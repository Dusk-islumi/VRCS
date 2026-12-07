//! VRCS-mod configuration validation helpers extracted from `core/src/config/validation.rs`.

use crate::config::{TranslationBackend, TranslationTargetConfig};
use crate::mod_ext::config::{LocalStreamingAsrConfig, is_supported_local_streaming_engine};
use crate::mod_ext::translation::{
    HY_MT_MODEL_ID, NLLB_MT_MODEL_ID, OPUS_MT_MODEL_ID, hy_mt_supports_language,
    opus_mt_only_supports_target, opus_mt_supports_language,
};

pub(crate) fn validate_mod_model_defaults(
    backend: TranslationBackend,
    profile_id: Option<&str>,
    model: &str,
) -> Result<(), String> {
    if backend == TranslationBackend::OpusMtLocal {
        if profile_id.is_some() {
            return Err(
                "model_defaults.translation cannot select an API profile for local OPUS-MT translation"
                    .into(),
            );
        }
        if model != OPUS_MT_MODEL_ID && model != NLLB_MT_MODEL_ID {
            return Err(format!(
                "model_defaults.translation.model must be {OPUS_MT_MODEL_ID} or {NLLB_MT_MODEL_ID}"
            ));
        }
    }
    if backend == TranslationBackend::HyMtLocal {
        if profile_id.is_some() {
            return Err(
                "model_defaults.translation cannot select an API profile for local HY-MT1.5 translation"
                    .into(),
            );
        }
        if model != HY_MT_MODEL_ID {
            return Err(format!(
                "model_defaults.translation.model must be {HY_MT_MODEL_ID}"
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate_local_streaming_asr(config: &LocalStreamingAsrConfig) -> Result<(), String> {
    if !is_supported_local_streaming_engine(&config.engine) {
        return Err(format!(
            "Unsupported local streaming ASR engine: {}",
            config.engine
        ));
    }
    if !(1..=32).contains(&config.threads) {
        return Err("Local streaming ASR threads must be between 1 and 32".into());
    }
    Ok(())
}

/// Validates VRCS-mod local translation targets (`OpusMtLocal` / `HyMtLocal`).
/// Returns `Ok(true)` when the target was handled as a mod backend, or `Ok(false)` otherwise.
pub(crate) fn validate_mod_translation_target(
    target: &TranslationTargetConfig,
) -> Result<bool, String> {
    if target.backend == TranslationBackend::OpusMtLocal {
        if target.profile_id.is_some() {
            return Err(format!(
                "A local OPUS-MT translation binding cannot select an API profile for {}",
                target.target_language
            ));
        }
        if target.model != OPUS_MT_MODEL_ID && target.model != NLLB_MT_MODEL_ID {
            return Err(format!(
                "The local fast translation model must be {OPUS_MT_MODEL_ID} or {NLLB_MT_MODEL_ID}"
            ));
        }
        if target.thinking_enabled || target.reasoning_control.is_some() {
            return Err("Local OPUS-MT translation does not support reasoning controls".into());
        }
        let supported = if target.model == OPUS_MT_MODEL_ID {
            opus_mt_only_supports_target(&target.target_language)
        } else {
            opus_mt_supports_language(&target.target_language)
        };
        if !supported {
            return Err(format!(
                "Local fast MT ({}) does not support target language: {}",
                target.model, target.target_language
            ));
        }
        return Ok(true);
    }
    if target.backend == TranslationBackend::HyMtLocal {
        if target.profile_id.is_some() {
            return Err(format!(
                "A local HY-MT1.5 translation binding cannot select an API profile for {}",
                target.target_language
            ));
        }
        if target.model != HY_MT_MODEL_ID {
            return Err(format!(
                "The local HY-MT1.5 translation model must be {HY_MT_MODEL_ID}"
            ));
        }
        if target.thinking_enabled || target.reasoning_control.is_some() {
            return Err("Local HY-MT1.5 translation does not support reasoning controls".into());
        }
        if !hy_mt_supports_language(&target.target_language) {
            return Err(format!(
                "HY-MT1.5-1.8B does not support target language: {}",
                target.target_language
            ));
        }
        return Ok(true);
    }
    Ok(false)
}

pub(crate) fn expected_mod_local_model(
    backend: TranslationBackend,
    requested_model: &str,
) -> Option<&'static str> {
    match backend {
        TranslationBackend::OpusMtLocal => {
            if requested_model == NLLB_MT_MODEL_ID {
                Some(NLLB_MT_MODEL_ID)
            } else {
                Some(OPUS_MT_MODEL_ID)
            }
        }
        TranslationBackend::HyMtLocal => Some(HY_MT_MODEL_ID),
        _ => None,
    }
}
