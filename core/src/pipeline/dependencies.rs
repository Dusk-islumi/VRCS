use std::collections::{HashMap, HashSet};
#[cfg(any(windows, target_os = "linux", test))]
use std::sync::Weak;
use std::sync::{Arc, Mutex, RwLock};

use tokio::sync::broadcast;

use crate::asr::{ModelManager, QwenRuntime};
use crate::config::{AppConfig, TranslationConfig};
use crate::db::Database;
use crate::db::conversations::{CatalogRefresh, ConversationCatalog};
use crate::models::{
    LiveTranscription, Subtitle, SubtitleTranslation, TranslationSourceGroup, now_iso8601,
};
use crate::subtitle_output::{SubtitleLifecyclePublisher, TranslationFailure};
use crate::translation::{TranslationDispatcher, same_translation_language};
use crate::vrchat_chatbox::TaskValidity;

#[derive(Clone)]
struct PendingNative {
    subtitle_id: i64,
    source: String,
    target_language: String,
    completed: Option<SubtitleTranslation>,
}

struct RecognizedText {
    text: String,
    language: Option<String>,
    speaker: Option<crate::models::SpeakerIdentity>,
}

type PlayerIdentity = Arc<RwLock<crate::models::SpeakerIdentity>>;
#[cfg(any(windows, target_os = "linux", test))]
type PlayerIdentities = Arc<Mutex<HashMap<String, Weak<RwLock<crate::models::SpeakerIdentity>>>>>;

#[derive(Default)]
struct HybridDraftState {
    seq_by_utterance: HashMap<String, u64>,
    emitted_seq_by_utterance: HashMap<String, u64>,
    last_trigger_by_utterance: HashMap<String, std::time::Instant>,
    last_text_by_utterance: HashMap<String, String>,
    latest_translation: HashMap<String, String>,
    finalized: HashSet<String>,
}

/// 跟踪同一轮流式识别中已提前定稿发布的完整前缀句子，避免长语音在草稿框越滚越大、反复抖动。
#[derive(Default)]
struct StreamingUtteranceState {
    emitted_chunks: Vec<String>,
    emitted_subtitle_ids: Vec<i64>,
    first_conversation_id: Option<String>,
}

impl StreamingUtteranceState {
    fn partial_id(&self, base_id: &str) -> String {
        if self.emitted_chunks.is_empty() {
            base_id.to_owned()
        } else {
            format!("{base_id}#t{}", self.emitted_chunks.len())
        }
    }
}

pub(crate) const WORLD_AUDIO_SPEAKER_ID: &str = "vrc:world-audio";

/// 方案 1 双路门控：记录网络分玩家语音包的最新活跃时间与近期文本，
/// 让并行采集的系统/VRChat 音频自动抑制正在发言的真实玩家，只放行纯世界地图/影片/NPC 声音。
pub(crate) struct PlayerVoiceActivityGate {
    origin: std::time::Instant,
    last_active_ms: std::sync::atomic::AtomicU64,
    hold_ms: u64,
    recent_player_texts: Mutex<std::collections::VecDeque<(std::time::Instant, String)>>,
}

impl Default for PlayerVoiceActivityGate {
    fn default() -> Self {
        Self::new(750)
    }
}

impl PlayerVoiceActivityGate {
    pub(crate) fn new(hold_ms: u64) -> Self {
        Self {
            origin: std::time::Instant::now(),
            last_active_ms: std::sync::atomic::AtomicU64::new(0),
            hold_ms,
            recent_player_texts: Mutex::new(std::collections::VecDeque::with_capacity(24)),
        }
    }

    pub(crate) fn mark_active(&self) {
        let elapsed = self.origin.elapsed().as_millis().max(1) as u64;
        self.last_active_ms
            .store(elapsed, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn is_suppressed(&self) -> bool {
        let last = self
            .last_active_ms
            .load(std::sync::atomic::Ordering::Relaxed);
        if last == 0 {
            return false;
        }
        let now = self.origin.elapsed().as_millis() as u64;
        now.saturating_sub(last) <= self.hold_ms
    }

    pub(crate) fn record_player_text(&self, text: &str) {
        let norm = normalize_gate_text(text);
        if norm.is_empty() {
            return;
        }
        let now = std::time::Instant::now();
        let mut queue = self
            .recent_player_texts
            .lock()
            .expect("recent player texts lock");
        while queue
            .front()
            .is_some_and(|(ts, _)| now.saturating_duration_since(*ts) > std::time::Duration::from_secs(8))
        {
            queue.pop_front();
        }
        if queue.len() >= 24 {
            queue.pop_front();
        }
        queue.push_back((now, norm));
    }

    pub(crate) fn is_duplicate_of_recent_player(&self, text: &str) -> bool {
        let norm = normalize_gate_text(text);
        if norm.len() < 2 {
            return false;
        }
        let now = std::time::Instant::now();
        let mut queue = self
            .recent_player_texts
            .lock()
            .expect("recent player texts lock");
        while queue
            .front()
            .is_some_and(|(ts, _)| now.saturating_duration_since(*ts) > std::time::Duration::from_secs(8))
        {
            queue.pop_front();
        }
        queue.iter().any(|(_, prev)| {
            prev == &norm
                || (norm.chars().count() >= 4 && (prev.contains(&norm) || norm.contains(prev.as_str())))
        })
    }
}

fn normalize_gate_text(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn world_audio_speaker_identity() -> crate::models::SpeakerIdentity {
    crate::models::SpeakerIdentity {
        id: WORLD_AUDIO_SPEAKER_ID.to_owned(),
        index: 999,
        display_name: Some("世界音频".into()),
        user_id: None,
    }
}

#[derive(Clone)]
pub(crate) struct PipelineDependencies {
    database: Arc<Mutex<Database>>,
    live: broadcast::Sender<LiveTranscription>,
    catalog: CatalogRefresh,
    translation: TranslationDispatcher,
    config: Arc<std::sync::RwLock<AppConfig>>,
    language_session: Arc<std::sync::RwLock<crate::language_session::ActiveLanguageSession>>,
    output: SubtitleLifecyclePublisher,
    pending_native: Arc<Mutex<HashMap<String, PendingNative>>>,
    managed_qwen: Option<(Arc<QwenRuntime>, Arc<ModelManager>)>,
    local_engine: Option<Arc<crate::mod_ext::local_engine::LocalEngineRuntime>>,
    hybrid_drafts: Arc<Mutex<HybridDraftState>>,
    streaming_splits: Arc<Mutex<HashMap<String, StreamingUtteranceState>>>,
    player: Option<(PlayerIdentity, String)>,
    player_validity: Option<TaskValidity>,
    #[cfg(any(windows, target_os = "linux", test))]
    player_identities: PlayerIdentities,
    player_previews: Arc<Mutex<HashSet<String>>>,
    room_context: crate::room_context::RoomContextReader,
    vrcx: Option<crate::vrcx::VrcxIntegration>,
    recordings_dir: Option<std::path::PathBuf>,
    race_arbiter: Option<Arc<crate::mod_ext::game_ocr::SubtitleRaceArbiter>>,
    asr_context_source: Option<crate::asr::AsrContextSource>,
    world_audio_gate: Option<Arc<PlayerVoiceActivityGate>>,
    is_world_audio_track: bool,
}

impl PipelineDependencies {
    pub(super) fn player_selected(&self, speaker: &crate::models::SpeakerIdentity) -> bool {
        let config = self.config.read().expect("config lock");
        let player_audio = &config.audio.output.player_audio;
        let selected = player_audio
            .selected_tracks
            .as_ref()
            .is_none_or(|ids| speaker.user_id.as_ref().is_some_and(|id| ids.contains(id)));
        // A revoked voice source must also suppress results from tasks that
        // already left the active map while finishing their last utterance.
        let rule = speaker
            .user_id
            .as_ref()
            .and_then(|id| player_audio.source_overrides.get(id));
        let voice_blocked = rule.map_or(player_audio.source_mode != "everyone", |rule| {
            rule.voice_disabled
        });
        selected && !voice_blocked
    }

    pub(super) fn current_player_selected(&self) -> bool {
        self.player_validity
            .as_ref()
            .is_none_or(TaskValidity::is_current)
            && self
                .player_identity()
                .is_none_or(|player| self.player_selected(&player))
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        database: Arc<Mutex<Database>>,
        live: broadcast::Sender<LiveTranscription>,
        conversation_catalog: broadcast::Sender<ConversationCatalog>,
        translation: TranslationDispatcher,
        config: Arc<std::sync::RwLock<AppConfig>>,
        language_session: Arc<std::sync::RwLock<crate::language_session::ActiveLanguageSession>>,
        output: SubtitleLifecyclePublisher,
    ) -> Self {
        Self {
            catalog: CatalogRefresh::new(Arc::clone(&database), conversation_catalog),
            database,
            live,
            translation,
            config,
            language_session,
            output,
            pending_native: Arc::default(),
            managed_qwen: None,
            local_engine: None,
            hybrid_drafts: Arc::default(),
            streaming_splits: Arc::default(),
            player: None,
            player_validity: None,
            #[cfg(any(windows, target_os = "linux", test))]
            player_identities: Arc::default(),
            player_previews: Arc::default(),
            room_context: crate::room_context::RoomContextReader::default(),
            vrcx: None,
            recordings_dir: None,
            race_arbiter: None,
            asr_context_source: None,
            world_audio_gate: None,
            is_world_audio_track: false,
        }
    }

    pub(crate) fn with_world_audio_gate(
        mut self,
        gate: Arc<PlayerVoiceActivityGate>,
        is_world_audio_track: bool,
    ) -> Self {
        self.world_audio_gate = Some(gate);
        self.is_world_audio_track = is_world_audio_track;
        self
    }

    pub(crate) fn mark_network_player_voice_active(&self) {
        if let Some(gate) = &self.world_audio_gate {
            gate.mark_active();
        }
    }

    pub(crate) fn is_world_audio_suppressed(&self) -> bool {
        self.is_world_audio_track
            && self
                .world_audio_gate
                .as_ref()
                .is_some_and(|gate| gate.is_suppressed())
    }

    pub(crate) fn with_vrcx(mut self, vrcx: crate::vrcx::VrcxIntegration) -> Self {
        self.vrcx = Some(vrcx);
        self
    }

    pub(crate) fn with_recordings_dir(mut self, dir: std::path::PathBuf) -> Self {
        self.recordings_dir = Some(dir);
        self
    }

    pub(crate) fn with_race_arbiter(
        mut self,
        arbiter: Arc<crate::mod_ext::game_ocr::SubtitleRaceArbiter>,
    ) -> Self {
        self.race_arbiter = Some(arbiter);
        self
    }

    pub(crate) fn with_asr_context_source(mut self, source: crate::asr::AsrContextSource) -> Self {
        self.asr_context_source = Some(source);
        self
    }

    pub(super) fn asr_context_source(
        &self,
        speaker: Option<&crate::models::SpeakerIdentity>,
    ) -> Option<crate::asr::AsrContextSource> {
        let source = self.asr_context_source.as_ref()?;
        Some(match speaker {
            Some(speaker) => source.for_player(speaker.clone()),
            None => source.clone(),
        })
    }

    pub(crate) fn with_room_context(
        mut self,
        room_context: crate::room_context::RoomContextReader,
    ) -> Self {
        self.room_context = room_context;
        self
    }

    pub(crate) fn with_managed_qwen(
        mut self,
        runtime: Arc<QwenRuntime>,
        manager: Arc<ModelManager>,
    ) -> Self {
        self.managed_qwen = Some((runtime, manager));
        self
    }

    pub(crate) fn managed_qwen(&self) -> Option<(Arc<QwenRuntime>, Arc<ModelManager>)> {
        self.managed_qwen.clone()
    }

    pub(crate) fn with_local_engine(
        mut self,
        engine: Arc<crate::mod_ext::local_engine::LocalEngineRuntime>,
    ) -> Self {
        self.local_engine = Some(engine);
        self
    }

    pub(crate) fn local_engine(
        &self,
    ) -> Option<Arc<crate::mod_ext::local_engine::LocalEngineRuntime>> {
        self.local_engine.clone()
    }

    /// Zero-VRAM Multilingual Hybrid Draft Mode (零显存多语种混合极速草稿):
    /// during live speech, auto-detect script/language and translate partial transcripts
    /// purely on CPU (0 VRAM):
    /// - English -> Chinese: OPUS-MT (en->zh, ~26ms)
    /// - Japanese/Korean/German/Russian/French/Spanish -> Chinese (and Chinese -> EN/JA):
    ///   NLLB-200-distilled-600M CT2 INT8 (~60-120ms)
    /// When the sentence finishes, the configured cloud LLM (`qwen-mt-flash` / `hy-mt2-lite` / etc.)
    /// produces the final polished translation.
    pub(crate) fn maybe_trigger_opus_hybrid_draft(
        &self,
        source: &'static str,
        utterance_id: &str,
        text: &str,
        language: Option<&str>,
    ) {
        if !self.current_player_selected() {
            return;
        }
        let Some(engine) = self.local_engine.clone() else {
            return;
        };
        let trimmed_text = text.trim();
        if trimmed_text.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
            return;
        }
        let detected_src = crate::mod_ext::game_ocr::detect_text_language(trimmed_text, language);
        let target_language = {
            let config = self.config.read().expect("config lock");
            let resolved = self
                .language_session
                .read()
                .expect("language session lock")
                .resolve(&config);
            if resolved.translation.mode != "automatic" || !resolved.translation.opus_hybrid_draft {
                return;
            }
            let targets = if source == "microphone" {
                &resolved.translation.microphone_targets
            } else {
                &resolved.translation.speaker_targets
            };
            match targets.first() {
                Some(t) if crate::mod_ext::translation::opus_mt_supports_language(&t.target_language) => {
                    t.target_language.clone()
                }
                _ => return,
            }
        };
        if detected_src
            .as_deref()
            .is_some_and(|src| same_translation_language(src, &target_language))
        {
            return;
        }

        let my_seq = {
            let mut drafts = self.hybrid_drafts.lock().expect("hybrid drafts lock");
            if drafts.finalized.contains(utterance_id) {
                return;
            }
            let trimmed = text.trim();
            if drafts
                .last_text_by_utterance
                .get(utterance_id)
                .is_some_and(|prev| prev == trimmed)
            {
                return;
            }
            let now = std::time::Instant::now();
            if let Some(last) = drafts.last_trigger_by_utterance.get(utterance_id)
                && now.duration_since(*last) < std::time::Duration::from_millis(180)
            {
                return;
            }
            if drafts.seq_by_utterance.len() > 64 {
                drafts.seq_by_utterance.clear();
                drafts.emitted_seq_by_utterance.clear();
                drafts.last_trigger_by_utterance.clear();
                drafts.last_text_by_utterance.clear();
                drafts.latest_translation.clear();
            }
            drafts
                .last_trigger_by_utterance
                .insert(utterance_id.to_owned(), now);
            drafts
                .last_text_by_utterance
                .insert(utterance_id.to_owned(), trimmed.to_owned());
            let seq = drafts
                .seq_by_utterance
                .entry(utterance_id.to_owned())
                .or_insert(0);
            *seq += 1;
            *seq
        };

        let deps = self.clone();
        let uid = utterance_id.to_owned();
        let text_owned = text.to_owned();
        let lang_owned = detected_src.or_else(|| language.map(str::to_owned));
        let target_for_req = target_language.clone();
        tokio::spawn(async move {
            let Ok((translated, _elapsed_ms, _model)) = engine
                .translate_local_fast(&text_owned, lang_owned.as_deref(), &target_for_req, 1)
                .await
            else {
                return;
            };
            if translated.trim().is_empty() {
                return;
            }
            {
                let mut drafts = deps.hybrid_drafts.lock().expect("hybrid drafts lock");
                if drafts.finalized.contains(&uid) {
                    return;
                }
                let emitted = drafts.emitted_seq_by_utterance.get(&uid).copied().unwrap_or(0);
                if my_seq < emitted {
                    return;
                }
                drafts.emitted_seq_by_utterance.insert(uid.clone(), my_seq);
                drafts
                    .latest_translation
                    .insert(uid.clone(), translated.clone());
            }
            deps.publish_live_translation(
                source,
                crate::models::LiveTranslation {
                    utterance_id: uid,
                    source_utterance_id: None,
                    completed_original: None,
                    conversation_preview: None,
                    speaker: deps.player_identity(),
                    text: text_owned,
                    language: lang_owned,
                    translation: translated,
                    target_language,
                },
            );
        });
    }

    #[cfg(any(windows, target_os = "linux", test))]
    pub(crate) fn with_player(mut self, speaker: crate::models::SpeakerIdentity) -> Self {
        let shared = {
            let mut identities = self.player_identities.lock().expect("player identities");
            identities.retain(|_, value| value.strong_count() > 0);
            let shared = identities
                .get(&speaker.id)
                .and_then(Weak::upgrade)
                .unwrap_or_else(|| Arc::new(RwLock::new(speaker.clone())));
            if speaker.display_name.is_some() {
                shared
                    .write()
                    .expect("player identity")
                    .display_name
                    .clone_from(&speaker.display_name);
            }
            if speaker.user_id.is_some() {
                shared
                    .write()
                    .expect("player identity")
                    .user_id
                    .clone_from(&speaker.user_id);
            }
            identities.insert(speaker.id.clone(), Arc::downgrade(&shared));
            shared
        };
        self.player = Some((shared, format!("player-{}", uuid::Uuid::new_v4())));
        self.player_validity = Some(TaskValidity::new());
        self.pending_native = Arc::default();
        self.player_previews = Arc::default();
        self.streaming_splits = Arc::default();
        self
    }

    pub(super) fn player_validity(&self) -> Option<TaskValidity> {
        self.player_validity.clone()
    }

    #[cfg(any(windows, target_os = "linux", test))]
    pub(super) fn invalidate_player(&self) {
        if let Some(validity) = &self.player_validity {
            validity.invalidate();
        }
    }

    pub(super) fn player_identity(&self) -> Option<crate::models::SpeakerIdentity> {
        self.player
            .as_ref()
            .map(|(speaker, _)| speaker.read().expect("player identity").clone())
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub(super) fn update_player(&self, speaker: &crate::models::SpeakerIdentity) -> bool {
        let Some((current, _)) = &self.player else {
            return false;
        };
        let mut current = current.write().expect("player identity");
        if current.id != speaker.id
            || (current.display_name == speaker.display_name && current.user_id == speaker.user_id)
        {
            return false;
        }
        current.display_name.clone_from(&speaker.display_name);
        current.user_id.clone_from(&speaker.user_id);
        true
    }

    #[cfg(any(windows, target_os = "linux", test))]
    pub(super) async fn publish_speaker(&self, speaker: crate::models::SpeakerIdentity) {
        // Retiring ASR tasks can still be saving their last sentence.
        // They share this identity even after removal from the active task map.
        if let Some(shared) = self
            .player_identities
            .lock()
            .expect("player identities")
            .get(&speaker.id)
            .and_then(Weak::upgrade)
        {
            let mut current = shared.write().expect("player identity");
            current.display_name.clone_from(&speaker.display_name);
            current.user_id.clone_from(&speaker.user_id);
        }
        let database = Arc::clone(&self.database);
        let update = speaker.clone();
        match tokio::task::spawn_blocking(move || {
            database
                .lock()
                .expect("database")
                .update_speaker_identity(&update)
        })
        .await
        {
            Ok(Ok(())) => {}
            _ => tracing::warn!("Could not update stored player display names"),
        }
        self.output.speaker_updated(&speaker);
    }

    pub(super) fn scope_id(&self, id: &str) -> String {
        self.player
            .as_ref()
            .map_or_else(|| id.to_owned(), |(_, prefix)| format!("{prefix}:{id}"))
    }

    pub(super) fn scope_event(&self, mut event: crate::asr::CloudEvent) -> crate::asr::CloudEvent {
        let Some(speaker) = self.player_identity() else {
            return event;
        };
        let transcript = |value: &mut crate::models::LiveTranslation| {
            value.utterance_id = self.scope_id(&value.utterance_id);
            value.source_utterance_id = value
                .source_utterance_id
                .as_ref()
                .map(|id| self.scope_id(id));
            value.speaker = Some(speaker.clone());
        };
        match &mut event {
            crate::asr::CloudEvent::Partial { utterance_id, .. }
            | crate::asr::CloudEvent::Final { utterance_id, .. }
            | crate::asr::CloudEvent::EchoFiltered { utterance_id } => {
                *utterance_id = self.scope_id(utterance_id)
            }
            crate::asr::CloudEvent::Failed { utterance_id, .. } => {
                *utterance_id = utterance_id.as_ref().map(|id| self.scope_id(id))
            }
            crate::asr::CloudEvent::LiveTranslation {
                snapshot,
                completed,
                translations,
                finished_preview_ids,
                ..
            } => {
                transcript(snapshot);
                for result in completed.iter_mut().chain(translations) {
                    transcript(&mut result.transcript);
                    result.source_utterance_ids = result
                        .source_utterance_ids
                        .iter()
                        .map(|id| self.scope_id(id))
                        .collect();
                }
                *finished_preview_ids = finished_preview_ids
                    .iter()
                    .map(|id| self.scope_id(id))
                    .collect();
            }
        }
        event
    }

    pub(crate) fn publish_live_translation(
        &self,
        source: &str,
        snapshot: crate::models::LiveTranslation,
    ) {
        if !self.current_player_selected() {
            return;
        }
        if self.player.is_some() {
            self.player_previews
                .lock()
                .expect("player previews")
                .insert(snapshot.utterance_id.clone());
        }
        self.output.live_translation(source, snapshot);
    }

    pub(crate) fn publish_live(&self, event: LiveTranscription) {
        if !self.current_player_selected() {
            return;
        }
        match &event {
            LiveTranscription::Partial {
                utterance_id,
                source,
                text,
                language,
            } => {
                if let Some(speaker) = self.player_identity() {
                    self.player_previews
                        .lock()
                        .expect("player previews")
                        .insert(utterance_id.clone());
                    self.output.asr_player_partial(
                        utterance_id,
                        source,
                        text,
                        language.as_deref(),
                        &speaker,
                    );
                } else {
                    self.output
                        .asr_partial(utterance_id, source, text, language.as_deref());
                }
            }
            LiveTranscription::Failed {
                utterance_id,
                source,
                code,
                detail,
            } => {
                if self.player.is_some() {
                    if let Some(id) = utterance_id {
                        self.player_previews
                            .lock()
                            .expect("player previews")
                            .remove(id);
                    } else {
                        self.reset_recognition(source);
                    }
                }
                let scoped = self
                    .player
                    .as_ref()
                    .map(|(_, prefix)| format!("{prefix}:session"));
                self.output.asr_failed(
                    utterance_id.as_deref().or(scoped.as_deref()),
                    source,
                    code,
                    detail,
                );
            }
            LiveTranscription::AudioLevel { .. } => {}
        }
        if let LiveTranscription::Failed { source, .. } = &event {
            self.fail_pending_native(source);
        }
        let _ = self.live.send(event);
    }

    pub(crate) fn cancel_recognition(&self, utterance_id: &str, source: &str, reason: &str) {
        let active_partial_id = self
            .streaming_splits
            .lock()
            .expect("streaming splits lock")
            .remove(utterance_id)
            .map(|st| st.partial_id(utterance_id))
            .unwrap_or_else(|| utterance_id.to_owned());
        self.player_previews
            .lock()
            .expect("player previews")
            .remove(&active_partial_id);
        self.player_previews
            .lock()
            .expect("player previews")
            .remove(utterance_id);
        self.output
            .asr_cancelled(&active_partial_id, source, reason);
    }

    /// 实时流式「遇标点即定稿」处理器：
    /// 说话人连续不停顿说多句时，一旦前一句出现句末标点且后一句已跟出 >= 16 视觉字符，
    /// 立即把前一句发布为独立正式气泡并送入翻译，草稿框里只保留当前正在说的这一小句，
    /// 彻底解决长段语音在实时界面糊成一大片、翻译反复重排和整屏抖动的问题。
    pub(crate) async fn handle_streaming_partial(
        &self,
        source: &'static str,
        utterance_id: String,
        text: String,
        language: Option<String>,
    ) -> Result<(), String> {
        if !self.current_player_selected() {
            return Ok(());
        }
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }

        // 1) 剥离本轮已提前定稿的前缀句子，并检查是否有新的稳定完整句可提前发布
        let (to_commit, active_tail, active_partial_id) = {
            let mut map = self.streaming_splits.lock().expect("streaming splits lock");
            if map.len() > 64 {
                map.clear();
            }
            let entry = map.entry(utterance_id.clone()).or_default();
            let remaining = strip_emitted_prefix(trimmed, &entry.emitted_chunks);
            let (ready, tail) = extract_incremental_sentences(remaining);
            let mut commit_items = Vec::with_capacity(ready.len());
            for sentence in ready {
                let commit_msg_id = entry.partial_id(&utterance_id);
                entry.emitted_chunks.push(sentence.clone());
                commit_items.push((commit_msg_id, sentence));
            }
            let next_partial_id = entry.partial_id(&utterance_id);
            (commit_items, tail, next_partial_id)
        };

        // 2) 立即将已稳定说完的前缀句子发布为正式气泡（原子替换旧草稿 ID），并清理旧草稿缓存
        let speaker = self.player_identity();
        for (commit_msg_id, sentence) in to_commit {
            let cached_draft = {
                let mut drafts = self.hybrid_drafts.lock().expect("hybrid drafts lock");
                if drafts.finalized.len() > 128 {
                    drafts.finalized.clear();
                }
                drafts.finalized.insert(commit_msg_id.clone());
                drafts.seq_by_utterance.remove(&commit_msg_id);
                drafts.emitted_seq_by_utterance.remove(&commit_msg_id);
                drafts.last_trigger_by_utterance.remove(&commit_msg_id);
                drafts.last_text_by_utterance.remove(&commit_msg_id);
                drafts.latest_translation.remove(&commit_msg_id)
            };
            self.player_previews
                .lock()
                .expect("player previews")
                .remove(&commit_msg_id);
            if let Some((sid, conv_id)) = self
                .publish_single_subtitle(
                    RecognizedText {
                        text: sentence,
                        language: language.clone(),
                        speaker: speaker.clone(),
                    },
                    source,
                    commit_msg_id,
                    None,
                    false,
                    cached_draft,
                    None,
                )
                .await?
            {
                let mut map = self.streaming_splits.lock().expect("streaming splits lock");
                if let Some(entry) = map.get_mut(&utterance_id) {
                    if entry.first_conversation_id.is_none() {
                        entry.first_conversation_id = conv_id;
                    }
                    entry.emitted_subtitle_ids.push(sid);
                }
            }
        }

        // 3) 仅把当前这一小句（active_tail）推送到实时草稿框与多语种本地混血草稿；
        //    若游戏字幕 OCR 刚刚已抢先发布覆盖了同一句，静默吸收抖动草稿（画面外无字幕语音仍正常流式显示）。
        if !active_tail.is_empty() {
            let covered_by_ocr = source == "speaker"
                && self
                    .race_arbiter
                    .as_ref()
                    .is_some_and(|arbiter| arbiter.is_covered_by_recent_ocr(&active_tail));
            if covered_by_ocr {
                self.output
                    .asr_cancelled(&active_partial_id, source, "ocr_covered");
            } else {
                self.publish_live(LiveTranscription::Partial {
                    utterance_id: active_partial_id.clone(),
                    source: source.into(),
                    text: active_tail.clone(),
                    language: language.clone(),
                });
                self.maybe_trigger_opus_hybrid_draft(
                    source,
                    &active_partial_id,
                    &active_tail,
                    language.as_deref(),
                );
            }
        }
        Ok(())
    }

    pub(crate) fn reset_recognition(&self, source: &str) {
        self.fail_pending_native(source);
        if self.player.is_none() {
            self.output.asr_reset(source);
        } else {
            for id in self
                .player_previews
                .lock()
                .expect("player previews")
                .drain()
            {
                self.output
                    .asr_cancelled(&id, source, "player_session_ended");
            }
        }
    }

    #[cfg(test)]
    pub(crate) async fn publish_text(
        &self,
        text: String,
        language: Option<String>,
        source: &'static str,
        message_id: String,
    ) -> Result<(), String> {
        self.publish_text_with_audio(text, language, source, message_id, None)
            .await
    }

    pub(crate) async fn publish_text_with_audio(
        &self,
        text: String,
        language: Option<String>,
        source: &'static str,
        message_id: String,
        utterance_audio: Option<(Vec<f32>, u32)>,
    ) -> Result<(), String> {
        self.publish_text_with_translation(
            RecognizedText {
                text,
                language,
                speaker: self.player_identity(),
            },
            source,
            message_id,
            None,
            false,
            utterance_audio,
        )
        .await
    }

    #[cfg(test)]
    pub(crate) async fn publish_native_translation(
        &self,
        source: &'static str,
        result: crate::asr::LiveTranslationResult,
    ) -> Result<(), String> {
        self.publish_native_translation_with_audio(source, result, None)
            .await
    }

    pub(crate) async fn publish_native_translation_with_audio(
        &self,
        source: &'static str,
        result: crate::asr::LiveTranslationResult,
        utterance_audio: Option<(Vec<f32>, u32)>,
    ) -> Result<(), String> {
        let transcript = result.transcript;
        let translation = SubtitleTranslation {
            source_group: None,
            text: transcript.translation.trim().to_owned(),
            source_language: transcript.language.clone(),
            target_language: transcript.target_language,
            provider: result.provider,
            model: Some(result.model),
            created_at: now_iso8601(),
        };
        self.publish_text_with_translation(
            RecognizedText {
                text: transcript.text,
                language: transcript.language,
                speaker: transcript.speaker,
            },
            source,
            transcript.utterance_id,
            Some(translation),
            result.pending,
            utterance_audio,
        )
        .await
    }

    fn fail_pending_native(&self, source: &str) {
        let mut pending = self.pending_native.lock().expect("native translation lock");
        pending.retain(|id, item| {
            if item.source != source {
                return true;
            }
            if item.completed.is_some() {
                return false;
            }
            self.output
                .translation_failed_with_message(TranslationFailure {
                    subtitle_id: item.subtitle_id,
                    code: "translation.live_incomplete".into(),
                    detail: "Live translation ended before the translated text arrived".into(),
                    target_language: &item.target_language,
                    preferred: true,
                    message_id: id,
                    source,
                });
            false
        });
    }

    pub(crate) async fn publish_native_translation_update(
        &self,
        source: &'static str,
        result: crate::asr::LiveTranslationResult,
    ) -> Result<(), String> {
        if !self.current_player_selected() {
            return Ok(());
        }
        if result.source_utterance_ids.len() > 1 {
            return self.publish_native_translation_group(source, result).await;
        }
        let transcript = result.transcript;
        let message_id = &transcript.utterance_id;
        let item = self
            .pending_native
            .lock()
            .expect("native translation lock")
            .get(message_id)
            .filter(|item| item.source == source)
            .cloned();
        let Some(item) = item else {
            return Ok(());
        };
        if result.pending {
            if item.completed.is_none() {
                if transcript.translation.trim().is_empty() {
                    self.output.translation_started_with_message(
                        item.subtitle_id,
                        &item.target_language,
                        true,
                        message_id,
                        source,
                    );
                } else {
                    self.output.translation_partial_with_message(
                        item.subtitle_id,
                        transcript.translation,
                        item.target_language,
                        true,
                        message_id,
                        source,
                    );
                }
            }
            return Ok(());
        }
        let translation = SubtitleTranslation {
            text: transcript.translation.trim().to_owned(),
            source_language: transcript.language,
            target_language: item.target_language.clone(),
            provider: result.provider,
            model: Some(result.model),
            created_at: now_iso8601(),
            source_group: None,
        };
        if item
            .completed
            .as_ref()
            .is_some_and(|previous| previous.text == translation.text)
        {
            return Ok(());
        }
        let storage_error = if translation.text.is_empty() {
            None
        } else {
            let database = Arc::clone(&self.database);
            let record = translation.clone();
            let catalog = self.catalog.clone();
            let task_validity = self.player_validity();
            match tokio::task::spawn_blocking(move || {
                let save = || {
                    let database = database
                        .lock()
                        .map_err(|_| "Database lock is unavailable".to_string())?;
                    let changed = database
                        .save_translation(item.subtitle_id, &record)
                        .map_err(|error| error.to_string())?;
                    if changed {
                        catalog.request();
                    }
                    Ok::<_, String>(())
                };
                match task_validity.as_ref() {
                    Some(validity) => validity.with_current(save).unwrap_or(Ok(())),
                    None => save(),
                }
            })
            .await
            {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(error),
                Err(error) => Some(error.to_string()),
            }
        };
        if !self.current_player_selected() {
            return Ok(());
        }
        if translation.text.is_empty() || storage_error.is_some() {
            self.pending_native
                .lock()
                .expect("native translation lock")
                .remove(message_id);
            self.output
                .translation_failed_with_message(TranslationFailure {
                    subtitle_id: item.subtitle_id,
                    code: if storage_error.is_some() {
                        "translation.storage_failed"
                    } else {
                        "translation.live_incomplete"
                    }
                    .into(),
                    detail: storage_error.unwrap_or_else(|| {
                        "Live translation ended before this sentence was translated".into()
                    }),
                    target_language: &item.target_language,
                    preferred: true,
                    message_id,
                    source,
                });
        } else {
            let mut pending = self.pending_native.lock().expect("native translation lock");
            // Retain only the last completed sentence for a trailing target continuation.
            pending.retain(|id, item| {
                item.source != source || item.completed.is_none() || id == message_id
            });
            if let Some(item) = pending.get_mut(message_id) {
                item.completed = Some(translation.clone());
            }
            drop(pending);
            self.output.translation_completed_with_message(
                item.subtitle_id,
                translation,
                true,
                message_id,
                source,
            );
        }
        Ok(())
    }

    async fn publish_native_translation_group(
        &self,
        source: &'static str,
        result: crate::asr::LiveTranslationResult,
    ) -> Result<(), String> {
        let items = {
            let pending = self.pending_native.lock().expect("native translation lock");
            result
                .source_utterance_ids
                .iter()
                .map(|id| {
                    pending
                        .get(id)
                        .filter(|item| item.source == source)
                        .cloned()
                })
                .collect::<Option<Vec<_>>>()
        };
        let Some(items) = items else {
            return Ok(());
        };
        // OpenAI native results come only from Realtime Translation; preserve its text.
        let repair = if result.provider == crate::providers::OPENAI_PROVIDER {
            None
        } else {
            let config = self.config.read().expect("config lock");
            let language = self
                .language_session
                .read()
                .expect("language session lock")
                .resolve(&config);
            native_repair_target(
                &language.translation,
                &config.asr.api_profiles,
                source,
                &result.transcript.target_language,
            )
            .map(|target| {
                (
                    target,
                    language.translation.prompt,
                    config.asr.api_profiles.clone(),
                    config.vrcx.enabled && config.vrcx.include_in_llm_context,
                )
            })
        };
        if let Some((target, prompt, profiles, include_vrcx_context)) = repair {
            let subtitles = {
                let database = self
                    .database
                    .lock()
                    .map_err(|_| "Database lock is unavailable".to_string())?;
                items
                    .iter()
                    .map(|item| {
                        database
                            .subtitle(item.subtitle_id)
                            .map_err(|error| error.to_string())
                    })
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .collect::<Option<Vec<_>>>()
            };
            if let Some(subtitles) = subtitles {
                self.pending_native
                    .lock()
                    .expect("native translation lock")
                    .retain(|id, _| !result.source_utterance_ids.contains(id));
                for ((message_id, item), subtitle) in result
                    .source_utterance_ids
                    .iter()
                    .zip(&items)
                    .zip(subtitles)
                {
                    let enqueue = match self.player_validity() {
                        Some(validity) => self.translation.enqueue_guarded(
                            subtitle,
                            vec![target.clone()],
                            prompt.clone(),
                            profiles.clone(),
                            message_id.clone(),
                            include_vrcx_context,
                            true,
                            validity,
                        ),
                        None => self.translation.enqueue(
                            subtitle,
                            vec![target.clone()],
                            prompt.clone(),
                            profiles.clone(),
                            message_id.clone(),
                            include_vrcx_context,
                            true,
                        ),
                    };
                    if let Err(detail) = enqueue {
                        self.output
                            .translation_failed_with_message(TranslationFailure {
                                subtitle_id: item.subtitle_id,
                                code: "translation.queue_full".into(),
                                detail,
                                target_language: &target.target_language,
                                preferred: true,
                                message_id,
                                source,
                            });
                    }
                }
                return Ok(());
            }
        }
        let subtitle_ids = items
            .iter()
            .map(|item| item.subtitle_id)
            .collect::<Vec<_>>();
        let translation = SubtitleTranslation {
            source_group: Some(TranslationSourceGroup {
                subtitle_ids: subtitle_ids.clone(),
                text: result.transcript.text,
            }),
            text: result.transcript.translation.trim().to_owned(),
            source_language: result.transcript.language,
            target_language: result.transcript.target_language,
            provider: result.provider,
            model: Some(result.model),
            created_at: now_iso8601(),
        };
        let storage_error = {
            let database = Arc::clone(&self.database);
            let record = translation.clone();
            let catalog = self.catalog.clone();
            let task_validity = self.player_validity();
            match tokio::task::spawn_blocking(move || {
                let save = || {
                    let database = database
                        .lock()
                        .map_err(|_| "Database lock is unavailable".to_string())?;
                    let changed = database
                        .save_translation_group(&subtitle_ids, &record)
                        .map_err(|error| error.to_string())?;
                    if changed {
                        catalog.request();
                    }
                    Ok::<_, String>(())
                };
                match task_validity.as_ref() {
                    Some(validity) => validity.with_current(save).unwrap_or(Ok(())),
                    None => save(),
                }
            })
            .await
            {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(error),
                Err(error) => Some(error.to_string()),
            }
        };
        if !self.current_player_selected() {
            return Ok(());
        }
        self.pending_native
            .lock()
            .expect("native translation lock")
            .retain(|id, _| !result.source_utterance_ids.contains(id));
        for (id, item) in result.source_utterance_ids.iter().zip(items) {
            if let Some(detail) = &storage_error {
                self.output
                    .translation_failed_with_message(TranslationFailure {
                        subtitle_id: item.subtitle_id,
                        code: "translation.storage_failed".into(),
                        detail: detail.clone(),
                        target_language: &item.target_language,
                        preferred: true,
                        message_id: id,
                        source,
                    });
            } else {
                self.output.translation_completed_with_message(
                    item.subtitle_id,
                    translation.clone(),
                    true,
                    id,
                    source,
                );
            }
        }
        Ok(())
    }

    async fn publish_text_with_translation(
        &self,
        transcript: RecognizedText,
        source: &'static str,
        message_id: String,
        native: Option<SubtitleTranslation>,
        native_pending: bool,
        utterance_audio: Option<(Vec<f32>, u32)>,
    ) -> Result<(), String> {
        if !self.current_player_selected() {
            self.output
                .asr_cancelled(&message_id, source, "track_unselected");
            return Ok(());
        }
        let RecognizedText {
            text,
            language,
            speaker,
        } = transcript;
        let streaming_state = if native.is_none() {
            self.streaming_splits
                .lock()
                .expect("streaming splits lock")
                .remove(&message_id)
        } else {
            None
        };
        let active_partial_id = streaming_state
            .as_ref()
            .map(|st| st.partial_id(&message_id))
            .unwrap_or_else(|| message_id.clone());
        let cached_hybrid_draft = {
            let mut drafts = self.hybrid_drafts.lock().expect("hybrid drafts lock");
            if drafts.finalized.len() > 128 {
                drafts.finalized.clear();
            }
            drafts.finalized.insert(message_id.clone());
            drafts.finalized.insert(active_partial_id.clone());
            drafts.seq_by_utterance.remove(&message_id);
            drafts.emitted_seq_by_utterance.remove(&message_id);
            drafts.last_trigger_by_utterance.remove(&message_id);
            drafts.last_text_by_utterance.remove(&message_id);
            drafts.seq_by_utterance.remove(&active_partial_id);
            drafts.emitted_seq_by_utterance.remove(&active_partial_id);
            drafts.last_trigger_by_utterance.remove(&active_partial_id);
            drafts.last_text_by_utterance.remove(&active_partial_id);
            drafts
                .latest_translation
                .remove(&active_partial_id)
                .or_else(|| drafts.latest_translation.remove(&message_id))
        };
        {
            let mut previews = self.player_previews.lock().expect("player previews");
            previews.remove(&message_id);
            previews.remove(&active_partial_id);
        }
        let raw_trimmed = text.trim();
        let text = if let Some(ref st) = streaming_state
            && !st.emitted_chunks.is_empty()
        {
            strip_emitted_prefix(raw_trimmed, &st.emitted_chunks)
                .trim()
                .to_owned()
        } else {
            raw_trimmed.to_owned()
        };
        if text.is_empty() {
            self.output.asr_cancelled(&active_partial_id, source, "empty");
            if let Some(st) = streaming_state
                && !st.emitted_subtitle_ids.is_empty()
            {
                let room_snapshot = self.room_context.snapshot();
                let (scene_world_name, _) =
                    capture_scene_context(self.vrcx.as_ref(), &room_snapshot);
                self.spawn_audio_and_voiceprint_postprocess_many(
                    st.emitted_subtitle_ids,
                    st.first_conversation_id,
                    source == "speaker",
                    speaker,
                    scene_world_name,
                    utterance_audio,
                );
            }
            return Ok(());
        }
        // 长多句自动按句末标点/长分句拆分为独立气泡（仅针对非原生翻译的纯 ASR 终稿），
        // 避免语速快时多句话挤成一堵难以阅读的文字墙，同时让每句话 1 对 1 精准对齐译文。
        if native.is_none() {
            let split = split_long_multi_sentence_text(&text);
            let prior_ids = streaming_state
                .as_ref()
                .map(|st| st.emitted_subtitle_ids.clone())
                .unwrap_or_default();
            let prior_conv = streaming_state
                .as_ref()
                .and_then(|st| st.first_conversation_id.clone());
            if split.len() > 1 || !prior_ids.is_empty() {
                let mut created_ids = prior_ids;
                let mut first_conv = prior_conv;
                for (idx, sentence) in split.into_iter().enumerate() {
                    let sub_msg_id = if idx == 0 {
                        active_partial_id.clone()
                    } else {
                        format!("{active_partial_id}#s{}", idx + 1)
                    };
                    let draft_for_item = (idx == 0)
                        .then(|| cached_hybrid_draft.clone())
                        .flatten();
                    if let Some((sid, conv_id)) = self
                        .publish_single_subtitle(
                            RecognizedText {
                                text: sentence,
                                language: language.clone(),
                                speaker: speaker.clone(),
                            },
                            source,
                            sub_msg_id,
                            None,
                            false,
                            draft_for_item,
                            None,
                        )
                        .await?
                    {
                        if first_conv.is_none() {
                            first_conv = conv_id;
                        }
                        created_ids.push(sid);
                    }
                }
                if !created_ids.is_empty() {
                    let room_snapshot = self.room_context.snapshot();
                    let (scene_world_name, _) =
                        capture_scene_context(self.vrcx.as_ref(), &room_snapshot);
                    self.spawn_audio_and_voiceprint_postprocess_many(
                        created_ids,
                        first_conv,
                        source == "speaker",
                        speaker,
                        scene_world_name,
                        utterance_audio,
                    );
                }
                return Ok(());
            }
        }
        self.publish_single_subtitle(
            RecognizedText {
                text,
                language,
                speaker,
            },
            source,
            active_partial_id,
            native,
            native_pending,
            cached_hybrid_draft,
            utterance_audio,
        )
        .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn publish_single_subtitle(
        &self,
        transcript: RecognizedText,
        source: &'static str,
        message_id: String,
        native: Option<SubtitleTranslation>,
        native_pending: bool,
        cached_hybrid_draft: Option<String>,
        utterance_audio: Option<(Vec<f32>, u32)>,
    ) -> Result<Option<(i64, Option<String>)>, String> {
        let RecognizedText {
            text,
            language,
            speaker,
        } = transcript;
        // Idea B 并发竞速仲裁：若固定区域游戏 OCR 在 8 秒窗口内已抢先发布高度相似的字幕，
        // 跳过重复弹窗，但把这段语音的声纹与原始 WAV 录音无缝挂接到那条 OCR 字幕上！
        if source == "speaker"
            && let Some(arbiter) = self.race_arbiter.as_ref()
            && let Some((existing_id, existing_conv)) = arbiter.check_asr_against_ocr(&text)
        {
            self.output.asr_cancelled(&message_id, source, "ocr_deduped");
            let room_snapshot = self.room_context.snapshot();
            let (scene_world_name, _) = capture_scene_context(self.vrcx.as_ref(), &room_snapshot);
            self.spawn_audio_and_voiceprint_postprocess_many(
                vec![existing_id],
                existing_conv,
                true,
                speaker,
                scene_world_name,
                utterance_audio,
            );
            return Ok(None);
        }
        if self.is_world_audio_track
            && self
                .world_audio_gate
                .as_ref()
                .is_some_and(|gate| gate.is_duplicate_of_recent_player(&text))
        {
            self.output
                .asr_cancelled(&message_id, source, "player_audio_deduped");
            return Ok(None);
        }
        if !self.is_world_audio_track
            && self.player.is_some()
            && let Some(gate) = &self.world_audio_gate
        {
            gate.record_player_text(&text);
        }
        let speaker = if self.is_world_audio_track {
            Some(world_audio_speaker_identity())
        } else {
            speaker
        };
        let mut subtitle = Subtitle {
            speaker,
            id: None,
            conversation_id: None,
            text,
            language,
            started_at: None,
            ended_at: None,
            source: source.into(),
            created_at: now_iso8601(),
            translations: Vec::new(),
        };
        let database = Arc::clone(&self.database);
        let player = self.player.as_ref().map(|(speaker, _)| Arc::clone(speaker));
        let catalog = self.catalog.clone();
        let native_record = native
            .clone()
            .filter(|translation| !translation.text.is_empty());
        let task_validity = self.player_validity();
        let room_snapshot = self.room_context.snapshot();
        let context_scope_id = room_snapshot.scope_id.clone();
        let (scene_world_name, scene_members) =
            capture_scene_context(self.vrcx.as_ref(), &room_snapshot);
        let scene_world_for_db = scene_world_name.clone();
        let scene_members_json = (!scene_members.is_empty())
            .then(|| serde_json::to_string(&scene_members).ok())
            .flatten();
        let (saved, native_error) = match tokio::task::spawn_blocking(move || {
            let save = || {
                let database = database
                    .lock()
                    .map_err(|_| "Database lock is unavailable".to_string())?;
                // Read under the database lock so a late metadata update cannot
                // backfill history and then be overwritten by an older ASR snapshot.
                if let Some(player) = player {
                    subtitle.speaker = Some(player.read().expect("player identity").clone());
                }
                let mut saved = database
                    .add_subtitle_in_scope(&subtitle, context_scope_id.as_deref(), None)
                    .map_err(|error| error.to_string())?;
                let saved_id = saved.id.expect("saved subtitle id");
                if scene_world_for_db.is_some() || scene_members_json.is_some() {
                    let _ = database.set_subtitle_scene_context(
                        saved_id,
                        scene_world_for_db.as_deref(),
                        scene_members_json.as_deref(),
                    );
                }
                let mut native_error = None;
                if let Some(translation) = native_record {
                    match database.save_translation(saved_id, &translation) {
                        Ok(_) => saved.translations.push(translation),
                        Err(error) => native_error = Some(error.to_string()),
                    }
                }
                catalog.request();
                Ok::<_, String>((saved, native_error))
            };
            match task_validity.as_ref() {
                Some(validity) => validity.with_current(save).transpose(),
                None => save().map(Some),
            }
        })
        .await
        {
            Ok(Ok(Some(saved))) => saved,
            Ok(Ok(None)) => return Ok(None),
            Ok(Err(detail)) => {
                self.output
                    .asr_failed(Some(&message_id), source, "asr.storage_failed", &detail);
                return Err(detail);
            }
            Err(error) => {
                let detail = format!("Subtitle storage task exited unexpectedly: {error}");
                self.output
                    .asr_failed(Some(&message_id), source, "asr.storage_failed", &detail);
                return Err(detail);
            }
        };
        if !self.current_player_selected() {
            return Ok(None);
        }
        if let Some(subtitle_id) = saved.id {
            self.spawn_audio_and_voiceprint_postprocess_many(
                vec![subtitle_id],
                saved.conversation_id.clone(),
                source == "speaker" && !self.is_world_audio_track,
                saved.speaker.clone(),
                scene_world_name,
                utterance_audio,
            );
        }
        let effective_source_lang = match saved.language.as_deref() {
            Some(lang)
                if matches!(
                    lang.replace('_', "-").to_ascii_lowercase().as_str(),
                    "zh-hant" | "zh-tw" | "zh-hk" | "zh-mo"
                ) =>
            {
                saved.language.clone()
            }
            other => crate::mod_ext::game_ocr::detect_text_language(&saved.text, other)
                .or_else(|| saved.language.clone()),
        };
        let (mut translation_targets, translation_prompt, api_profiles, include_vrcx_context) = {
            let config = self.config.read().expect("config lock");
            let language = self
                .language_session
                .read()
                .expect("language session lock")
                .resolve(&config);
            (
                automatic_translation_targets(
                    &language.translation,
                    source,
                    effective_source_lang.as_deref(),
                ),
                language.translation.prompt,
                config.asr.api_profiles.clone(),
                config.vrcx.enabled && config.vrcx.include_in_llm_context,
            )
        };
        if let (Some(targets), Some(native)) = (&mut translation_targets, &native) {
            targets.retain(|target| target.target_language != native.target_language);
        }
        let mut output_targets = translation_targets
            .as_ref()
            .map(|targets| {
                targets
                    .iter()
                    .map(|target| target.target_language.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if let Some(native) = &native
            && (native_pending || !native.text.is_empty())
        {
            output_targets.insert(0, native.target_language.clone());
        }
        self.output.subtitle_stored_with_message(
            saved.clone(),
            !output_targets.is_empty(),
            output_targets,
            &message_id,
        );
        if let Some(native) = &native {
            if let Some(detail) = native_error {
                self.output
                    .translation_failed_with_message(TranslationFailure {
                        subtitle_id: saved.id.unwrap(),
                        code: "translation.storage_failed".into(),
                        detail,
                        target_language: &native.target_language,
                        preferred: true,
                        message_id: &message_id,
                        source,
                    });
            } else if native_pending {
                self.pending_native
                    .lock()
                    .expect("native translation lock")
                    .insert(
                        message_id.clone(),
                        PendingNative {
                            subtitle_id: saved.id.unwrap(),
                            source: source.into(),
                            target_language: native.target_language.clone(),
                            completed: None,
                        },
                    );
                self.output.translation_started_with_message(
                    saved.id.unwrap(),
                    &native.target_language,
                    true,
                    &message_id,
                    source,
                );
            } else if !native.text.is_empty() {
                self.output.translation_completed_with_message(
                    saved.id.unwrap(),
                    native.clone(),
                    true,
                    &message_id,
                    source,
                );
            } else if !saved.language.as_deref().is_some_and(|language| {
                same_translation_language(language, &native.target_language)
                    || (native.provider == crate::providers::GEMINI_PROVIDER
                        && crate::providers::same_live_translation_language(
                            language,
                            &native.target_language,
                        ))
            }) {
                self.output
                    .translation_failed_with_message(TranslationFailure {
                        subtitle_id: saved.id.unwrap(),
                        code: "translation.live_incomplete".into(),
                        detail: "Live translation ended before the translated sentence arrived"
                            .into(),
                        target_language: &native.target_language,
                        preferred: true,
                        message_id: &message_id,
                        source,
                    });
            }
        }
        if let Some(targets) = translation_targets {
            if targets.is_empty() {
                return Ok(saved.id.map(|id| (id, saved.conversation_id.clone())));
            }
            if native.is_none()
                && let Some(draft_zh) = cached_hybrid_draft
                && let Some(subtitle_id) = saved.id
                && let Some(first_target) = targets.first()
                && crate::mod_ext::translation::opus_mt_supports_language(&first_target.target_language)
            {
                self.output.translation_partial_with_message(
                    subtitle_id,
                    draft_zh,
                    first_target.target_language.clone(),
                    true,
                    &message_id,
                    source,
                );
            }
            let failed_targets = targets.clone();
            let enqueue = match self.player_validity() {
                Some(validity) => self.translation.enqueue_guarded(
                    saved.clone(),
                    targets,
                    translation_prompt,
                    api_profiles,
                    message_id.clone(),
                    include_vrcx_context,
                    native.is_none(),
                    validity,
                ),
                None => self.translation.enqueue(
                    saved.clone(),
                    targets,
                    translation_prompt,
                    api_profiles,
                    message_id.clone(),
                    include_vrcx_context,
                    native.is_none(),
                ),
            };
            if let Err(detail) = enqueue {
                if let Some(subtitle_id) = saved.id {
                    for (index, target) in failed_targets.iter().enumerate() {
                        self.output
                            .translation_failed_with_message(TranslationFailure {
                                subtitle_id,
                                code: "translation.queue_full".into(),
                                detail: detail.clone(),
                                target_language: &target.target_language,
                                preferred: native.is_none() && index == 0,
                                message_id: &message_id,
                                source,
                            });
                    }
                }
                tracing::warn!(%detail, "automatic translation was not queued");
            }
        }
        Ok(saved.id.map(|id| (id, saved.conversation_id.clone())))
    }

    fn spawn_audio_and_voiceprint_postprocess_many(
        &self,
        subtitle_ids: Vec<i64>,
        conversation_id: Option<String>,
        run_voiceprint: bool,
        known_speaker: Option<crate::models::SpeakerIdentity>,
        world_name: Option<String>,
        utterance_audio: Option<(Vec<f32>, u32)>,
    ) {
        if subtitle_ids.is_empty() {
            return;
        }
        let primary_subtitle_id = subtitle_ids[0];
        let has_known_uid = run_voiceprint
            && known_speaker
                .as_ref()
                .and_then(|s| s.user_id.as_deref())
                .is_some_and(|uid| !uid.trim().is_empty());
        let has_audio = utterance_audio
            .as_ref()
            .is_some_and(|(samples, sr)| *sr > 0 && !samples.is_empty());
        // 支持低至 0.45 秒的短句提取声纹（适配 0.2s–0.4s 极速断句）
        let has_enough_for_voiceprint = run_voiceprint
            && utterance_audio
                .as_ref()
                .is_some_and(|(samples, sr)| *sr > 0 && samples.len() * 20 >= (*sr as usize) * 9);
        if !has_audio && !has_known_uid {
            return;
        }
        let database = Arc::clone(&self.database);
        let engine = self.local_engine.clone();
        let output = self.output.clone();
        let recordings_dir = self.recordings_dir.clone();
        tokio::spawn(async move {
            let settings = {
                let db = Arc::clone(&database);
                tokio::task::spawn_blocking(move || {
                    db.lock()
                        .ok()
                        .and_then(|guard| guard.speaker_settings().ok())
                        .unwrap_or_default()
                })
                .await
                .unwrap_or_default()
            };

            // 1) 后台保存原始 16kHz PCM16 WAV 录音，并关联到同一轮拆分出的全部句子
            if settings.save_audio_recordings
                && let Some(rec_dir) = recordings_dir
                && let Some((ref samples, sample_rate)) = utterance_audio
                && samples.len() * 10 >= sample_rate as usize * 2
            {
                let conv = conversation_id.unwrap_or_else(|| "default".into());
                let samples_clone = samples.clone();
                let ids_for_wav = subtitle_ids.clone();
                let db = Arc::clone(&database);
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(rel_path) = crate::mod_ext::db::speakers::save_utterance_wav(
                        &rec_dir,
                        &conv,
                        primary_subtitle_id,
                        &samples_clone,
                        sample_rate,
                    ) && let Ok(guard) = db.lock()
                    {
                        for sid in ids_for_wav {
                            let _ = guard.set_subtitle_audio_path(sid, &rel_path);
                        }
                    }
                })
                .await;
            }

            // 2) 后台声纹提取与聚类绑定（仅 speaker 轨道）
            if !run_voiceprint || !settings.enabled {
                return;
            }
            let audio_duration_sec = utterance_audio.as_ref().and_then(|(samples, sr)| {
                (*sr > 0 && !samples.is_empty()).then(|| samples.len() as f32 / *sr as f32)
            });
            let embedding = if has_enough_for_voiceprint
                && let Some(engine) = engine
                && let Some((samples, sample_rate)) = utterance_audio
            {
                match engine.extract_speaker_embedding(&samples, sample_rate).await {
                    Ok(vec) => vec,
                    Err(error) => {
                        tracing::debug!(%error, "Speaker voiceprint extraction skipped");
                        None
                    }
                }
            } else {
                None
            };
            if embedding.is_none() && !has_known_uid {
                return;
            }
            let known_uid = known_speaker.as_ref().and_then(|s| s.user_id.clone());
            let known_name = known_speaker.as_ref().and_then(|s| s.display_name.clone());
            let db = Arc::clone(&database);
            let ids_for_sp = subtitle_ids.clone();
            let matched = tokio::task::spawn_blocking(move || {
                let guard = db
                    .lock()
                    .map_err(|_| "Database lock unavailable".to_string())?;
                let result = guard
                    .match_or_enroll_speaker_with_duration(
                        embedding.as_deref(),
                        known_uid.as_deref(),
                        known_name.as_deref(),
                        world_name.as_deref(),
                        audio_duration_sec,
                    )
                    .map_err(|e| e.to_string())?;
                if let Some(ref matched) = result {
                    for sid in ids_for_sp {
                        let _ = guard.attach_subtitle_speaker_profile(
                            sid,
                            &matched.profile.id,
                            &matched.identity,
                        );
                    }
                }
                Ok::<_, String>(result)
            })
            .await;

            if let Ok(Ok(Some(matched))) = matched {
                tracing::debug!(
                    subtitle_id = primary_subtitle_id,
                    speaker = %matched.profile.display_name,
                    matched_by = matched.matched_by,
                    confidence = matched.confidence,
                    "Attached voiceprint speaker profile"
                );
                #[cfg(any(windows, target_os = "linux", test))]
                output.subtitles_speaker_updated(&subtitle_ids, &matched.identity);
            }
        });
    }
}

fn visual_sentence_len(s: &str) -> usize {
    s.chars()
        .map(|c| {
            if ('\u{3000}'..='\u{9fff}').contains(&c) || ('\u{f900}'..='\u{ffef}').contains(&c) {
                2
            } else {
                1
            }
        })
        .sum()
}

/// 扫描句末强标点，返回 `(句子文本, 该句末尾在原串中的字节位置, 是否以强标点结尾)`。
fn scan_strong_sentences(trimmed: &str) -> Vec<(&str, usize, bool)> {
    const ABBREVS: &[&str] = &[
        "mr.", "mrs.", "ms.", "dr.", "prof.", "sr.", "jr.", "st.", "vs.", "etc.", "e.g.", "i.e.",
        "u.s.", "u.k.", "no.", "fig.",
    ];
    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    let mut parts: Vec<(&str, usize, bool)> = Vec::new();
    let mut start_byte = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        let (_, ch) = chars[i];
        let is_cjk_end = matches!(ch, '。' | '？' | '！');
        let is_ascii_end = matches!(ch, '.' | '?' | '!');
        if is_cjk_end || is_ascii_end {
            let mut end_i = i;
            let mut dot_run = usize::from(ch == '.');
            while end_i + 1 < chars.len()
                && matches!(
                    chars[end_i + 1].1,
                    '.' | '?' | '!' | '。' | '？' | '！' | '"' | '\'' | '”' | '’' | '」' | '』' | ')'
                )
            {
                if chars[end_i + 1].1 == '.' {
                    dot_run += 1;
                }
                end_i += 1;
            }
            let next_char = chars.get(end_i + 1).map(|(_, c)| *c);
            let prev_char = i.checked_sub(1).and_then(|p| chars.get(p)).map(|(_, c)| *c);

            let is_decimal = ch == '.'
                && prev_char.is_some_and(|c| c.is_ascii_digit())
                && next_char.is_some_and(|c| c.is_ascii_digit());
            let is_ellipsis = dot_run >= 2 && ch == '.';
            let needs_boundary = is_ascii_end && next_char.is_some_and(|c| !c.is_whitespace());
            let end_byte = chars.get(end_i + 1).map_or(trimmed.len(), |(b, _)| *b);
            let segment = trimmed[start_byte..end_byte].trim();
            let last_token = segment
                .split_whitespace()
                .last()
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_abbrev = ch == '.'
                && (ABBREVS.contains(&last_token.as_str())
                    || (last_token.len() == 2
                        && last_token.ends_with('.')
                        && last_token.as_bytes()[0].is_ascii_alphabetic()));

            if !is_decimal && !is_ellipsis && !needs_boundary && !is_abbrev {
                if !segment.is_empty() {
                    parts.push((segment, end_byte, true));
                }
                let mut next_i = end_i + 1;
                while next_i < chars.len() && chars[next_i].1.is_whitespace() {
                    next_i += 1;
                }
                start_byte = chars.get(next_i).map_or(trimmed.len(), |(b, _)| *b);
                i = next_i;
                continue;
            }
            i = end_i + 1;
            continue;
        }
        i += 1;
    }
    if start_byte < trimmed.len() {
        let tail = trimmed[start_byte..].trim();
        if !tail.is_empty() {
            parts.push((tail, trimmed.len(), false));
        }
    }
    parts
}

/// 在自然分句边界（逗号/分号/英文从句连词）切分超长无句号口语连说（例如 220+ 字符的一整段），
/// 返回 `(前半句, 后半句)`。
fn find_clause_split_point(text: &str, min_left_visual: usize, min_right_visual: usize) -> Option<usize> {
    let total = visual_sentence_len(text);
    if total < min_left_visual + min_right_visual {
        return None;
    }
    let target = total / 2;
    let mut best: Option<(usize, usize, usize)> = None; // (priority, distance_to_mid, split_byte)
    let mut vis = 0usize;
    let chars: Vec<(usize, char)> = text.char_indices().collect();

    for idx in 0..chars.len() {
        let (byte_pos, ch) = chars[idx];
        let w = if ('\u{3000}'..='\u{9fff}').contains(&ch) || ('\u{f900}'..='\u{ffef}').contains(&ch)
        {
            2
        } else {
            1
        };
        vis += w;
        let next_byte = chars.get(idx + 1).map_or(text.len(), |(b, _)| *b);
        let right_vis = total.saturating_sub(vis);
        if vis < min_left_visual || right_vis < min_right_visual {
            continue;
        }
        // Priority 0: 强分句标点（中文逗号/分号，或英文逗号/分号后接空格）
        let is_punct_clause = matches!(ch, '，' | '；' | '、')
            || (matches!(ch, ',' | ';')
                && chars.get(idx + 1).is_some_and(|(_, nc)| nc.is_whitespace()));
        if is_punct_clause {
            let dist = vis.abs_diff(target);
            if best.is_none_or(|(p, d, _)| (0, dist) < (p, d)) {
                best = Some((0, dist, next_byte));
            }
            continue;
        }
        // Priority 1: 英文自然连词前切分（" because ", " but ", " so ", " and then ", " which "）
        if ch == ' ' {
            let rest = &text[byte_pos..];
            let lower = rest.to_ascii_lowercase();
            if [
                " because ",
                " and then ",
                " but ",
                " so ",
                " which ",
                " while ",
                " although ",
            ]
            .iter()
            .any(|kw| lower.starts_with(kw))
            {
                let dist = vis.abs_diff(target);
                if best.is_none_or(|(p, d, _)| (1, dist) < (p, d)) {
                    best = Some((1, dist, byte_pos));
                }
            }
        }
    }
    best.map(|(_, _, split_byte)| split_byte)
}

fn split_overlong_clause(sentence: &str) -> Vec<String> {
    let trimmed = sentence.trim();
    if visual_sentence_len(trimmed) < 140 {
        return vec![trimmed.to_owned()];
    }
    let Some(split_byte) = find_clause_split_point(trimmed, 55, 35) else {
        return vec![trimmed.to_owned()];
    };
    let left = trimmed[..split_byte].trim();
    let right = trimmed[split_byte..].trim();
    if left.is_empty() || right.is_empty() {
        return vec![trimmed.to_owned()];
    }
    let mut out = vec![left.to_owned()];
    out.extend(split_overlong_clause(right));
    out
}

/// 鲁棒地从流式累积文本中剥离已经提前定稿发布的前缀句子。
/// 通过尾部字母数字锚点定位，即使 ASR 后续修正了前一句的大小写或逗号，也绝不会重复发句。
pub(crate) fn strip_emitted_prefix<'a>(full_text: &'a str, emitted: &[String]) -> &'a str {
    if emitted.is_empty() {
        return full_text.trim();
    }
    let mut cursor = 0usize;
    for chunk in emitted {
        let rem = full_text[cursor..].trim_start();
        let leading_ws = full_text[cursor..].len() - rem.len();
        cursor += leading_ws;
        if rem.is_empty() {
            return "";
        }
        let target_alnum: Vec<char> = chunk
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        if target_alnum.is_empty() {
            continue;
        }
        let mut rem_alnum: Vec<(usize, char)> = Vec::new();
        for (b, ch) in rem.char_indices() {
            if ch.is_alphanumeric() {
                let end_b = b + ch.len_utf8();
                for lc in ch.to_lowercase() {
                    rem_alnum.push((end_b, lc));
                }
            }
        }
        if rem_alnum.len() < target_alnum.len().saturating_sub(4) {
            return "";
        }
        // 在预期长度 ±25%（至少 ±12 字符）窗口内寻找 chunk 末尾锚点（最多取最后 10 个字母/汉字）
        let anchor_len = target_alnum.len().min(10);
        let anchor = &target_alnum[target_alnum.len() - anchor_len..];
        let target_len = target_alnum.len();
        let tol = (target_len / 4).max(12);
        let lo = target_len.saturating_sub(tol).max(anchor_len);
        let hi = (target_len + tol).min(rem_alnum.len());

        let mut best_end_idx: Option<(usize, usize)> = None; // (dist_from_target, end_idx_1based)
        if lo <= hi {
            for end_idx in lo..=hi {
                let start_idx = end_idx - anchor_len;
                if rem_alnum[start_idx..end_idx]
                    .iter()
                    .zip(anchor.iter())
                    .all(|((_, rc), tc)| rc == tc)
                {
                    let dist = end_idx.abs_diff(target_len);
                    if best_end_idx.is_none_or(|(d, _)| dist < d) {
                        best_end_idx = Some((dist, end_idx));
                    }
                }
            }
        }
        let chosen_end_idx = best_end_idx
            .map(|(_, idx)| idx)
            .unwrap_or_else(|| target_len.min(rem_alnum.len()));
        let mut byte_adv = rem_alnum[chosen_end_idx - 1].0;
        // 跳过紧跟在句尾词后面的标点与空白
        for (b, ch) in rem[byte_adv..].char_indices() {
            if matches!(
                ch,
                '.' | '?' | '!' | ',' | ';' | '。' | '？' | '！' | '，' | '；' | '、'
                    | '"' | '\'' | '”' | '’' | '」' | '』' | ')' | '-'
            ) || ch.is_whitespace()
            {
                byte_adv += ch.len_utf8();
                let _ = b;
            } else {
                break;
            }
        }
        cursor += byte_adv;
    }
    full_text[cursor..].trim_start()
}

/// 从当前活跃草稿中提取“已经稳定说完、可以立刻定稿成独立气泡”的前缀句子，
/// 以及保留在草稿框里的当前未说完尾巴。
pub(crate) fn extract_incremental_sentences(remaining: &str) -> (Vec<String>, String) {
    let trimmed = remaining.trim();
    if trimmed.is_empty() {
        return (Vec::new(), String::new());
    }
    let scanned = scan_strong_sentences(trimmed);
    let mut committed: Vec<String> = Vec::new();

    if scanned.len() >= 2 {
        // 只要某个强标点结尾的句子后面还有 >= 16 视觉字符的新内容（说明 ASR 已推进到下一句），
        // 且累积句视觉长度 >= 22，立即将其定稿！
        let mut idx = 0usize;
        let mut pending_prefix = String::new();
        while idx + 1 < scanned.len() {
            let (seg, end_byte, has_punct) = scanned[idx];
            if !has_punct {
                break;
            }
            let tail_after = trimmed[end_byte..].trim();
            if visual_sentence_len(tail_after) < 16 {
                break;
            }
            if !pending_prefix.is_empty() {
                let ascii_join = pending_prefix.chars().last().is_some_and(|c| c.is_ascii())
                    && seg.chars().next().is_some_and(|c| c.is_ascii());
                if ascii_join {
                    pending_prefix.push(' ');
                }
            }
            pending_prefix.push_str(seg);
            idx += 1;
            if visual_sentence_len(&pending_prefix) >= 22 {
                committed.extend(split_overlong_clause(&pending_prefix));
                pending_prefix.clear();
            }
        }
        if !committed.is_empty() {
            let tail_start_idx = idx;
            let rest = if !pending_prefix.is_empty() {
                let mut joined = pending_prefix;
                for (seg, _, _) in &scanned[tail_start_idx..] {
                    let ascii_join = joined.chars().last().is_some_and(|c| c.is_ascii())
                        && seg.chars().next().is_some_and(|c| c.is_ascii());
                    if ascii_join {
                        joined.push(' ');
                    }
                    joined.push_str(seg);
                }
                joined
            } else {
                let prev_end = scanned[tail_start_idx - 1].1;
                trimmed[prev_end..].trim().to_owned()
            };
            return (committed, rest);
        }
    }

    // 无句号但持续连说超过 155 视觉字符：在自然分句逗号/连词处提前定稿前半句，防止草稿越滚越大
    if visual_sentence_len(trimmed) >= 155
        && let Some(split_byte) = find_clause_split_point(trimmed, 70, 35)
    {
        let left = trimmed[..split_byte].trim();
        let right = trimmed[split_byte..].trim();
        if !left.is_empty() && visual_sentence_len(right) >= 30 {
            return (vec![left.to_owned()], right.to_owned());
        }
    }

    (Vec::new(), trimmed.to_owned())
}

/// 将过长的多句连说文本按句末强标点/长分句拆分为多条独立短句，提升实时字幕可读性与 1:1 译文对齐度。
/// 自动规避缩写（Mr./Dr./e.g./U.S.）、小数（3.14）和省略号（...）。
/// CJK 字符按双倍视觉宽度计，确保中/日文长段也能在合理长度拆句。
pub(crate) fn split_long_multi_sentence_text(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if visual_sentence_len(trimmed) < 56 {
        return vec![trimmed.to_owned()];
    }
    let scanned = scan_strong_sentences(trimmed);
    let raw_parts: Vec<String> = scanned.into_iter().map(|(s, _, _)| s.to_owned()).collect();

    if raw_parts.len() <= 1 {
        return split_overlong_clause(trimmed);
    }

    // 合并过短的碎片（视觉宽度 < 14，例如英文 "Right?" 或中文 "好吧。"）到相邻句子，避免碎片化气泡
    let mut merged: Vec<String> = Vec::with_capacity(raw_parts.len());
    for part in raw_parts {
        if let Some(last) = merged.last_mut()
            && (visual_sentence_len(&part) < 14 || visual_sentence_len(last) < 14)
        {
            let sep = if last.chars().last().is_some_and(|c| c.is_ascii())
                && part.chars().next().is_some_and(|c| c.is_ascii())
            {
                " "
            } else {
                ""
            };
            last.push_str(sep);
            last.push_str(&part);
        } else {
            merged.push(part);
        }
    }
    let final_parts: Vec<String> = merged
        .into_iter()
        .flat_map(|s| split_overlong_clause(&s))
        .collect();
    if final_parts.len() <= 1 {
        vec![trimmed.to_owned()]
    } else {
        final_parts
    }
}

pub(crate) fn capture_scene_context(
    vrcx: Option<&crate::vrcx::VrcxIntegration>,
    room: &crate::room_context::RoomContextSnapshot,
) -> (Option<String>, Vec<crate::mod_ext::db::speakers::SceneMember>) {
    use crate::mod_ext::db::speakers::SceneMember;
    let vrcx_room = vrcx.and_then(|v| v.room_snapshot());
    let vrcx_world = vrcx_room
        .as_ref()
        .map(|r| r.world_name.trim().to_owned())
        .filter(|w| !w.is_empty());
    let world_name = vrcx_world.or_else(|| room.world_name.clone());

    let mut members: Vec<SceneMember> = Vec::new();
    let mut seen_uids: HashSet<String> = HashSet::new();
    let mut seen_names: HashSet<String> = HashSet::new();

    if let Some(vrcx_room) = vrcx_room {
        for m in vrcx_room.members {
            let name = m.display_name.trim().to_owned();
            if name.is_empty() {
                continue;
            }
            let uid = (!m.user_id.trim().is_empty()).then(|| m.user_id.trim().to_owned());
            if let Some(ref u) = uid {
                seen_uids.insert(u.clone());
            }
            seen_names.insert(name.to_lowercase());
            members.push(SceneMember {
                display_name: name,
                user_id: uid,
                is_self: m.is_self,
            });
        }
    }
    for m in &room.members {
        let name = m.display_name.trim();
        if name.is_empty() {
            continue;
        }
        if let Some(ref u) = m.user_id
            && seen_uids.contains(u)
        {
            continue;
        }
        if seen_names.contains(&name.to_lowercase()) {
            continue;
        }
        if let Some(ref u) = m.user_id {
            seen_uids.insert(u.clone());
        }
        seen_names.insert(name.to_lowercase());
        members.push(SceneMember {
            display_name: name.to_owned(),
            user_id: m.user_id.clone(),
            is_self: false,
        });
    }
    (world_name, members)
}

fn automatic_translation_targets(
    config: &TranslationConfig,
    source: &str,
    source_language: Option<&str>,
) -> Option<Vec<crate::config::TranslationTargetConfig>> {
    if config.mode != "automatic" {
        return None;
    }
    let targets = if source == "microphone" {
        &config.microphone_targets
    } else {
        &config.speaker_targets
    };
    let targets = targets
        .iter()
        .filter(|target| {
            !source_language
                .is_some_and(|source| same_translation_language(source, &target.target_language))
        })
        .cloned()
        .collect::<Vec<_>>();
    (!targets.is_empty()).then_some(targets)
}

fn native_repair_target(
    config: &TranslationConfig,
    profiles: &[crate::config::ApiProfile],
    source: &str,
    target_language: &str,
) -> Option<crate::config::TranslationTargetConfig> {
    automatic_translation_targets(config, source, None)?
        .into_iter()
        .find(|target| {
            target.target_language == target_language
                && target.profile_id.as_ref().is_some_and(|profile_id| {
                    profiles.iter().any(|profile| {
                        profile.id == *profile_id
                            && crate::providers::supports_translation_language(
                                profile,
                                target_language,
                            )
                    })
                })
        })
}

#[cfg(test)]
mod tests {
    use super::{automatic_translation_targets, native_repair_target};
    use crate::config::{ApiAuthMode, ApiProfile, TranslationConfig, TranslationTargetConfig};

    #[tokio::test]
    async fn deselected_track_discards_late_previews_and_results_without_affecting_selected_track()
    {
        use crate::models::{LiveTranscription, SpeakerIdentity};
        let hub = crate::domain_events::DomainEventHub::new();
        let mut events = hub.subscribe();
        let base = super::super::tests::test_dependencies(hub);
        let first = base.clone().with_player(SpeakerIdentity {
            id: "track-a".into(),
            index: 0,
            display_name: None,
            user_id: Some("usr_00000000-0000-4000-8000-000000000001".into()),
        });
        let second = base.clone().with_player(SpeakerIdentity {
            id: "track-b".into(),
            index: 1,
            display_name: None,
            user_id: Some("usr_00000000-0000-4000-8000-000000000002".into()),
        });
        base.config
            .write()
            .unwrap()
            .audio
            .output
            .player_audio
            .selected_tracks = Some(vec!["usr_00000000-0000-4000-8000-000000000001".into()]);
        second.publish_live(LiveTranscription::Partial {
            utterance_id: "late-b".into(),
            source: "speaker".into(),
            text: "must not display".into(),
            language: None,
        });
        second.publish_live_translation("speaker", native_result().transcript);
        assert!(events.try_recv().is_err());
        second
            .publish_text("must not save".into(), None, "speaker", "late-b".into())
            .await
            .unwrap();
        first
            .publish_text("selected track".into(), None, "speaker", "a".into())
            .await
            .unwrap();
        let history = base.database.lock().unwrap().subtitle_history(20).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].speaker.as_ref().unwrap().id, "track-a");
        // Returning to the default accepts new tracks again.
        base.config
            .write()
            .unwrap()
            .audio
            .output
            .player_audio
            .selected_tracks = None;
        second
            .publish_text("enabled again".into(), None, "speaker", "new-b".into())
            .await
            .unwrap();
        assert_eq!(
            base.database
                .lock()
                .unwrap()
                .subtitle_history(20)
                .unwrap()
                .len(),
            2
        );
        second.invalidate_player();
        second
            .publish_text(
                "must not save after exclusion".into(),
                None,
                "speaker",
                "late-b-again".into(),
            )
            .await
            .unwrap();
        assert_eq!(
            base.database
                .lock()
                .unwrap()
                .subtitle_history(20)
                .unwrap()
                .len(),
            2
        );
    }

    fn native_result() -> crate::asr::LiveTranslationResult {
        crate::asr::LiveTranslationResult {
            pending: false,
            source_utterance_ids: vec!["native-1".into()],
            provider: crate::providers::GEMINI_PROVIDER.into(),
            transcript: crate::models::LiveTranslation {
                source_utterance_id: None,
                completed_original: None,
                conversation_preview: None,
                speaker: None,
                utterance_id: "native-1".into(),
                text: "Hello.".into(),
                language: Some("en".into()),
                translation: "你好。".into(),
                target_language: "zh-Hans".into(),
            },
            model: "gemini-3.5-live-translate-preview".into(),
        }
    }

    #[test]
    fn native_repair_requires_the_configured_text_translation_profile() {
        let mut target = TranslationTargetConfig::new("zh-Hans");
        target.profile_id = Some("local".into());
        let config = TranslationConfig {
            mode: "automatic".into(),
            microphone_targets: vec![target.clone()],
            ..TranslationConfig::default()
        };
        let profile = ApiProfile {
            id: "local".into(),
            provider: crate::providers::OLLAMA_PROVIDER.into(),
            enabled_capabilities: vec![crate::providers::CAPABILITY_TEXT_TRANSLATION.into()],
            auth_mode: ApiAuthMode::None,
            is_local: true,
            ..ApiProfile::default()
        };

        assert_eq!(
            native_repair_target(&config, &[profile], "microphone", "zh-Hans"),
            Some(target)
        );
        assert!(native_repair_target(&config, &[], "microphone", "zh-Hans").is_none());
        assert!(native_repair_target(&config, &[], "microphone", "ja").is_none());
    }

    #[tokio::test]
    async fn revoked_voice_source_suppresses_late_results_from_a_retired_task() {
        use crate::config::PlayerSourceOverride;
        use crate::models::SpeakerIdentity;
        let base =
            super::super::tests::test_dependencies(crate::domain_events::DomainEventHub::new());
        let user = "usr_00000000-0000-4000-8000-000000000008";
        let speaker = SpeakerIdentity {
            id: "retired-track".into(),
            index: 0,
            display_name: None,
            user_id: Some(user.into()),
        };
        {
            let mut config = base.config.write().unwrap();
            config.audio.output.player_audio.source_mode = "allowlist".into();
            config.audio.output.player_audio.source_overrides.insert(
                user.into(),
                PlayerSourceOverride {
                    chatbox_disabled: true,
                    voice_disabled: false,
                },
            );
        }
        let task = base.clone().with_player(speaker);
        task.publish_text("kept".into(), None, "speaker", "before-revocation".into())
            .await
            .unwrap();
        base.config
            .write()
            .unwrap()
            .audio
            .output
            .player_audio
            .source_overrides
            .get_mut(user)
            .unwrap()
            .voice_disabled = true;
        // This task never leaves the active map, so only the source policy can stop it.
        task.publish_text("revoked".into(), None, "speaker", "after-revocation".into())
            .await
            .unwrap();
        let rows = base.database.lock().unwrap().subtitle_history(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "kept");
    }

    #[tokio::test]
    async fn late_player_name_updates_saved_and_inflight_results_without_crossing_players() {
        use crate::models::SpeakerIdentity;
        let hub = crate::domain_events::DomainEventHub::new();
        let base = super::super::tests::test_dependencies(hub);
        let mut speaker = SpeakerIdentity {
            id: "vrc-actor".into(),
            index: 0,
            display_name: None,
            user_id: None,
        };
        let first = base.clone().with_player(speaker.clone());
        first
            .publish_text(
                "Before name".into(),
                None,
                "speaker",
                first.scope_id("before"),
            )
            .await
            .unwrap();
        // A retiring session and a new ASR task share late identity metadata.
        let replacement = base.clone().with_player(speaker.clone());
        let other = base.clone().with_player(SpeakerIdentity {
            id: "other-actor".into(),
            index: 1,
            display_name: None,
            user_id: None,
        });
        speaker.display_name = Some("VRC 玩家".into());
        base.publish_speaker(speaker.clone()).await;
        assert_eq!(first.player_identity(), Some(speaker.clone()));
        assert_eq!(replacement.player_identity(), Some(speaker.clone()));
        assert_eq!(other.player_identity().unwrap().display_name, None);
        first
            .publish_text(
                "Finishing retired task".into(),
                None,
                "speaker",
                first.scope_id("after"),
            )
            .await
            .unwrap();
        let mut native = native_result();
        native.transcript.speaker = Some(SpeakerIdentity {
            display_name: None,
            user_id: None,
            ..speaker.clone()
        });
        first
            .publish_native_translation("speaker", native)
            .await
            .unwrap();
        let database = base.database.lock().unwrap();
        let rows = database.subtitle_history(10).unwrap();
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter()
                .all(|row| row.speaker.as_ref() == Some(&speaker))
        );
    }

    #[tokio::test]
    async fn player_sessions_scope_native_and_plain_results_and_reset_only_their_previews() {
        use crate::asr::CloudEvent;
        use crate::models::{LiveTranscription, SpeakerIdentity};
        let hub = crate::domain_events::DomainEventHub::new();
        let mut events = hub.subscribe();
        let base = super::super::tests::test_dependencies(hub);
        let first = base.clone().with_player(SpeakerIdentity {
            id: "actor-1".into(),
            index: 0,
            display_name: None,
            user_id: None,
        });
        let second = base.clone().with_player(SpeakerIdentity {
            id: "actor-2".into(),
            index: 1,
            display_name: None,
            user_id: None,
        });
        assert_ne!(first.scope_id("sentence-1"), second.scope_id("sentence-1"));
        for player in [&first, &second] {
            while events.try_recv().is_ok() {}
            player.publish_live(LiveTranscription::Partial {
                utterance_id: player.scope_id("sentence-1"),
                source: "speaker".into(),
                text: "hello".into(),
                language: Some("en".into()),
            });
            let event = events.try_recv().unwrap();
            assert_eq!(
                event.payload["speaker"]["id"],
                player.player_identity().unwrap().id
            );
            player
                .publish_text(
                    "hello".into(),
                    Some("en".into()),
                    "speaker",
                    player.scope_id("sentence-1"),
                )
                .await
                .unwrap();
        }
        for service in [
            "qwen_live_translate",
            "openai_live_translate",
            "gemini_live_translate",
        ] {
            for player in [&first, &second] {
                let mut result = native_result();
                result.transcript.speaker = Some(SpeakerIdentity {
                    id: "provider-diarized-speaker".into(),
                    index: 99,
                    display_name: None,
                    user_id: None,
                });
                let event = player.scope_event(CloudEvent::LiveTranslation {
                    service: service.into(),
                    snapshot: Box::new(result.transcript.clone()),
                    completed: vec![result],
                    translations: vec![],
                    finished_preview_ids: vec!["old-preview".into()],
                });
                let CloudEvent::LiveTranslation {
                    snapshot,
                    completed,
                    finished_preview_ids,
                    ..
                } = event
                else {
                    unreachable!()
                };
                assert_eq!(snapshot.utterance_id, player.scope_id("native-1"));
                assert_eq!(
                    completed[0].source_utterance_ids,
                    [player.scope_id("native-1")]
                );
                assert_eq!(finished_preview_ids, [player.scope_id("old-preview")]);
                assert_eq!(
                    snapshot.speaker.as_ref().unwrap().id,
                    player.player_identity().unwrap().id
                );
                player.publish_live_translation("speaker", *snapshot);
                player
                    .publish_native_translation("speaker", completed[0].clone())
                    .await
                    .unwrap();
            }
        }
        let rows = base.database.lock().unwrap().subtitle_history(20).unwrap();
        assert_eq!(rows.len(), 8);
        for id in ["actor-1", "actor-2"] {
            let own: Vec<_> = rows
                .iter()
                .filter(|r| r.speaker.as_ref().unwrap().id == id)
                .collect();
            assert_eq!(own.len(), 4);
            assert_eq!(own.iter().filter(|s| !s.translations.is_empty()).count(), 3);
        }
        // A failed continuous session must not clear the other player's preview.
        while events.try_recv().is_ok() {}
        for player in [&first, &second] {
            let mut preview = native_result().transcript;
            preview.utterance_id = player.scope_id("preview-2");
            player.publish_live_translation("speaker", preview);
        }
        while events.try_recv().is_ok() {}
        first.reset_recognition("speaker");
        assert!(!second.player_previews.lock().unwrap().is_empty());
        while let Ok(event) = events.try_recv() {
            assert_ne!(event.event_type, "asr.reset");
            assert_eq!(event.message_id, first.scope_id("preview-2"));
        }
    }

    #[tokio::test]
    async fn twelve_player_pcm_streams_reach_independent_asr_and_translation_requests() {
        use super::super::{PipelineRunContext, run};
        use crate::config::{ApiAuthMode, ApiProfile, AsrConfig};
        use crate::models::SpeakerIdentity;
        use axum::{Json, Router, body::Bytes, routing::post};
        use serde_json::{Value, json};
        use std::sync::{Arc, atomic::AtomicBool};
        use std::time::Duration;
        use tokio::sync::{mpsc, watch};
        let router = Router::new()
            .route(
                "/v1/audio/transcriptions",
                post(|body: Bytes| async move {
                    let at = body.windows(4).position(|v| v == b"RIFF").unwrap();
                    let length =
                        u32::from_le_bytes(body[at + 4..at + 8].try_into().unwrap()) as usize + 8;
                    let mut wav =
                        hound::WavReader::new(std::io::Cursor::new(&body[at..at + length]))
                            .unwrap();
                    assert_eq!(wav.spec().sample_rate, 16_000);
                    assert_eq!(wav.spec().channels, 1);
                    let samples: Vec<_> = wav.samples::<i16>().map(Result::unwrap).collect();
                    let positive = samples.iter().any(|s| *s > 1000);
                    let negative = samples.iter().any(|s| *s < -1000);
                    assert_ne!(positive, negative, "player PCM must never mix");
                    Json(json!({"text": if positive { "alpha" } else { "beta" }, "language": "en"}))
                }),
            )
            .route(
                "/v1/chat/completions",
                post(|Json(body): Json<Value>| async move {
                    let text = body["messages"].as_array().unwrap().last().unwrap()["content"]
                        .as_str()
                        .unwrap();
                    assert!(text.contains("alpha") ^ text.contains("beta"));
                    let translation = if text.contains("alpha") { "甲" } else { "乙" };
                    let delta = json!({"choices":[{"delta":{"content":translation}}]});
                    (
                        [("content-type", "text/event-stream")],
                        format!("data: {delta}\n\ndata: [DONE]\n\n"),
                    )
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let hub = crate::domain_events::DomainEventHub::new();
        let mut events = hub.subscribe();
        let base = super::super::tests::test_dependencies(hub);
        let recognizer = ApiProfile {
            id: "recognizer".into(),
            provider: crate::providers::QWEN_LOCAL_PROVIDER.into(),
            base_url: Some(url.clone()),
            auth_mode: ApiAuthMode::None,
            is_local: true,
            enabled_capabilities: vec![crate::providers::CAPABILITY_SPEECH_TO_TEXT.into()],
            ..Default::default()
        };
        let translator = ApiProfile {
            id: "translator".into(),
            provider: crate::providers::OPENAI_COMPATIBLE_PROVIDER.into(),
            base_url: Some(url),
            auth_mode: ApiAuthMode::None,
            is_local: true,
            enabled_capabilities: vec![crate::providers::CAPABILITY_TEXT_TRANSLATION.into()],
            ..Default::default()
        };
        let asr = AsrConfig {
            backend: crate::providers::SERVICE_QWEN_LOCAL_TRANSCRIPTION.into(),
            active_profile_id: Some(recognizer.id.clone()),
            api_profiles: vec![recognizer, translator],
            ..Default::default()
        };
        {
            let mut config = base.config.write().unwrap();
            config.asr = asr.clone();
            config.translation.mode = "automatic".into();
            let mut target = TranslationTargetConfig::new("zh-Hans");
            target.use_default_model = false;
            target.profile_id = Some("translator".into());
            target.model = "test-translator".into();
            config.translation.speaker_targets = vec![target];
        }
        let (shutdown, _) = watch::channel(false);
        let (stop, _) = watch::channel(false);
        let mut tasks = Vec::new();
        let mut audio_senders = Vec::new();
        for index in 0..12 {
            let amplitude = if index % 2 == 0 { 0.1f32 } else { -0.2 };
            let dependencies = base.clone().with_player(SpeakerIdentity {
                id: format!("actor-{index}"),
                index: index as u64,
                display_name: None,
                user_id: None,
            });
            let session = crate::asr::spawn_cloud_recognition_session(asr.clone(), 0.2)
                .await
                .unwrap();
            let (sender, receiver) = mpsc::channel(64);
            for frame in 0..36 {
                sender
                    .send(vec![
                        if (4..24).contains(&frame) {
                            amplitude
                        } else {
                            0.0
                        };
                        512
                    ])
                    .await
                    .unwrap();
            }
            audio_senders.push(sender);
            let mut shutdown_rx = shutdown.subscribe();
            let stop_rx = stop.subscribe();
            tasks.push(tokio::spawn(async move {
                let mut capture =
                    crate::audio::AudioCapture::from_stream(receiver, Default::default());
                run(
                    &mut capture,
                    crate::vad::VoiceDetector::default(),
                    crate::vad::SpeechSegmenter::new(16_000, 0.2, 6.0),
                    PipelineRunContext {
                        dependencies,
                        source: "speaker",
                        cloud: session,
                        sample_rate: 16_000,
                        trigger_threshold_dbfs: Some(-45.0),
                        discard_on_stop: Arc::new(AtomicBool::new(false)),
                        smart_turn: None,
                    },
                    &mut shutdown_rx,
                    stop_rx,
                )
                .await
                .unwrap();
            }));
        }
        tokio::time::timeout(Duration::from_secs(10), async {
            let mut translated = 0;
            while translated < 12 {
                let event = events.recv().await.unwrap();
                assert_ne!(event.event_type, "asr.failed");
                assert_ne!(event.event_type, "translation.failed");
                if event.event_type == "translation.completed" {
                    translated += 1;
                }
            }
            stop.send(true).unwrap();
            for task in tasks {
                task.await.unwrap();
            }
        })
        .await
        .unwrap();
        drop(audio_senders);
        let rows = base.database.lock().unwrap().subtitle_history(20).unwrap();
        assert_eq!(rows.len(), 12);
        for row in rows {
            let first = row.speaker.as_ref().unwrap().index % 2 == 0;
            assert_eq!(row.text, if first { "alpha" } else { "beta" });
            assert_eq!(row.translations[0].text, if first { "甲" } else { "乙" });
        }
        server.abort();
    }

    #[tokio::test]
    async fn native_sentences_stream_and_complete_on_their_original_rows_without_llm_jobs() {
        let dependencies =
            super::super::tests::test_dependencies(crate::domain_events::DomainEventHub::new());
        let mut events = dependencies.output.subscribe_translations();
        {
            let mut config = dependencies.config.write().unwrap();
            config.translation.mode = "automatic".into();
            config.translation.microphone_targets = vec![TranslationTargetConfig::new("zh-Hans")];
        }
        for (id, text) in [("first", "Hello."), ("second", "How are you?")] {
            let mut result = native_result();
            result.pending = true;
            result.transcript.utterance_id = id.into();
            result.transcript.text = text.into();
            result.transcript.translation.clear();
            dependencies
                .publish_native_translation("microphone", result)
                .await
                .unwrap();
            assert!(matches!(
                events.try_recv().unwrap(),
                crate::subtitle_output::TranslationEvent::TranslationStarted { .. }
            ));
        }
        let before = dependencies
            .database
            .lock()
            .unwrap()
            .subtitle_history(10)
            .unwrap();
        let mut partial = native_result();
        partial.pending = true;
        partial.transcript.utterance_id = "first".into();
        partial.transcript.translation = "你".into();
        dependencies
            .publish_native_translation_update("microphone", partial.clone())
            .await
            .unwrap();
        assert!(
            matches!(events.try_recv().unwrap(), crate::subtitle_output::TranslationEvent::TranslationPartial { text, .. } if text == "你")
        );
        partial.transcript.translation.clear();
        dependencies
            .publish_native_translation_update("microphone", partial)
            .await
            .unwrap();
        assert!(matches!(
            events.try_recv().unwrap(),
            crate::subtitle_output::TranslationEvent::TranslationStarted { .. }
        ));
        assert!(
            dependencies
                .database
                .lock()
                .unwrap()
                .subtitle_history(10)
                .unwrap()
                .iter()
                .all(|subtitle| subtitle.translations.is_empty())
        );
        for (id, text) in [("first", "你好。"), ("second", "最近怎么样？")] {
            let mut result = native_result();
            result.transcript.utterance_id = id.into();
            result.transcript.translation = text.into();
            dependencies
                .publish_native_translation_update("microphone", result.clone())
                .await
                .unwrap();
            assert!(
                matches!(events.try_recv().unwrap(), crate::subtitle_output::TranslationEvent::TranslationCompleted { translation, .. } if translation.text == text && translation.source_group.is_none())
            );
            dependencies
                .publish_native_translation_update("microphone", result)
                .await
                .unwrap();
            assert!(events.try_recv().is_err());
        }
        let after = dependencies
            .database
            .lock()
            .unwrap()
            .subtitle_history(10)
            .unwrap();
        assert_eq!(
            after.iter().map(|subtitle| subtitle.id).collect::<Vec<_>>(),
            before
                .iter()
                .map(|subtitle| subtitle.id)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            after
                .iter()
                .find(|subtitle| subtitle.text == "Hello.")
                .unwrap()
                .translations[0]
                .text,
            "你好。"
        );
        assert_eq!(
            after
                .iter()
                .find(|subtitle| subtitle.text == "How are you?")
                .unwrap()
                .translations[0]
                .text,
            "最近怎么样？"
        );
        assert_eq!(dependencies.pending_native.lock().unwrap().len(), 1);
        let mut continuation = native_result();
        continuation.transcript.utterance_id = "second".into();
        continuation.transcript.translation = "最近怎么样？ 还好吗？".into();
        dependencies
            .publish_native_translation_update("microphone", continuation)
            .await
            .unwrap();
        assert!(matches!(
            events.try_recv().unwrap(),
            crate::subtitle_output::TranslationEvent::TranslationCompleted { .. }
        ));
        let continued = dependencies
            .database
            .lock()
            .unwrap()
            .subtitle_history(10)
            .unwrap();
        assert_eq!(continued.len(), 2);
        assert_eq!(
            continued
                .iter()
                .find(|subtitle| subtitle.text == "How are you?")
                .unwrap()
                .translations[0]
                .text,
            "最近怎么样？ 还好吗？"
        );
        dependencies.reset_recognition("microphone");
        assert!(dependencies.pending_native.lock().unwrap().is_empty());
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), events.recv())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn native_group_is_saved_and_completed_for_every_source_row() {
        let dependencies =
            super::super::tests::test_dependencies(crate::domain_events::DomainEventHub::new());
        let mut events = dependencies.output.subscribe_translations();
        for (id, text) in [("first", "First."), ("second", "Second.")] {
            let mut result = native_result();
            result.pending = true;
            result.source_utterance_ids = vec![id.into()];
            result.transcript.utterance_id = id.into();
            result.transcript.text = text.into();
            result.transcript.translation.clear();
            dependencies
                .publish_native_translation("microphone", result)
                .await
                .unwrap();
            events.try_recv().unwrap();
        }

        let mut result = native_result();
        result.source_utterance_ids = vec!["first".into(), "second".into()];
        result.transcript.text = "First. Second.".into();
        result.transcript.translation = "第一句。 第二句。".into();
        dependencies
            .publish_native_translation_update("microphone", result)
            .await
            .unwrap();

        let history = dependencies
            .database
            .lock()
            .unwrap()
            .subtitle_history(10)
            .unwrap();
        let expected_ids = ["First.", "Second."]
            .iter()
            .map(|text| {
                history
                    .iter()
                    .find(|row| row.text == *text)
                    .unwrap()
                    .id
                    .unwrap()
            })
            .collect::<Vec<_>>();
        for expected_id in &expected_ids {
            let event = events.try_recv().unwrap();
            let crate::subtitle_output::TranslationEvent::TranslationCompleted {
                subtitle_id,
                translation,
                ..
            } = event
            else {
                panic!()
            };
            assert_eq!(subtitle_id, *expected_id);
            assert_eq!(translation.text, "第一句。 第二句。");
            assert_eq!(translation.source_group.unwrap().subtitle_ids, expected_ids);
        }
        assert!(dependencies.pending_native.lock().unwrap().is_empty());
        assert!(history.iter().all(|row| {
            row.translations.len() == 1
                && row.translations[0]
                    .source_group
                    .as_ref()
                    .is_some_and(|group| group.subtitle_ids == expected_ids)
        }));
    }

    #[tokio::test]
    async fn native_group_uses_individual_translation_jobs_when_a_profile_is_available() {
        let dependencies =
            super::super::tests::test_dependencies(crate::domain_events::DomainEventHub::new());
        let mut events = dependencies.output.subscribe_translations();
        {
            let mut config = dependencies.config.write().unwrap();
            let mut target = TranslationTargetConfig::new("zh-Hans");
            target.use_default_model = false;
            target.profile_id = Some("repair".into());
            config.translation.mode = "automatic".into();
            config.translation.microphone_targets = vec![target];
            config.asr.api_profiles.push(ApiProfile {
                id: "repair".into(),
                provider: crate::providers::OLLAMA_PROVIDER.into(),
                base_url: Some("http://127.0.0.1:9/v1".into()),
                enabled_capabilities: vec![crate::providers::CAPABILITY_TEXT_TRANSLATION.into()],
                auth_mode: ApiAuthMode::None,
                is_local: true,
                timeout_ms: 100,
                ..ApiProfile::default()
            });
        }
        for (id, text) in [("first", "First."), ("second", "Second.")] {
            let mut result = native_result();
            result.pending = true;
            result.source_utterance_ids = vec![id.into()];
            result.transcript.utterance_id = id.into();
            result.transcript.text = text.into();
            result.transcript.translation.clear();
            dependencies
                .publish_native_translation("microphone", result)
                .await
                .unwrap();
            events.try_recv().unwrap();
        }

        let mut result = native_result();
        result.source_utterance_ids = vec!["first".into(), "second".into()];
        result.transcript.text = "First. Second.".into();
        result.transcript.translation = "第一句和第二句。".into();
        dependencies
            .publish_native_translation_update("microphone", result)
            .await
            .unwrap();

        let mut started = 0;
        while started < 2 {
            let event = tokio::time::timeout(std::time::Duration::from_secs(1), events.recv())
                .await
                .unwrap()
                .unwrap();
            if matches!(
                event,
                crate::subtitle_output::TranslationEvent::TranslationStarted { .. }
            ) {
                started += 1;
            }
        }
        assert!(dependencies.pending_native.lock().unwrap().is_empty());
        assert!(
            dependencies
                .database
                .lock()
                .unwrap()
                .subtitle_history(10)
                .unwrap()
                .iter()
                .all(|subtitle| subtitle.translations.is_empty())
        );
    }

    #[tokio::test]
    async fn native_group_preserves_translation_when_a_text_profile_is_available() {
        let dependencies =
            super::super::tests::test_dependencies(crate::domain_events::DomainEventHub::new());
        let mut events = dependencies.output.subscribe_translations();
        {
            let mut config = dependencies.config.write().unwrap();
            let mut target = TranslationTargetConfig::new("zh-Hans");
            target.profile_id = Some("repair".into());
            config.translation.mode = "automatic".into();
            config.translation.microphone_targets = vec![target];
            config.asr.api_profiles.push(ApiProfile {
                id: "repair".into(),
                provider: crate::providers::OLLAMA_PROVIDER.into(),
                base_url: Some("http://127.0.0.1:9/v1".into()),
                enabled_capabilities: vec![crate::providers::CAPABILITY_TEXT_TRANSLATION.into()],
                auth_mode: ApiAuthMode::None,
                is_local: true,
                timeout_ms: 100,
                ..ApiProfile::default()
            });
        }
        for (id, text) in [("first", "First."), ("second", "Second.")] {
            let mut result = native_result();
            result.provider = crate::providers::OPENAI_PROVIDER.into();
            result.pending = true;
            result.source_utterance_ids = vec![id.into()];
            result.transcript.utterance_id = id.into();
            result.transcript.text = text.into();
            result.transcript.translation.clear();
            dependencies
                .publish_native_translation("microphone", result)
                .await
                .unwrap();
            events.try_recv().unwrap();
        }

        let mut result = native_result();
        result.provider = crate::providers::OPENAI_PROVIDER.into();
        result.source_utterance_ids = vec!["first".into(), "second".into()];
        result.transcript.text = "First. Second.".into();
        result.transcript.translation = "第一句和第二句。".into();
        dependencies
            .publish_native_translation_update("microphone", result)
            .await
            .unwrap();

        for _ in 0..2 {
            assert!(matches!(
                events.try_recv().unwrap(),
                crate::subtitle_output::TranslationEvent::TranslationCompleted { .. }
            ));
        }
        assert!(events.try_recv().is_err());
        assert!(dependencies.pending_native.lock().unwrap().is_empty());
        assert!(
            dependencies
                .database
                .lock()
                .unwrap()
                .subtitle_history(10)
                .unwrap()
                .iter()
                .all(|row| row.translations.len() == 1
                    && row.translations[0].text == "第一句和第二句。")
        );
    }

    #[tokio::test]
    async fn reset_fails_only_its_pending_sources_and_rejects_late_updates() {
        let dependencies =
            super::super::tests::test_dependencies(crate::domain_events::DomainEventHub::new());
        let mut events = dependencies.output.subscribe_translations();
        for source in ["microphone", "speaker"] {
            let mut result = native_result();
            result.pending = true;
            result.transcript.translation.clear();
            result.transcript.utterance_id = source.into();
            dependencies
                .publish_native_translation(source, result)
                .await
                .unwrap();
            events.try_recv().unwrap();
        }
        dependencies.reset_recognition("microphone");
        assert!(matches!(
            events.try_recv().unwrap(),
            crate::subtitle_output::TranslationEvent::TranslationFailed { .. }
        ));
        assert_eq!(dependencies.pending_native.lock().unwrap().len(), 1);
        dependencies
            .publish_native_translation_update(
                "microphone",
                crate::asr::LiveTranslationResult {
                    transcript: crate::models::LiveTranslation {
                        source_utterance_id: None,
                        completed_original: None,
                        conversation_preview: None,
                        speaker: None,
                        utterance_id: "microphone".into(),
                        ..native_result().transcript
                    },
                    ..native_result()
                },
            )
            .await
            .unwrap();
        assert!(events.try_recv().is_err());
        assert!(
            dependencies
                .database
                .lock()
                .unwrap()
                .subtitle_history(10)
                .unwrap()
                .iter()
                .all(|subtitle| subtitle.translations.is_empty())
        );
    }

    #[tokio::test]
    async fn native_translation_is_stored_and_extra_targets_are_not_preferred() {
        for (provider, model) in [
            ("gemini", "gemini-3.5-live-translate-preview"),
            ("openai", "gpt-realtime-translate"),
        ] {
            let events = crate::domain_events::DomainEventHub::new();
            let dependencies = super::super::tests::test_dependencies(events);
            let mut presentation = dependencies.output.subscribe_presentation_events();
            let mut translation_events = dependencies.output.subscribe_translations();
            {
                let mut config = dependencies.config.write().unwrap();
                config.translation.mode = "automatic".into();
                config.translation.speaker_targets = vec![
                    TranslationTargetConfig::new("zh-Hans"),
                    TranslationTargetConfig::new("ja"),
                ];
            }
            let mut result = native_result();
            result.transcript.text = "Hello. How are you?".into();
            result.transcript.translation = "你好，最近怎么样？很高兴见到你。".into();
            result.provider = provider.into();
            result.model = model.into();
            dependencies
                .publish_native_translation("speaker", result)
                .await
                .unwrap();
            let history = dependencies
                .database
                .lock()
                .unwrap()
                .subtitle_history(10)
                .unwrap();
            assert_eq!(history.len(), 1);
            assert_eq!(history[0].text, "Hello. How are you?");
            assert_eq!(history[0].translations.len(), 1);
            assert_eq!(
                history[0].translations[0].text,
                "你好，最近怎么样？很高兴见到你。"
            );
            assert_eq!(history[0].translations[0].provider, provider);
            assert_eq!(history[0].translations[0].model.as_deref(), Some(model));
            assert!(matches!(presentation.try_recv().unwrap(),
            crate::subtitle_output::PresentationEvent::Final { subtitle, .. }
                if subtitle.translations.len() == 1));
            assert!(matches!(
                translation_events.recv().await.unwrap(),
                crate::subtitle_output::TranslationEvent::TranslationCompleted {
                    preferred: true,
                    ..
                }
            ));
            let event =
                tokio::time::timeout(std::time::Duration::from_secs(2), translation_events.recv())
                    .await
                    .unwrap()
                    .unwrap();
            assert!(matches!(event,
            crate::subtitle_output::TranslationEvent::TranslationStarted { target_language, preferred: false, .. }
                if target_language == "ja"));
        }
    }

    #[tokio::test]
    async fn failed_native_translation_storage_preserves_source_without_success_event() {
        let events = crate::domain_events::DomainEventHub::new();
        let dependencies = super::super::tests::test_dependencies(events);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("storage-failure.db");
        *dependencies.database.lock().unwrap() = crate::db::Database::open(&path).unwrap();
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection.execute_batch("CREATE TRIGGER fail_translation BEFORE INSERT ON subtitle_translations BEGIN SELECT RAISE(FAIL, 'test storage failure'); END;").unwrap();
        let mut translations = dependencies.output.subscribe_translations();
        dependencies
            .publish_native_translation("speaker", native_result())
            .await
            .unwrap();
        let history = dependencies
            .database
            .lock()
            .unwrap()
            .subtitle_history(10)
            .unwrap();
        assert_eq!(history[0].text, "Hello.");
        assert!(history[0].translations.is_empty());
        assert!(matches!(translations.try_recv().unwrap(),
            crate::subtitle_output::TranslationEvent::TranslationFailed { code, .. }
                if code == "translation.storage_failed"));
        assert!(translations.try_recv().is_err());
    }

    #[tokio::test]
    async fn native_only_does_not_enqueue_llm_and_missing_translation_keeps_source() {
        let events = crate::domain_events::DomainEventHub::new();
        let dependencies = super::super::tests::test_dependencies(events);
        let mut translations = dependencies.output.subscribe_translations();
        {
            let mut config = dependencies.config.write().unwrap();
            config.translation.mode = "automatic".into();
            config.translation.microphone_targets = vec![TranslationTargetConfig::new("zh-Hans")];
        }
        dependencies
            .publish_native_translation("microphone", native_result())
            .await
            .unwrap();
        assert!(matches!(
            translations.try_recv().unwrap(),
            crate::subtitle_output::TranslationEvent::TranslationCompleted { .. }
        ));
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), translations.recv())
                .await
                .is_err()
        );
        let mut missing = native_result();
        missing.transcript.utterance_id = "native-2".into();
        missing.transcript.translation.clear();
        dependencies
            .publish_native_translation("microphone", missing)
            .await
            .unwrap();
        let history = dependencies
            .database
            .lock()
            .unwrap()
            .subtitle_history(10)
            .unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].source, "microphone");
        assert_eq!(history[0].text, "Hello.");
        assert!(history[0].translations.is_empty());
        assert!(matches!(translations.try_recv().unwrap(),
            crate::subtitle_output::TranslationEvent::TranslationFailed { code, .. }
                if code == "translation.live_incomplete"));
    }

    #[test]
    fn automatic_mode_translates_microphone_with_its_own_target() {
        let config = TranslationConfig {
            mode: "automatic".into(),
            speaker_targets: vec![TranslationTargetConfig::new("zh-Hans")],
            microphone_targets: vec![TranslationTargetConfig::new("ja")],
            ..TranslationConfig::default()
        };

        let microphone = automatic_translation_targets(&config, "microphone", None).unwrap();
        assert_eq!(microphone[0].target_language, "ja");
        let speaker = automatic_translation_targets(&config, "speaker", None).unwrap();
        assert_eq!(speaker[0].target_language, "zh-Hans");
    }

    #[test]
    fn automatic_mode_skips_matching_source_and_target_languages() {
        let config = TranslationConfig {
            mode: "automatic".into(),
            speaker_targets: vec![TranslationTargetConfig::new("zh-Hans")],
            microphone_targets: vec![TranslationTargetConfig::new("ja")],
            ..TranslationConfig::default()
        };

        assert!(automatic_translation_targets(&config, "speaker", Some("zh-Hans")).is_none());
        assert!(automatic_translation_targets(&config, "microphone", Some("ja")).is_none());
        assert!(automatic_translation_targets(&config, "speaker", Some("ja")).is_some());
        assert!(automatic_translation_targets(&config, "speaker", None).is_some());
    }

    #[test]
    fn non_automatic_modes_do_not_translate_any_voice_automatically() {
        for mode in ["disabled", "manual"] {
            let config = TranslationConfig {
                mode: mode.into(),
                ..TranslationConfig::default()
            };

            assert!(automatic_translation_targets(&config, "microphone", Some("ja")).is_none());
            assert!(automatic_translation_targets(&config, "speaker", Some("en")).is_none());
        }
    }
    #[tokio::test]
    async fn same_language_native_source_is_stored_and_published_without_translation_waiting() {
        let dependencies =
            super::super::tests::test_dependencies(crate::domain_events::DomainEventHub::new());
        let mut presentations = dependencies.output.subscribe_presentation_events();
        let mut translations = dependencies.output.subscribe_translations();
        let mut result = native_result();
        result.transcript.language = Some("zh".into());
        result.transcript.target_language = "zh-Hant".into();
        result.transcript.text = "你好。".into();
        result.transcript.translation.clear();
        dependencies
            .publish_native_translation("microphone", result)
            .await
            .unwrap();
        let history = dependencies
            .database
            .lock()
            .unwrap()
            .subtitle_history(10)
            .unwrap();
        assert_eq!(history[0].text, "你好。");
        assert!(history[0].translations.is_empty());
        assert!(
            matches!(presentations.try_recv().unwrap(),crate::subtitle_output::PresentationEvent::Final{subtitle,..} if subtitle.text=="你好。")
        );
        assert!(translations.try_recv().is_err());
    }
    #[tokio::test]
    async fn native_speaker_metadata_is_saved_with_source_and_translation() {
        let dependencies =
            super::super::tests::test_dependencies(crate::domain_events::DomainEventHub::new());
        let mut result = native_result();
        let speaker = crate::models::SpeakerIdentity {
            id: "qwen-session-0".into(),
            index: 0,
            display_name: None,
            user_id: None,
        };
        result.transcript.speaker = Some(speaker.clone());
        dependencies
            .publish_native_translation("speaker", result)
            .await
            .unwrap();
        let history = dependencies
            .database
            .lock()
            .unwrap()
            .subtitle_history(10)
            .unwrap();
        assert_eq!(history[0].speaker.as_ref(), Some(&speaker));
        assert_eq!(history[0].translations[0].text, "你好。");
    }

    #[test]
    fn splits_long_multi_sentence_transcripts_and_preserves_abbreviations() {
        use super::split_long_multi_sentence_text;
        let helldivers = "how all three factions are quite different and each and every one of us can have something we like about them. For example, I used to be a huge bot diver, right? But as of recently, I started using the Maxigan on the squids just because I don't know, it just feels so good, you know?";
        let parts = split_long_multi_sentence_text(helldivers);
        assert_eq!(
            parts,
            vec![
                "how all three factions are quite different and each and every one of us can have something we like about them.",
                "For example, I used to be a huge bot diver, right?",
                "But as of recently, I started using the Maxigan on the squids just because I don't know, it just feels so good, you know?",
            ]
        );

        // Short sentences stay combined
        assert_eq!(
            split_long_multi_sentence_text("Hello! How are you today?"),
            vec!["Hello! How are you today?"]
        );

        // Abbreviations, decimals, and ellipses are preserved
        let abbrev = "Dr. Smith flew to the U.S. at 3.5 km altitude on Tuesday morning... It was calm. Then he met Mr. Tanaka in Tokyo for dinner!";
        let abbrev_parts = split_long_multi_sentence_text(abbrev);
        assert_eq!(
            abbrev_parts,
            vec![
                "Dr. Smith flew to the U.S. at 3.5 km altitude on Tuesday morning... It was calm.",
                "Then he met Mr. Tanaka in Tokyo for dinner!",
            ]
        );

        // Long CJK multi-sentence splits cleanly
        let cjk = "今天我们在游戏里打了一整晚的虫族任务，队友配合非常默契。但是到了最后撤离点的时候突然刷出三只泰坦！大家一边跑一边狂笑，差点就没赶上飞船。";
        let cjk_parts = split_long_multi_sentence_text(cjk);
        assert_eq!(
            cjk_parts,
            vec![
                "今天我们在游戏里打了一整晚的虫族任务，队友配合非常默契。",
                "但是到了最后撤离点的时候突然刷出三只泰坦！",
                "大家一边跑一边狂笑，差点就没赶上飞船。",
            ]
        );

        // Overlong 229-char run-on sentence without internal periods splits cleanly at a clause comma
        let runon = "I, I wish they would lean more into that and really think about the narrative and stuff because when the writers and the story really cooks, like again with the Void arc, the Void of Liberty, that's, that was really, really cool.";
        let runon_parts = split_long_multi_sentence_text(runon);
        assert_eq!(runon_parts.len(), 2);
        assert!(runon_parts[0].len() >= 60 && runon_parts[1].len() >= 40);
    }

    #[tokio::test]
    async fn streaming_incremental_sentence_commit_prevents_live_text_walls_and_duplicates() {
        let dependencies =
            super::super::tests::test_dependencies(crate::domain_events::DomainEventHub::new());
        let mut live_rx = dependencies.live.subscribe();

        // Step 1: Sentence 1 alone -> stays in live partial, nothing committed yet
        dependencies
            .handle_streaming_partial(
                "speaker",
                "utt-live-1".into(),
                "how all three factions are quite different and each and every one of us can have something we like about them.".into(),
                Some("en".into()),
            )
            .await
            .unwrap();
        assert_eq!(
            dependencies.database.lock().unwrap().subtitle_history(10).unwrap().len(),
            0
        );

        // Step 2: Sentence 2 starts (>= 16 chars) -> Sentence 1 IMMEDIATELY commits, live partial trims to Sentence 2 only!
        dependencies
            .handle_streaming_partial(
                "speaker",
                "utt-live-1".into(),
                "How all three factions are quite different and each and every one of us can have something we like about them. For example, I used to be".into(),
                Some("en".into()),
            )
            .await
            .unwrap();
        let history = dependencies.database.lock().unwrap().subtitle_history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert!(history[0].text.ends_with("like about them."));

        // Drain live events and inspect latest partial -> must ONLY contain Sentence 2 tail!
        let mut last_partial_text = String::new();
        while let Ok(ev) = live_rx.try_recv() {
            if let crate::models::LiveTranscription::Partial { text, .. } = ev {
                last_partial_text = text;
            }
        }
        assert_eq!(last_partial_text, "For example, I used to be");

        // Step 3: Sentence 3 starts -> Sentence 2 IMMEDIATELY commits even though Sentence 1 got capitalized!
        dependencies
            .handle_streaming_partial(
                "speaker",
                "utt-live-1".into(),
                "How all three factions are quite different and each and every one of us can have something we like about them. For example, I used to be a huge bot diver, right? But as of recently, I started".into(),
                Some("en".into()),
            )
            .await
            .unwrap();
        assert_eq!(
            dependencies.database.lock().unwrap().subtitle_history(10).unwrap().len(),
            2
        );

        // Step 4: Final arrives -> commits ONLY Sentence 3 (total = 3, ZERO duplicates!)
        dependencies
            .publish_text_with_audio(
                "How all three factions are quite different and each and every one of us can have something we like about them. For example, I used to be a huge bot diver, right? But as of recently, I started using the Maxigan on the squids just because I don't know, it just feels so good, you know?".into(),
                Some("en".into()),
                "speaker",
                "utt-live-1".into(),
                None,
            )
            .await
            .unwrap();
        let final_hist = dependencies.database.lock().unwrap().subtitle_history(10).unwrap();
        assert_eq!(final_hist.len(), 3);
        let texts: Vec<&str> = final_hist.iter().rev().map(|s| s.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "How all three factions are quite different and each and every one of us can have something we like about them.",
                "For example, I used to be a huge bot diver, right?",
                "But as of recently, I started using the Maxigan on the squids just because I don't know, it just feels so good, you know?",
            ]
        );
    }
}
