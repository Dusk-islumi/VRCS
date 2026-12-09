use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use crate::config::{AppConfig, TranslationTargetConfig};
use crate::db::Database;
use crate::language_session::ActiveLanguageSession;
use crate::mod_ext::game_ocr::SubtitleRaceArbiter;
use crate::mod_ext::local_engine::LocalEngineRuntime;
use crate::models::SpeakerIdentity;
use crate::room_context::RoomContextSnapshot;
use crate::subtitle_output::SubtitleLifecyclePublisher;
use crate::vrcx::VrcxIntegration;

use super::hybrid_draft::{HybridDraftEmission, HybridDraftState, maybe_trigger_opus_hybrid_draft};
use super::sentence_split::{
    StreamingUtteranceState, extract_incremental_sentences, split_long_multi_sentence_text,
    strip_emitted_prefix,
};
use super::voiceprint_postprocess::{
    check_utterance_blacklisted, spawn_audio_and_voiceprint_postprocess_many,
};
use super::world_audio_gate::{
    PlayerVoiceActivityGate, capture_scene_context, world_audio_speaker_identity,
};

pub(crate) struct FinalUtterancePlan {
    pub(crate) active_partial_id: String,
    pub(crate) cached_hybrid_draft: Option<String>,
    pub(crate) text: String,
    pub(crate) prior_ids: Vec<i64>,
    pub(crate) prior_conv: Option<String>,
    pub(crate) split_sentences: Vec<String>,
}

/// Consolidated VRCS-mod hooks attached to `PipelineDependencies`, keeping
/// upstream `core/src/pipeline/dependencies.rs` minimal and low-conflict.
#[derive(Clone, Default)]
pub(crate) struct ModPipelineHooks {
    local_engine: Option<Arc<LocalEngineRuntime>>,
    hybrid_drafts: Arc<Mutex<HybridDraftState>>,
    streaming_splits: Arc<Mutex<HashMap<String, StreamingUtteranceState>>>,
    vrcx: Option<VrcxIntegration>,
    recordings_dir: Option<PathBuf>,
    race_arbiter: Option<Arc<SubtitleRaceArbiter>>,
    world_audio_gate: Option<Arc<PlayerVoiceActivityGate>>,
    is_world_audio_track: bool,
}

impl ModPipelineHooks {
    pub(crate) fn with_local_engine(mut self, engine: Arc<LocalEngineRuntime>) -> Self {
        self.local_engine = Some(engine);
        self
    }

    pub(crate) fn with_vrcx(mut self, vrcx: VrcxIntegration) -> Self {
        self.vrcx = Some(vrcx);
        self
    }

    pub(crate) fn with_recordings_dir(mut self, dir: PathBuf) -> Self {
        self.recordings_dir = Some(dir);
        self
    }

    pub(crate) fn with_race_arbiter(mut self, arbiter: Arc<SubtitleRaceArbiter>) -> Self {
        self.race_arbiter = Some(arbiter);
        self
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

    pub(crate) fn local_engine(&self) -> Option<Arc<LocalEngineRuntime>> {
        self.local_engine.clone()
    }

    pub(crate) fn reset_for_player(&mut self) {
        self.streaming_splits = Arc::default();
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

    pub(crate) fn is_world_audio_track(&self) -> bool {
        self.is_world_audio_track
    }

    pub(crate) fn cancel_streaming_utterance(&self, utterance_id: &str) -> String {
        self.streaming_splits
            .lock()
            .expect("streaming splits lock")
            .remove(utterance_id)
            .map(|st| st.partial_id(utterance_id))
            .unwrap_or_else(|| utterance_id.to_owned())
    }

    pub(crate) fn advance_streaming_partial(
        &self,
        utterance_id: &str,
        trimmed: &str,
    ) -> (Vec<(String, String)>, String, String) {
        let mut map = self.streaming_splits.lock().expect("streaming splits lock");
        if map.len() > 64 {
            map.clear();
        }
        let entry = map.entry(utterance_id.to_owned()).or_default();
        let remaining = strip_emitted_prefix(trimmed, &entry.emitted_chunks);
        let (ready, tail) = extract_incremental_sentences(remaining);
        let mut commit_items = Vec::with_capacity(ready.len());
        for sentence in ready {
            let commit_msg_id = entry.partial_id(utterance_id);
            entry.emitted_chunks.push(sentence.clone());
            commit_items.push((commit_msg_id, sentence));
        }
        let next_partial_id = entry.partial_id(utterance_id);
        (commit_items, tail, next_partial_id)
    }

    pub(crate) fn finalize_hybrid_draft(&self, id: &str) -> Option<String> {
        self.hybrid_drafts
            .lock()
            .expect("hybrid drafts lock")
            .finalize_and_take(id, None)
    }

    pub(crate) fn record_emitted_subtitle(
        &self,
        utterance_id: &str,
        subtitle_id: i64,
        conversation_id: Option<String>,
    ) {
        let mut map = self.streaming_splits.lock().expect("streaming splits lock");
        if let Some(entry) = map.get_mut(utterance_id) {
            if entry.first_conversation_id.is_none() {
                entry.first_conversation_id = conversation_id;
            }
            entry.emitted_subtitle_ids.push(subtitle_id);
        }
    }

    pub(crate) fn is_partial_covered_by_ocr(&self, source: &str, text: &str) -> bool {
        source == "speaker"
            && self
                .race_arbiter
                .as_ref()
                .is_some_and(|arbiter| arbiter.is_covered_by_recent_ocr(text))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn maybe_trigger_hybrid_draft(
        &self,
        config: &Arc<RwLock<AppConfig>>,
        language_session: &Arc<RwLock<ActiveLanguageSession>>,
        source: &'static str,
        utterance_id: &str,
        text: &str,
        language: Option<&str>,
        on_emit: impl FnOnce(HybridDraftEmission) + Send + 'static,
    ) {
        let Some(engine) = self.local_engine.clone() else {
            return;
        };
        maybe_trigger_opus_hybrid_draft(
            engine,
            Arc::clone(&self.hybrid_drafts),
            config,
            language_session,
            source,
            utterance_id,
            text,
            language,
            on_emit,
        );
    }

    pub(crate) fn prepare_final_utterance(
        &self,
        message_id: &str,
        raw_text: &str,
        is_native: bool,
    ) -> FinalUtterancePlan {
        let streaming_state = if !is_native {
            self.streaming_splits
                .lock()
                .expect("streaming splits lock")
                .remove(message_id)
        } else {
            None
        };
        let active_partial_id = streaming_state
            .as_ref()
            .map(|st| st.partial_id(message_id))
            .unwrap_or_else(|| message_id.to_owned());
        let cached_hybrid_draft = self
            .hybrid_drafts
            .lock()
            .expect("hybrid drafts lock")
            .finalize_and_take(&active_partial_id, Some(message_id));
        let raw_trimmed = raw_text.trim();
        let text = if let Some(ref st) = streaming_state
            && !st.emitted_chunks.is_empty()
        {
            strip_emitted_prefix(raw_trimmed, &st.emitted_chunks)
                .trim()
                .to_owned()
        } else {
            raw_trimmed.to_owned()
        };
        let (prior_ids, prior_conv) = match streaming_state {
            Some(st) => (st.emitted_subtitle_ids, st.first_conversation_id),
            None => (Vec::new(), None),
        };
        let split_sentences = if !is_native && !text.is_empty() {
            split_long_multi_sentence_text(&text)
        } else {
            Vec::new()
        };
        FinalUtterancePlan {
            active_partial_id,
            cached_hybrid_draft,
            text,
            prior_ids,
            prior_conv,
            split_sentences,
        }
    }

    pub(crate) fn check_asr_against_ocr(
        &self,
        source: &str,
        text: &str,
    ) -> Option<(i64, Option<String>)> {
        if source != "speaker" {
            return None;
        }
        self.race_arbiter.as_ref()?.check_asr_against_ocr(text)
    }

    pub(crate) fn is_world_audio_duplicate(&self, text: &str) -> bool {
        self.is_world_audio_track
            && self
                .world_audio_gate
                .as_ref()
                .is_some_and(|gate| gate.is_duplicate_of_recent_player(text))
    }

    pub(crate) fn record_player_text_if_applicable(&self, has_player: bool, text: &str) {
        if !self.is_world_audio_track
            && has_player
            && let Some(gate) = &self.world_audio_gate
        {
            gate.record_player_text(text);
        }
    }

    pub(crate) fn effective_speaker(
        &self,
        speaker: Option<SpeakerIdentity>,
    ) -> Option<SpeakerIdentity> {
        if self.is_world_audio_track {
            Some(world_audio_speaker_identity())
        } else {
            speaker
        }
    }

    pub(crate) fn scene_context_for_db(
        &self,
        room: &RoomContextSnapshot,
    ) -> (Option<String>, Option<String>) {
        let (scene_world_name, scene_members) = capture_scene_context(self.vrcx.as_ref(), room);
        let scene_members_json = (!scene_members.is_empty())
            .then(|| serde_json::to_string(&scene_members).ok())
            .flatten();
        (scene_world_name, scene_members_json)
    }

    pub(crate) fn maybe_emit_cached_hybrid_draft(
        &self,
        output: &SubtitleLifecyclePublisher,
        source: &str,
        message_id: &str,
        subtitle_id: Option<i64>,
        is_native: bool,
        cached_hybrid_draft: Option<String>,
        targets: &[TranslationTargetConfig],
    ) {
        if !is_native
            && let Some(draft_zh) = cached_hybrid_draft
            && let Some(subtitle_id) = subtitle_id
            && let Some(first_target) = targets.first()
            && crate::mod_ext::translation::opus_mt_supports_language(&first_target.target_language)
        {
            output.translation_partial_with_message(
                subtitle_id,
                draft_zh,
                first_target.target_language.clone(),
                true,
                message_id,
                source,
            );
        }
    }

    pub(crate) async fn check_utterance_blacklisted(
        &self,
        database: &Arc<Mutex<Database>>,
        source: &str,
        known_speaker: Option<&SpeakerIdentity>,
        utterance_audio: Option<&(Vec<f32>, u32)>,
    ) -> (bool, Option<Vec<f32>>) {
        if source != "speaker" || self.is_world_audio_track {
            return (false, None);
        }
        check_utterance_blacklisted(
            database,
            self.local_engine.as_ref(),
            known_speaker,
            utterance_audio,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_postprocess(
        &self,
        database: Arc<Mutex<Database>>,
        output: SubtitleLifecyclePublisher,
        room_snapshot: &RoomContextSnapshot,
        subtitle_ids: Vec<i64>,
        conversation_id: Option<String>,
        run_voiceprint: bool,
        known_speaker: Option<SpeakerIdentity>,
        utterance_audio: Option<(Vec<f32>, u32)>,
        precomputed_embedding: Option<Vec<f32>>,
    ) {
        let (scene_world_name, scene_members) = capture_scene_context(self.vrcx.as_ref(), room_snapshot);
        spawn_audio_and_voiceprint_postprocess_many(
            database,
            self.local_engine.clone(),
            output,
            self.recordings_dir.clone(),
            subtitle_ids,
            conversation_id,
            run_voiceprint,
            known_speaker,
            scene_world_name,
            scene_members,
            utterance_audio,
            precomputed_embedding,
        );
    }
}
