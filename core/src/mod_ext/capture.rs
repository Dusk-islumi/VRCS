//! VRCS-mod capture extensions extracted from `core/src/server/capture.rs`:
//! local streaming ASR validation, independent Chinese-capable microphone ASR
//! selection/hot-reload, ModPipelineHooks wiring, and Scheme 1 dual-path gated
//! world audio pipeline lifecycle.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::http::StatusCode;

use crate::config::{AppConfig, AsrConfig};
use crate::mod_ext::config::LOCAL_STREAMING_BACKEND;
use crate::mod_ext::pipeline::ModPipelineHooks;
use crate::server::capture::{
    CaptureReloadPlan, effective_asr_config, pipeline_dependencies, start_pipelines, stop_pipelines,
};
use crate::server::{ApiResult, CaptureContext, api_error};

pub(crate) fn asr_local_streaming_changed(current: &AsrConfig, candidate: &AsrConfig) -> bool {
    (current.backend == LOCAL_STREAMING_BACKEND || candidate.backend == LOCAL_STREAMING_BACKEND)
        && current.local_streaming != candidate.local_streaming
}

pub(crate) async fn validate_local_streaming_capture(
    state: &CaptureContext,
    config: &AppConfig,
) -> ApiResult<()> {
    let engine = config.asr.local_streaming.engine.clone();
    let installed = state
        .capture
        .mod_ext
        .local_engine
        .is_model_installed(&engine)
        .await
        .map_err(|detail| {
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "local_engine.unavailable",
                detail,
            )
        })?;
    if !installed {
        return Err(api_error(
            StatusCode::CONFLICT,
            "asr.local_streaming.not_installed",
            format!(
                "The selected local streaming ASR model ({engine}) is not installed. Download it first in Recognition settings."
            ),
        ));
    }
    Ok(())
}

pub(crate) async fn validate_microphone_override_model(
    state: &CaptureContext,
    config: &AppConfig,
) -> ApiResult<()> {
    if config.audio.microphone.mode == "disabled" {
        return Ok(());
    }
    let settings = state
        .content
        .db
        .lock()
        .ok()
        .and_then(|db| db.speaker_settings().ok());
    if let Some(mic_override) = settings
        .as_ref()
        .and_then(|s| s.microphone_asr.as_ref())
    {
        if mic_override.backend == LOCAL_STREAMING_BACKEND {
            let installed = state
                .capture
                .mod_ext
                .local_engine
                .is_model_installed(&mic_override.local_streaming.engine)
                .await
                .map_err(|detail| {
                    api_error(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "local_engine.unavailable",
                        detail,
                    )
                })?;
            if !installed {
                return Err(api_error(
                    StatusCode::CONFLICT,
                    "asr.local_streaming.not_installed",
                    format!(
                        "The selected microphone ASR model ({}) is not installed. Download it first in Recognition settings.",
                        mic_override.local_streaming.engine
                    ),
                ));
            }
        }
        return Ok(());
    }
    let mic_engine = settings
        .map(|s| s.microphone_asr_engine)
        .unwrap_or_else(|| "auto_chinese".into());
    if matches!(
        mic_engine.as_str(),
        "funasr_nano" | "sensevoice_small" | "moonshine_v2_medium"
    ) {
        let installed = state
            .capture
            .mod_ext
            .local_engine
            .is_model_installed(&mic_engine)
            .await
            .map_err(|detail| {
                api_error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "local_engine.unavailable",
                    detail,
                )
            })?;
        if !installed {
            return Err(api_error(
                StatusCode::CONFLICT,
                "asr.local_streaming.not_installed",
                format!(
                    "The selected microphone ASR model ({mic_engine}) is not installed. Download it first in Recognition settings."
                ),
            ));
        }
    }
    Ok(())
}

pub(crate) fn is_non_chinese_asr(asr: &AsrConfig) -> bool {
    let langs = if !asr.preferred_languages.is_empty() {
        &asr.preferred_languages
    } else {
        &asr.microphone_languages
    };
    let has_chinese = langs.iter().any(|lang| {
        let lower = lang.trim().to_ascii_lowercase();
        lower.starts_with("zh")
    });
    if asr.backend == LOCAL_STREAMING_BACKEND {
        matches!(
            asr.local_streaming.engine.as_str(),
            "parakeet_tdt_en"
                | "parakeet_tdt_v3_eu"
                | "moonshine_v2_small_en"
                | "moonshine_v2_small_ja"
        ) || (asr.local_streaming.engine == "moonshine_v2_medium" && !has_chinese)
    } else {
        if langs.is_empty() {
            return false;
        }
        !langs.iter().any(|lang| {
            let lower = lang.trim().to_ascii_lowercase();
            lower.is_empty() || lower == "auto" || lower.starts_with("zh")
        })
    }
}

pub(crate) async fn effective_asr_config_for_capture(
    state: &CaptureContext,
    config: &AppConfig,
    source: &str,
) -> AsrConfig {
    let mut asr = effective_asr_config(config, source);
    if source != "microphone" {
        return asr;
    }
    let settings = state
        .content
        .db
        .lock()
        .ok()
        .and_then(|db| db.speaker_settings().ok());
    if let Some(mic_override) = settings.as_ref().and_then(|s| s.microphone_asr.clone()) {
        tracing::info!(
            speaker_backend = %asr.backend,
            mic_backend = %mic_override.backend,
            mic_engine = %mic_override.local_streaming.engine,
            "Using independent ASR configuration for microphone track"
        );
        asr.backend = mic_override.backend;
        asr.active_profile_id = mic_override.active_profile_id;
        asr.service_settings = mic_override.service_settings;
        asr.managed_qwen = mic_override.managed_qwen;
        asr.local_streaming = mic_override.local_streaming;
        asr.preferred_languages = asr.microphone_languages.clone();
        asr.live_translation_target = if crate::providers::is_live_translation(&asr.backend) {
            config
                .translation
                .microphone_targets
                .first()
                .map(|target| target.target_language.clone())
        } else {
            None
        };
        return asr;
    }
    let mic_engine = settings
        .map(|s| s.microphone_asr_engine)
        .unwrap_or_else(|| "auto_chinese".into());
    if mic_engine == "follow" {
        return asr;
    }
    let chosen: Option<&str> = match mic_engine.as_str() {
        "auto_chinese" => {
            if !is_non_chinese_asr(&asr) {
                None
            } else if state
                .capture
                .mod_ext
                .local_engine
                .is_model_installed("funasr_nano")
                .await
                .unwrap_or(false)
            {
                Some("funasr_nano")
            } else if state
                .capture
                .mod_ext
                .local_engine
                .is_model_installed("sensevoice_small")
                .await
                .unwrap_or(false)
            {
                Some("sensevoice_small")
            } else {
                None
            }
        }
        "funasr_nano" => Some("funasr_nano"),
        "sensevoice_small" => Some("sensevoice_small"),
        "moonshine_v2_medium" => Some("moonshine_v2_medium"),
        _ => None,
    };
    if let Some(engine) = chosen {
        tracing::info!(
            speaker_backend = %asr.backend,
            speaker_engine = %asr.local_streaming.engine,
            mic_engine = engine,
            mode = %mic_engine,
            "Using independent local Chinese-capable ASR model for microphone track"
        );
        asr.backend = LOCAL_STREAMING_BACKEND.to_owned();
        asr.local_streaming.engine = engine.to_owned();
        let target_langs = if engine == "moonshine_v2_medium" {
            vec!["zh".to_owned()]
        } else {
            Vec::new()
        };
        asr.preferred_languages = target_langs.clone();
        asr.microphone_languages = target_langs;
    }
    asr
}

pub(crate) fn build_mod_pipeline_hooks(state: &CaptureContext) -> ModPipelineHooks {
    let recordings_dir = state
        .config
        .config_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("recordings");
    ModPipelineHooks::default()
        .with_local_engine(Arc::clone(&state.capture.mod_ext.local_engine))
        .with_vrcx(state.integrations.vrcx.clone())
        .with_recordings_dir(recordings_dir)
        .with_race_arbiter(state.capture.mod_ext.game_ocr.arbiter())
}

pub(crate) async fn reload_microphone_pipeline(state: &CaptureContext) -> ApiResult<()> {
    let _control = state.capture.capture_control.lock().await;
    if !state.capture.capture_requested.load(Ordering::SeqCst) {
        return Ok(());
    }
    let global = state.config.config.read().expect("config lock").clone();
    let config = state
        .config
        .language_session
        .read()
        .expect("language session lock")
        .apply_to(&global);
    if config.audio.microphone.mode == "disabled" {
        return Ok(());
    }
    let plan = CaptureReloadPlan::microphone_only();
    stop_pipelines(state, plan).await;
    start_pipelines(state, &config, plan).await
}

pub(crate) async fn start_dual_world_audio_pipeline(
    state: &CaptureContext,
    config: &AppConfig,
    asr: AsrConfig,
) {
    let mut world = state.capture.mod_ext.world_audio_pipeline.lock().await;
    if world.running() {
        return;
    }
    let deps = pipeline_dependencies(state)
        .with_world_audio_gate(Arc::clone(&state.capture.mod_ext.player_voice_gate), true);
    let threshold = Some(config.audio.output.trigger_threshold_dbfs);
    let vrchat_attempt = world
        .start(
            config.audio.sample_rate,
            None,
            None,
            Some("VRChat.exe"),
            threshold,
            &config.vad,
            asr.clone(),
            deps.clone(),
        )
        .await;
    match vrchat_attempt {
        Ok(device) => {
            tracing::info!(
                device = %device.name,
                "Started dual-path gated world audio pipeline (VRChat process audio)"
            );
        }
        Err(first_err) => {
            tracing::info!(
                %first_err,
                "VRChat process audio unavailable for dual-path world audio; falling back to default system loopback"
            );
            if let Err(fallback_err) = world
                .start(
                    config.audio.sample_rate,
                    None,
                    None,
                    None,
                    threshold,
                    &config.vad,
                    asr,
                    deps,
                )
                .await
            {
                tracing::warn!(
                    %fallback_err,
                    "Dual-path gated world audio pipeline could not start"
                );
            }
        }
    }
}

pub(crate) async fn sync_dual_world_audio_pipeline(state: &CaptureContext) {
    let _control = state.capture.capture_control.lock().await;
    if !state.capture.capture_requested.load(Ordering::SeqCst) {
        state
            .capture
            .mod_ext
            .world_audio_pipeline
            .lock()
            .await
            .stop()
            .await;
        return;
    }
    let global = state.config.config.read().expect("config lock").clone();
    let config = state
        .config
        .language_session
        .read()
        .expect("language session lock")
        .apply_to(&global);
    let should_run = config.audio.output.mode == "vrchat_players"
        && state.integrations.osc.relay().dual_world_audio_enabled
        && state.capture.speaker_pipeline.lock().await.running();
    let is_running = state
        .capture
        .mod_ext
        .world_audio_pipeline
        .lock()
        .await
        .running();
    if should_run && !is_running {
        let asr = effective_asr_config(&config, "speaker");
        start_dual_world_audio_pipeline(state, &config, asr).await;
    } else if !should_run && is_running {
        state
            .capture
            .mod_ext
            .world_audio_pipeline
            .lock()
            .await
            .stop()
            .await;
    }
}

pub(crate) async fn world_audio_running(state: &CaptureContext) -> bool {
    state
        .capture
        .mod_ext
        .world_audio_pipeline
        .lock()
        .await
        .running()
}

#[cfg(test)]
mod tests {
    use crate::config::AsrConfig;
    use crate::mod_ext::config::LOCAL_STREAMING_BACKEND;
    use crate::providers::SERVICE_OPENAI_REALTIME;

    use super::is_non_chinese_asr;

    #[test]
    fn detects_non_chinese_asr_configs_for_independent_mic_fallback() {
        let mut asr = AsrConfig::default();
        asr.backend = LOCAL_STREAMING_BACKEND.into();
        asr.local_streaming.engine = "parakeet_tdt_en".into();
        assert!(is_non_chinese_asr(&asr));

        asr.local_streaming.engine = "moonshine_v2_small_ja".into();
        assert!(is_non_chinese_asr(&asr));

        asr.local_streaming.engine = "funasr_nano".into();
        assert!(!is_non_chinese_asr(&asr));

        asr.local_streaming.engine = "sensevoice_small".into();
        assert!(!is_non_chinese_asr(&asr));

        asr.local_streaming.engine = "moonshine_v2_medium".into();
        asr.speaker_languages = vec!["en".into()];
        asr.microphone_languages = vec!["en".into()];
        assert!(is_non_chinese_asr(&asr.for_source("microphone")));
        asr.microphone_languages = vec!["zh".into()];
        assert!(!is_non_chinese_asr(&asr.for_source("microphone")));

        asr.backend = SERVICE_OPENAI_REALTIME.into();
        asr.speaker_languages = vec!["en".into()];
        asr.microphone_languages = Vec::new();
        assert!(!is_non_chinese_asr(&asr.for_source("microphone")));
        asr.microphone_languages = vec!["en".into()];
        assert!(is_non_chinese_asr(&asr.for_source("microphone")));
        asr.microphone_languages = vec!["ja".into(), "zh".into()];
        assert!(!is_non_chinese_asr(&asr.for_source("microphone")));
        asr.microphone_languages = vec!["ja".into(), "en".into()];
        assert!(is_non_chinese_asr(&asr.for_source("microphone")));
    }
}
