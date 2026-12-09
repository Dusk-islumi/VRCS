use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::Value;
use tokio::net::UdpSocket;
use tokio::sync::{Notify, broadcast, mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::Message;

use crate::config::UniTextConfig;
use crate::mod_ext::output_router::{OscRelaySettings, unitext_allows_source_speaker};
use crate::models::{SpeakerIdentity, now_iso8601};
use crate::osc::ManualSendError;
use crate::osc::oscquery::{
    AvatarChangeProbe, OscQueryAdvertisement, OscQueryConsumer, OscQueryDiscovery,
    connect_ws_and_listen, fetch_avatar_change_id,
};
use crate::subtitle_output::PresentationEvent;

use layout::{UniTextLayout, build_test_screen, has_distinct_translation};
use protocol::{
    BaseViewport, DiffScheduler, LiveOscParamEvent, OSC_PARAM_HEIGHT, OSC_PARAM_LOCAL_CLEAR,
    OSC_PARAM_WIDTH, OscQueryAvatarInfo, Packet, ShadowCrt, UniTextTier, ViewportConfig,
    VirtualScreen, decode_live_osc_events, encode_osc_bundle, encode_visible_packet,
    parse_oscquery_avatar,
};

mod advance;
mod layout;
mod lut12;
mod protocol;

const DEFAULT_OSC_RECEIVE_PORT: u16 = 9001;
const QUEUE_CAPACITY: usize = 64;
const OVERFLOW_SCROLL_DWELL: Duration = Duration::from_millis(900);
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(100);
const IDLE_REFRESH_TICKS: u8 = 14;
const MAX_DEFERRED_ENTRIES: usize = 32;
const PROBE_TICK_INTERVAL: Duration = Duration::from_secs(4);
const FULL_AVATAR_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
const WS_RECONNECT_INITIAL_BACKOFF: Duration = Duration::from_secs(2);
const WS_RECONNECT_MAX_BACKOFF: Duration = Duration::from_secs(15);
const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const WS_STABLE_CONNECTION_DURATION: Duration = Duration::from_secs(10);
const UNITEXT_PARAM_PREFIX: &[u8] = b"/avatar/parameters/UniText_";
const UNITEXT_PARAM_NEEDLE: &[u8] = b"UniText_";
const AVATAR_CHANGE_NEEDLE: &[u8] = b"/avatar/change\0";

#[derive(Debug, Clone, Serialize)]
pub struct UniTextRuntimeStatus {
    pub enabled: bool,
    pub status: String,
    pub target: String,
    pub detected_tier: Option<String>,
    pub active_tier: Option<String>,
    pub last_error: Option<String>,
    pub last_sent_at: Option<String>,
}

enum UniTextCommand {
    ManualChatbox {
        key: String,
        source: String,
        original: String,
        translation: Option<String>,
        preserve_original: Option<bool>,
        responder: oneshot::Sender<Result<String, ManualSendError>>,
    },
    Test,
    Clear,
}

#[derive(Clone, PartialEq)]
struct ProbeState {
    connection: &'static str,
    avatar: OscQueryAvatarInfo,
    error: Option<String>,
}

impl Default for ProbeState {
    fn default() -> Self {
        Self {
            connection: "discovering",
            avatar: OscQueryAvatarInfo::default(),
            error: None,
        }
    }
}

#[derive(Clone)]
pub struct UniTextDispatcher {
    sender: mpsc::Sender<UniTextCommand>,
    config_tx: watch::Sender<(UniTextConfig, String)>,
    muted_tx: watch::Sender<Option<bool>>,
    routing_rx: watch::Receiver<OscRelaySettings>,
    status: Arc<Mutex<UniTextRuntimeStatus>>,
}

impl UniTextDispatcher {
    pub(crate) fn new_with_discovery(
        config: UniTextConfig,
        self_player_id: String,
        presentation_rx: broadcast::Receiver<PresentationEvent>,
        shutdown: watch::Receiver<bool>,
        discovery: OscQueryDiscovery,
        routing_rx: watch::Receiver<OscRelaySettings>,
    ) -> Self {
        discovery.set_enabled(OscQueryConsumer::UniText, config.enabled);
        let (sender, cmd_rx) = mpsc::channel(QUEUE_CAPACITY);
        let initial_status = initial_runtime_status(&config);
        let status = Arc::new(Mutex::new(initial_status));
        let (probe_enable_tx, probe_enable_rx) = watch::channel(config.enabled);
        let (probe_tx, probe_rx) = watch::channel(ProbeState::default());
        let (live_osc_tx, live_osc_rx) = mpsc::channel(QUEUE_CAPACITY);
        let (config_tx, config_rx) = watch::channel((config.clone(), self_player_id.clone()));
        let (muted_tx, muted_rx) = watch::channel(None);
        let avatar_change_notify = Arc::new(Notify::new());

        tokio::spawn(run_udp_osc_listener(
            DEFAULT_OSC_RECEIVE_PORT,
            probe_enable_rx.clone(),
            shutdown.clone(),
            live_osc_tx.clone(),
            Arc::clone(&avatar_change_notify),
        ));
        tokio::spawn(run_probe(
            probe_enable_rx,
            shutdown.clone(),
            probe_tx,
            live_osc_tx,
            avatar_change_notify,
            discovery,
        ));
        tokio::spawn(run_worker(
            config,
            self_player_id,
            cmd_rx,
            config_rx,
            muted_rx,
            routing_rx.clone(),
            presentation_rx,
            live_osc_rx,
            probe_enable_tx,
            probe_rx,
            shutdown,
            Arc::clone(&status),
        ));

        Self {
            sender,
            config_tx,
            muted_tx,
            routing_rx,
            status,
        }
    }

    pub fn update_config(&self, config: UniTextConfig, self_player_id: String) {
        {
            let mut status = self.status.lock().expect("UniText status lock");
            status.enabled = config.enabled;
            status.target = format!("127.0.0.1:{}", config.port);
            if !config.enabled {
                status.status = "disabled".into();
                status.active_tier = None;
                status.last_error = None;
            }
        }
        self.config_tx.send_replace((config, self_player_id));
    }

    pub fn is_enabled(&self) -> bool {
        self.status.lock().expect("UniText status lock").enabled
    }

    pub fn allows_source(&self, source: &str) -> bool {
        unitext_allows_source_speaker(source, None, &self.routing_rx.borrow())
    }

    #[allow(dead_code)]
    pub async fn send_manual(
        &self,
        key: String,
        original: String,
        translation: Option<String>,
        preserve_original: Option<bool>,
    ) -> Result<String, ManualSendError> {
        self.send_manual_with_source(key, original, translation, preserve_original, "manual")
            .await
    }

    pub async fn send_manual_with_source(
        &self,
        key: String,
        original: String,
        translation: Option<String>,
        preserve_original: Option<bool>,
        source: &str,
    ) -> Result<String, ManualSendError> {
        if !self.is_enabled() {
            return Err(ManualSendError {
                code: "unitext.disabled",
                detail: "UniText prop output is disabled".into(),
            });
        }
        if !self.allows_source(source) {
            return Ok(now_iso8601());
        }
        let (responder, receiver) = oneshot::channel();
        self.sender
            .try_send(UniTextCommand::ManualChatbox {
                key,
                source: source.to_owned(),
                original,
                translation,
                preserve_original,
                responder,
            })
            .map_err(|_| ManualSendError {
                code: "unitext.queue_full",
                detail: "UniText command queue is full".into(),
            })?;
        tokio::time::timeout(Duration::from_secs(5), receiver)
            .await
            .map_err(|_| ManualSendError {
                code: "unitext.queue_full",
                detail: "UniText send timed out".into(),
            })?
            .map_err(|_| ManualSendError {
                code: "unitext.queue_full",
                detail: "UniText worker stopped before handling the message".into(),
            })?
    }

    pub fn update_mute_status(&self, muted: Option<bool>) {
        self.muted_tx.send_if_modified(|current| {
            if *current == muted {
                false
            } else {
                *current = muted;
                true
            }
        });
    }

    pub fn queue_test(&self) -> Result<(), &'static str> {
        let status = self.status();
        if !status.enabled {
            return Err("unitext.disabled");
        }
        if status.active_tier.is_none() {
            return Err("unitext.not_detected");
        }
        self.sender
            .try_send(UniTextCommand::Test)
            .map_err(|_| "unitext.queue_full")
    }

    pub fn clear(&self) -> Result<(), &'static str> {
        let status = self.status();
        if !status.enabled {
            return Err("unitext.disabled");
        }
        self.sender
            .try_send(UniTextCommand::Clear)
            .map_err(|_| "unitext.queue_full")
    }

    pub fn status(&self) -> UniTextRuntimeStatus {
        self.status.lock().expect("UniText status lock").clone()
    }
}

fn initial_runtime_status(config: &UniTextConfig) -> UniTextRuntimeStatus {
    let manual_tier = UniTextTier::from_str_name(&config.tier);
    UniTextRuntimeStatus {
        enabled: config.enabled,
        status: if !config.enabled {
            "disabled".into()
        } else if manual_tier.is_some() {
            "ready".into()
        } else {
            "discovering".into()
        },
        target: format!("127.0.0.1:{}", config.port),
        detected_tier: None,
        active_tier: if config.enabled {
            manual_tier.map(|t| t.as_str().into())
        } else {
            None
        },
        last_error: None,
        last_sent_at: None,
    }
}

struct DeferredEntry {
    utterance_id: Option<String>,
    subtitle_id: Option<i64>,
    source: String,
    speaker: Option<SpeakerIdentity>,
    original: String,
    translation: Option<String>,
}

struct WorkerSession {
    config: UniTextConfig,
    routing: OscRelaySettings,
    deferred: VecDeque<DeferredEntry>,
    layout: UniTextLayout,
    target: VirtualScreen,
    shadow: ShadowCrt,
    scheduler: DiffScheduler,
    base_viewport: BaseViewport,
    live_width: f64,
    live_height: f64,
    last_polled_axes: Option<(f64, f64)>,
    had_connected_probe: bool,
    viewport: ViewportConfig,
    pending_viewport: Option<(ViewportConfig, Instant)>,
    showing_test_screen: bool,
    force_clear_all: bool,
    refresh_row: usize,
    idle_ticks: u8,
    active_since_view_refresh: u8,
    needs_nop: bool,
    need_visible_sync: bool,
    muted: Option<bool>,
    last_content_at: Option<Instant>,
    overflow_ready_since: Option<Instant>,
    last_avatar_id: Option<String>,
    last_local_clear: bool,
    send_geometry: bool,
    active_tier: Option<UniTextTier>,
}

fn probe_supports_geometry(probe: &ProbeState) -> bool {
    probe.connection == "connected"
        && (probe.avatar.proto_ver.unwrap_or(1) >= 2 || probe.avatar.has_resize_axes)
}

impl WorkerSession {
    fn new(config: UniTextConfig, initial_probe: &ProbeState) -> Self {
        let base_viewport = resolve_base_viewport(initial_probe);
        let live_width = initial_probe.avatar.width;
        let live_height = initial_probe.avatar.height;
        let had_connected_probe = initial_probe.connection == "connected";
        let last_polled_axes = had_connected_probe.then_some((live_width, live_height));
        let viewport = base_viewport.resolve_live(live_width, live_height);
        let active_tier = resolve_active_tier(&config, initial_probe);
        let send_geometry = probe_supports_geometry(initial_probe);
        let mut target = VirtualScreen::new(viewport.cols, viewport.rows);
        target.geometry = send_geometry.then_some((viewport.rows, viewport.row_px));

        Self {
            config,
            routing: OscRelaySettings::default(),
            deferred: VecDeque::new(),
            layout: UniTextLayout::default(),
            target,
            shadow: ShadowCrt::new(viewport.rows),
            scheduler: DiffScheduler::default(),
            base_viewport,
            live_width,
            live_height,
            last_polled_axes,
            had_connected_probe,
            viewport,
            pending_viewport: None,
            showing_test_screen: false,
            force_clear_all: false,
            refresh_row: 0,
            idle_ticks: 0,
            active_since_view_refresh: 0,
            needs_nop: false,
            need_visible_sync: false,
            muted: None,
            last_content_at: None,
            overflow_ready_since: None,
            last_avatar_id: None,
            last_local_clear: false,
            send_geometry,
            active_tier,
        }
    }

    fn set_routing(&mut self, routing: OscRelaySettings) {
        self.routing = routing;
    }

    fn sync_target_geometry(&mut self) {
        self.target.geometry = self
            .send_geometry
            .then_some((self.viewport.rows, self.viewport.row_px));
    }

    fn clear_display(&mut self, emit_clear_all: bool) {
        self.deferred.clear();
        self.layout.clear(&mut self.target);
        self.shadow.reset_cleared();
        self.scheduler.reset();
        self.showing_test_screen = false;
        self.needs_nop = false;
        self.overflow_ready_since = None;
        self.last_content_at = None;
        self.force_clear_all = emit_clear_all && self.config.enabled && self.active_tier.is_some();
    }

    fn apply_viewport_transition(&mut self, next_viewport: ViewportConfig) {
        if next_viewport.rows != self.viewport.rows || next_viewport.cols != self.viewport.cols {
            self.viewport = next_viewport;
            self.target = VirtualScreen::new(self.viewport.cols, self.viewport.rows);
            self.shadow = ShadowCrt::new(self.viewport.rows);
            self.scheduler.reset();
            self.refresh_row = 0;
            self.overflow_ready_since = None;
            if self.showing_test_screen {
                self.target = build_test_screen(self.viewport);
            } else {
                self.layout.reset_viewport();
                self.layout
                    .sync_to_screen(&mut self.target, &self.config, self.viewport);
            }
            self.sync_target_geometry();
            if self.config.enabled && self.active_tier.is_some() {
                self.force_clear_all = true;
                self.needs_nop = false;
            }
        } else if next_viewport != self.viewport {
            let row_page_changed = next_viewport.send_row_page != self.viewport.send_row_page;
            self.viewport = next_viewport;
            self.overflow_ready_since = None;
            if self.showing_test_screen {
                self.target = build_test_screen(self.viewport);
            } else {
                self.layout.reset_viewport();
                self.layout
                    .sync_to_screen(&mut self.target, &self.config, self.viewport);
            }
            self.sync_target_geometry();
            if row_page_changed && !self.target.is_empty() {
                self.shadow.invalidate_all();
            }
        }
    }

    fn schedule_resize_debounce(&mut self, now: Instant) {
        let candidate = self
            .base_viewport
            .resolve_live(self.live_width, self.live_height);
        if candidate == self.viewport {
            self.pending_viewport = None;
        } else if self.pending_viewport.is_none_or(|(p, _)| p != candidate) {
            self.pending_viewport = Some((candidate, now + RESIZE_DEBOUNCE));
        }
    }

    fn flush_pending_resize(&mut self) {
        if let Some((next_viewport, _)) = self.pending_viewport.take()
            && next_viewport != self.viewport
        {
            self.apply_viewport_transition(next_viewport);
        }
    }

    fn handle_probe_update(&mut self, probe: &ProbeState) {
        if !self.last_local_clear && probe.avatar.local_clear {
            self.clear_display(false);
        }
        self.last_local_clear = probe.avatar.local_clear;

        let avatar_changed =
            probe.avatar.avatar_id.is_some() && probe.avatar.avatar_id != self.last_avatar_id;
        if probe.avatar.avatar_id.is_some() {
            self.last_avatar_id = probe.avatar.avatar_id.clone();
        }

        let next_base = resolve_base_viewport(probe);
        let base_changed = next_base != self.base_viewport;
        let newly_connected = !self.had_connected_probe && probe.connection == "connected";
        let polled_axes = (probe.avatar.width, probe.avatar.height);
        let polled_axes_changed = self.last_polled_axes != Some(polled_axes);
        if probe.connection == "connected" {
            self.had_connected_probe = true;
            self.last_polled_axes = Some(polled_axes);
        }
        if newly_connected || avatar_changed || base_changed || polled_axes_changed {
            self.live_width = probe.avatar.width;
            self.live_height = probe.avatar.height;
        }
        self.base_viewport = next_base;
        self.pending_viewport = None;

        let next_viewport = self
            .base_viewport
            .resolve_live(self.live_width, self.live_height);
        let size_changed =
            next_viewport.rows != self.viewport.rows || next_viewport.cols != self.viewport.cols;
        let viewport_changed = next_viewport != self.viewport;
        let next_tier = resolve_active_tier(&self.config, probe);
        let tier_changed = next_tier != self.active_tier;
        self.active_tier = next_tier;
        self.send_geometry = probe_supports_geometry(probe);

        if viewport_changed {
            self.apply_viewport_transition(next_viewport);
        } else {
            self.sync_target_geometry();
        }

        if avatar_changed {
            self.shadow = ShadowCrt::new(self.viewport.rows);
        }

        if self.config.enabled
            && self.active_tier.is_some()
            && (avatar_changed || size_changed || tier_changed)
        {
            self.scheduler.reset();
            self.overflow_ready_since = None;
            if size_changed || self.target.is_empty() {
                self.force_clear_all = true;
            } else {
                self.shadow.invalidate_all();
            }
        }
    }

    fn handle_live_osc_event(&mut self, event: LiveOscParamEvent, now: Instant) {
        if !self.config.enabled {
            return;
        }
        match event {
            LiveOscParamEvent::Width(w) => {
                self.live_width = w;
                self.schedule_resize_debounce(now);
            }
            LiveOscParamEvent::Height(h) => {
                self.live_height = h;
                self.schedule_resize_debounce(now);
            }
            LiveOscParamEvent::LocalClear(val) => {
                if !self.last_local_clear && val {
                    self.clear_display(false);
                }
                self.last_local_clear = val;
            }
        }
    }

    fn handle_presentation_event(&mut self, event: PresentationEvent, now: Instant) {
        if !self.config.enabled {
            return;
        }
        if apply_presentation_event(
            &mut self.layout,
            &mut self.deferred,
            &mut self.target,
            event,
            &self.config,
            self.muted,
            &self.routing,
        ) {
            self.showing_test_screen = false;
            self.layout
                .sync_to_screen(&mut self.target, &self.config, self.viewport);
            self.overflow_ready_since = None;
            self.last_content_at = (!self.target.is_empty()).then_some(now);
        }
    }

    fn next_tick_packet(&mut self, tier: UniTextTier, now: Instant) -> Option<Packet> {
        if self.config.clear_after_seconds > 0
            && !self.target.is_empty()
            && !self.layout.has_pending_overflow()
            && self.last_content_at.is_some_and(|at| {
                now.saturating_duration_since(at)
                    >= Duration::from_secs(self.config.clear_after_seconds as u64)
            })
        {
            self.clear_display(true);
        }

        if self.force_clear_all {
            self.force_clear_all = false;
            self.needs_nop = true;
            self.idle_ticks = 0;
            self.overflow_ready_since = None;
            return Some(Packet::clear_all(tier));
        }

        if let Some(pkt) = self
            .scheduler
            .next_packet(&self.target, &self.shadow, tier, now)
        {
            self.idle_ticks = 0;
            self.overflow_ready_since = None;
            self.needs_nop = pkt.ctrl != protocol::CTRL_NOP;
            return Some(pkt);
        }

        if self.needs_nop {
            self.needs_nop = false;
            self.overflow_ready_since = None;
            return Some(Packet::nop(tier));
        }

        if self.layout.has_pending_overflow() {
            self.idle_ticks = 0;
            let ready_at = *self.overflow_ready_since.get_or_insert(now);
            if now.duration_since(ready_at) >= OVERFLOW_SCROLL_DWELL
                && self
                    .layout
                    .advance_overflow(&mut self.target, &self.config, self.viewport)
            {
                self.overflow_ready_since = None;
                self.last_content_at = Some(now);
                return self
                    .scheduler
                    .next_packet(&self.target, &self.shadow, tier, now)
                    .inspect(|pkt| {
                        self.needs_nop = pkt.ctrl != protocol::CTRL_NOP;
                    });
            }
            return None;
        }

        if !self.target.is_empty() {
            self.overflow_ready_since = None;
            self.idle_ticks = self.idle_ticks.saturating_add(1);
            if self.idle_ticks >= IDLE_REFRESH_TICKS {
                self.idle_ticks = 0;
                let rows = self.target.rows;
                let prev_refresh = self.refresh_row % rows;
                let mut invalidated = false;
                for step in 0..rows {
                    let vr = (prev_refresh + step) % rows;
                    let phys = self.target.visual_to_physical(vr);
                    if self.target.row_has_content_or_style(phys) {
                        let occupied_cols = occupied_row_cols(&self.target, &self.shadow, phys);
                        if occupied_cols >= self.target.cols {
                            self.shadow.invalidate_occupied_row(phys, &self.target);
                        } else {
                            self.shadow.invalidate_row(phys, occupied_cols);
                        }
                        self.refresh_row = (vr + 1) % rows;
                        invalidated = true;
                        break;
                    }
                }
                if !invalidated {
                    self.shadow.invalidate_view();
                    self.refresh_row = (prev_refresh + 1) % rows;
                }
                if self.refresh_row <= prev_refresh && self.target.geometry.is_some() {
                    self.shadow.invalidate_geometry();
                }
            }
            return None;
        }

        self.overflow_ready_since = None;
        None
    }
}

async fn wait_resize_debounce(pending: Option<(ViewportConfig, Instant)>) {
    match pending {
        Some((_, deadline)) => {
            tokio::time::sleep(deadline.saturating_duration_since(Instant::now())).await;
        }
        None => std::future::pending().await,
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_worker(
    config: UniTextConfig,
    self_player_id: String,
    mut cmd_rx: mpsc::Receiver<UniTextCommand>,
    mut config_rx: watch::Receiver<(UniTextConfig, String)>,
    mut muted_rx: watch::Receiver<Option<bool>>,
    mut routing_rx: watch::Receiver<OscRelaySettings>,
    mut presentation_rx: broadcast::Receiver<PresentationEvent>,
    mut live_osc_rx: mpsc::Receiver<LiveOscParamEvent>,
    probe_enable_tx: watch::Sender<bool>,
    mut probe_rx: watch::Receiver<ProbeState>,
    mut shutdown: watch::Receiver<bool>,
    status: Arc<Mutex<UniTextRuntimeStatus>>,
) {
    let socket = match UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).await {
        Ok(socket) => Some(socket),
        Err(error) => {
            set_error_status(&status, &config, format!("UDP bind failed: {error}"));
            None
        }
    };

    let mut session = WorkerSession::new(config, &probe_rx.borrow());
    session.set_routing(routing_rx.borrow_and_update().clone());
    session.layout.set_self_player_name(&self_player_id);
    let mut routing_open = true;

    let mut ticker = tokio::time::interval(Duration::from_millis(
        session.config.interval_ms.max(80) as u64,
    ));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    refresh_status(
        &status,
        &session.config,
        &probe_rx.borrow(),
        session.active_tier,
    );

    loop {
        if *shutdown.borrow() {
            break;
        }
        tokio::select! {
            _ = shutdown.changed() => break,
            changed = config_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                let (next, self_player_id) = config_rx.borrow_and_update().clone();
                let interval_changed = next.interval_ms != session.config.interval_ms;
                let became_enabled = !session.config.enabled && next.enabled;
                let preserve_changed =
                    session.config.preserve_original_text != next.preserve_original_text;
                let show_player_id_changed = session.config.show_player_id != next.show_player_id;
                let player_name_changed =
                    session.layout.set_self_player_name(&self_player_id);
                session.config = next;
                probe_enable_tx.send_if_modified(|enabled| {
                    if *enabled == session.config.enabled {
                        false
                    } else {
                        *enabled = session.config.enabled;
                        true
                    }
                });
                if interval_changed {
                    ticker = tokio::time::interval(Duration::from_millis(session.config.interval_ms.max(80) as u64));
                    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                }
                let next_tier = resolve_active_tier(&session.config, &probe_rx.borrow());
                if !session.config.enabled {
                    session.need_visible_sync = false;
                    session.force_clear_all = false;
                    session.needs_nop = false;
                    session.overflow_ready_since = None;
                    session.pending_viewport = None;
                    session.scheduler.reset();
                } else if became_enabled || next_tier != session.active_tier {
                    session.active_tier = next_tier;
                    if session.active_tier.is_some() {
                        session.scheduler.reset();
                        session.overflow_ready_since = None;
                        if !session.showing_test_screen {
                            session.layout.sync_to_screen(
                                &mut session.target,
                                &session.config,
                                session.viewport,
                            );
                        }
                        if session.target.is_empty() {
                            session.force_clear_all = true;
                        } else {
                            session.shadow.invalidate_all();
                        }
                    }
                } else if (preserve_changed || show_player_id_changed || player_name_changed)
                    && !session.showing_test_screen
                {
                    session.overflow_ready_since = None;
                    session.layout.sync_to_screen(
                        &mut session.target,
                        &session.config,
                        session.viewport,
                    );
                }
                session.active_tier = next_tier;
                refresh_status(&status, &session.config, &probe_rx.borrow(), session.active_tier);
            }
            changed = muted_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                session.muted = *muted_rx.borrow_and_update();
            }
            changed = routing_rx.changed(), if routing_open => {
                match changed {
                    Ok(()) => session.set_routing(routing_rx.borrow_and_update().clone()),
                    Err(_) => routing_open = false,
                }
            }
            cmd = cmd_rx.recv() => match cmd {
                None => break,
                Some(UniTextCommand::ManualChatbox {
                    key,
                    source,
                    original,
                    translation,
                    preserve_original,
                    responder,
                }) => {
                    let result = if !session.config.enabled {
                        Err(ManualSendError {
                            code: "unitext.disabled",
                            detail: "UniText prop output is disabled".into(),
                        })
                    } else if !unitext_allows_source_speaker(&source, None, &session.routing) {
                        Ok(now_iso8601())
                    } else if session.active_tier.is_none() {
                        Err(ManualSendError {
                            code: "unitext.not_detected",
                            detail: "UniText avatar parameters have not been detected yet".into(),
                        })
                    } else {
                        session.showing_test_screen = false;
                        session.layout.upsert_manual_chatbox(
                            key,
                            original,
                            translation,
                            preserve_original,
                        );
                        session.layout.sync_to_screen(
                            &mut session.target,
                            &session.config,
                            session.viewport,
                        );
                        session.overflow_ready_since = None;
                        session.last_content_at = Some(Instant::now());
                        Ok(now_iso8601())
                    };
                    let _ = responder.send(result);
                }
                Some(UniTextCommand::Test) => {
                    if session.config.enabled && session.active_tier.is_some() {
                        session.need_visible_sync = true;
                        session.layout.clear(&mut session.target);
                        session.target = build_test_screen(session.viewport);
                        session.sync_target_geometry();
                        session.showing_test_screen = true;
                        session.shadow.reset_cleared();
                        session.scheduler.reset();
                        session.needs_nop = false;
                        session.overflow_ready_since = None;
                        session.force_clear_all = true;
                        session.last_content_at = Some(Instant::now());
                    }
                }
                Some(UniTextCommand::Clear) => {
                    session.clear_display(true);
                }
            },
            changed = probe_rx.changed() => {
                if changed.is_ok() {
                    let probe = probe_rx.borrow().clone();
                    session.handle_probe_update(&probe);
                    refresh_status(&status, &session.config, &probe, session.active_tier);
                }
            }
            live_ev = live_osc_rx.recv() => match live_ev {
                Some(ev) => session.handle_live_osc_event(ev, Instant::now()),
                None => break,
            },
            _ = wait_resize_debounce(session.pending_viewport) => {
                session.flush_pending_resize();
            }
            event = presentation_rx.recv() => match event {
                Ok(ev) => session.handle_presentation_event(ev, Instant::now()),
                Err(broadcast::error::RecvError::Lagged(dropped)) => {
                    tracing::warn!(dropped, "UniText presentation stream lagged; resyncing display state");
                    session.showing_test_screen = false;
                    session.layout.sync_to_screen(
                        &mut session.target,
                        &session.config,
                        session.viewport,
                    );
                    session.shadow.invalidate_all();
                    session.need_visible_sync =
                        session.config.enabled && session.active_tier.is_some();
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = ticker.tick() => {
                if !session.config.enabled {
                    continue;
                }
                let Some(tier) = session.active_tier else {
                    continue;
                };
                let Some(sock) = socket.as_ref() else {
                    continue;
                };

                let now = Instant::now();
                let packet_to_send = session.next_tick_packet(tier, now);

                if session.need_visible_sync {
                    session.need_visible_sync = false;
                    if let Ok(bytes) = encode_visible_packet(true) {
                        let _ = sock
                            .send_to(
                                &bytes,
                                SocketAddrV4::new(Ipv4Addr::LOCALHOST, session.config.port),
                            )
                            .await;
                    }
                }

                if let Some(pkt) = packet_to_send {
                    let n_bytes = tier.payload_bytes();
                    match encode_osc_bundle(
                        &pkt,
                        n_bytes,
                        session.viewport.send_bank,
                        session.viewport.send_row_page,
                    )
                    .map(|bytes| {
                        (
                            bytes,
                            SocketAddrV4::new(Ipv4Addr::LOCALHOST, session.config.port),
                        )
                    }) {
                        Ok((bytes, addr)) => match sock.send_to(&bytes, addr).await {
                            Ok(_) => {
                                session.shadow.apply(&pkt, n_bytes);
                                if matches!(
                                    pkt.ctrl,
                                    protocol::CTRL_SET_VIEW
                                        | protocol::CTRL_CLEAR_ALL
                                        | protocol::CTRL_NOP
                                ) {
                                    session.active_since_view_refresh = 0;
                                } else if !session.target.is_empty() {
                                    session.active_since_view_refresh =
                                        session.active_since_view_refresh.saturating_add(1);
                                    if session.active_since_view_refresh >= 8 {
                                        session.active_since_view_refresh = 0;
                                        session.shadow.invalidate_view();
                                    }
                                }
                                mark_sent(&status);
                            }
                            Err(error) => {
                                set_error_status(&status, &session.config, error.to_string());
                            }
                        },
                        Err(error) => set_error_status(&status, &session.config, error),
                    }
                }
            }
        }
    }
}

fn occupied_row_cols(target: &VirtualScreen, shadow: &ShadowCrt, phys_row: usize) -> usize {
    for col in (0..target.cols).rev() {
        if target.cell(phys_row, col) != 0 || shadow.cell(phys_row, col) != 0 {
            return col + 1;
        }
    }
    0
}

fn is_non_self_source(source: &str) -> bool {
    matches!(source, "speaker" | "vrchat_chatbox" | "game_ocr")
}

fn source_allowed(
    source: &str,
    speaker: Option<&SpeakerIdentity>,
    config: &UniTextConfig,
    muted: Option<bool>,
    routing: &OscRelaySettings,
) -> bool {
    let coarse_allowed = match source {
        "microphone" => {
            config.include_microphone && !(config.mute_sync_enabled && muted == Some(true))
        }
        "speaker" | "vrchat_chatbox" | "game_ocr" => config.include_speaker,
        _ => false,
    };
    coarse_allowed && unitext_allows_source_speaker(source, speaker, routing)
}

fn source_allowed_for_reset(
    source: &str,
    config: &UniTextConfig,
    muted: Option<bool>,
    routing: &OscRelaySettings,
) -> bool {
    if source == "speaker" {
        return config.include_speaker
            && (routing.unitext.include_world_audio || routing.unitext.include_player_voices);
    }
    source_allowed(source, None, config, muted, routing)
}

fn push_deferred(deferred: &mut VecDeque<DeferredEntry>, entry: DeferredEntry) {
    deferred.retain(|existing| {
        let same_sub = entry.subtitle_id.is_some() && existing.subtitle_id == entry.subtitle_id;
        let same_utt = entry.utterance_id.is_some() && existing.utterance_id == entry.utterance_id;
        !(same_sub || same_utt)
    });
    while deferred.len() >= MAX_DEFERRED_ENTRIES {
        deferred.pop_front();
    }
    deferred.push_back(entry);
}

fn merge_speaker_identity(target: &mut Option<SpeakerIdentity>, update: &SpeakerIdentity) {
    let merged_display_name = update
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| target.as_ref().and_then(|s| s.display_name.clone()));
    let merged_user_id = update
        .user_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| target.as_ref().and_then(|s| s.user_id.clone()));
    *target = Some(SpeakerIdentity {
        id: update.id.clone(),
        index: update.index,
        display_name: merged_display_name,
        user_id: merged_user_id,
    });
}

fn apply_presentation_event(
    layout: &mut UniTextLayout,
    deferred: &mut VecDeque<DeferredEntry>,
    target: &mut VirtualScreen,
    event: PresentationEvent,
    config: &UniTextConfig,
    muted: Option<bool>,
    routing: &OscRelaySettings,
) -> bool {
    match event {
        PresentationEvent::RecognitionPartial {
            source, speaker, ..
        } => {
            if source_allowed(&source, speaker.as_ref(), config, muted, routing) {
                layout.set_status(1, target);
            }
            false
        }
        PresentationEvent::TranslationPartial { subtitle_id, .. } => {
            let tracked = layout.subtitle_source_speaker(subtitle_id).or_else(|| {
                deferred
                    .iter()
                    .find(|entry| entry.subtitle_id == Some(subtitle_id))
                    .map(|entry| (entry.source.as_str(), entry.speaker.as_ref()))
            });
            if let Some((source, speaker)) = tracked
                && source_allowed(source, speaker, config, muted, routing)
            {
                layout.set_status(2, target);
            }
            false
        }
        PresentationEvent::RecognitionCancelled {
            utterance_id,
            source,
        } => {
            deferred.retain(|entry| entry.utterance_id.as_deref() != Some(utterance_id.as_str()));
            if source_allowed_for_reset(&source, config, muted, routing) {
                return layout.cancel_utterance(&utterance_id);
            }
            false
        }
        PresentationEvent::RecognitionReset { source } => {
            if source_allowed_for_reset(&source, config, muted, routing) {
                layout.set_status(0, target);
            }
            false
        }
        PresentationEvent::Final {
            utterance_id,
            subtitle,
        } => {
            deferred.retain(|existing| {
                let same_sub =
                    subtitle.id.is_some() && existing.subtitle_id == subtitle.id;
                let same_utt =
                    utterance_id.is_some() && existing.utterance_id == utterance_id;
                !(same_sub || same_utt)
            });

            let first_distinct_translation = subtitle
                .translations
                .iter()
                .find(|t| has_distinct_translation(&subtitle.text, &t.text))
                .map(|t| t.text.clone());

            let allowed = source_allowed(
                &subtitle.source,
                subtitle.speaker.as_ref(),
                config,
                muted,
                routing,
            );
            if !allowed {
                let removed_live = utterance_id
                    .as_deref()
                    .is_some_and(|uid| layout.cancel_utterance(uid));
                if subtitle.source == "speaker"
                    && config.include_speaker
                    && subtitle.speaker.is_some()
                    && routing.unitext.filter_vrc_players_by_voiceprint
                {
                    push_deferred(
                        deferred,
                        DeferredEntry {
                            utterance_id,
                            subtitle_id: subtitle.id,
                            source: subtitle.source,
                            speaker: subtitle.speaker,
                            original: subtitle.text,
                            translation: first_distinct_translation,
                        },
                    );
                }
                return removed_live;
            }

            let skip_untranslated =
                routing.unitext.skip_untranslated && is_non_self_source(&subtitle.source);
            if skip_untranslated && first_distinct_translation.is_none() {
                let removed_live = utterance_id
                    .as_deref()
                    .is_some_and(|uid| layout.cancel_utterance(uid));
                if subtitle.id.is_some() {
                    push_deferred(
                        deferred,
                        DeferredEntry {
                            utterance_id,
                            subtitle_id: subtitle.id,
                            source: subtitle.source,
                            speaker: subtitle.speaker,
                            original: subtitle.text,
                            translation: None,
                        },
                    );
                }
                return removed_live;
            }

            let first_translation = if skip_untranslated {
                first_distinct_translation
            } else {
                subtitle.translations.first().map(|t| t.text.clone())
            };
            layout.upsert_final(
                utterance_id.as_deref(),
                subtitle.id,
                &subtitle.source,
                subtitle.speaker.as_ref(),
                subtitle.text,
            );
            if let (Some(id), Some(text)) = (subtitle.id, first_translation) {
                layout.update_translation(id, text, true);
            }
            true
        }
        PresentationEvent::TranslationCompleted {
            subtitle_id,
            translation,
            preferred,
        } => {
            if let Some(idx) = deferred
                .iter()
                .position(|entry| entry.subtitle_id == Some(subtitle_id))
            {
                let distinct =
                    has_distinct_translation(&deferred[idx].original, &translation.text);
                let skip_untranslated = routing.unitext.skip_untranslated
                    && is_non_self_source(&deferred[idx].source);
                if !distinct {
                    if skip_untranslated && target.status == 2 {
                        layout.set_status(0, target);
                    }
                    return false;
                }
                let allowed = source_allowed(
                    &deferred[idx].source,
                    deferred[idx].speaker.as_ref(),
                    config,
                    muted,
                    routing,
                );
                if !allowed {
                    if preferred || deferred[idx].translation.is_none() {
                        deferred[idx].translation = Some(translation.text);
                    }
                    return false;
                }
                let entry = deferred.remove(idx).expect("deferred entry index valid");
                layout.upsert_final(
                    entry.utterance_id.as_deref(),
                    entry.subtitle_id,
                    &entry.source,
                    entry.speaker.as_ref(),
                    entry.original,
                );
                layout.update_translation(subtitle_id, translation.text, preferred);
                return true;
            }
            layout.update_translation(subtitle_id, translation.text, preferred)
        }
        PresentationEvent::LiveTranslationUpdated { source, snapshot } => {
            if !source_allowed(&source, snapshot.speaker.as_ref(), config, muted, routing) {
                let mut removed = layout.cancel_utterance(&snapshot.utterance_id);
                if let Some(src_uid) = snapshot.source_utterance_id.as_deref() {
                    removed |= layout.cancel_utterance(src_uid);
                }
                return removed;
            }
            if routing.unitext.skip_untranslated && is_non_self_source(&source) {
                return false;
            }
            let live_translation = if routing.unitext.hybrid_streaming {
                if snapshot.text.trim().is_empty() {
                    return false;
                }
                String::new()
            } else {
                snapshot.translation
            };
            layout.upsert_live(
                &snapshot.utterance_id,
                snapshot.source_utterance_id.as_deref(),
                &source,
                snapshot.speaker.as_ref(),
                snapshot.text,
                live_translation,
            )
        }
        PresentationEvent::SpeakerUpdated { speaker } => {
            let mut changed = layout.update_speaker_filtered(&speaker, |src, sp| {
                source_allowed(src, sp, config, muted, routing)
            });
            let mut idx = 0;
            while idx < deferred.len() {
                let matches = deferred[idx]
                    .speaker
                    .as_ref()
                    .is_some_and(|sp| sp.id == speaker.id);
                if !matches {
                    idx += 1;
                    continue;
                }
                merge_speaker_identity(&mut deferred[idx].speaker, &speaker);
                let allowed = source_allowed(
                    &deferred[idx].source,
                    deferred[idx].speaker.as_ref(),
                    config,
                    muted,
                    routing,
                );
                if !allowed {
                    deferred.remove(idx);
                    continue;
                }
                let needs_translation = routing.unitext.skip_untranslated
                    && is_non_self_source(&deferred[idx].source);
                let has_ready_translation = deferred[idx]
                    .translation
                    .as_deref()
                    .is_some_and(|t| has_distinct_translation(&deferred[idx].original, t));
                if !needs_translation || has_ready_translation {
                    let entry = deferred.remove(idx).expect("deferred entry index valid");
                    layout.upsert_final(
                        entry.utterance_id.as_deref(),
                        entry.subtitle_id,
                        &entry.source,
                        entry.speaker.as_ref(),
                        entry.original,
                    );
                    if let (Some(sub_id), Some(trans)) = (entry.subtitle_id, entry.translation) {
                        layout.update_translation(sub_id, trans, true);
                    }
                    changed = true;
                    continue;
                }
                idx += 1;
            }
            changed
        }
    }
}

fn resolve_base_viewport(probe: &ProbeState) -> BaseViewport {
    if probe.connection == "connected" && probe.avatar.has_unitext_params {
        probe.avatar.base_viewport
    } else {
        BaseViewport::default()
    }
}

fn resolve_active_tier(config: &UniTextConfig, probe: &ProbeState) -> Option<UniTextTier> {
    if !config.enabled {
        return None;
    }
    UniTextTier::from_str_name(&config.tier).or(probe.avatar.tier)
}

fn refresh_status(
    status_lock: &Arc<Mutex<UniTextRuntimeStatus>>,
    config: &UniTextConfig,
    probe: &ProbeState,
    active_tier: Option<UniTextTier>,
) {
    let mut guard = status_lock.lock().expect("UniText status lock");
    let status = if !config.enabled {
        "disabled"
    } else if active_tier.is_some() {
        "ready"
    } else if probe.connection == "connected" {
        "not_detected"
    } else {
        "discovering"
    };
    guard.enabled = config.enabled;
    guard.status = status.into();
    guard.target = format!("127.0.0.1:{}", config.port);
    guard.detected_tier = probe.avatar.tier.map(|t| t.as_str().into());
    guard.active_tier = active_tier.map(|t| t.as_str().into());
    guard.last_error = if config.enabled && active_tier.is_none() {
        probe.error.clone()
    } else {
        None
    };
}

fn mark_sent(status_lock: &Arc<Mutex<UniTextRuntimeStatus>>) {
    let mut guard = status_lock.lock().expect("UniText status lock");
    guard.last_sent_at = Some(now_iso8601());
    if guard.status == "error" && guard.active_tier.is_some() {
        guard.status = "ready".into();
        guard.last_error = None;
    }
}

fn set_error_status(
    status_lock: &Arc<Mutex<UniTextRuntimeStatus>>,
    config: &UniTextConfig,
    error: String,
) {
    let mut guard = status_lock.lock().expect("UniText status lock");
    guard.enabled = config.enabled;
    guard.target = format!("127.0.0.1:{}", config.port);
    guard.status = "error".into();
    guard.last_error = Some(error);
}

#[inline]
fn bytes_contain_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.len() < needle.len() {
        return false;
    }
    let first = needle[0];
    let last_start = haystack.len() - needle.len();
    let mut i = 0;
    while i <= last_start {
        if let Some(rel) = haystack[i..=last_start].iter().position(|&b| b == first) {
            let pos = i + rel;
            if &haystack[pos..pos + needle.len()] == needle {
                return true;
            }
            i = pos + 1;
        } else {
            break;
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UdpOscPrefilterMatch {
    has_unitext_param: bool,
    has_avatar_change: bool,
}

/// Zero-allocation byte prefilter for high-frequency (60–90 Hz) VRChat UDP 9001 traffic.
/// Rejects unrelated avatar parameter packets without invoking `rosc::decoder::decode_udp`.
#[inline]
fn prefilter_udp_osc_packet(raw: &[u8]) -> UdpOscPrefilterMatch {
    if raw.starts_with(UNITEXT_PARAM_PREFIX) {
        return UdpOscPrefilterMatch {
            has_unitext_param: true,
            has_avatar_change: false,
        };
    }
    if raw.starts_with(AVATAR_CHANGE_NEEDLE) {
        return UdpOscPrefilterMatch {
            has_unitext_param: false,
            has_avatar_change: true,
        };
    }
    if raw.starts_with(b"#bundle\0") && raw.len() > 16 {
        let body = &raw[16..];
        return UdpOscPrefilterMatch {
            has_unitext_param: bytes_contain_subslice(body, UNITEXT_PARAM_NEEDLE),
            has_avatar_change: bytes_contain_subslice(body, AVATAR_CHANGE_NEEDLE),
        };
    }
    UdpOscPrefilterMatch {
        has_unitext_param: false,
        has_avatar_change: false,
    }
}

async fn run_udp_osc_listener(
    port: u16,
    mut enabled: watch::Receiver<bool>,
    mut shutdown: watch::Receiver<bool>,
    live_osc_tx: mpsc::Sender<LiveOscParamEvent>,
    avatar_change_notify: Arc<Notify>,
) {
    loop {
        if *shutdown.borrow() {
            break;
        }
        if !*enabled.borrow() {
            tokio::select! {
                _ = shutdown.changed() => continue,
                _ = enabled.changed() => continue,
            }
        }

        let bound = match UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).await {
            Ok(socket) => Ok((socket, None)),
            Err(primary_error) => match UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
                .await
            {
                Ok(socket) => {
                    let fallback_port = socket.local_addr().map(|addr| addr.port()).unwrap_or(0);
                    if fallback_port == 0 {
                        Err(primary_error)
                    } else {
                        match OscQueryAdvertisement::start(fallback_port).await {
                            Ok(ad) => {
                                tracing::info!(
                                    preferred_port = port,
                                    fallback_port,
                                    %primary_error,
                                    "UniText preferred UDP port busy; using ephemeral port advertised via OSCQuery"
                                );
                                Ok((socket, Some(ad)))
                            }
                            Err(ad_error) => {
                                tracing::debug!(
                                    preferred_port = port,
                                    fallback_port,
                                    %ad_error,
                                    "UniText fallback UDP OSCQuery advertisement failed"
                                );
                                Err(primary_error)
                            }
                        }
                    }
                }
                Err(_) => Err(primary_error),
            },
        };

        match bound {
            Ok((socket, _advertisement)) => {
                serve_udp_osc_socket(
                    &socket,
                    &mut enabled,
                    &mut shutdown,
                    &live_osc_tx,
                    &avatar_change_notify,
                )
                .await;
            }
            Err(error) => {
                tracing::debug!(
                    port,
                    %error,
                    "UniText UDP OSC receive port unavailable; relying on OSCQuery"
                );
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(10)) => {},
                    _ = shutdown.changed() => {},
                    _ = enabled.changed() => {},
                }
            }
        }
    }
}

async fn serve_udp_osc_socket(
    socket: &UdpSocket,
    enabled: &mut watch::Receiver<bool>,
    shutdown: &mut watch::Receiver<bool>,
    live_osc_tx: &mpsc::Sender<LiveOscParamEvent>,
    avatar_change_notify: &Notify,
) {
    let mut buf = [0u8; 4096];
    loop {
        if *shutdown.borrow() || !*enabled.borrow() {
            break;
        }
        tokio::select! {
            recv = socket.recv_from(&mut buf) => match recv {
                Ok((len, _)) => {
                    let raw = &buf[..len];
                    let matched = prefilter_udp_osc_packet(raw);
                    if matched.has_avatar_change {
                        avatar_change_notify.notify_one();
                    }
                    if matched.has_unitext_param {
                        for ev in decode_live_osc_events(raw) {
                            let _ = live_osc_tx.try_send(ev);
                        }
                    }
                }
                Err(error) => {
                    tracing::debug!(%error, "UniText UDP OSC receive failed");
                    break;
                }
            },
            _ = enabled.changed() => {},
            _ = shutdown.changed() => break,
        }
    }
}

async fn run_probe(
    mut enabled: watch::Receiver<bool>,
    mut shutdown: watch::Receiver<bool>,
    state: watch::Sender<ProbeState>,
    live_osc_tx: mpsc::Sender<LiveOscParamEvent>,
    avatar_change_notify: Arc<Notify>,
    discovery: OscQueryDiscovery,
) {
    loop {
        if *shutdown.borrow() {
            break;
        }
        let is_enabled = *enabled.borrow();
        discovery.set_enabled(OscQueryConsumer::UniText, is_enabled);
        if !is_enabled {
            let _ = state.send(ProbeState::default());
            tokio::select! {
                _ = shutdown.changed() => continue,
                _ = enabled.changed() => continue,
            }
        }

        let _ = state.send(ProbeState::default());
        if let Err(error) = discover_and_poll(
            &mut enabled,
            &mut shutdown,
            &state,
            &live_osc_tx,
            &avatar_change_notify,
            &discovery,
        )
        .await
        {
            let _ = state.send(ProbeState {
                connection: "discovering",
                avatar: OscQueryAvatarInfo::default(),
                error: Some(error),
            });
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(3)) => {},
                _ = shutdown.changed() => {},
                _ = enabled.changed() => {},
            }
        }
    }
}

async fn next_ws_message(
    ws_opt: &mut Option<crate::osc::oscquery::OscQueryWs>,
) -> Option<Result<Message, tokio_tungstenite::tungstenite::Error>> {
    match ws_opt {
        Some(ws) => ws.next().await,
        None => std::future::pending().await,
    }
}

async fn wait_optional_deadline(deadline: Option<Instant>) {
    match deadline {
        Some(at) => {
            tokio::time::sleep(at.saturating_duration_since(Instant::now())).await;
        }
        None => std::future::pending().await,
    }
}

fn next_ws_reconnect_backoff(current: Duration, min: Duration, max: Duration) -> Duration {
    current.saturating_mul(2).clamp(min, max)
}

async fn connect_unitext_ws(port: u16) -> Result<crate::osc::oscquery::OscQueryWs, String> {
    tokio::time::timeout(
        WS_CONNECT_TIMEOUT,
        connect_ws_and_listen(
            port,
            &[OSC_PARAM_WIDTH, OSC_PARAM_HEIGHT, OSC_PARAM_LOCAL_CLEAR],
        ),
    )
    .await
    .map_err(|_| "OSCQuery WebSocket connect timed out".to_owned())?
}

async fn fetch_full_avatar(
    client: &reqwest::Client,
    port: u16,
) -> Result<OscQueryAvatarInfo, String> {
    let response = client
        .get(format!("http://127.0.0.1:{port}/avatar"))
        .send()
        .await
        .and_then(|resp| resp.error_for_status())
        .map_err(|error| error.to_string())?;
    let tree: Value = response.json().await.map_err(|error| error.to_string())?;
    Ok(parse_oscquery_avatar(&tree))
}

async fn discover_and_poll(
    enabled: &mut watch::Receiver<bool>,
    shutdown: &mut watch::Receiver<bool>,
    state: &watch::Sender<ProbeState>,
    live_osc_tx: &mpsc::Sender<LiveOscParamEvent>,
    avatar_change_notify: &Notify,
    discovery: &OscQueryDiscovery,
) -> Result<(), String> {
    let mut endpoint_rx = discovery.subscribe();
    let port = loop {
        if let Some(port) = *endpoint_rx.borrow_and_update() {
            break port;
        }
        tokio::select! {
            changed = endpoint_rx.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
            }
            _ = enabled.changed() => return Ok(()),
            _ = shutdown.changed() => return Ok(()),
        }
    };

    poll_connected_oscquery(
        port,
        enabled,
        shutdown,
        &mut endpoint_rx,
        state,
        live_osc_tx,
        avatar_change_notify,
        discovery,
        PROBE_TICK_INTERVAL,
        FULL_AVATAR_KEEPALIVE_INTERVAL,
        WS_RECONNECT_INITIAL_BACKOFF,
        WS_RECONNECT_MAX_BACKOFF,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn poll_connected_oscquery(
    port: u16,
    enabled: &mut watch::Receiver<bool>,
    shutdown: &mut watch::Receiver<bool>,
    endpoint_rx: &mut watch::Receiver<Option<u16>>,
    state: &watch::Sender<ProbeState>,
    live_osc_tx: &mpsc::Sender<LiveOscParamEvent>,
    avatar_change_notify: &Notify,
    discovery: &OscQueryDiscovery,
    poll_interval: Duration,
    keepalive_interval: Duration,
    ws_initial_backoff: Duration,
    ws_max_backoff: Duration,
) -> Result<(), String> {
    let client = crate::http_client_builder()
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|error| error.to_string())?;

    let mut ws_reconnect_backoff = ws_initial_backoff;
    let mut ws_connected_at: Option<Instant> = None;
    let mut ws_reconnect_at: Option<Instant> = None;
    let mut websocket = match connect_unitext_ws(port).await {
        Ok(ws) => {
            ws_connected_at = Some(Instant::now());
            Some(ws)
        }
        Err(error) => {
            tracing::debug!(
                %error,
                "VRChat OSCQuery WebSocket unavailable; scheduling reconnect while polling HTTP/UDP"
            );
            ws_reconnect_at = Some(Instant::now() + ws_reconnect_backoff);
            ws_reconnect_backoff =
                next_ws_reconnect_backoff(ws_reconnect_backoff, ws_initial_backoff, ws_max_backoff);
            None
        }
    };

    let mut last_full_probe_at: Option<Instant> = None;
    let mut last_known_avatar_id: Option<String> = None;
    let mut lightweight_probe_supported = true;
    let mut tick = tokio::time::interval(poll_interval);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let publish_full = |avatar: OscQueryAvatarInfo,
                        last_full_probe_at: &mut Option<Instant>,
                        last_known_avatar_id: &mut Option<String>| {
        *last_known_avatar_id = avatar.avatar_id.clone();
        *last_full_probe_at = Some(Instant::now());
        let next = ProbeState {
            connection: "connected",
            avatar,
            error: None,
        };
        state.send_if_modified(|current| {
            if *current == next {
                false
            } else {
                *current = next;
                true
            }
        });
    };

    loop {
        tokio::select! {
            _ = tick.tick() => {
                let mut need_full_fetch = last_full_probe_at
                    .is_none_or(|at| at.elapsed() >= keepalive_interval)
                    || !lightweight_probe_supported;
                if !need_full_fetch {
                    match fetch_avatar_change_id(&client, port).await {
                        AvatarChangeProbe::AvatarId(avatar_id) => {
                            if avatar_id != last_known_avatar_id {
                                need_full_fetch = true;
                            }
                        }
                        AvatarChangeProbe::Unsupported => {
                            lightweight_probe_supported = false;
                            need_full_fetch = true;
                        }
                        AvatarChangeProbe::Unavailable(error) => {
                            discovery.report_unavailable(port);
                            return Err(error);
                        }
                    }
                }
                if need_full_fetch {
                    match fetch_full_avatar(&client, port).await {
                        Ok(avatar) => {
                            publish_full(avatar, &mut last_full_probe_at, &mut last_known_avatar_id);
                        }
                        Err(error) => {
                            discovery.report_unavailable(port);
                            return Err(error);
                        }
                    }
                }
            }
            _ = avatar_change_notify.notified() => {
                match fetch_full_avatar(&client, port).await {
                    Ok(avatar) => {
                        publish_full(avatar, &mut last_full_probe_at, &mut last_known_avatar_id);
                    }
                    Err(error) => {
                        discovery.report_unavailable(port);
                        return Err(error);
                    }
                }
            }
            _ = wait_optional_deadline(ws_reconnect_at), if websocket.is_none() => {
                match connect_unitext_ws(port).await {
                    Ok(ws) => {
                        tracing::debug!(port, "Reconnected VRChat OSCQuery WebSocket for UniText");
                        websocket = Some(ws);
                        ws_connected_at = Some(Instant::now());
                        ws_reconnect_at = None;
                    }
                    Err(error) => {
                        tracing::debug!(
                            %error,
                            backoff_ms = ws_reconnect_backoff.as_millis(),
                            "VRChat OSCQuery WebSocket reconnect failed; backing off"
                        );
                        ws_reconnect_at = Some(Instant::now() + ws_reconnect_backoff);
                        ws_reconnect_backoff = next_ws_reconnect_backoff(
                            ws_reconnect_backoff,
                            ws_initial_backoff,
                            ws_max_backoff,
                        );
                    }
                }
            }
            ws_msg = next_ws_message(&mut websocket) => match ws_msg {
                Some(Ok(Message::Binary(bytes))) => {
                    let matched = prefilter_udp_osc_packet(&bytes);
                    if matched.has_avatar_change {
                        avatar_change_notify.notify_one();
                    }
                    if matched.has_unitext_param {
                        for ev in decode_live_osc_events(&bytes) {
                            let _ = live_osc_tx.try_send(ev);
                        }
                    }
                }
                Some(Ok(Message::Ping(bytes))) => {
                    if let Some(ws) = websocket.as_mut()
                        && ws.send(Message::Pong(bytes)).await.is_err()
                    {
                        websocket = None;
                        if ws_connected_at
                            .take()
                            .is_some_and(|at| at.elapsed() >= WS_STABLE_CONNECTION_DURATION)
                        {
                            ws_reconnect_backoff = ws_initial_backoff;
                        }
                        ws_reconnect_at = Some(Instant::now() + ws_reconnect_backoff);
                        ws_reconnect_backoff = next_ws_reconnect_backoff(
                            ws_reconnect_backoff,
                            ws_initial_backoff,
                            ws_max_backoff,
                        );
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                    websocket = None;
                    if ws_connected_at
                        .take()
                        .is_some_and(|at| at.elapsed() >= WS_STABLE_CONNECTION_DURATION)
                    {
                        ws_reconnect_backoff = ws_initial_backoff;
                    }
                    ws_reconnect_at = Some(Instant::now() + ws_reconnect_backoff);
                    ws_reconnect_backoff = next_ws_reconnect_backoff(
                        ws_reconnect_backoff,
                        ws_initial_backoff,
                        ws_max_backoff,
                    );
                }
                _ => {}
            },
            changed = endpoint_rx.changed() => {
                if changed.is_err() || *endpoint_rx.borrow() != Some(port) {
                    return Ok(());
                }
            }
            _ = enabled.changed() => return Ok(()),
            _ = shutdown.changed() => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rosc::{OscBundle, OscMessage, OscPacket, OscTime, OscType, encoder};

    #[tokio::test]
    async fn udp_osc_listener_forwards_width_and_height_packets() {
        let receiver = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = receiver.local_addr().unwrap();
        let sender = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();

        let (enabled_tx, mut enabled_rx) = watch::channel(true);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let (tx, mut rx) = mpsc::channel(16);
        let avatar_change_notify = Arc::new(Notify::new());

        let handle = tokio::spawn({
            let avatar_change_notify = Arc::clone(&avatar_change_notify);
            async move {
                serve_udp_osc_socket(
                    &receiver,
                    &mut enabled_rx,
                    &mut shutdown_rx,
                    &tx,
                    &avatar_change_notify,
                )
                .await;
            }
        });

        let msg = encoder::encode(&OscPacket::Message(OscMessage {
            addr: OSC_PARAM_WIDTH.into(),
            args: vec![OscType::Float(0.25)],
        }))
        .unwrap();
        sender.send_to(&msg, addr).await.unwrap();

        let bundle = encoder::encode(&OscPacket::Bundle(OscBundle {
            timetag: OscTime {
                seconds: 0,
                fractional: 1,
            },
            content: vec![OscPacket::Message(OscMessage {
                addr: OSC_PARAM_HEIGHT.into(),
                args: vec![OscType::Float(0.75)],
            })],
        }))
        .unwrap();
        sender.send_to(&bundle, addr).await.unwrap();

        let first = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        let second = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first, LiveOscParamEvent::Width(0.25));
        assert_eq!(second, LiveOscParamEvent::Height(0.75));

        let _ = enabled_tx.send(false);
        let _ = shutdown_tx.send(true);
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn live_resize_reflows_history_and_clears_on_row_count_change() {
        let config = UniTextConfig {
            enabled: true,
            ..UniTextConfig::default()
        };
        let initial_tree = serde_json::json!({
            "CONTENTS": {
                "change": {
                    "FULL_PATH": "/avatar/change",
                    "VALUE": ["avtr_resize_test"]
                },
                "parameters": {
                    "CONTENTS": {
                        "UniText_ProtoVer": { "VALUE": [2] },
                        "UniText_D7": { "FULL_PATH": "/avatar/parameters/UniText_D7" },
                        "UniText_Bank": { "FULL_PATH": "/avatar/parameters/UniText_Bank" },
                        "UniText_RowPage": { "FULL_PATH": "/avatar/parameters/UniText_RowPage" },
                        "UniText_Rows": { "VALUE": [6] },
                        "UniText_RowPx8": { "VALUE": [48] },
                        "UniText_Width": { "VALUE": [0.5] },
                        "UniText_Height": { "VALUE": [0.5] }
                    }
                }
            }
        });
        let probe = ProbeState {
            connection: "connected",
            avatar: parse_oscquery_avatar(&initial_tree),
            error: None,
        };

        let mut session = WorkerSession::new(config, &ProbeState::default());
        session.handle_probe_update(&probe);
        assert_eq!(session.viewport.cols, 64);
        assert_eq!(session.viewport.rows, 6);
        assert_eq!(session.viewport.row_px, 384);
        assert!(session.viewport.send_bank);
        assert!(!session.viewport.send_row_page);

        let now = Instant::now();
        for i in 1..=3 {
            session.handle_presentation_event(
                PresentationEvent::Final {
                    utterance_id: Some(format!("u{i}")),
                    subtitle: crate::models::Subtitle {
                        id: Some(i),
                        conversation_id: None,
                        text: format!(
                            "第{i}句实时字幕：支持宽窄缩放与行高调整的统一版本协议测试内容！"
                        ),
                        speaker: None,
                        language: Some("zh".into()),
                        started_at: None,
                        ended_at: None,
                        source: "speaker".into(),
                        created_at: "00:00:00".into(),
                        translations: vec![crate::models::SubtitleTranslation {
                            source_group: None,
                            text: format!(
                                "Line {i}: Unified UniText v1 supports live width and height reflow in VRChat!"
                            ),
                            source_language: Some("zh".into()),
                            target_language: "en".into(),
                            provider: "test".into(),
                            model: None,
                            created_at: "00:00:00".into(),
                        }],
                    },
                },
                now,
            );
        }

        // Drain initial 6x384 packets to shadow CRT.
        let tier = session.active_tier.unwrap();
        while let Some(pkt) = session.next_tick_packet(tier, now) {
            session.shadow.apply(&pkt, tier.payload_bytes());
        }
        assert_eq!(session.shadow.read_geometry(), Some((6, 384)));
        assert_eq!(
            session.shadow.read_visual_cells(64, 6),
            session.target.read_visual_cells()
        );

        // 1. Narrow width via live OSC (b_px=384, min=192 -> raw=1/6 maps to w=-2/3 -> 256 px, rows unchanged = 6).
        session.handle_live_osc_event(LiveOscParamEvent::Width(1.0 / 6.0), now);
        assert!(session.pending_viewport.is_some());
        session.flush_pending_resize();
        assert_eq!(session.viewport.rows, 6);
        assert_eq!(session.viewport.row_px, 256);
        assert!(!session.force_clear_all);
        while let Some(pkt) = session.next_tick_packet(tier, now) {
            session.shadow.apply(&pkt, tier.payload_bytes());
        }
        assert_eq!(session.shadow.read_geometry(), Some((6, 256)));
        assert_eq!(
            session.shadow.read_visual_cells(64, 6),
            session.target.read_visual_cells()
        );
        for r in 0..session.viewport.rows {
            assert!(session.target.visual_row_px(r) <= 256);
        }

        // 2. Widen via live OSC (raw = 1.0 -> w = +1.0 -> 576 px, rows still 6).
        session.handle_live_osc_event(LiveOscParamEvent::Width(1.0), now);
        session.flush_pending_resize();
        assert_eq!(session.viewport.rows, 6);
        assert_eq!(session.viewport.row_px, 576);
        assert!(!session.force_clear_all);
        while let Some(pkt) = session.next_tick_packet(tier, now) {
            session.shadow.apply(&pkt, tier.payload_bytes());
        }
        assert_eq!(session.shadow.read_geometry(), Some((6, 576)));
        assert_eq!(
            session.shadow.read_visual_cells(64, 6),
            session.target.read_visual_cells()
        );
        for r in 0..session.viewport.rows {
            assert!(session.target.visual_row_px(r) <= 576);
        }

        // 3. Stale HTTP poll with old (0.5, 0.5) must NOT snap back live axes.
        session.handle_probe_update(&probe);
        assert_eq!(session.viewport.row_px, 576);
        assert_eq!(session.viewport.rows, 6);

        // 4. Expand height via live OSC (raw=5/6 maps to h=+2/3 of 6..12 -> 10 rows): must force CMD_CLEAR_ALL
        //    resetting topRow=0, emit CMD_SET_GEOMETRY (10, 576), and enable UniText_RowPage for rows 6..9.
        session.handle_live_osc_event(LiveOscParamEvent::Height(5.0 / 6.0), now);
        session.flush_pending_resize();
        assert_eq!(session.viewport.rows, 10);
        assert!(session.viewport.send_row_page);
        assert_eq!(session.target.top_row, 0);
        assert!(session.force_clear_all);

        let first = session.next_tick_packet(tier, now).unwrap();
        assert_eq!(first.ctrl, protocol::CTRL_CLEAR_ALL);
        session.shadow.apply(&first, tier.payload_bytes());

        let second = session.next_tick_packet(tier, now).unwrap();
        assert_eq!(second.ctrl, protocol::CTRL_SET_GEOMETRY);
        session.shadow.apply(&second, tier.payload_bytes());

        let mut saw_row_page_1 = false;
        while let Some(pkt) = session.next_tick_packet(tier, now) {
            if pkt.row_page == 1 {
                saw_row_page_1 = true;
            }
            session.shadow.apply(&pkt, tier.payload_bytes());
        }
        assert_eq!(session.shadow.read_geometry(), Some((10, 576)));
        assert!(
            saw_row_page_1,
            "10-row layout must write rows 6..9 with row_page=1"
        );
        assert_eq!(session.shadow.read_top_row(), 0);
        assert_eq!(
            session.shadow.read_visual_cells(64, 10),
            session.target.read_visual_cells()
        );
        for r in 0..10 {
            assert!(session.target.visual_row_px(r) <= 576);
        }
    }

    #[test]
    fn speaker_updated_event_refreshes_header_row_in_worker_session() {
        let config = UniTextConfig {
            enabled: true,
            ..UniTextConfig::default()
        };
        let mut session = WorkerSession::new(config, &ProbeState::default());
        let now = Instant::now();
        let unresolved = crate::models::SpeakerIdentity {
            id: "track:1".into(),
            index: 0,
            display_name: None,
            user_id: None,
        };

        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("u1".into()),
                subtitle: crate::models::Subtitle {
                    id: Some(1),
                    conversation_id: None,
                    text: "Hello".into(),
                    speaker: Some(unresolved),
                    language: Some("en".into()),
                    started_at: None,
                    ended_at: None,
                    source: "speaker".into(),
                    created_at: "00:00:00".into(),
                    translations: Vec::new(),
                },
            },
            now,
        );

        let read_row = |target: &VirtualScreen, row: usize| -> String {
            target
                .visual_row_cells(row)
                .into_iter()
                .take_while(|&cp| cp != 0)
                .map(|cp| char::from_u32(cp as u32).unwrap_or('\u{FFFD}'))
                .collect()
        };
        assert_eq!(read_row(&session.target, 0), "#1：");
        assert_eq!(read_row(&session.target, 1), "Hello");

        session.handle_presentation_event(
            PresentationEvent::SpeakerUpdated {
                speaker: crate::models::SpeakerIdentity {
                    id: "track:1".into(),
                    index: 0,
                    display_name: Some("Alice".into()),
                    user_id: Some("usr_alice".into()),
                },
            },
            now,
        );
        assert_eq!(read_row(&session.target, 0), "Alice：");
        assert_eq!(read_row(&session.target, 1), "Hello");
    }

    #[test]
    fn default_probe_and_avatar_without_resize_axes_use_neutral_center() {
        let config = UniTextConfig {
            enabled: true,
            ..UniTextConfig::default()
        };
        let mut session = WorkerSession::new(config, &ProbeState::default());
        assert_eq!(session.viewport.rows, 6);
        assert_eq!(session.viewport.row_px, 384);

        let no_resize_tree = serde_json::json!({
            "CONTENTS": {
                "change": {
                    "FULL_PATH": "/avatar/change",
                    "VALUE": ["avtr_no_resize"]
                },
                "parameters": {
                    "CONTENTS": {
                        "UniText_ProtoVer": { "VALUE": [2] },
                        "UniText_D7": { "FULL_PATH": "/avatar/parameters/UniText_D7" },
                        "UniText_Bank": { "FULL_PATH": "/avatar/parameters/UniText_Bank" },
                        "UniText_RowPage": { "FULL_PATH": "/avatar/parameters/UniText_RowPage" },
                        "UniText_Rows": { "VALUE": [8] },
                        "UniText_RowPx8": { "VALUE": [32] }
                    }
                }
            }
        });
        let probe = ProbeState {
            connection: "connected",
            avatar: parse_oscquery_avatar(&no_resize_tree),
            error: None,
        };
        session.handle_probe_update(&probe);
        assert_eq!(session.viewport.rows, 8);
        assert_eq!(session.viewport.row_px, 256);
        assert!(session.viewport.send_row_page);
    }

    #[test]
    fn show_player_id_toggle_updates_existing_worker_session_rows_and_tracks_speaker_updates() {
        let config = UniTextConfig {
            enabled: true,
            show_player_id: false,
            ..UniTextConfig::default()
        };
        let mut session = WorkerSession::new(config, &ProbeState::default());
        let now = Instant::now();
        let unresolved = crate::models::SpeakerIdentity {
            id: "track:1".into(),
            index: 0,
            display_name: None,
            user_id: None,
        };

        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("u1".into()),
                subtitle: crate::models::Subtitle {
                    id: Some(1),
                    conversation_id: None,
                    text: "Hello".into(),
                    speaker: Some(unresolved),
                    language: Some("en".into()),
                    started_at: None,
                    ended_at: None,
                    source: "speaker".into(),
                    created_at: "00:00:00".into(),
                    translations: Vec::new(),
                },
            },
            now,
        );

        let read_row = |target: &VirtualScreen, row: usize| -> String {
            target
                .visual_row_cells(row)
                .into_iter()
                .take_while(|&cp| cp != 0)
                .map(|cp| char::from_u32(cp as u32).unwrap_or('\u{FFFD}'))
                .collect()
        };
        assert_eq!(read_row(&session.target, 0), "Hello");
        assert_eq!(read_row(&session.target, 1), "");

        session.handle_presentation_event(
            PresentationEvent::SpeakerUpdated {
                speaker: crate::models::SpeakerIdentity {
                    id: "track:1".into(),
                    index: 0,
                    display_name: Some("Alice".into()),
                    user_id: Some("usr_alice".into()),
                },
            },
            now,
        );
        assert_eq!(read_row(&session.target, 0), "Hello");

        session.config.show_player_id = true;
        session
            .layout
            .sync_to_screen(&mut session.target, &session.config, session.viewport);
        assert_eq!(read_row(&session.target, 0), "Alice：");
        assert_eq!(read_row(&session.target, 1), "Hello");
    }

    fn read_visual_row(target: &VirtualScreen, row: usize) -> String {
        target
            .visual_row_cells(row)
            .into_iter()
            .take_while(|&cp| cp != 0)
            .map(|cp| char::from_u32(cp as u32).unwrap_or('\u{FFFD}'))
            .collect()
    }

    fn test_subtitle(
        id: Option<i64>,
        source: &str,
        text: &str,
        speaker: Option<SpeakerIdentity>,
    ) -> crate::models::Subtitle {
        crate::models::Subtitle {
            id,
            conversation_id: None,
            text: text.into(),
            speaker,
            language: Some("en".into()),
            started_at: None,
            ended_at: None,
            source: source.into(),
            created_at: "00:00:00".into(),
            translations: Vec::new(),
        }
    }

    fn test_translation(text: &str) -> crate::models::SubtitleTranslation {
        crate::models::SubtitleTranslation {
            source_group: None,
            text: text.into(),
            source_language: Some("en".into()),
            target_language: "zh".into(),
            provider: "test".into(),
            model: None,
            created_at: "00:00:00".into(),
        }
    }

    #[test]
    fn translation_partial_and_recognition_reset_filtered_by_source_allowed() {
        let config = UniTextConfig {
            enabled: true,
            include_microphone: true,
            include_speaker: false,
            mute_sync_enabled: true,
            ..UniTextConfig::default()
        };
        let mut session = WorkerSession::new(config, &ProbeState::default());
        let now = Instant::now();

        // Fail-open when muted == None: allowed microphone RecognitionPartial flips status -> 1.
        session.muted = None;
        session.handle_presentation_event(
            PresentationEvent::RecognitionPartial {
                utterance_id: "m1".into(),
                source: "microphone".into(),
                text: "Hel".into(),
                language: Some("en".into()),
                speaker: None,
            },
            now,
        );
        assert_eq!(session.target.status, 1);

        // Disabled speaker RecognitionReset must NOT clobber active microphone status.
        session.handle_presentation_event(
            PresentationEvent::RecognitionReset {
                source: "speaker".into(),
            },
            now,
        );
        assert_eq!(session.target.status, 1);

        // Disabled speaker Final is rejected, so its TranslationPartial must NOT flip status -> 2.
        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("s1".into()),
                subtitle: test_subtitle(Some(99), "speaker", "Blocked line", None),
            },
            now,
        );
        session.handle_presentation_event(
            PresentationEvent::TranslationPartial {
                subtitle_id: 99,
                text: "被过滤".into(),
                target_language: "zh".into(),
                preferred: true,
            },
            now,
        );
        assert_eq!(session.target.status, 1);

        // Allowed microphone Final is tracked, so its TranslationPartial flips status -> 2.
        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("m1".into()),
                subtitle: test_subtitle(Some(100), "microphone", "Hello", None),
            },
            now,
        );
        assert_eq!(session.target.status, 0);
        session.handle_presentation_event(
            PresentationEvent::TranslationPartial {
                subtitle_id: 100,
                text: "你".into(),
                target_language: "zh".into(),
                preferred: true,
            },
            now,
        );
        assert_eq!(session.target.status, 2);

        // When mic becomes muted (Some(true)), mic TranslationPartial & RecognitionReset are gated.
        session.muted = Some(true);
        session.handle_presentation_event(
            PresentationEvent::RecognitionReset {
                source: "microphone".into(),
            },
            now,
        );
        assert_eq!(session.target.status, 2);

        // Unmuting restores microphone RecognitionReset.
        session.muted = Some(false);
        session.handle_presentation_event(
            PresentationEvent::RecognitionReset {
                source: "microphone".into(),
            },
            now,
        );
        assert_eq!(session.target.status, 0);
    }

    #[tokio::test]
    async fn five_source_routing_gates_world_player_ocr_manual_osc_inbound_and_speaker_updates() {
        use crate::mod_ext::output_router::UnitextRoutingSettings;
        use crate::mod_ext::pipeline::WORLD_AUDIO_SPEAKER_ID;

        let config = UniTextConfig {
            enabled: true,
            include_microphone: true,
            include_speaker: true,
            ..UniTextConfig::default()
        };
        let mut session = WorkerSession::new(config, &ProbeState::default());
        let now = Instant::now();

        let world_sp = SpeakerIdentity {
            id: WORLD_AUDIO_SPEAKER_ID.into(),
            index: 9,
            display_name: Some("世界音频".into()),
            user_id: None,
        };
        let player_sp = SpeakerIdentity {
            id: "vrc:bob".into(),
            index: 1,
            display_name: Some("Bob".into()),
            user_id: Some("usr_bob".into()),
        };

        // World-only + OCR disabled + players disabled + voiceprint filter active.
        session.set_routing(OscRelaySettings {
            unitext: UnitextRoutingSettings {
                include_manual: false,
                include_osc_inbound: false,
                include_microphone: false,
                include_world_audio: true,
                include_game_ocr: false,
                include_player_voices: false,
                skip_untranslated: false,
                filter_vrc_players_by_voiceprint: true,
                hybrid_streaming: true,
            },
            ..OscRelaySettings::default()
        });

        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("m1".into()),
                subtitle: test_subtitle(Some(1), "microphone", "My mic blocked", None),
            },
            now,
        );
        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("ocr1".into()),
                subtitle: test_subtitle(Some(2), "game_ocr", "OCR blocked", None),
            },
            now,
        );
        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("p1".into()),
                subtitle: test_subtitle(Some(3), "speaker", "Player blocked", Some(player_sp)),
            },
            now,
        );
        assert!(session.target.is_empty());

        // World audio passes.
        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("w1".into()),
                subtitle: test_subtitle(Some(4), "speaker", "World line", Some(world_sp)),
            },
            now,
        );
        assert_eq!(read_visual_row(&session.target, 0), "世界音频：");
        assert_eq!(read_visual_row(&session.target, 1), "World line");

        // Unresolved auto speaker initially admitted as world audio, then resolved to named player -> excluded!
        let auto_sp = SpeakerIdentity {
            id: "prof-alice".into(),
            index: 2,
            display_name: Some("发言人 #1".into()),
            user_id: None,
        };
        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("a1".into()),
                subtitle: test_subtitle(Some(5), "speaker", "Soon excluded", Some(auto_sp)),
            },
            now,
        );
        assert_eq!(read_visual_row(&session.target, 3), "Soon excluded");

        session.handle_presentation_event(
            PresentationEvent::SpeakerUpdated {
                speaker: SpeakerIdentity {
                    id: "prof-alice".into(),
                    index: 2,
                    display_name: Some("Alice".into()),
                    user_id: Some("usr_alice".into()),
                },
            },
            now,
        );
        assert_eq!(read_visual_row(&session.target, 2), "");
        assert_eq!(read_visual_row(&session.target, 3), "");

        // Initially filtered named speaker deferred, then admitted when updated to world narrator label.
        let deferred_sp = SpeakerIdentity {
            id: "prof-narrator".into(),
            index: 3,
            display_name: Some("Char".into()),
            user_id: None,
        };
        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("n1".into()),
                subtitle: test_subtitle(Some(6), "speaker", "Narrator line", Some(deferred_sp)),
            },
            now,
        );
        assert_eq!(read_visual_row(&session.target, 2), "");

        session.handle_presentation_event(
            PresentationEvent::SpeakerUpdated {
                speaker: SpeakerIdentity {
                    id: "prof-narrator".into(),
                    index: 3,
                    display_name: Some("世界旁白".into()),
                    user_id: None,
                },
            },
            now,
        );
        assert_eq!(read_visual_row(&session.target, 2), "世界旁白：");
        assert_eq!(read_visual_row(&session.target, 3), "Narrator line");

        // Live UniTextDispatcher::send_manual_with_source skips cleanly (Ok) when disabled in routing.
        let (pres_tx, pres_rx) = broadcast::channel(8);
        let _keep_tx = pres_tx;
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let discovery = OscQueryDiscovery::new(shutdown_rx.clone());
        let (routing_tx, routing_rx) = watch::channel(OscRelaySettings {
            unitext: UnitextRoutingSettings {
                include_manual: false,
                include_osc_inbound: false,
                ..UnitextRoutingSettings::default()
            },
            ..OscRelaySettings::default()
        });
        let dispatcher = UniTextDispatcher::new_with_discovery(
            UniTextConfig {
                enabled: true,
                tier: "auto".into(),
                ..UniTextConfig::default()
            },
            String::new(),
            pres_rx,
            shutdown_rx,
            discovery,
            routing_rx,
        );
        assert!(
            dispatcher
                .send_manual_with_source("k1".into(), "manual skip".into(), None, None, "manual")
                .await
                .is_ok()
        );
        assert!(
            dispatcher
                .send_manual_with_source(
                    "k2".into(),
                    "inbound skip".into(),
                    None,
                    None,
                    "osc_inbound",
                )
                .await
                .is_ok()
        );

        // Enabling include_manual without detected tier now reaches worker tier check (unitext.not_detected).
        routing_tx.send_replace(OscRelaySettings::default());
        let err = dispatcher
            .send_manual_with_source("k3".into(), "manual active".into(), None, None, "manual")
            .await
            .unwrap_err();
        assert_eq!(err.code, "unitext.not_detected");
        let _ = shutdown_tx.send(true);
    }

    #[test]
    fn skip_untranslated_defers_non_self_until_distinct_translation_and_bounds_buffer() {
        use crate::mod_ext::output_router::UnitextRoutingSettings;

        let config = UniTextConfig {
            enabled: true,
            show_player_id: false,
            ..UniTextConfig::default()
        };
        let mut session = WorkerSession::new(config, &ProbeState::default());
        session.set_routing(OscRelaySettings {
            unitext: UnitextRoutingSettings {
                skip_untranslated: true,
                ..UnitextRoutingSettings::default()
            },
            ..OscRelaySettings::default()
        });
        let now = Instant::now();

        // Non-self LiveTranslationUpdated is suppressed under skip_untranslated.
        session.handle_presentation_event(
            PresentationEvent::LiveTranslationUpdated {
                source: "speaker".into(),
                snapshot: crate::models::LiveTranslation {
                    utterance_id: "live-1".into(),
                    source_utterance_id: Some("u1".into()),
                    completed_original: None,
                    conversation_preview: None,
                    speaker: None,
                    text: "Hello live".into(),
                    language: Some("en".into()),
                    translation: "你好草稿".into(),
                    target_language: "zh".into(),
                },
            },
            now,
        );
        assert!(session.target.is_empty());

        // Non-self Final without translation is deferred, not displayed.
        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("u1".into()),
                subtitle: test_subtitle(Some(10), "game_ocr", "Press Start", None),
            },
            now,
        );
        assert!(session.target.is_empty());
        assert_eq!(session.deferred.len(), 1);

        // Identical translation does NOT promote.
        session.handle_presentation_event(
            PresentationEvent::TranslationCompleted {
                subtitle_id: 10,
                translation: test_translation("Press  Start"),
                preferred: true,
            },
            now,
        );
        assert!(session.target.is_empty());

        // Distinct translation promotes and displays!
        session.handle_presentation_event(
            PresentationEvent::TranslationCompleted {
                subtitle_id: 10,
                translation: test_translation("按开始键"),
                preferred: true,
            },
            now,
        );
        assert_eq!(read_visual_row(&session.target, 0), "Press Start");
        assert_eq!(read_visual_row(&session.target, 1), "按开始键");
        assert!(session.deferred.is_empty());

        // Self microphone source is NOT deferred by skip_untranslated.
        session.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("m1".into()),
                subtitle: test_subtitle(Some(11), "microphone", "Self line", None),
            },
            now,
        );
        assert_eq!(read_visual_row(&session.target, 2), "Self line");

        // Deferred buffer stays bounded at MAX_DEFERRED_ENTRIES (32).
        for id in 100..(100 + MAX_DEFERRED_ENTRIES as i64 + 8) {
            session.handle_presentation_event(
                PresentationEvent::Final {
                    utterance_id: Some(format!("u-{id}")),
                    subtitle: test_subtitle(Some(id), "speaker", "Pending line", None),
                },
                now,
            );
        }
        assert_eq!(session.deferred.len(), MAX_DEFERRED_ENTRIES);
    }

    #[test]
    fn hybrid_streaming_suppresses_live_mt_rewrites_and_eliminates_clear_row_flickers() {
        use crate::mod_ext::output_router::UnitextRoutingSettings;

        let run_stream = |hybrid: bool| -> (usize, usize, String, String) {
            let config = UniTextConfig {
                enabled: true,
                show_player_id: false,
                preserve_original_text: true,
                ..UniTextConfig::default()
            };
            let mut session = WorkerSession::new(config, &ProbeState::default());
            session.set_routing(OscRelaySettings {
                unitext: UnitextRoutingSettings {
                    hybrid_streaming: hybrid,
                    ..UnitextRoutingSettings::default()
                },
                ..OscRelaySettings::default()
            });
            let tier = UniTextTier::Standard;
            let now = Instant::now();

            let updates = [
                ("今天我们", "Today we"),
                ("今天我们一起", "We together now"),
                ("今天我们一起测试", "Let us test here"),
                ("今天我们一起测试字幕", "Testing subtitles together"),
            ];
            let mut total_pkts = 0usize;
            let mut clear_rows = 0usize;
            for (orig, draft_mt) in updates {
                session.handle_presentation_event(
                    PresentationEvent::LiveTranslationUpdated {
                        source: "microphone".into(),
                        snapshot: crate::models::LiveTranslation {
                            utterance_id: "live-w5".into(),
                            source_utterance_id: Some("u-w5".into()),
                            completed_original: None,
                            conversation_preview: None,
                            speaker: None,
                            text: orig.into(),
                            language: Some("zh".into()),
                            translation: draft_mt.into(),
                            target_language: "en".into(),
                        },
                    },
                    now,
                );
                if hybrid {
                    assert_eq!(read_visual_row(&session.target, 0), orig);
                    assert_eq!(read_visual_row(&session.target, 1), "");
                } else {
                    assert_eq!(read_visual_row(&session.target, 1), draft_mt);
                }
                while let Some(pkt) = session.next_tick_packet(tier, now) {
                    total_pkts += 1;
                    if pkt.ctrl == protocol::CTRL_CLEAR_ROW {
                        clear_rows += 1;
                    }
                    session.shadow.apply(&pkt, tier.payload_bytes());
                }
            }

            session.handle_presentation_event(
                PresentationEvent::Final {
                    utterance_id: Some("u-w5".into()),
                    subtitle: test_subtitle(
                        Some(50),
                        "microphone",
                        "今天我们一起测试字幕",
                        None,
                    ),
                },
                now,
            );
            session.handle_presentation_event(
                PresentationEvent::TranslationCompleted {
                    subtitle_id: 50,
                    translation: test_translation("Today we test subtitles together"),
                    preferred: true,
                },
                now,
            );
            while let Some(pkt) = session.next_tick_packet(tier, now) {
                total_pkts += 1;
                if pkt.ctrl == protocol::CTRL_CLEAR_ROW {
                    clear_rows += 1;
                }
                session.shadow.apply(&pkt, tier.payload_bytes());
            }
            (
                total_pkts,
                clear_rows,
                read_visual_row(&session.target, 0),
                read_visual_row(&session.target, 1),
            )
        };

        let (hybrid_pkts, hybrid_clears, h_orig, h_trans) = run_stream(true);
        let (legacy_pkts, legacy_clears, l_orig, l_trans) = run_stream(false);
        assert_eq!(h_orig, "今天我们一起测试字幕");
        assert_eq!(h_trans, "Today we test subtitles together");
        assert_eq!((h_orig, h_trans), (l_orig, l_trans));
        assert_eq!(
            hybrid_clears, 0,
            "hybrid streaming should avoid CLEAR_ROW MT-rewrite flickers"
        );
        assert!(
            legacy_clears >= 3,
            "legacy streaming expected >=3 MT-rewrite CLEAR_ROW flickers, got {legacy_clears}"
        );
        assert!(
            hybrid_pkts < legacy_pkts,
            "hybrid ({hybrid_pkts}) should emit fewer packets than legacy ({legacy_pkts})"
        );
    }

    #[tokio::test]
    async fn udp_9001_prefilter_rejects_unrelated_traffic_and_signals_avatar_change() {
        let non_unitext_msg = encoder::encode(&OscPacket::Message(OscMessage {
            addr: "/avatar/parameters/VelocityX".into(),
            args: vec![OscType::Float(1.0)],
        }))
        .unwrap();
        assert_eq!(
            prefilter_udp_osc_packet(&non_unitext_msg),
            UdpOscPrefilterMatch {
                has_unitext_param: false,
                has_avatar_change: false,
            }
        );

        let non_unitext_bundle = encoder::encode(&OscPacket::Bundle(OscBundle {
            timetag: OscTime {
                seconds: 0,
                fractional: 1,
            },
            content: vec![
                OscPacket::Message(OscMessage {
                    addr: "/avatar/parameters/VRCEmote".into(),
                    args: vec![OscType::Int(1)],
                }),
                OscPacket::Message(OscMessage {
                    addr: "/avatar/parameters/Voice".into(),
                    args: vec![OscType::Float(0.2)],
                }),
            ],
        }))
        .unwrap();
        assert_eq!(
            prefilter_udp_osc_packet(&non_unitext_bundle),
            UdpOscPrefilterMatch {
                has_unitext_param: false,
                has_avatar_change: false,
            }
        );

        let avatar_change_msg = encoder::encode(&OscPacket::Message(OscMessage {
            addr: "/avatar/change".into(),
            args: vec![OscType::String("avtr_next".into())],
        }))
        .unwrap();
        assert_eq!(
            prefilter_udp_osc_packet(&avatar_change_msg),
            UdpOscPrefilterMatch {
                has_unitext_param: false,
                has_avatar_change: true,
            }
        );

        let mixed_bundle = encoder::encode(&OscPacket::Bundle(OscBundle {
            timetag: OscTime {
                seconds: 0,
                fractional: 1,
            },
            content: vec![
                OscPacket::Message(OscMessage {
                    addr: "/avatar/change".into(),
                    args: vec![OscType::String("avtr_bundle".into())],
                }),
                OscPacket::Message(OscMessage {
                    addr: OSC_PARAM_LOCAL_CLEAR.into(),
                    args: vec![OscType::Bool(true)],
                }),
            ],
        }))
        .unwrap();
        assert_eq!(
            prefilter_udp_osc_packet(&mixed_bundle),
            UdpOscPrefilterMatch {
                has_unitext_param: true,
                has_avatar_change: true,
            }
        );

        // Live loopback socket test: unrelated traffic skipped, /avatar/change notifies, UniText_LocalClear forwarded.
        let receiver = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = receiver.local_addr().unwrap();
        let sender = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let (enabled_tx, mut enabled_rx) = watch::channel(true);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let (tx, mut rx) = mpsc::channel(8);
        let avatar_notify = Arc::new(Notify::new());
        let handle = tokio::spawn({
            let avatar_notify = Arc::clone(&avatar_notify);
            async move {
                serve_udp_osc_socket(
                    &receiver,
                    &mut enabled_rx,
                    &mut shutdown_rx,
                    &tx,
                    &avatar_notify,
                )
                .await;
            }
        });

        sender.send_to(&non_unitext_msg, addr).await.unwrap();
        sender.send_to(&avatar_change_msg, addr).await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), avatar_notify.notified())
            .await
            .expect("UDP /avatar/change must wake probe notify");

        sender.send_to(&mixed_bundle, addr).await.unwrap();
        let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ev, LiveOscParamEvent::LocalClear(true));

        let _ = enabled_tx.send(false);
        let _ = shutdown_tx.send(true);
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn bounded_idle_refresh_skips_empty_rows_and_heals_six_rows_within_15s_budget() {
        let config = UniTextConfig {
            enabled: true,
            clear_after_seconds: 0,
            show_player_id: false,
            preserve_original_text: true,
            ..UniTextConfig::default()
        };
        let wide_tree = serde_json::json!({
            "CONTENTS": {
                "change": { "FULL_PATH": "/avatar/change", "VALUE": ["avtr_idle"] },
                "parameters": {
                    "CONTENTS": {
                        "UniText_ProtoVer": { "VALUE": [2] },
                        "UniText_D7": { "FULL_PATH": "/avatar/parameters/UniText_D7" },
                        "UniText_Bank": { "FULL_PATH": "/avatar/parameters/UniText_Bank" },
                        "UniText_Rows": { "VALUE": [6] },
                        "UniText_RowPx8": { "VALUE": [48] }
                    }
                }
            }
        });
        let probe = ProbeState {
            connection: "connected",
            avatar: parse_oscquery_avatar(&wide_tree),
            error: None,
        };
        let tier = UniTextTier::Standard;
        let now = Instant::now();

        // Part A: 1 occupied short row skips empty rows 1..5 and trailing zero tail (cols >= 8).
        let mut sparse = WorkerSession::new(config.clone(), &probe);
        sparse.handle_presentation_event(
            PresentationEvent::Final {
                utterance_id: Some("s1".into()),
                subtitle: test_subtitle(Some(1), "speaker", "Hello", None),
            },
            now,
        );
        while let Some(pkt) = sparse.next_tick_packet(tier, now) {
            sparse.shadow.apply(&pkt, tier.payload_bytes());
        }
        assert_eq!(sparse.refresh_row, 0);
        // The None that exited the drain loop counted as idle tick #1; remaining ticks up to
        // IDLE_REFRESH_TICKS stay silent before invalidating row 0 on tick IDLE_REFRESH_TICKS.
        assert_eq!(sparse.idle_ticks, 1);
        for _ in 1..IDLE_REFRESH_TICKS {
            assert!(sparse.next_tick_packet(tier, now).is_none());
        }
        assert_eq!(sparse.idle_ticks, 0);
        assert_eq!(sparse.refresh_row, 1);
        // Only row 0 cols 0..5 invalidated -> 1 SET_VIEW + 1 WRITE_ASCII + 1 NOP = <= 3 packets!
        let mut refresh_pkts = 0usize;
        while let Some(pkt) = sparse.next_tick_packet(tier, now) {
            refresh_pkts += 1;
            sparse.shadow.apply(&pkt, tier.payload_bytes());
        }
        assert!(
            refresh_pkts <= 4,
            "occupied-span idle refresh of 'Hello' should send <=4 packets, got {refresh_pkts}"
        );
        // Next idle cycle must skip empty rows 1..5 and wrap straight back to row 0 (setting refresh_row = 1).
        assert_eq!(sparse.idle_ticks, 1);
        for _ in 1..IDLE_REFRESH_TICKS {
            assert!(sparse.next_tick_packet(tier, now).is_none());
        }
        assert_eq!(sparse.refresh_row, 1);

        // Part B: 6 occupied rows on 64x6 Standard @ 150ms heal for a late-joiner within <=15s (<=100 ticks)
        // and keep 60s (400-tick) idle duty cycle well below 30% (vs ~75% before).
        let mut full = WorkerSession::new(config, &probe);
        for (idx, (orig, trans)) in [
            ("Hello world!", "你好世界！"),
            ("Good morning!", "早上好呀！"),
            ("See you soon!", "待会儿见！"),
        ]
        .into_iter()
        .enumerate()
        {
            let id = (idx + 1) as i64;
            full.handle_presentation_event(
                PresentationEvent::Final {
                    utterance_id: Some(format!("f{id}")),
                    subtitle: test_subtitle(Some(id), "speaker", orig, None),
                },
                now,
            );
            full.handle_presentation_event(
                PresentationEvent::TranslationCompleted {
                    subtitle_id: id,
                    translation: test_translation(trans),
                    preferred: true,
                },
                now,
            );
        }
        while let Some(pkt) = full.next_tick_packet(tier, now) {
            full.shadow.apply(&pkt, tier.payload_bytes());
        }
        for r in 0..6 {
            assert!(!read_visual_row(&full.target, r).is_empty());
        }

        let mut late_joiner = ShadowCrt::new(6);
        let mut healed_at_tick = None;
        let mut idle_packets_in_60s = 0usize;
        for tick in 1..=400 {
            if let Some(pkt) = full.next_tick_packet(tier, now) {
                idle_packets_in_60s += 1;
                full.shadow.apply(&pkt, tier.payload_bytes());
                late_joiner.apply(&pkt, tier.payload_bytes());
                if healed_at_tick.is_none()
                    && late_joiner.read_visual_cells(64, 6) == full.target.read_visual_cells()
                {
                    healed_at_tick = Some(tick);
                }
            }
        }
        let healed_tick = healed_at_tick.expect("late-joiner must heal all 6 rows");
        assert!(
            healed_tick <= 105,
            "6-row idle heal took {healed_tick} ticks ({:.2}s), exceeding ~15s budget",
            healed_tick as f64 * 0.15
        );
        assert!(
            idle_packets_in_60s <= 100,
            "expected <=100 idle packets/min (~20-25% duty), got {idle_packets_in_60s}/400"
        );
    }

    #[tokio::test]
    async fn oscquery_probe_uses_lightweight_avatar_change_and_reconnects_ws() {
        use axum::extract::ws::{Message as AxumWsMsg, WebSocketUpgrade};
        use axum::{Json, Router, http::StatusCode, routing::get};
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let full_hits = Arc::new(AtomicUsize::new(0));
        let light_hits = Arc::new(AtomicUsize::new(0));
        let ws_connections = Arc::new(AtomicUsize::new(0));
        let avatar_id = Arc::new(Mutex::new("avtr_one".to_owned()));
        let support_light = Arc::new(AtomicBool::new(true));

        let app = Router::new()
            .route(
                "/",
                get({
                    let ws_connections = Arc::clone(&ws_connections);
                    move |ws: WebSocketUpgrade| {
                        let ws_connections = Arc::clone(&ws_connections);
                        async move {
                            ws.on_upgrade(move |mut socket| async move {
                                let conn = ws_connections.fetch_add(1, Ordering::SeqCst) + 1;
                                // Read LISTEN commands sent by connect_ws_and_listen.
                                for _ in 0..3 {
                                    let _ = socket.recv().await;
                                }
                                if conn == 1 {
                                    // Drop first WS connection while HTTP stays healthy.
                                    let _ = socket.close().await;
                                } else {
                                    // Second connection pushes a live UniText_Width event.
                                    let osc_bytes =
                                        encoder::encode(&OscPacket::Message(OscMessage {
                                            addr: OSC_PARAM_WIDTH.into(),
                                            args: vec![OscType::Float(0.25)],
                                        }))
                                        .unwrap();
                                    let _ = socket.send(AxumWsMsg::Binary(osc_bytes.into())).await;
                                    // Keep alive until client closes.
                                    while socket.recv().await.is_some() {}
                                }
                            })
                        }
                    }
                }),
            )
            .route(
                "/avatar",
                get({
                    let full_hits = Arc::clone(&full_hits);
                    let avatar_id = Arc::clone(&avatar_id);
                    move || {
                        let full_hits = Arc::clone(&full_hits);
                        let avatar_id = Arc::clone(&avatar_id);
                        async move {
                            full_hits.fetch_add(1, Ordering::SeqCst);
                            let id = avatar_id.lock().unwrap().clone();
                            Json(serde_json::json!({
                                "CONTENTS": {
                                    "change": { "FULL_PATH": "/avatar/change", "VALUE": [id] },
                                    "parameters": {
                                        "CONTENTS": {
                                            "UniText_ProtoVer": { "VALUE": [2] },
                                            "UniText_D7": { "FULL_PATH": "/avatar/parameters/UniText_D7" },
                                            "UniText_Width": { "VALUE": [0.5] }
                                        }
                                    }
                                }
                            }))
                        }
                    }
                }),
            )
            .route(
                "/avatar/change",
                get({
                    let light_hits = Arc::clone(&light_hits);
                    let avatar_id = Arc::clone(&avatar_id);
                    let support_light = Arc::clone(&support_light);
                    move || {
                        let light_hits = Arc::clone(&light_hits);
                        let avatar_id = Arc::clone(&avatar_id);
                        let support_light = Arc::clone(&support_light);
                        async move {
                            light_hits.fetch_add(1, Ordering::SeqCst);
                            if !support_light.load(Ordering::SeqCst) {
                                return (StatusCode::NOT_FOUND, Json(serde_json::json!({})));
                            }
                            let id = avatar_id.lock().unwrap().clone();
                            (StatusCode::OK, Json(serde_json::json!({ "VALUE": [id] })))
                        }
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let (enabled_tx, mut enabled_rx) = watch::channel(true);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let (_ep_tx, mut ep_rx) = watch::channel(Some(port));
        let (probe_tx, mut probe_rx) = watch::channel(ProbeState::default());
        let (live_tx, mut live_rx) = mpsc::channel(8);
        let avatar_notify = Arc::new(Notify::new());
        let discovery = OscQueryDiscovery::new(shutdown_rx.clone());

        let poll_task = tokio::spawn({
            let avatar_notify = Arc::clone(&avatar_notify);
            async move {
                poll_connected_oscquery(
                    port,
                    &mut enabled_rx,
                    &mut shutdown_rx,
                    &mut ep_rx,
                    &probe_tx,
                    &live_tx,
                    &avatar_notify,
                    &discovery,
                    Duration::from_millis(35),
                    Duration::from_secs(10),
                    Duration::from_millis(25),
                    Duration::from_millis(100),
                )
                .await
            }
        });

        // 1. Initial connect fetches full /avatar once.
        tokio::time::timeout(Duration::from_secs(2), probe_rx.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            probe_rx.borrow().avatar.avatar_id.as_deref(),
            Some("avtr_one")
        );
        assert_eq!(full_hits.load(Ordering::SeqCst), 1);

        // 2. Subsequent ticks poll lightweight /avatar/change?VALUE without full /avatar refetch,
        //    AND dropped WS #1 reconnects as WS #2 and delivers UniText_Width = 0.25!
        let live_ev = tokio::time::timeout(Duration::from_secs(2), live_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(live_ev, LiveOscParamEvent::Width(0.25));
        assert!(ws_connections.load(Ordering::SeqCst) >= 2);

        tokio::time::sleep(Duration::from_millis(110)).await;
        assert!(
            light_hits.load(Ordering::SeqCst) >= 2,
            "expected lightweight /avatar/change?VALUE polls"
        );
        assert_eq!(
            full_hits.load(Ordering::SeqCst),
            1,
            "unchanged avatar must not refetch full /avatar before keepalive"
        );

        // 3. Avatar ID change in lightweight endpoint triggers full /avatar refetch immediately.
        *avatar_id.lock().unwrap() = "avtr_two".into();
        tokio::time::timeout(Duration::from_secs(2), probe_rx.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            probe_rx.borrow().avatar.avatar_id.as_deref(),
            Some("avtr_two")
        );
        let hits_after_change = full_hits.load(Ordering::SeqCst);
        assert!(hits_after_change >= 2);

        // 4. UDP /avatar/change notify triggers immediate full /avatar refetch.
        avatar_notify.notify_one();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(full_hits.load(Ordering::SeqCst) > hits_after_change);

        // 5. Fallback when /avatar/change?VALUE returns 404: seamlessly falls back to /avatar.
        support_light.store(false, Ordering::SeqCst);
        let hits_before_fallback = full_hits.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(full_hits.load(Ordering::SeqCst) > hits_before_fallback);

        let _ = enabled_tx.send(false);
        let _ = shutdown_tx.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(2), poll_task).await;
        server.abort();
    }
}
