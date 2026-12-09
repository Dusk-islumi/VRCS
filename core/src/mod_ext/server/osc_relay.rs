//! OSC relay settings endpoints extracted from `core/src/server/osc.rs`.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::mod_ext::capture as mod_capture;
use crate::server::{ApiResult, CaptureContext, api_error, db_call};

pub(super) async fn get_relay(State(state): State<CaptureContext>) -> ApiResult<Json<Value>> {
    let settings = state.integrations.osc.relay();
    let payload = relay_status_payload(&state, settings).await;
    Ok(Json(payload))
}

pub(super) async fn update_relay(
    State(state): State<CaptureContext>,
    Json(incoming): Json<crate::osc::OscRelaySettings>,
) -> ApiResult<Json<Value>> {
    let previous = state.integrations.osc.relay();
    let saved = db_call(Arc::clone(&state.content.db), move |db| {
        db.save_osc_relay_settings(&incoming)
    })
    .await
    .map_err(|err| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "osc.relay_save_failed",
            err.to_string(),
        )
    })?;
    state.integrations.osc.update_relay(saved.clone());
    if previous.dual_world_audio_enabled != saved.dual_world_audio_enabled {
        mod_capture::sync_dual_world_audio_pipeline(&state).await;
    }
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

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    #[tokio::test]
    async fn put_and_get_osc_relay_persists_unitext_routing_via_spawn_blocking() {
        let directory = tempfile::tempdir().unwrap();
        let config_path = directory.path().join("config.json");
        let mut config = crate::config::AppConfig::default();
        config.audio.output.mode = "disabled".into();
        config.audio.microphone.mode = "disabled".into();
        crate::config::save_config(&config_path, &config).unwrap();

        let token = "osc-relay-unitext-token";
        let handle = crate::start_inner_with_vad_preparation(
            crate::CoreOptions {
                config_path,
                host: Some("127.0.0.1".into()),
                port: Some(0),
                session_token: Some(token.into()),
                vad_model_path: None,
                asr_model_dir: Some(directory.path().join("models")),
            },
            false,
            |_, _| async { Ok(()) },
        )
        .await
        .unwrap();

        let base = format!("http://{}", handle.address());
        let client = crate::http_client();

        let updated: Value = client
            .put(format!("{base}/api/osc/relay"))
            .bearer_auth(token)
            .json(&json!({
                "enabled": true,
                "include_game_ocr": true,
                "include_world_audio": true,
                "include_player_voices": false,
                "unitext": {
                    "include_manual": false,
                    "include_osc_inbound": false,
                    "include_microphone": false,
                    "include_world_audio": true,
                    "include_game_ocr": true,
                    "include_player_voices": true,
                    "skip_untranslated": true,
                    "filter_vrc_players_by_voiceprint": true,
                    "hybrid_streaming": false
                }
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();

        assert!(updated.get("world_audio_running").is_some());
        assert_eq!(updated["settings"]["enabled"], true);
        assert_eq!(updated["settings"]["unitext"]["include_manual"], false);
        assert_eq!(updated["settings"]["unitext"]["skip_untranslated"], true);
        assert_eq!(updated["settings"]["unitext"]["hybrid_streaming"], false);

        let fetched: Value = client
            .get(format!("{base}/api/osc/relay"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(fetched["settings"], updated["settings"]);
        assert!(fetched.get("world_audio_running").is_some());

        handle.shutdown().await.unwrap();
    }
}
