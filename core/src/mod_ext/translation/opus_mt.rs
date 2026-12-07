//! Local zero-VRAM fast NMT (OPUS-MT / NLLB-200) backend extracted from `core/src/translation/mod.rs`.

use std::sync::Arc;

use crate::config::TranslationTargetConfig;
use crate::llm::LlmProgress;
use crate::mod_ext::game_ocr::detect_text_language;
use crate::mod_ext::local_engine::LocalEngineRuntime;
use crate::translation::{TranslationError, TranslationResult, error};

pub const OPUS_MT_MODEL_ID: &str = "opus-mt-en-zh-ct2-int8";
pub const NLLB_MT_MODEL_ID: &str = "nllb-200-distilled-600M-ct2-int8";

pub fn opus_mt_only_supports_target(language: &str) -> bool {
    matches!(language, "zh-Hans" | "zh-Hant" | "zh" | "zh-CN")
}

pub fn opus_mt_supports_language(language: &str) -> bool {
    matches!(
        language,
        "zh-Hans"
            | "zh-Hant"
            | "zh"
            | "zh-CN"
            | "yue-Hant"
            | "en"
            | "ja"
            | "ko"
            | "de"
            | "ru"
            | "fr"
            | "es"
            | "it"
            | "pt-BR"
            | "pt-PT"
            | "nl"
            | "pl"
            | "tr"
            | "vi"
            | "th"
            | "id"
            | "ms"
            | "ar"
            | "uk"
            | "cs"
            | "sv"
            | "da"
            | "fi"
            | "hu"
            | "ro"
            | "el"
            | "he"
            | "hi"
            | "fil"
            | "bg"
            | "nb"
    )
}

pub(crate) async fn translate_opus_mt(
    local_engine: Option<&Arc<LocalEngineRuntime>>,
    target_config: &TranslationTargetConfig,
    text: &str,
    source_language: Option<&str>,
    on_progress: Option<&LlmProgress>,
) -> Result<TranslationResult, TranslationError> {
    if !opus_mt_supports_language(&target_config.target_language) {
        return Err(error(
            "translation.invalid_target_language",
            format!(
                "Local fast MT (OPUS-MT / NLLB-200) does not support target language: {}",
                target_config.target_language
            ),
            false,
        ));
    }
    let engine = local_engine.ok_or_else(|| {
        error(
            "translation.local_runtime_unavailable",
            "Local fast MT runtime is unavailable in this process",
            false,
        )
    })?;
    let detected_src = detect_text_language(text, source_language);
    let engine_pref = if target_config.model == NLLB_MT_MODEL_ID {
        "nllb"
    } else if target_config.model == OPUS_MT_MODEL_ID {
        if !opus_mt_only_supports_target(&target_config.target_language) {
            return Err(error(
                "translation.invalid_target_language",
                format!(
                    "OPUS-MT only supports translating English into Chinese (target was {})",
                    target_config.target_language
                ),
                false,
            ));
        }
        "opus_mt"
    } else {
        "auto"
    };
    let (translated, _elapsed_ms, used_model) = engine
        .translate_local_fast(
            text,
            detected_src.as_deref(),
            &target_config.target_language,
            1,
            engine_pref,
        )
        .await?;
    if let Some(progress) = on_progress {
        progress(&translated);
    }
    Ok(TranslationResult {
        text: translated,
        source_language: detected_src.or_else(|| source_language.map(str::to_owned)),
        target_language: target_config.target_language.clone(),
        provider: "opus_mt_local".into(),
        model: used_model.or_else(|| Some(OPUS_MT_MODEL_ID.into())),
    })
}
