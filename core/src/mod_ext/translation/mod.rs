//! VRCS-mod translation backends (OPUS-MT/NLLB-200, HY-MT1.5, Qwen-MT) and prompt previews.

pub(crate) mod hy_mt;
pub(crate) mod opus_mt;
pub(crate) mod qwen_mt;

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::config::{
    ApiProfile, AppConfig, GlossaryEntry, TranslationBackend, TranslationPromptConfig,
    TranslationTargetConfig,
};
use crate::llm::LlmProgress;
use crate::mod_ext::game_ocr::detect_text_language;
use crate::mod_ext::local_engine::LocalEngineRuntime;
use crate::providers::ServiceAdapter;
use crate::translation::{
    RoomTranslationContext, TranslationContextEntry, TranslationError, TranslationResult,
    capture_requires_backend, error,
};

pub(crate) use hy_mt::{
    HY_MT_MODEL_ID, HyMtRuntime, build_prompt as build_hy_mt_prompt,
    supports_language as hy_mt_supports_language,
};
pub(crate) use opus_mt::{OPUS_MT_MODEL_ID, opus_mt_supports_language};

#[derive(Clone)]
pub(crate) struct ModTranslationBackends {
    hy_mt: Arc<HyMtRuntime>,
    local_engine: Arc<LocalEngineRuntime>,
}

impl ModTranslationBackends {
    pub(crate) fn new(
        hy_mt: Arc<HyMtRuntime>,
        local_engine: Arc<LocalEngineRuntime>,
    ) -> Self {
        Self {
            hy_mt,
            local_engine,
        }
    }

    pub(crate) async fn prepare_capture_runtime(
        &self,
        config: &AppConfig,
    ) -> Result<(), TranslationError> {
        if capture_requires_backend(config, TranslationBackend::HyMtLocal) {
            let model_path = self.checked_hy_mt_model_path()?;
            self.hy_mt.ensure_started(&model_path).await?;
        }
        Ok(())
    }

    pub(crate) async fn stop_capture_runtime(&self) -> Result<(), String> {
        self.hy_mt.stop().await
    }

    fn checked_hy_mt_model_path(&self) -> Result<PathBuf, TranslationError> {
        self.local_engine.find_hy_mt_model_path().ok_or_else(|| {
            error(
                "translation.local_model_missing",
                "Tencent HY-MT1.5-1.8B (GGUF Q4_K_M) is not downloaded yet. Download it in Local Models.",
                false,
            )
        })
    }
}

pub(crate) async fn prepare_capture_runtime(
    backends: Option<&Arc<ModTranslationBackends>>,
    config: &AppConfig,
) -> Result<(), TranslationError> {
    if !capture_requires_backend(config, TranslationBackend::HyMtLocal) {
        return Ok(());
    }
    let backends = backends.ok_or_else(|| {
        error(
            "translation.local_runtime_unavailable",
            "Local HY-MT1.5-1.8B runtime is not available in this process",
            false,
        )
    })?;
    backends.prepare_capture_runtime(config).await
}

pub(crate) async fn stop_capture_runtime(
    backends: Option<&Arc<ModTranslationBackends>>,
) -> Result<(), String> {
    if let Some(backends) = backends {
        backends.stop_capture_runtime().await?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn maybe_translate_mod_local(
    backends: Option<&Arc<ModTranslationBackends>>,
    glossary: Option<&Arc<crate::glossary::GlossaryStore>>,
    target_config: &TranslationTargetConfig,
    prompt: &TranslationPromptConfig,
    text: &str,
    source_language: Option<&str>,
    context: &[TranslationContextEntry],
    room_context: Option<&RoomTranslationContext>,
    on_progress: Option<&LlmProgress>,
) -> Option<Result<TranslationResult, TranslationError>> {
    match target_config.backend {
        TranslationBackend::OpusMtLocal => Some(
            opus_mt::translate_opus_mt(
                backends.map(|b| &b.local_engine),
                target_config,
                text,
                source_language,
                on_progress,
            )
            .await,
        ),
        TranslationBackend::HyMtLocal => Some(
            translate_hy_mt(
                backends,
                glossary,
                target_config,
                prompt,
                text,
                source_language,
                context,
                room_context,
                on_progress,
            )
            .await,
        ),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
async fn translate_hy_mt(
    backends: Option<&Arc<ModTranslationBackends>>,
    glossary_store: Option<&Arc<crate::glossary::GlossaryStore>>,
    target_config: &TranslationTargetConfig,
    prompt: &TranslationPromptConfig,
    text: &str,
    source_language: Option<&str>,
    context: &[TranslationContextEntry],
    room_context: Option<&RoomTranslationContext>,
    on_progress: Option<&LlmProgress>,
) -> Result<TranslationResult, TranslationError> {
    if !hy_mt_supports_language(&target_config.target_language) {
        return Err(error(
            "translation.invalid_target_language",
            format!(
                "HY-MT1.5-1.8B does not support target language: {}",
                target_config.target_language
            ),
            false,
        ));
    }
    let backends = backends.ok_or_else(|| {
        error(
            "translation.local_runtime_unavailable",
            "Local HY-MT1.5-1.8B runtime is not available in this process",
            false,
        )
    })?;
    let model_path = backends.checked_hy_mt_model_path()?;
    backends.hy_mt.ensure_started(&model_path).await?;
    let glossary = glossary_store
        .map(|glossary| glossary.entries_for_llm())
        .unwrap_or_else(|| prompt.glossary.clone());
    let detected_src = detect_text_language(text, source_language);
    let translated = backends
        .hy_mt
        .translate(
            text,
            detected_src.as_deref(),
            &target_config.target_language,
            context,
            &glossary,
            room_context,
            on_progress,
        )
        .await?;
    Ok(TranslationResult {
        text: translated,
        source_language: detected_src.or_else(|| source_language.map(str::to_owned)),
        target_language: target_config.target_language.clone(),
        provider: "hy_mt_local".into(),
        model: Some(HY_MT_MODEL_ID.into()),
    })
}

pub(crate) fn is_qwen_mt_adapter(adapter: ServiceAdapter, model: &str) -> bool {
    matches!(adapter, ServiceAdapter::AlibabaChatCompletions) && qwen_mt::is_qwen_mt_model(model)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn translate_qwen_mt(
    http: &reqwest::Client,
    glossary_store: Option<&Arc<crate::glossary::GlossaryStore>>,
    prompt: &TranslationPromptConfig,
    profile: &ApiProfile,
    api_key: &str,
    model: &str,
    text: &str,
    source_language: Option<&str>,
    target: &str,
    on_progress: Option<&LlmProgress>,
) -> Result<TranslationResult, TranslationError> {
    let glossary = glossary_store
        .map(|glossary| glossary.entries_for_llm())
        .unwrap_or_else(|| prompt.glossary.clone());
    qwen_mt::translate(
        http,
        profile,
        api_key,
        model,
        text,
        source_language,
        target,
        &glossary,
        on_progress,
    )
    .await
}

pub(crate) fn prompt_preview(
    backend: TranslationBackend,
    source_language: Option<&str>,
    target: &str,
    context: &[TranslationContextEntry],
    glossary: &[GlossaryEntry],
    room_context: Option<&RoomTranslationContext>,
) -> Option<Value> {
    match backend {
        TranslationBackend::OpusMtLocal => Some(json!({
            "format": "opus_mt",
            "instructions": "Local zero-VRAM fast NMT (OPUS-MT en->zh ~26ms + NLLB-200 multilingual ~60-120ms on pure CPU) does not use LLM system prompts.",
            "prompt": "",
            "context_message_count": 0,
            "context_char_count": 0,
        })),
        TranslationBackend::HyMtLocal => {
            let preview = build_hy_mt_prompt(
                "",
                source_language,
                target,
                context,
                glossary,
                room_context,
            );
            Some(json!({
                "format": "hy_mt",
                "instructions": preview,
                "prompt": preview,
                "context_message_count": context.len().min(4),
                "context_char_count": context
                    .iter()
                    .rev()
                    .take(4)
                    .map(|entry| entry.text.chars().count())
                    .sum::<usize>(),
            }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::config::{ApiProfile, TranslationBackend, TranslationTargetConfig};
    use crate::providers::{ALIBABA_PROVIDER, CAPABILITY_TEXT_TRANSLATION};
    use crate::translation::TranslationService;

    #[test]
    fn supports_ocr_batch_excludes_qwen_mt_and_allows_regular_dashscope_llm() {
        let profile = ApiProfile {
            id: "dashscope-1".into(),
            name: "DashScope".into(),
            provider: ALIBABA_PROVIDER.into(),
            enabled_capabilities: vec![CAPABILITY_TEXT_TRANSLATION.into()],
            ..ApiProfile::default()
        };
        let profiles = [profile];

        let qwen_mt_target = TranslationTargetConfig {
            target_language: "zh-Hans".into(),
            backend: TranslationBackend::Api,
            profile_id: Some("dashscope-1".into()),
            model: "qwen-mt-flash".into(),
            ..TranslationTargetConfig::new("zh-Hans")
        };
        assert!(!TranslationService::supports_ocr_batch(
            &qwen_mt_target,
            &profiles
        ));

        let qwen_plus_target = TranslationTargetConfig {
            target_language: "zh-Hans".into(),
            backend: TranslationBackend::Api,
            profile_id: Some("dashscope-1".into()),
            model: "qwen-plus".into(),
            ..TranslationTargetConfig::new("zh-Hans")
        };
        assert!(TranslationService::supports_ocr_batch(
            &qwen_plus_target,
            &profiles
        ));
    }
}
