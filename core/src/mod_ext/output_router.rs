//! Unified VRChat subtitle output router shared by OSC Chatbox and UniText sinks.
//!
//! Persisted in SQLite `osc_relay_settings` without modifying the upstream `AppConfig` schema.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::mod_ext::pipeline::{BLACKLISTED_SPEAKER_ID, WORLD_AUDIO_SPEAKER_ID};
use crate::models::SpeakerIdentity;

pub(crate) const VOICEPRINT_GRACE: Duration = Duration::from_millis(320);
pub(crate) const RELAY_TRANSLATION_TIMEOUT: Duration = Duration::from_secs(8);
pub const MAX_OSC_HOLD_SECONDS: u16 = 30;

const NO_VOICEPRINT_HINTS_CAPACITY: usize = 64;

static VOICEPRINT_MATCHING_ENABLED: AtomicBool = AtomicBool::new(true);
static NO_RELAY_PROFILE_IDS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static HAS_BLACKLIST_PROFILES: AtomicBool = AtomicBool::new(false);

pub(crate) fn sync_speaker_policy_cache(no_relay_ids: HashSet<String>, has_blacklist: bool) {
    HAS_BLACKLIST_PROFILES.store(has_blacklist, Ordering::Relaxed);
    let cache = NO_RELAY_PROFILE_IDS.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut guard) = cache.lock() {
        *guard = no_relay_ids;
    }
}

pub(crate) fn has_blacklist_profiles() -> bool {
    HAS_BLACKLIST_PROFILES.load(Ordering::Relaxed)
}

pub(crate) fn is_blacklisted_speaker(speaker: Option<&SpeakerIdentity>) -> bool {
    speaker.is_some_and(|s| s.id == BLACKLISTED_SPEAKER_ID)
}

pub(crate) fn is_no_relay_speaker(speaker: Option<&SpeakerIdentity>) -> bool {
    let Some(sp) = speaker else {
        return false;
    };
    if sp.id == BLACKLISTED_SPEAKER_ID {
        return true;
    }
    let cache = NO_RELAY_PROFILE_IDS.get_or_init(|| Mutex::new(HashSet::new()));
    cache.lock().is_ok_and(|guard| guard.contains(&sp.id))
}

fn has_policy_filters() -> bool {
    if HAS_BLACKLIST_PROFILES.load(Ordering::Relaxed) {
        return true;
    }
    let cache = NO_RELAY_PROFILE_IDS.get_or_init(|| Mutex::new(HashSet::new()));
    cache.lock().is_ok_and(|guard| !guard.is_empty())
}
static NO_VOICEPRINT_SUBTITLE_HINTS: OnceLock<Mutex<VecDeque<i64>>> = OnceLock::new();
#[cfg(test)]
pub(crate) static VOICEPRINT_FLAG_TEST_LOCK: Mutex<()> = Mutex::new(());

fn default_true() -> bool {
    true
}

fn default_world_prefix() -> String {
    "[世界]".into()
}

fn default_hold_manual() -> u16 {
    5
}

fn default_hold_osc_inbound() -> u16 {
    4
}

fn default_hold_microphone() -> u16 {
    4
}

fn default_hold_world() -> u16 {
    3
}

fn default_hold_player() -> u16 {
    3
}

/// 可参与 VRChat OSC Chatbox 发送调度的 5 类来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OscSourceChannel {
    Manual,
    OscInbound,
    Microphone,
    World,
    Player,
}

impl OscSourceChannel {
    pub const ALL: [Self; 5] = [
        Self::Manual,
        Self::OscInbound,
        Self::Microphone,
        Self::World,
        Self::Player,
    ];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Manual => 0,
            Self::OscInbound => 1,
            Self::Microphone => 2,
            Self::World => 3,
            Self::Player => 4,
        }
    }
}

pub fn default_priority_order() -> Vec<OscSourceChannel> {
    OscSourceChannel::ALL.to_vec()
}

/// 每类 OSC 发送来源的最短显示保护时长（秒，0 表示不额外停留，仅遵守 VRChat 1.5s 间隔）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OscSourceHoldSeconds {
    #[serde(default = "default_hold_manual")]
    pub manual: u16,
    #[serde(default = "default_hold_osc_inbound")]
    pub osc_inbound: u16,
    #[serde(default = "default_hold_microphone")]
    pub microphone: u16,
    #[serde(default = "default_hold_world")]
    pub world: u16,
    #[serde(default = "default_hold_player")]
    pub player: u16,
}

impl Default for OscSourceHoldSeconds {
    fn default() -> Self {
        Self {
            manual: default_hold_manual(),
            osc_inbound: default_hold_osc_inbound(),
            microphone: default_hold_microphone(),
            world: default_hold_world(),
            player: default_hold_player(),
        }
    }
}

impl OscSourceHoldSeconds {
    #[cfg(test)]
    pub const fn zero() -> Self {
        Self {
            manual: 0,
            osc_inbound: 0,
            microphone: 0,
            world: 0,
            player: 0,
        }
    }

    pub const fn for_channel(&self, channel: OscSourceChannel) -> u16 {
        match channel {
            OscSourceChannel::Manual => self.manual,
            OscSourceChannel::OscInbound => self.osc_inbound,
            OscSourceChannel::Microphone => self.microphone,
            OscSourceChannel::World => self.world,
            OscSourceChannel::Player => self.player,
        }
    }

    pub fn sanitized(self) -> Self {
        Self {
            manual: self.manual.min(MAX_OSC_HOLD_SECONDS),
            osc_inbound: self.osc_inbound.min(MAX_OSC_HOLD_SECONDS),
            microphone: self.microphone.min(MAX_OSC_HOLD_SECONDS),
            world: self.world.min(MAX_OSC_HOLD_SECONDS),
            player: self.player.min(MAX_OSC_HOLD_SECONDS),
        }
    }
}

/// UniText 字幕板扩展分流与防闪烁策略（作为 `OscRelaySettings::unitext` 持久化在 SQLite）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct UnitextRoutingSettings {
    #[serde(default = "default_true")]
    pub include_manual: bool,
    #[serde(default = "default_true")]
    pub include_osc_inbound: bool,
    #[serde(default = "default_true")]
    pub include_microphone: bool,
    #[serde(default = "default_true")]
    pub include_world_audio: bool,
    #[serde(default = "default_true")]
    pub include_game_ocr: bool,
    #[serde(default = "default_true")]
    pub include_player_voices: bool,
    #[serde(default)]
    pub skip_untranslated: bool,
    #[serde(default)]
    pub filter_vrc_players_by_voiceprint: bool,
    #[serde(default = "default_true")]
    pub hybrid_streaming: bool,
}

impl Default for UnitextRoutingSettings {
    fn default() -> Self {
        Self {
            include_manual: true,
            include_osc_inbound: true,
            include_microphone: true,
            include_world_audio: true,
            include_game_ocr: true,
            include_player_voices: true,
            skip_untranslated: false,
            filter_vrc_players_by_voiceprint: false,
            hybrid_streaming: true,
        }
    }
}

/// 将世界音频 / 游戏字幕 OCR / 指定他人语音转发到 VRChat OSC Chatbox 与 UniText 的统一路由规则。
/// 持久化保存在 SQLite `osc_relay_settings` 表中，不改动 `AppConfig` schema 契约。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct OscRelaySettings {
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub include_manual: bool,
    #[serde(default = "default_true")]
    pub include_osc_inbound: bool,
    #[serde(default = "default_true")]
    pub include_microphone: bool,
    #[serde(default = "default_true")]
    pub include_game_ocr: bool,
    #[serde(default = "default_true")]
    pub include_world_audio: bool,
    pub include_player_voices: bool,
    #[serde(default = "default_true")]
    pub filter_vrc_players_by_voiceprint: bool,
    #[serde(default = "default_true")]
    pub dual_world_audio_enabled: bool,
    #[serde(default = "default_true")]
    pub translation_only: bool,
    #[serde(default)]
    pub osc_original_only: bool,
    #[serde(default = "default_true")]
    pub skip_untranslated_relay: bool,
    #[serde(default = "default_true")]
    pub allow_when_muted: bool,
    #[serde(default = "default_world_prefix")]
    pub world_prefix: String,
    #[serde(default)]
    pub allowed_profile_ids: Vec<String>,
    #[serde(default = "default_priority_order")]
    pub priority_order: Vec<OscSourceChannel>,
    #[serde(default)]
    pub hold_seconds: OscSourceHoldSeconds,
    #[serde(default)]
    pub unitext: UnitextRoutingSettings,
}

impl Default for OscRelaySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            include_manual: true,
            include_osc_inbound: true,
            include_microphone: true,
            include_game_ocr: true,
            include_world_audio: true,
            include_player_voices: false,
            filter_vrc_players_by_voiceprint: true,
            dual_world_audio_enabled: true,
            translation_only: true,
            osc_original_only: false,
            skip_untranslated_relay: true,
            allow_when_muted: true,
            world_prefix: default_world_prefix(),
            allowed_profile_ids: Vec::new(),
            priority_order: default_priority_order(),
            hold_seconds: OscSourceHoldSeconds::default(),
            unitext: UnitextRoutingSettings::default(),
        }
    }
}

impl OscRelaySettings {
    #[cfg(test)]
    pub(crate) fn zero_hold_for_tests() -> Self {
        Self {
            hold_seconds: OscSourceHoldSeconds::zero(),
            ..Self::default()
        }
    }

    pub fn sanitized(&self) -> Self {
        let mut seen = HashSet::new();
        let allowed_profile_ids = self
            .allowed_profile_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty() && seen.insert((*id).to_owned()))
            .take(64)
            .map(str::to_owned)
            .collect();
        let world_prefix = self
            .world_prefix
            .trim()
            .chars()
            .filter(|ch| !ch.is_control())
            .take(20)
            .collect();
        let mut seen_channels = HashSet::new();
        let mut priority_order = Vec::with_capacity(OscSourceChannel::ALL.len());
        for &channel in &self.priority_order {
            if seen_channels.insert(channel) {
                priority_order.push(channel);
            }
        }
        for channel in OscSourceChannel::ALL {
            if seen_channels.insert(channel) {
                priority_order.push(channel);
            }
        }
        Self {
            enabled: self.enabled,
            include_manual: self.include_manual,
            include_osc_inbound: self.include_osc_inbound,
            include_microphone: self.include_microphone,
            include_game_ocr: self.include_game_ocr,
            include_world_audio: self.include_world_audio,
            include_player_voices: self.include_player_voices,
            filter_vrc_players_by_voiceprint: self.filter_vrc_players_by_voiceprint,
            dual_world_audio_enabled: self.dual_world_audio_enabled,
            translation_only: self.translation_only,
            osc_original_only: self.osc_original_only,
            skip_untranslated_relay: self.skip_untranslated_relay,
            allow_when_muted: true,
            world_prefix,
            allowed_profile_ids,
            priority_order,
            hold_seconds: self.hold_seconds.sanitized(),
            unitext: self.unitext.clone(),
        }
    }

    #[allow(dead_code)]
    pub fn priority_rank(&self, channel: OscSourceChannel) -> usize {
        PriorityRankLut::from_order(&self.priority_order).rank(channel)
    }

    pub fn hold_duration(&self, channel: OscSourceChannel) -> Duration {
        Duration::from_secs(u64::from(
            self.hold_seconds.for_channel(channel).min(MAX_OSC_HOLD_SECONDS),
        ))
    }
}

/// O(1) lookup table mapping `OscSourceChannel` to its priority rank (0 = highest).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PriorityRankLut {
    ranks: [u8; 5],
}

impl PriorityRankLut {
    pub(crate) fn from_order(order: &[OscSourceChannel]) -> Self {
        let mut ranks = [u8::MAX; 5];
        let mut next_rank: u8 = 0;
        for &channel in order {
            let idx = channel.index();
            if ranks[idx] == u8::MAX {
                ranks[idx] = next_rank;
                next_rank += 1;
            }
        }
        for channel in OscSourceChannel::ALL {
            let idx = channel.index();
            if ranks[idx] == u8::MAX {
                ranks[idx] = next_rank;
                next_rank += 1;
            }
        }
        Self { ranks }
    }

    #[inline]
    pub(crate) const fn rank(self, channel: OscSourceChannel) -> usize {
        self.ranks[channel.index()] as usize
    }
}

/// Encapsulates Chatbox 5-channel arbitration (O(1) priority rank LUT, hold durations,
/// preemption timing, and bounded queue eviction/insertion) outside upstream `core/src/osc/mod.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChatboxArbiter {
    ranks: PriorityRankLut,
    hold_durations: [Duration; 5],
}

impl ChatboxArbiter {
    pub(crate) fn from_relay(relay: &OscRelaySettings) -> Self {
        let mut hold_durations = [Duration::ZERO; 5];
        for channel in OscSourceChannel::ALL {
            hold_durations[channel.index()] = relay.hold_duration(channel);
        }
        Self {
            ranks: PriorityRankLut::from_order(&relay.priority_order),
            hold_durations,
        }
    }

    pub(crate) fn update_relay(&mut self, relay: &OscRelaySettings) {
        *self = Self::from_relay(relay);
    }

    #[inline]
    pub(crate) const fn rank(&self, channel: OscSourceChannel) -> usize {
        self.ranks.rank(channel)
    }

    #[inline]
    pub(crate) const fn hold_duration(&self, channel: OscSourceChannel) -> Duration {
        self.hold_durations[channel.index()]
    }

    pub(crate) fn max_hold_duration(&self) -> Duration {
        self.hold_durations
            .into_iter()
            .max()
            .unwrap_or(Duration::ZERO)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn effective_send_ready_at(
        &self,
        base_ready_at: Instant,
        next_channel: OscSourceChannel,
        next_message_id: &str,
        last_send: Option<Instant>,
        last_sent_channel: Option<OscSourceChannel>,
        last_sent_message_id: Option<&str>,
        send_interval: Duration,
    ) -> Instant {
        let mut ready = base_ready_at;
        if let Some(last_send) = last_send {
            ready = ready.max(last_send + send_interval);
            if let Some(last_channel) = last_sent_channel {
                let is_same_message_refresh = last_sent_message_id == Some(next_message_id);
                if !is_same_message_refresh {
                    let next_rank = self.rank(next_channel);
                    let last_rank = self.rank(last_channel);
                    let hold_applies = next_rank > last_rank
                        || (next_rank == last_rank
                            && matches!(
                                next_channel,
                                OscSourceChannel::World | OscSourceChannel::Player
                            ));
                    if hold_applies {
                        let hold = self.hold_duration(last_channel);
                        if !hold.is_zero() {
                            ready = ready.max(last_send + hold);
                        }
                    }
                }
            }
        }
        ready
    }

    pub(crate) fn select_eviction_index(
        &self,
        queued: impl Iterator<Item = (usize, OscSourceChannel, bool)>,
        incoming_channel: OscSourceChannel,
        incoming_is_manual: bool,
    ) -> Option<usize> {
        let incoming_rank = self.rank(incoming_channel);
        let worst = queued.fold(
            None::<(usize, usize, bool)>,
            |acc, (idx, channel, is_manual)| {
                let rank = self.rank(channel);
                match acc {
                    None => Some((idx, rank, is_manual)),
                    Some((_, worst_rank, _)) if rank > worst_rank => Some((idx, rank, is_manual)),
                    _ => acc,
                }
            },
        );
        match worst {
            Some((worst_idx, worst_rank, _)) if incoming_rank < worst_rank => Some(worst_idx),
            Some((worst_idx, worst_rank, worst_is_manual))
                if incoming_rank == worst_rank && (incoming_is_manual || !worst_is_manual) =>
            {
                Some(worst_idx)
            }
            _ => None,
        }
    }

    pub(crate) fn insert_position(
        &self,
        queued: impl Iterator<Item = OscSourceChannel>,
        incoming_channel: OscSourceChannel,
        prefer_same_rank_front: bool,
    ) -> usize {
        let incoming_rank = self.rank(incoming_channel);
        let mut count = 0;
        for channel in queued {
            let queued_rank = self.rank(channel);
            let should_insert_here = if prefer_same_rank_front {
                queued_rank >= incoming_rank
            } else {
                queued_rank > incoming_rank
            };
            if should_insert_here {
                return count;
            }
            count += 1;
        }
        count
    }
}

pub(crate) fn set_voiceprint_matching_enabled(enabled: bool) {
    VOICEPRINT_MATCHING_ENABLED.store(enabled, Ordering::Relaxed);
}

pub(crate) fn is_voiceprint_matching_enabled() -> bool {
    VOICEPRINT_MATCHING_ENABLED.load(Ordering::Relaxed)
}

/// Records that no voiceprint speaker update will be emitted for `subtitle_id`
/// (e.g. utterance audio `< 0.45s` or voiceprint disabled), so OSC skips `VOICEPRINT_GRACE`.
pub(crate) fn mark_subtitle_no_voiceprint(subtitle_id: i64) {
    let hints = NO_VOICEPRINT_SUBTITLE_HINTS.get_or_init(|| Mutex::new(VecDeque::new()));
    if let Ok(mut guard) = hints.lock() {
        if guard.contains(&subtitle_id) {
            return;
        }
        if guard.len() >= NO_VOICEPRINT_HINTS_CAPACITY {
            guard.pop_front();
        }
        guard.push_back(subtitle_id);
    }
}

pub(crate) fn take_subtitle_no_voiceprint(subtitle_id: i64) -> bool {
    let Some(hints) = NO_VOICEPRINT_SUBTITLE_HINTS.get() else {
        return false;
    };
    if let Ok(mut guard) = hints.lock()
        && let Some(idx) = guard.iter().position(|&id| id == subtitle_id)
    {
        guard.remove(idx);
        return true;
    }
    false
}

pub(crate) fn classify_osc_channel(
    is_relay: bool,
    source: &str,
    speaker: Option<&SpeakerIdentity>,
) -> OscSourceChannel {
    if source == "osc_inbound" {
        return OscSourceChannel::OscInbound;
    }
    if !is_relay {
        return if source == "microphone" {
            OscSourceChannel::Microphone
        } else {
            OscSourceChannel::Manual
        };
    }
    if source == "game_ocr"
        || is_world_audio_speaker(speaker)
        || !speaker.is_some_and(is_identified_vrc_or_named_player)
    {
        OscSourceChannel::World
    } else {
        OscSourceChannel::Player
    }
}

pub(crate) fn is_world_audio_speaker(speaker: Option<&SpeakerIdentity>) -> bool {
    speaker.is_some_and(|s| s.id == WORLD_AUDIO_SPEAKER_ID)
}

fn is_auto_speaker_name(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.starts_with("发言人 #")
        || trimmed.starts_with("路人 #")
        || trimmed.starts_with("Speaker #")
}

fn is_network_player_speaker(speaker: &SpeakerIdentity) -> bool {
    speaker.id.starts_with("vrc:")
        || speaker.id.starts_with("player:")
        || speaker.id.starts_with("track:")
}

pub(crate) fn is_identified_vrc_or_named_player(speaker: &SpeakerIdentity) -> bool {
    if speaker.id == WORLD_AUDIO_SPEAKER_ID {
        return false;
    }
    if speaker
        .user_id
        .as_deref()
        .is_some_and(|uid| !uid.trim().is_empty())
    {
        return true;
    }
    if is_network_player_speaker(speaker) {
        return true;
    }
    if let Some(name) = speaker
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        let lower = name.to_lowercase();
        if lower.contains("世界")
            || lower.contains("旁白")
            || lower.contains("world")
            || lower.contains("npc")
            || lower.contains("bgm")
        {
            return false;
        }
        if !is_auto_speaker_name(name) {
            return true;
        }
    }
    false
}

pub(crate) fn osc_allows_source(source: &str, relay: &OscRelaySettings) -> bool {
    match source {
        "manual" | "chatbox" => relay.include_manual,
        "osc_inbound" => relay.include_osc_inbound,
        "microphone" => relay.include_microphone,
        _ => true,
    }
}

pub(crate) fn should_enqueue_relay_subtitle(
    osc_enabled: bool,
    source: &str,
    speaker: Option<&SpeakerIdentity>,
    relay: &OscRelaySettings,
) -> bool {
    if !matches!(source, "game_ocr" | "speaker") {
        return false;
    }
    if !osc_enabled || !relay.enabled {
        return false;
    }
    if source == "game_ocr" && !relay.include_game_ocr {
        return false;
    }
    if source == "speaker" {
        if is_world_audio_speaker(speaker) {
            if !relay.include_world_audio {
                return false;
            }
        } else if !relay.include_world_audio
            && !relay.include_player_voices
            && relay.allowed_profile_ids.is_empty()
        {
            return false;
        }
    }
    true
}

pub(crate) fn needs_voiceprint_grace(
    is_relay: bool,
    source: &str,
    speaker: Option<&SpeakerIdentity>,
    relay: &OscRelaySettings,
) -> bool {
    needs_voiceprint_grace_with_matching(
        is_relay,
        source,
        speaker,
        relay,
        is_voiceprint_matching_enabled(),
    )
}

pub(crate) fn needs_voiceprint_grace_with_matching(
    is_relay: bool,
    source: &str,
    speaker: Option<&SpeakerIdentity>,
    relay: &OscRelaySettings,
    voiceprint_matching_enabled: bool,
) -> bool {
    voiceprint_matching_enabled
        && is_relay
        && source == "speaker"
        && speaker.is_none()
        && (relay.filter_vrc_players_by_voiceprint
            || !relay.allowed_profile_ids.is_empty()
            || has_policy_filters())
}

pub(crate) fn relay_allows_source_speaker(
    source: &str,
    speaker: Option<&SpeakerIdentity>,
    relay: &OscRelaySettings,
) -> bool {
    if !relay.enabled {
        return false;
    }
    if is_blacklisted_speaker(speaker) || is_no_relay_speaker(speaker) {
        return false;
    }
    match source {
        "game_ocr" => relay.include_game_ocr,
        "speaker" => {
            if is_world_audio_speaker(speaker) {
                return relay.include_world_audio;
            }
            if !relay.allowed_profile_ids.is_empty() {
                return speaker.is_some_and(|s| relay.allowed_profile_ids.contains(&s.id));
            }
            if speaker.is_some_and(is_identified_vrc_or_named_player) {
                if relay.include_player_voices {
                    true
                } else if relay.filter_vrc_players_by_voiceprint {
                    false
                } else {
                    relay.include_world_audio
                }
            } else {
                relay.include_world_audio || relay.include_player_voices
            }
        }
        _ => false,
    }
}

/// Evaluates whether a subtitle/event source and optional speaker are allowed to render on UniText.
#[allow(dead_code)]
pub(crate) fn unitext_allows_source_speaker(
    source: &str,
    speaker: Option<&SpeakerIdentity>,
    relay: &OscRelaySettings,
) -> bool {
    if is_blacklisted_speaker(speaker) || is_no_relay_speaker(speaker) {
        return false;
    }
    let u = &relay.unitext;
    match source {
        "manual" | "chatbox" => u.include_manual,
        "osc_inbound" => u.include_osc_inbound,
        "microphone" => u.include_microphone,
        "game_ocr" => u.include_game_ocr,
        "vrchat_chatbox" => u.include_player_voices,
        "speaker" => {
            if is_world_audio_speaker(speaker) {
                return u.include_world_audio;
            }
            if u.filter_vrc_players_by_voiceprint && !relay.allowed_profile_ids.is_empty() {
                if let Some(sp) = speaker {
                    if relay.allowed_profile_ids.contains(&sp.id) {
                        return u.include_player_voices || u.include_world_audio;
                    }
                    if is_identified_vrc_or_named_player(sp) {
                        return false;
                    }
                }
                return u.include_world_audio;
            }
            if let Some(sp) = speaker
                && is_identified_vrc_or_named_player(sp)
            {
                if u.include_player_voices {
                    true
                } else if u.filter_vrc_players_by_voiceprint || is_network_player_speaker(sp) {
                    false
                } else {
                    u.include_world_audio
                }
            } else {
                u.include_world_audio || u.include_player_voices
            }
        }
        _ => false,
    }
}

pub(crate) fn apply_relay_prefix(
    source: &str,
    speaker: Option<&SpeakerIdentity>,
    preview_text: String,
    preview_truncated: bool,
    relay: &OscRelaySettings,
) -> (String, bool) {
    let prefix = if source == "game_ocr"
        || is_world_audio_speaker(speaker)
        || !speaker.is_some_and(is_identified_vrc_or_named_player)
    {
        relay.world_prefix.trim().to_owned()
    } else if let Some(name) = speaker
        .and_then(|s| s.display_name.as_deref())
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        format!("[{}]", name.chars().take(16).collect::<String>())
    } else {
        String::new()
    };
    if prefix.is_empty() || preview_text.is_empty() {
        return (preview_text, preview_truncated);
    }
    let combined = format!("{prefix} {preview_text}");
    let limit = crate::chatbox::CHATBOX_LIMIT;
    if combined.chars().count() <= limit {
        return (combined, preview_truncated);
    }
    let prefix_chars = prefix.chars().count();
    let budget = limit.saturating_sub(prefix_chars + 1);
    if budget <= 1 {
        let clipped: String = combined.chars().take(limit).collect();
        return (clipped, true);
    }
    let body: String = preview_text.chars().take(budget - 1).collect();
    (format!("{prefix} {body}…"), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player_speaker(id: &str, name: &str, uid: Option<&str>) -> SpeakerIdentity {
        SpeakerIdentity {
            id: id.into(),
            index: 1,
            display_name: Some(name.into()),
            user_id: uid.map(str::to_owned),
        }
    }

    #[test]
    fn unitext_routing_settings_serde_defaults_and_legacy_compat() {
        // Legacy OscRelaySettings JSON without `unitext` or self-source toggles must default cleanly.
        let legacy_json = r#"{"enabled":true,"include_game_ocr":false,"world_prefix":"[W]"}"#;
        let parsed: OscRelaySettings = serde_json::from_str(legacy_json).unwrap();
        assert!(parsed.enabled);
        assert!(parsed.include_manual);
        assert!(parsed.include_osc_inbound);
        assert!(parsed.include_microphone);
        assert!(!parsed.include_game_ocr);
        assert_eq!(parsed.world_prefix, "[W]");
        assert!(osc_allows_source("manual", &parsed));
        assert!(osc_allows_source("osc_inbound", &parsed));
        assert!(osc_allows_source("microphone", &parsed));

        let chatbox_disabled_self = OscRelaySettings {
            include_manual: false,
            include_osc_inbound: false,
            include_microphone: false,
            ..OscRelaySettings::default()
        };
        assert!(!osc_allows_source("manual", &chatbox_disabled_self));
        assert!(!osc_allows_source("chatbox", &chatbox_disabled_self));
        assert!(!osc_allows_source("osc_inbound", &chatbox_disabled_self));
        assert!(!osc_allows_source("microphone", &chatbox_disabled_self));
        assert_eq!(parsed.unitext, UnitextRoutingSettings::default());
        assert!(parsed.unitext.include_manual);
        assert!(parsed.unitext.include_osc_inbound);
        assert!(parsed.unitext.include_microphone);
        assert!(parsed.unitext.include_world_audio);
        assert!(parsed.unitext.include_game_ocr);
        assert!(parsed.unitext.include_player_voices);
        assert!(!parsed.unitext.skip_untranslated);
        assert!(!parsed.unitext.filter_vrc_players_by_voiceprint);
        assert!(parsed.unitext.hybrid_streaming);

        // Partial `unitext` JSON must keep true defaults for omitted include_* and hybrid_streaming.
        let partial_json = r#"{"unitext":{"skip_untranslated":true,"include_microphone":false}}"#;
        let partial: OscRelaySettings = serde_json::from_str(partial_json).unwrap();
        assert!(partial.unitext.skip_untranslated);
        assert!(!partial.unitext.include_microphone);
        assert!(partial.unitext.include_manual);
        assert!(partial.unitext.include_world_audio);
        assert!(partial.unitext.hybrid_streaming);
        assert!(!partial.unitext.filter_vrc_players_by_voiceprint);
    }

    #[test]
    fn unitext_allows_source_speaker_respects_all_channels_and_voiceprint_filters() {
        let defaults = OscRelaySettings::default();
        let world_sp = SpeakerIdentity {
            id: WORLD_AUDIO_SPEAKER_ID.into(),
            index: 99,
            display_name: Some("世界音频".into()),
            user_id: None,
        };
        let vrc_player = player_speaker("vrc:alice", "Alice", Some("usr_1"));
        let vp_player = player_speaker("prof-bob", "Bob", None);
        let npc = player_speaker("auto-1", "NPC Guard", None);

        // Default routing allows all standard sources (backward-compatible).
        assert!(unitext_allows_source_speaker("manual", None, &defaults));
        assert!(unitext_allows_source_speaker("chatbox", None, &defaults));
        assert!(unitext_allows_source_speaker("osc_inbound", None, &defaults));
        assert!(unitext_allows_source_speaker("microphone", None, &defaults));
        assert!(unitext_allows_source_speaker("game_ocr", None, &defaults));
        assert!(unitext_allows_source_speaker(
            "vrchat_chatbox",
            Some(&vrc_player),
            &defaults
        ));
        assert!(unitext_allows_source_speaker(
            "speaker",
            Some(&world_sp),
            &defaults
        ));
        assert!(unitext_allows_source_speaker(
            "speaker",
            Some(&vrc_player),
            &defaults
        ));
        assert!(unitext_allows_source_speaker(
            "speaker",
            Some(&vp_player),
            &defaults
        ));
        assert!(!unitext_allows_source_speaker("unknown", None, &defaults));

        // Dual-screen split: UniText only shows world + OCR + other players (no self mic/manual/inbound).
        let dual_screen = OscRelaySettings {
            unitext: UnitextRoutingSettings {
                include_manual: false,
                include_osc_inbound: false,
                include_microphone: false,
                include_world_audio: true,
                include_game_ocr: true,
                include_player_voices: true,
                ..UnitextRoutingSettings::default()
            },
            ..OscRelaySettings::default()
        };
        assert!(!unitext_allows_source_speaker("manual", None, &dual_screen));
        assert!(!unitext_allows_source_speaker(
            "osc_inbound",
            None,
            &dual_screen
        ));
        assert!(!unitext_allows_source_speaker(
            "microphone",
            None,
            &dual_screen
        ));
        assert!(unitext_allows_source_speaker(
            "game_ocr",
            None,
            &dual_screen
        ));
        assert!(unitext_allows_source_speaker(
            "speaker",
            Some(&world_sp),
            &dual_screen
        ));
        assert!(unitext_allows_source_speaker(
            "speaker",
            Some(&vrc_player),
            &dual_screen
        ));

        // World-only with voiceprint filtering blocks known players while passing world/NPC.
        let world_filtered = OscRelaySettings {
            unitext: UnitextRoutingSettings {
                include_world_audio: true,
                include_player_voices: false,
                filter_vrc_players_by_voiceprint: true,
                ..UnitextRoutingSettings::default()
            },
            ..OscRelaySettings::default()
        };
        assert!(unitext_allows_source_speaker(
            "speaker",
            Some(&world_sp),
            &world_filtered
        ));
        assert!(unitext_allows_source_speaker(
            "speaker",
            Some(&npc),
            &world_filtered
        ));
        assert!(!unitext_allows_source_speaker(
            "speaker",
            Some(&vp_player),
            &world_filtered
        ));
        assert!(!unitext_allows_source_speaker(
            "speaker",
            Some(&vrc_player),
            &world_filtered
        ));

        // Whitelist with voiceprint filtering allows only whitelisted player + world audio.
        let whitelisted = OscRelaySettings {
            allowed_profile_ids: vec!["prof-bob".into()],
            unitext: UnitextRoutingSettings {
                include_world_audio: false,
                include_player_voices: true,
                filter_vrc_players_by_voiceprint: true,
                ..UnitextRoutingSettings::default()
            },
            ..OscRelaySettings::default()
        };
        assert!(unitext_allows_source_speaker(
            "speaker",
            Some(&vp_player),
            &whitelisted
        ));
        assert!(!unitext_allows_source_speaker(
            "speaker",
            Some(&vrc_player),
            &whitelisted
        ));
        assert!(!unitext_allows_source_speaker(
            "speaker",
            Some(&world_sp),
            &whitelisted
        ));
    }

    #[test]
    fn priority_rank_lut_and_arbiter_compute_ranks_and_eviction() {
        let relay = OscRelaySettings {
            priority_order: vec![
                OscSourceChannel::World,
                OscSourceChannel::Manual,
                OscSourceChannel::World, // duplicate ignored
            ],
            ..OscRelaySettings::default()
        };
        let arbiter = ChatboxArbiter::from_relay(&relay);
        assert_eq!(arbiter.rank(OscSourceChannel::World), 0);
        assert_eq!(relay.priority_rank(OscSourceChannel::World), 0);
        assert_eq!(arbiter.rank(OscSourceChannel::Manual), 1);
        assert_eq!(relay.priority_rank(OscSourceChannel::Manual), 1);
        assert_eq!(arbiter.rank(OscSourceChannel::OscInbound), 2);
        assert_eq!(arbiter.rank(OscSourceChannel::Microphone), 3);
        assert_eq!(arbiter.rank(OscSourceChannel::Player), 4);

        let queued = [
            (0, OscSourceChannel::World, false),
            (1, OscSourceChannel::Manual, true),
            (2, OscSourceChannel::Player, false),
            (3, OscSourceChannel::Microphone, false),
        ];
        assert_eq!(
            arbiter.select_eviction_index(queued.iter().copied(), OscSourceChannel::Manual, true),
            Some(2)
        );
        assert_eq!(
            arbiter.select_eviction_index(
                [
                    (0, OscSourceChannel::World, false),
                    (1, OscSourceChannel::Manual, true),
                ]
                .into_iter(),
                OscSourceChannel::Player,
                false,
            ),
            None
        );
    }

    #[test]
    fn voiceprint_grace_skips_when_matching_disabled_or_subtitle_marked() {
        let relay = OscRelaySettings {
            enabled: true,
            filter_vrc_players_by_voiceprint: true,
            ..OscRelaySettings::default()
        };
        assert!(needs_voiceprint_grace_with_matching(
            true, "speaker", None, &relay, true
        ));
        assert!(!needs_voiceprint_grace_with_matching(
            true, "speaker", None, &relay, false
        ));

        mark_subtitle_no_voiceprint(987_654);
        assert!(take_subtitle_no_voiceprint(987_654));
        assert!(!take_subtitle_no_voiceprint(987_654));
    }
}
