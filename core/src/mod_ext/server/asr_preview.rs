//! Real ASR runtime context preview endpoint (`POST /api/mod/asr/context-preview`).
//!
//! Assembles the exact effective context / hotword phrases that `vrcs-core` sends to the
//! selected ASR backend (combining manual per-service context, active glossary terms, and
//! live VRChat/VRCX room terms) so the Recognition settings preview reflects reality.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::asr::AsrContextSource;
use crate::config::AsrConfig;
use crate::mod_ext::config::is_managed_local_asr;
use crate::providers;
use crate::server::{ApiResult, ServiceContext};

#[derive(Debug, Default, Deserialize)]
pub(super) struct AsrContextPreviewRequest {
    backend: String,
    #[serde(default)]
    manual_context: Option<String>,
}

pub(super) async fn preview(
    State(state): State<ServiceContext>,
    Json(payload): Json<AsrContextPreviewRequest>,
) -> ApiResult<Json<Value>> {
    let backend = payload.backend.trim().to_owned();
    if backend.is_empty() || is_managed_local_asr(&backend) {
        return Ok(Json(json!({
            "capability": "unsupported",
            "context_max_chars": null,
            "effective_text": "",
            "live_phrases": [],
            "live_phrases_count": 0,
            "glossary_enabled": false,
        })));
    }

    let (mut preview_asr, glossary_asr_enabled) = {
        let config = state.config.config.read().expect("config lock");
        let mut asr: AsrConfig = config.asr.clone();
        asr.backend = backend.clone();
        if let Some(manual) = payload.manual_context {
            asr.service_settings
                .entry(backend.clone())
                .or_default()
                .context = manual;
        }
        (asr, config.features.glossary && config.glossary.asr_enabled)
    };

    let is_live_phrases = matches!(
        backend.as_str(),
        providers::SERVICE_QWEN_LIVE_TRANSLATE | providers::SERVICE_GEMINI_LIVE_TRANSLATE
    );
    let max_chars = providers::recognition_service(&backend)
        .and_then(|(_, service)| service.context_max_chars);

    if !is_live_phrases && max_chars.is_none() {
        return Ok(Json(json!({
            "capability": "unsupported",
            "context_max_chars": null,
            "effective_text": "",
            "live_phrases": [],
            "live_phrases_count": 0,
            "glossary_enabled": glossary_asr_enabled,
        })));
    }

    // Clamp manual context to service limit if needed before preparing
    if let Some(limit) = max_chars
        && let Some(entry) = preview_asr.service_settings.get_mut(&backend)
        && entry.context.chars().count() > limit
    {
        entry.context = entry.context.chars().take(limit).collect();
    }

    let source = AsrContextSource::new(
        Arc::clone(&state.config.config),
        state.content.room_context.clone(),
        Arc::clone(&state.content.glossary),
        state.integrations.vrcx.clone(),
    );
    let prepared = source.prepare(&preview_asr);

    if is_live_phrases {
        let total = prepared.asr_config.live_translation_phrases.len();
        let sample: Vec<String> = prepared
            .asr_config
            .live_translation_phrases
            .keys()
            .take(60)
            .cloned()
            .collect();
        return Ok(Json(json!({
            "capability": "live_phrases",
            "context_max_chars": null,
            "effective_text": "",
            "live_phrases": sample,
            "live_phrases_count": total,
            "glossary_enabled": glossary_asr_enabled,
        })));
    }

    let mut effective_text = prepared
        .asr_config
        .service_settings
        .get(&backend)
        .map(|s| s.context.clone())
        .unwrap_or_default();
    if let Some(limit) = max_chars && effective_text.chars().count() > limit {
        effective_text = effective_text.chars().take(limit).collect();
    }

    Ok(Json(json!({
        "capability": "prompt_text",
        "context_max_chars": max_chars,
        "effective_text": effective_text,
        "live_phrases": [],
        "live_phrases_count": 0,
        "glossary_enabled": glossary_asr_enabled,
    })))
}
