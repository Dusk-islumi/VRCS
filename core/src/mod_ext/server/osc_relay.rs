//! OSC relay settings endpoints extracted from `core/src/server/osc.rs`.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::mod_ext::capture as mod_capture;
use crate::server::{ApiResult, CaptureContext, api_error};

pub(super) async fn get_relay(State(state): State<CaptureContext>) -> ApiResult<Json<Value>> {
    let settings = state.integrations.osc.relay();
    let payload = relay_status_payload(&state, settings).await;
    Ok(Json(payload))
}

pub(super) async fn update_relay(
    State(state): State<CaptureContext>,
    Json(incoming): Json<crate::osc::OscRelaySettings>,
) -> ApiResult<Json<Value>> {
    let saved = {
        let db = state.content.db.lock().map_err(|_| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db.lock_poisoned",
                "Database lock poisoned",
            )
        })?;
        db.save_osc_relay_settings(&incoming).map_err(|err| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "osc.relay_save_failed",
                err.to_string(),
            )
        })?
    };
    state.integrations.osc.update_relay(saved.clone());
    mod_capture::sync_dual_world_audio_pipeline(&state).await;
    let payload = relay_status_payload(&state, saved).await;
    Ok(Json(payload))
}

async fn relay_status_payload(
    state: &CaptureContext,
    settings: crate::osc::OscRelaySettings,
) -> Value {
    let effective =
        crate::config::apply_feature_gates(&state.config.config.read().expect("config lock"));
    let world_audio_running = mod_capture::world_audio_running(state).await;
    let osc_status = state.integrations.osc.status();
    let unitext_status = state.integrations.unitext.status();
    json!({
        "settings": settings,
        "osc_enabled": effective.osc.enabled,
        "osc_status": osc_status,
        "output_mode": effective.audio.output.mode,
        "world_audio_running": world_audio_running,
        "unitext_status": unitext_status,
        "unitext_include_speaker": effective.unitext.include_speaker,
    })
}
