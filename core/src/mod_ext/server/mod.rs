//! VRCS-mod HTTP routes and health endpoint enrichments extracted from `core/src/server/`.

mod asr_preview;
mod conversations;
mod game_ocr;
mod local_engine;
mod osc_relay;
pub(crate) mod search;
mod speakers;

use std::collections::HashSet;
use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, patch, post, put};

use crate::mod_ext::config::LOCAL_STREAMING_BACKEND;
use crate::models::SpeakerIdentity;
use crate::player_audio::PlayerInfo;
use crate::server::{AppState, HealthContext};

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/osc/relay",
            get(osc_relay::get_relay).put(osc_relay::update_relay),
        )
        .route("/api/local-engine/status", get(local_engine::status))
        .route("/api/local-engine/models", get(local_engine::list_models))
        .route(
            "/api/local-engine/models/{id}/download",
            post(local_engine::download_model),
        )
        .route(
            "/api/local-engine/models/{id}",
            delete(local_engine::delete_model),
        )
        .route(
            "/api/mod/asr/context-preview",
            post(asr_preview::preview),
        )
        .route(
            "/api/speakers",
            get(speakers::list_speakers).post(speakers::create_speaker),
        )
        .route(
            "/api/speakers/settings",
            get(speakers::get_settings).put(speakers::update_settings),
        )
        .route("/api/speakers/merge", post(speakers::merge_speakers))
        .route(
            "/api/speakers/consolidate",
            post(speakers::consolidate_speakers),
        )
        .route(
            "/api/speakers/passerby/clear",
            post(speakers::clear_passerby_speakers),
        )
        .route(
            "/api/speakers/audio/purge",
            post(speakers::purge_cached_audio),
        )
        .route("/api/speakers/worlds", get(speakers::list_worlds))
        .route(
            "/api/speakers/worlds/timeline",
            get(speakers::world_timeline),
        )
        .route(
            "/api/speakers/identify-test",
            post(speakers::identify_test).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route(
            "/api/speakers/subtitles/{subtitle_id}/picker-context",
            get(speakers::subtitle_picker_context),
        )
        .route(
            "/api/speakers/subtitles/{subtitle_id}/assign",
            post(speakers::assign_subtitle),
        )
        .route(
            "/api/speakers/subtitles/{subtitle_id}/mark-world",
            post(speakers::mark_subtitle_world),
        )
        .route(
            "/api/speakers/subtitles/{subtitle_id}/audio",
            get(speakers::subtitle_audio),
        )
        .route(
            "/api/speakers/conversations/{conversation_id}/audio/summary",
            get(speakers::conversation_audio_summary),
        )
        .route(
            "/api/speakers/conversations/{conversation_id}/members",
            get(speakers::conversation_session_members),
        )
        .route(
            "/api/speakers/conversations/{conversation_id}/reassign",
            post(speakers::reassign_conversation_speaker),
        )
        .route(
            "/api/speakers/conversations/{conversation_id}/mark-world",
            post(speakers::mark_conversation_speaker_world),
        )
        .route("/api/game-ocr/status", get(game_ocr::status))
        .route("/api/game-ocr/config", put(game_ocr::update_config))
        .route("/api/game-ocr/start", post(game_ocr::start))
        .route("/api/game-ocr/stop", post(game_ocr::stop))
        .route(
            "/api/game-ocr/preview-capture",
            post(game_ocr::preview_capture),
        )
        .route("/api/game-ocr/scan-once", post(game_ocr::scan_once))
        .route(
            "/api/game-ocr/test-image",
            post(game_ocr::test_image).layer(DefaultBodyLimit::max(24 * 1024 * 1024)),
        )
        .route(
            "/api/speakers/{id}",
            patch(speakers::update_speaker).delete(speakers::delete_speaker),
        )
        .route(
            "/api/speakers/{id}/timeline",
            get(speakers::speaker_timeline),
        )
        .route(
            "/api/mod/conversations/meta",
            get(conversations::conversations_meta),
        )
        .route(
            "/api/mod/conversations/settings",
            get(conversations::get_conversation_settings)
                .put(conversations::update_conversation_settings),
        )
        .route(
            "/api/mod/conversations/new",
            post(conversations::create_manual_conversation),
        )
        .route(
            "/api/mod/conversations/prepare-capture-start",
            post(conversations::prepare_capture_start),
        )
        .route(
            "/api/mod/conversations/{id}/pin",
            put(conversations::set_conversation_pin),
        )
        .route(
            "/api/mod/conversations/{id}/timeline",
            get(conversations::conversation_timeline),
        )
        .route(
            "/api/mod/conversations/{id}/segments/generate",
            post(conversations::generate_segments),
        )
        .route(
            "/api/mod/conversations/{id}/summary",
            get(conversations::get_summary),
        )
        .route(
            "/api/mod/conversations/{id}/summary/generate",
            post(conversations::generate_summary),
        )
        .route(
            "/api/mod/conversations/{id}/audio-retention",
            get(conversations::audio_retention),
        )
        .route(
            "/api/mod/subtitles/{id}/audio-keep",
            put(conversations::set_subtitle_audio_keep),
        )
}

pub(crate) fn mod_asr_health(state: &HealthContext) -> Option<(&'static str, Option<String>)> {
    let local_streaming = {
        let config = state.config.config.read().expect("config lock");
        config.asr.backend == LOCAL_STREAMING_BACKEND
    };
    if !local_streaming {
        return None;
    }
    if state.capture.mod_ext.local_engine.is_runtime_available() {
        Some(("ready", None))
    } else {
        Some(("error", Some("Local streaming engine unavailable".into())))
    }
}

pub(crate) fn enrich_health_players(state: &HealthContext, network_players: &mut Vec<PlayerInfo>) {
    // 当 VRCX-0 API 已连接并上报当前房间成员时，把同房间玩家补全进 `network_players`，
    // 让用户在普通系统音频模式下也能在首页「当前世界」看到真实房间玩家并直接选择/配置！
    let Some(vrcx_room) = state.integrations.vrcx.room_snapshot() else {
        return;
    };
    let mut seen_uids: HashSet<String> = network_players
        .iter()
        .filter_map(|p| p.speaker.user_id.clone())
        .collect();
    let mut seen_names: HashSet<String> = network_players
        .iter()
        .filter_map(|p| p.speaker.display_name.as_ref().map(|n| n.to_lowercase()))
        .collect();
    let mut next_index = network_players
        .iter()
        .map(|p| p.speaker.index + 1)
        .max()
        .unwrap_or(0);
    for member in vrcx_room.members {
        if member.is_self {
            continue;
        }
        let uid = member.user_id.trim().to_owned();
        let name = member.display_name.trim().to_owned();
        if name.is_empty() && uid.is_empty() {
            continue;
        }
        if !uid.is_empty() && seen_uids.contains(&uid) {
            continue;
        }
        if !name.is_empty() && seen_names.contains(&name.to_lowercase()) {
            continue;
        }
        let id = if !uid.is_empty() {
            format!("vrc:{uid}")
        } else {
            format!("vrcx:{}", name.to_lowercase())
        };
        if !uid.is_empty() {
            seen_uids.insert(uid.clone());
        }
        if !name.is_empty() {
            seen_names.insert(name.to_lowercase());
        }
        network_players.push(PlayerInfo {
            speaker: SpeakerIdentity {
                id,
                index: next_index,
                display_name: (!name.is_empty()).then_some(name),
                user_id: (!uid.is_empty()).then_some(uid),
            },
            selected: true,
            active: true,
            distance_m: None,
        });
        next_index += 1;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    #[tokio::test]
    async fn mod_ext_routes_are_mounted_behind_auth_and_respond_end_to_end() {
        let directory = tempfile::tempdir().unwrap();
        let config_path = directory.path().join("config.json");
        let mut config = crate::config::AppConfig::default();
        config.audio.output.mode = "disabled".into();
        config.audio.microphone.mode = "disabled".into();
        crate::config::save_config(&config_path, &config).unwrap();

        let token = "phase2-mod-ext-token";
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

        // Auth middleware must still protect merged mod routes.
        let unauth = client
            .get(format!("{base}/api/osc/relay"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

        // OSC relay endpoint moved out of server/osc.rs.
        let relay: Value = client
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
        assert!(relay.get("settings").is_some());
        assert!(relay.get("world_audio_running").is_some());

        // Local engine, speakers, and game OCR status endpoints.
        for path in [
            "/api/local-engine/status",
            "/api/speakers",
            "/api/game-ocr/status",
        ] {
            let resp = client
                .get(format!("{base}{path}"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), reqwest::StatusCode::OK, "failed GET {path}");
        }

        // Filtered subtitle search works without q when filter is set, and rejects invalid source.
        let search_ok = client
            .get(format!("{base}/api/subtitles/search?source=game_ocr"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(search_ok.status(), reqwest::StatusCode::OK);

        let search_bad = client
            .get(format!("{base}/api/subtitles/search?source=invalid"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(
            search_bad.status(),
            reqwest::StatusCode::UNPROCESSABLE_ENTITY
        );
        let err_body: Value = search_bad.json().await.unwrap();
        assert_eq!(err_body["code"], "subtitles.search.invalid_source");

        // Mod translation prompt preview endpoints (opus_mt_local & hy_mt_local).
        for (backend, expected_format) in [("opus_mt_local", "opus_mt"), ("hy_mt_local", "hy_mt")] {
            let resp: Value = client
                .post(format!("{base}/api/translations/prompt-preview"))
                .bearer_auth(token)
                .json(&json!({
                    "prompt": crate::config::TranslationPromptConfig::default(),
                    "target_language": "zh-Hans",
                    "backend": backend,
                }))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(resp["format"], expected_format);
        }

        handle.shutdown().await.unwrap();
    }
}
