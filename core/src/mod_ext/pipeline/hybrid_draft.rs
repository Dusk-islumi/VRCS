use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use crate::config::AppConfig;
use crate::language_session::ActiveLanguageSession;
use crate::mod_ext::local_engine::LocalEngineRuntime;
use crate::translation::same_translation_language;

#[derive(Default)]
pub(crate) struct HybridDraftState {
    pub(crate) seq_by_utterance: HashMap<String, u64>,
    pub(crate) emitted_seq_by_utterance: HashMap<String, u64>,
    pub(crate) last_trigger_by_utterance: HashMap<String, Instant>,
    pub(crate) last_text_by_utterance: HashMap<String, String>,
    pub(crate) latest_translation: HashMap<String, String>,
    pub(crate) finalized: HashSet<String>,
}

impl HybridDraftState {
    pub(crate) fn finalize_and_take(
        &mut self,
        primary_id: &str,
        fallback_id: Option<&str>,
    ) -> Option<String> {
        if self.finalized.len() > 128 {
            self.finalized.clear();
        }
        for id in [Some(primary_id), fallback_id].into_iter().flatten() {
            self.finalized.insert(id.to_owned());
            self.seq_by_utterance.remove(id);
            self.emitted_seq_by_utterance.remove(id);
            self.last_trigger_by_utterance.remove(id);
            self.last_text_by_utterance.remove(id);
        }
        let primary_draft = self.latest_translation.remove(primary_id);
        let fallback_draft = fallback_id.and_then(|id| self.latest_translation.remove(id));
        primary_draft.or(fallback_draft)
    }
}

pub(crate) struct HybridDraftEmission {
    pub(crate) utterance_id: String,
    pub(crate) text: String,
    pub(crate) language: Option<String>,
    pub(crate) translation: String,
    pub(crate) target_language: String,
}

impl HybridDraftEmission {
    pub(crate) fn into_live_translation(
        self,
        speaker: Option<crate::models::SpeakerIdentity>,
    ) -> crate::models::LiveTranslation {
        crate::models::LiveTranslation {
            utterance_id: self.utterance_id,
            source_utterance_id: None,
            completed_original: None,
            conversation_preview: None,
            speaker,
            text: self.text,
            language: self.language,
            translation: self.translation,
            target_language: self.target_language,
        }
    }
}

/// Zero-VRAM Multilingual Hybrid Draft Mode (零显存多语种混合极速草稿):
/// during live speech, auto-detect script/language and translate partial transcripts
/// purely on CPU (0 VRAM):
/// - English -> Chinese: OPUS-MT (en->zh, ~26ms)
/// - Japanese/Korean/German/Russian/French/Spanish -> Chinese (and Chinese -> EN/JA):
///   NLLB-200-distilled-600M CT2 INT8 (~60-120ms)
/// When the sentence finishes, the configured cloud LLM (`qwen-mt-flash` / `hy-mt2-lite` / etc.)
/// produces the final polished translation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn maybe_trigger_opus_hybrid_draft(
    engine: Arc<LocalEngineRuntime>,
    hybrid_drafts: Arc<Mutex<HybridDraftState>>,
    config: &Arc<RwLock<AppConfig>>,
    language_session: &Arc<RwLock<ActiveLanguageSession>>,
    source: &'static str,
    utterance_id: &str,
    text: &str,
    language: Option<&str>,
    on_emit: impl FnOnce(HybridDraftEmission) + Send + 'static,
) {
    let trimmed_text = text.trim();
    if trimmed_text.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
        return;
    }
    let detected_src = crate::mod_ext::game_ocr::detect_text_language(trimmed_text, language);
    let target_language = {
        let config = config.read().expect("config lock");
        let resolved = language_session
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
            Some(t)
                if crate::mod_ext::translation::opus_mt_supports_language(&t.target_language) =>
            {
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
    let draft_engine = engine.draft_engine_pref();
    if draft_engine == "opus_mt" {
        let tgt_is_zh = target_language.to_ascii_lowercase().starts_with("zh");
        let src_non_en = detected_src
            .as_deref()
            .is_some_and(|src| !src.eq_ignore_ascii_case("en") && !src.to_ascii_lowercase().starts_with("en-"));
        if !tgt_is_zh || src_non_en {
            return;
        }
    }

    let my_seq = {
        let mut drafts = hybrid_drafts.lock().expect("hybrid drafts lock");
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
        let now = Instant::now();
        if let Some(last) = drafts.last_trigger_by_utterance.get(utterance_id)
            && now.duration_since(*last) < Duration::from_millis(180)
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

    let uid = utterance_id.to_owned();
    let text_owned = text.to_owned();
    let lang_owned = detected_src.or_else(|| language.map(str::to_owned));
    let target_for_req = target_language.clone();
    tokio::spawn(async move {
        let Ok((translated, _elapsed_ms, _model)) = engine
            .translate_local_fast(
                &text_owned,
                lang_owned.as_deref(),
                &target_for_req,
                1,
                &draft_engine,
            )
            .await
        else {
            return;
        };
        if translated.trim().is_empty() {
            return;
        }
        {
            let mut drafts = hybrid_drafts.lock().expect("hybrid drafts lock");
            if drafts.finalized.contains(&uid) {
                return;
            }
            let emitted = drafts
                .emitted_seq_by_utterance
                .get(&uid)
                .copied()
                .unwrap_or(0);
            if my_seq < emitted {
                return;
            }
            drafts.emitted_seq_by_utterance.insert(uid.clone(), my_seq);
            drafts
                .latest_translation
                .insert(uid.clone(), translated.clone());
        }
        on_emit(HybridDraftEmission {
            utterance_id: uid,
            text: text_owned,
            language: lang_owned,
            translation: translated,
            target_language,
        });
    });
}
