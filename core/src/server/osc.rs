use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{ApiResult, CaptureContext, IntegrationState, api_error};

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
    super::capture::sync_dual_world_audio_pipeline(&state).await;
    let payload = relay_status_payload(&state, saved).await;
    Ok(Json(payload))
}

async fn relay_status_payload(
    state: &CaptureContext,
    settings: crate::osc::OscRelaySettings,
) -> Value {
    let effective = crate::config::apply_feature_gates(&state.config.config.read().expect("config lock"));
    let world_audio_running = super::capture::world_audio_running(state).await;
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

pub(super) async fn test_message(State(state): State<IntegrationState>) -> ApiResult<Json<Value>> {
    state.osc.queue_test().map_err(|code| {
        let (status, detail) = match code {
            "osc.disabled" => (StatusCode::CONFLICT, "OSC chatbox output is disabled"),
            "osc.blocked_vrchat_muted" => (
                StatusCode::CONFLICT,
                "OSC chatbox output is blocked because VRChat is muted",
            ),
            "osc.blocked_mute_unknown" => (
                StatusCode::CONFLICT,
                "OSC chatbox output is blocked until the VRChat mute state is known",
            ),
            _ => (StatusCode::SERVICE_UNAVAILABLE, "OSC chatbox queue is full"),
        };
        api_error(status, code, detail)
    })?;
    Ok(Json(json!({ "queued": true })))
}

pub(super) async fn test_unitext(State(state): State<IntegrationState>) -> ApiResult<Json<Value>> {
    state.unitext.queue_test().map_err(map_unitext_error)?;
    Ok(Json(json!({ "queued": true })))
}

pub(super) async fn clear_unitext(State(state): State<IntegrationState>) -> ApiResult<Json<Value>> {
    state.unitext.clear().map_err(map_unitext_error)?;
    Ok(Json(json!({ "cleared": true })))
}

fn map_unitext_error(code: &'static str) -> (StatusCode, Json<Value>) {
    let (status, detail) = match code {
        "unitext.disabled" => (StatusCode::CONFLICT, "UniText prop output is disabled"),
        "unitext.not_detected" => (
            StatusCode::CONFLICT,
            "UniText avatar parameters have not been detected yet",
        ),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            "UniText command queue is full",
        ),
    };
    api_error(status, code, detail)
}
