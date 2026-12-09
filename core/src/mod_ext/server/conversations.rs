//! VRCS-mod conversation metadata, overview summary (D09), audio retention (D05),
//! and VRChat room-based capture-start rotation (D10) REST API endpoints.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::conversation_titles;
use crate::db::conversations::publish_catalog;
use crate::mod_ext::db::ModConversationSettings;
use crate::mod_ext::db::conversations::{
    ConversationSummaryRecord, ManualConversationOutcome, SegmentsPrepareOutcome,
    SummaryPrepareOutcome, VrchatRoomSyncOutcome,
};
use crate::mod_ext::db::subtitles::AudioKeepError;
use crate::mod_ext::room_format::detect_current_vrchat_room;
use crate::mod_ext::segments;
use crate::mod_ext::summary;
use crate::server::{
    ApiResult, CaptureContext, ServiceContext, api_domain_error, api_error, db_call,
};

#[derive(Debug, Deserialize)]
pub(super) struct AudioKeepRequest {
    kept: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct PinConversationRequest {
    pinned: bool,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct GenerateSegmentsRequest {
    #[serde(default = "default_force_true")]
    force: bool,
}

fn default_force_true() -> bool {
    true
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct PrepareCaptureStartRequest {
    #[serde(default)]
    #[allow(dead_code)]
    fallback_behavior: Option<String>,
}

fn valid_public_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn validate_conversation_id(value: &str) -> ApiResult<()> {
    if valid_public_id(value) {
        Ok(())
    } else {
        Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "conversations.invalid_id",
            "Conversation id must be an ASCII identifier of 1 to 64 characters",
        ))
    }
}

fn conversation_not_found() -> (StatusCode, Json<Value>) {
    api_error(
        StatusCode::NOT_FOUND,
        "conversations.not_found",
        "Conversation was not found",
    )
}

fn summary_payload(
    record: ConversationSummaryRecord,
    configured: bool,
    auto_generate_summary: bool,
) -> Value {
    json!({
        "conversation_id": record.conversation_id,
        "summary_text": record.summary_text,
        "summary_status": record.summary_status,
        "summary_error": record.summary_error,
        "summary_updated_at": record.summary_updated_at,
        "configured": configured,
        "auto_generate_summary": auto_generate_summary,
    })
}

/// `GET /api/mod/conversations/meta`
pub(super) async fn conversations_meta(
    State(state): State<ServiceContext>,
) -> ApiResult<Json<Value>> {
    let config = state.config.config.read().expect("config lock").clone();
    let summary_configured = summary::is_configured(&config);
    let (items, settings, mod_settings) = state
        .content
        .db_read_call(|db| {
            let items = db.all_conversations_mod_meta()?;
            let settings = db.speaker_settings()?;
            let mod_settings = db.mod_conversation_settings()?;
            Ok((items, settings, mod_settings))
        })
        .await
        .map_err(|error| api_domain_error(error, "mod.conversations_meta_failed"))?;
    let segments_configured = segments::is_configured(&config, &mod_settings);
    let effective_auto_new =
        settings.auto_new_conversation && mod_settings.title_display_mode == "world";

    Ok(Json(json!({
        "items": items,
        "summary_configured": summary_configured,
        "segments_configured": segments_configured,
        "auto_generate_summary": settings.auto_generate_summary,
        "auto_new_conversation": effective_auto_new,
        "title_display_mode": mod_settings.title_display_mode,
    })))
}

/// `GET /api/mod/conversations/settings`
pub(super) async fn get_conversation_settings(
    State(state): State<ServiceContext>,
) -> ApiResult<Json<Value>> {
    let settings = state
        .content
        .db_read_call(|db| db.mod_conversation_settings())
        .await
        .map_err(|error| api_domain_error(error, "mod.conversation_settings_read_failed"))?;
    Ok(Json(json!(settings)))
}

/// `PUT /api/mod/conversations/settings`
pub(super) async fn update_conversation_settings(
    State(state): State<CaptureContext>,
    Json(payload): Json<ModConversationSettings>,
) -> ApiResult<Json<Value>> {
    let saved = db_call(Arc::clone(&state.content.db), move |db| {
        db.save_mod_conversation_settings(payload)
    })
    .await
    .map_err(|error| api_domain_error(error, "mod.conversation_settings_save_failed"))?;
    state
        .capture
        .mod_ext
        .local_engine
        .set_draft_engine_pref(&saved.local_draft_engine);
    Ok(Json(json!(saved)))
}

/// `PUT /api/mod/conversations/{id}/pin`
pub(super) async fn set_conversation_pin(
    State(state): State<ServiceContext>,
    Path(id): Path<String>,
    Json(payload): Json<PinConversationRequest>,
) -> ApiResult<Json<Value>> {
    validate_conversation_id(&id)?;
    let conv_id = id.clone();
    let pinned = payload.pinned;
    let found = db_call(Arc::clone(&state.content.db), move |db| {
        db.set_conversation_pinned(&conv_id, pinned)
    })
    .await
    .map_err(|error| api_domain_error(error, "mod.conversation_pin_failed"))?;
    if !found {
        return Err(conversation_not_found());
    }
    Ok(Json(json!({ "conversation_id": id, "pinned": pinned })))
}

/// `GET /api/mod/conversations/{id}/timeline`
pub(super) async fn conversation_timeline(
    State(state): State<ServiceContext>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    validate_conversation_id(&id)?;
    let config = state.config.config.read().expect("config lock").clone();
    let (timeline, mod_settings) = state
        .content
        .db_read_call(move |db| {
            let timeline = db.conversation_timeline(&id)?;
            let mod_settings = db.mod_conversation_settings()?;
            Ok((timeline, mod_settings))
        })
        .await
        .map_err(|error| api_domain_error(error, "mod.conversation_timeline_failed"))?;
    let timeline = timeline.ok_or_else(conversation_not_found)?;
    let configured = segments::is_configured(&config, &mod_settings);
    let mut value = json!(timeline);
    if let Some(obj) = value.as_object_mut() {
        obj.insert("configured".into(), json!(configured));
    }
    Ok(Json(value))
}

/// `POST /api/mod/conversations/{id}/segments/generate`
pub(super) async fn generate_segments(
    State(state): State<ServiceContext>,
    Path(id): Path<String>,
    payload: Option<Json<GenerateSegmentsRequest>>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    validate_conversation_id(&id)?;
    let force = payload.map(|Json(v)| v.force).unwrap_or(true);
    let config = state.config.config.read().expect("config lock").clone();
    let conv_check = id.clone();
    let (has_text, mod_settings) = state
        .content
        .db_read_call(move |db| {
            let has_text = db.conversation_has_real_text(&conv_check)?;
            let mod_settings = db.mod_conversation_settings()?;
            Ok((has_text, mod_settings))
        })
        .await
        .map_err(|error| api_domain_error(error, "mod.segments_generate_failed"))?;
    let Some(has_text) = has_text else {
        return Err(conversation_not_found());
    };
    if !has_text {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "mod.segments_empty",
            "Conversation has no real subtitles to segment",
        ));
    }
    if !segments::is_configured(&config, &mod_settings) {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "mod.segments_not_configured",
            "No text-generation model is configured for AI segmentation",
        ));
    }

    let conv_id = id.clone();
    let outcome = db_call(Arc::clone(&state.content.db), move |db| {
        db.prepare_segments_generation(&conv_id, force)
    })
    .await
    .map_err(|error| api_domain_error(error, "mod.segments_generate_failed"))?;

    match outcome {
        SegmentsPrepareOutcome::NotFound => return Err(conversation_not_found()),
        SegmentsPrepareOutcome::Empty => {
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "mod.segments_empty",
                "Conversation has no real subtitles to segment",
            ));
        }
        SegmentsPrepareOutcome::AlreadyUpToDateOrBusy => {
            return Err(api_error(
                StatusCode::CONFLICT,
                "mod.segments_busy",
                "Segmentation is already up to date or in progress",
            ));
        }
        SegmentsPrepareOutcome::Queued => {}
    }

    segments::spawn(state, id, false);
    Ok((StatusCode::ACCEPTED, Json(json!({ "status": "pending" }))))
}

/// `POST /api/mod/conversations/new`
pub(super) async fn create_manual_conversation(
    State(state): State<CaptureContext>,
) -> ApiResult<Json<Value>> {
    let current_room =
        detect_current_vrchat_room(&state.integrations.vrcx, &state.capture.vrchat_log);
    let ai_title_configured = {
        let config = state.config.config.read().expect("config lock");
        config.conversation_titles.auto_generate
            && conversation_titles::configuration(&config).is_some()
    };
    let ManualConversationOutcome {
        catalog,
        archived_conversation_id,
        title_job,
    } = db_call(Arc::clone(&state.content.db), move |db| {
        db.create_manual_mod_conversation(current_room.as_ref(), ai_title_configured)
    })
    .await
    .map_err(|error| api_domain_error(error, "mod.conversation_new_failed"))?;

    publish_catalog(&state.content.conversation_catalog_tx, &catalog);
    if let Some(archived_id) = archived_conversation_id {
        let service = ServiceContext {
            config: Arc::clone(&state.config),
            content: Arc::clone(&state.content),
            integrations: Arc::clone(&state.integrations),
        };
        if let Some(job) = title_job {
            conversation_titles::spawn(service.clone(), job, true);
        }
        summary::maybe_spawn_auto_summary_for_conversation(service.clone(), archived_id.clone());
        segments::maybe_spawn_auto_for_conversation(service, archived_id);
    }
    Ok(Json(json!(catalog)))
}

/// `GET /api/mod/conversations/{id}/summary`
pub(super) async fn get_summary(
    State(state): State<ServiceContext>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    validate_conversation_id(&id)?;
    let configured = {
        let config = state.config.config.read().expect("config lock");
        summary::is_configured(&config)
    };
    let (record, auto_generate_summary) = state
        .content
        .db_read_call(move |db| {
            let record = db.conversation_summary_record(&id)?;
            let settings = db.speaker_settings()?;
            Ok((record, settings.auto_generate_summary))
        })
        .await
        .map_err(|error| api_domain_error(error, "mod.summary_read_failed"))?;

    let record = record.ok_or_else(conversation_not_found)?;
    Ok(Json(summary_payload(
        record,
        configured,
        auto_generate_summary,
    )))
}

/// `POST /api/mod/conversations/{id}/summary/generate`
pub(super) async fn generate_summary(
    State(state): State<ServiceContext>,
    Path(id): Path<String>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    validate_conversation_id(&id)?;
    let configured = {
        let config = state.config.config.read().expect("config lock");
        summary::is_configured(&config)
    };

    let conv_id = id.clone();
    let (has_text, auto_generate_summary) = state
        .content
        .db_read_call(move |db| {
            let has_text = db.conversation_has_real_text(&conv_id)?;
            let settings = db.speaker_settings()?;
            Ok((has_text, settings.auto_generate_summary))
        })
        .await
        .map_err(|error| api_domain_error(error, "mod.summary_generate_failed"))?;

    let Some(has_text) = has_text else {
        return Err(conversation_not_found());
    };
    if !has_text {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "mod.summary_empty",
            "The conversation has no text to summarize",
        ));
    }
    if !configured {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "mod.summary_not_configured",
            "Select a valid text generation profile and model in settings",
        ));
    }

    let conv_id = id.clone();
    let outcome = db_call(Arc::clone(&state.content.db), move |db| {
        db.prepare_summary_generation(&conv_id, true)
    })
    .await
    .map_err(|error| api_domain_error(error, "mod.summary_generate_failed"))?;

    let record = match outcome {
        SummaryPrepareOutcome::NotFound => return Err(conversation_not_found()),
        SummaryPrepareOutcome::Empty => {
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "mod.summary_empty",
                "The conversation has no text to summarize",
            ));
        }
        SummaryPrepareOutcome::AlreadyUpToDateOrBusy => {
            return Err(api_error(
                StatusCode::CONFLICT,
                "mod.summary_busy",
                "A summary generation is already up to date or in progress",
            ));
        }
        SummaryPrepareOutcome::Queued(record) => record,
    };

    summary::spawn_manual_summary(state, id);
    Ok((
        StatusCode::ACCEPTED,
        Json(summary_payload(record, configured, auto_generate_summary)),
    ))
}

/// `GET /api/mod/conversations/{id}/audio-retention`
pub(super) async fn audio_retention(
    State(state): State<ServiceContext>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    validate_conversation_id(&id)?;
    let (clips, retention_days) = state
        .content
        .db_read_call(move |db| {
            let retention_days = db.speaker_settings()?.audio_retention_days;
            let clips = db.conversation_audio_retention(&id)?;
            Ok((clips, retention_days))
        })
        .await
        .map_err(|error| api_domain_error(error, "mod.audio_retention_failed"))?;
    let clips = clips.ok_or_else(conversation_not_found)?;

    Ok(Json(json!({
        "retention_days": retention_days,
        "clips": clips,
    })))
}

/// `PUT /api/mod/subtitles/{id}/audio-keep`
pub(super) async fn set_subtitle_audio_keep(
    State(state): State<ServiceContext>,
    Path(subtitle_id): Path<i64>,
    Json(payload): Json<AudioKeepRequest>,
) -> ApiResult<Json<Value>> {
    if subtitle_id <= 0 {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "mod.invalid_subtitle_id",
            "Subtitle id must be a positive integer",
        ));
    }
    let result = db_call(Arc::clone(&state.content.db), move |db| {
        db.set_subtitle_audio_kept(subtitle_id, payload.kept)
    })
    .await
    .map_err(|error| api_domain_error(error, "mod.audio_keep_failed"))?;

    match result {
        Ok(update) => Ok(Json(json!(update))),
        Err(AudioKeepError::SubtitleNotFound) => Err(api_error(
            StatusCode::NOT_FOUND,
            "mod.subtitle_not_found",
            "Subtitle was not found",
        )),
        Err(AudioKeepError::AudioMissing) => Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "mod.audio_not_found",
            "No audio recording is stored for this subtitle",
        )),
    }
}

/// `POST /api/mod/conversations/prepare-capture-start`
pub(super) async fn prepare_capture_start(
    State(state): State<CaptureContext>,
    _payload: Option<Json<PrepareCaptureStartRequest>>,
) -> ApiResult<Json<Value>> {
    let (auto_new_conversation, title_display_mode) = state
        .content
        .db_read_call(|db| {
            Ok((
                db.speaker_settings()?.auto_new_conversation,
                db.mod_conversation_settings()?.title_display_mode,
            ))
        })
        .await
        .map_err(|error| api_domain_error(error, "mod.prepare_capture_start_failed"))?;

    if !auto_new_conversation || title_display_mode != "world" {
        return Ok(Json(json!({ "action": "delegate_upstream" })));
    }

    let Some(room) =
        detect_current_vrchat_room(&state.integrations.vrcx, &state.capture.vrchat_log)
    else {
        return Ok(Json(json!({ "action": "delegate_upstream" })));
    };

    let auto_generate_title = {
        let config = state.config.config.read().expect("config lock");
        config.conversation_titles.auto_generate
            && conversation_titles::configuration(&config).is_some()
    };

    let outcome = db_call(Arc::clone(&state.content.db), move |db| {
        db.sync_active_conversation_for_vrchat_room(&room, auto_generate_title)
    })
    .await
    .map_err(|error| api_domain_error(error, "mod.prepare_capture_start_failed"))?;

    match outcome {
        VrchatRoomSyncOutcome::Continued { catalog, changed } => {
            if changed {
                publish_catalog(&state.content.conversation_catalog_tx, &catalog);
            }
            Ok(Json(json!({
                "action": "continue",
                "catalog": catalog,
            })))
        }
        VrchatRoomSyncOutcome::Stamped { catalog } => {
            publish_catalog(&state.content.conversation_catalog_tx, &catalog);
            Ok(Json(json!({
                "action": "stamped",
                "catalog": catalog,
            })))
        }
        VrchatRoomSyncOutcome::Rotated {
            catalog,
            archived_conversation_id,
            title_job,
        } => {
            publish_catalog(&state.content.conversation_catalog_tx, &catalog);
            let service = ServiceContext {
                config: Arc::clone(&state.config),
                content: Arc::clone(&state.content),
                integrations: Arc::clone(&state.integrations),
            };
            if let Some(job) = title_job {
                conversation_titles::spawn(service.clone(), job, true);
            }
            summary::maybe_spawn_auto_summary_for_conversation(
                service.clone(),
                archived_conversation_id.clone(),
            );
            segments::maybe_spawn_auto_for_conversation(service, archived_conversation_id);
            Ok(Json(json!({
                "action": "rotated",
                "catalog": catalog,
            })))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use axum::{Json, Router, http::StatusCode, routing::post};
    use serde_json::{Value, json};

    use crate::config::{ApiAuthMode, ApiProfile, AppConfig};
    use crate::models::{SpeakerIdentity, Subtitle, now_iso8601};
    use crate::providers::CAPABILITY_TEXT_GENERATION;
    use crate::vrcx::VrcxRoomContext;

    fn make_subtitle(text: &str) -> Subtitle {
        Subtitle {
            id: None,
            conversation_id: None,
            text: text.into(),
            speaker: None,
            language: Some("en".into()),
            started_at: None,
            ended_at: None,
            source: "speaker".into(),
            created_at: now_iso8601(),
            translations: Vec::new(),
        }
    }

    async fn start_test_core(
        config: AppConfig,
        token: &str,
    ) -> (tempfile::TempDir, crate::CoreHandle) {
        let directory = tempfile::tempdir().unwrap();
        let config_path = directory.path().join("config.json");
        crate::config::save_config(&config_path, &config).unwrap();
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
        (directory, handle)
    }

    #[tokio::test]
    async fn d10_prepare_capture_start_and_room_rotation_rules() {
        let mut config = AppConfig::default();
        config.audio.output.mode = "disabled".into();
        config.audio.microphone.mode = "disabled".into();
        let token = "d10-test-token";
        let (_dir, handle) = start_test_core(config, token).await;
        let base = format!("http://{}", handle.address());
        let client = crate::http_client();

        // Backward compatibility: PUT /api/speakers/settings without auto_generate_summary defaults true
        let put_settings: Value = client
            .put(format!("{base}/api/speakers/settings"))
            .bearer_auth(token)
            .json(&json!({
                "enabled": true,
                "match_threshold": 0.42,
                "save_audio_recordings": true,
                "auto_new_conversation": false,
                "microphone_asr_engine": "auto_chinese"
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(put_settings["auto_generate_summary"], true);
        assert_eq!(put_settings["auto_new_conversation"], false);

        // 1) auto_new_conversation = false -> always delegate_upstream even when VRChat room exists
        handle
            .state
            .integrations
            .vrcx
            .set_room_for_test(Some(VrcxRoomContext {
                world_name: "Heart and Mind".into(),
                location: "wrld_abc:1001~hidden(usr_1)~region(jp)".into(),
                members: Vec::new(),
            }));
        let resp: Value = client
            .post(format!(
                "{base}/api/mod/conversations/prepare-capture-start"
            ))
            .bearer_auth(token)
            .json(&json!({ "fallback_behavior": "continue_current" }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["action"], "delegate_upstream");

        // Re-enable auto_new_conversation
        client
            .put(format!("{base}/api/speakers/settings"))
            .bearer_auth(token)
            .json(&json!({
                "enabled": true,
                "match_threshold": 0.42,
                "save_audio_recordings": true,
                "auto_new_conversation": true,
                "microphone_asr_engine": "auto_chinese",
                "auto_generate_summary": true
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();

        // 2) auto_new_conversation = true, no VRChat room detected -> delegate_upstream
        handle.state.integrations.vrcx.set_room_for_test(None);
        let resp: Value = client
            .post(format!(
                "{base}/api/mod/conversations/prepare-capture-start"
            ))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["action"], "delegate_upstream");

        // 3) VRChat room detected while active conversation is empty -> stamped in place
        handle
            .state
            .integrations
            .vrcx
            .set_room_silent_for_test(Some(VrcxRoomContext {
                world_name: "Heart and Mind".into(),
                location: "wrld_abc:1001~hidden(usr_1)~region(jp)".into(),
                members: Vec::new(),
            }));
        let resp: Value = client
            .post(format!(
                "{base}/api/mod/conversations/prepare-capture-start"
            ))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["action"], "stamped");
        let convs = resp["catalog"]["conversations"].as_array().unwrap();
        assert_eq!(convs.len(), 1);
        assert_eq!(convs[0]["automatic_title"], "Heart and Mind - 好友+");

        // 4) Same instance again -> continue without creating a new conversation
        let resp: Value = client
            .post(format!(
                "{base}/api/mod/conversations/prepare-capture-start"
            ))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["action"], "continue");
        assert_eq!(
            resp["catalog"]["conversations"].as_array().unwrap().len(),
            1
        );

        // 4b) P1-1 regression: add real subtitle, simulate VRCX disconnect falling back to log,
        // then VRCX reconnect -> MUST continue without splitting conversation!
        let first_conv_id = {
            let db = handle.state.content.db.lock().unwrap();
            db.add_subtitle(&make_subtitle("First room utterance"))
                .unwrap()
                .conversation_id
                .unwrap()
        };
        handle
            .state
            .capture
            .vrchat_log
            .publish_snapshot_for_test(crate::vrchat_log::Snapshot {
                ready: true,
                world_session_token: Some(77),
                world_name: Some("Heart and Mind".into()),
                instance_location: None,
                ..crate::vrchat_log::Snapshot::default()
            });
        handle.state.integrations.vrcx.set_room_for_test(None);
        tokio::time::sleep(Duration::from_millis(60)).await;
        let resp: Value = client
            .post(format!(
                "{base}/api/mod/conversations/prepare-capture-start"
            ))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["action"], "continue");
        assert_eq!(
            resp["catalog"]["conversations"].as_array().unwrap().len(),
            1
        );

        // VRCX reconnects to the same instance -> still continue!
        handle
            .state
            .integrations
            .vrcx
            .set_room_for_test(Some(VrcxRoomContext {
                world_name: "Heart and Mind".into(),
                location: "wrld_abc:1001~hidden(usr_1)~region(jp)".into(),
                members: Vec::new(),
            }));
        tokio::time::sleep(Duration::from_millis(60)).await;
        let resp: Value = client
            .post(format!(
                "{base}/api/mod/conversations/prepare-capture-start"
            ))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["action"], "continue");
        assert_eq!(
            resp["catalog"]["conversations"].as_array().unwrap().len(),
            1
        );

        // Clear log snapshot before testing explicit instance switch
        handle
            .state
            .capture
            .vrchat_log
            .publish_snapshot_for_test(crate::vrchat_log::Snapshot::default());

        // 5) Switch to a different instance (even same world name -> Public)
        handle
            .state
            .integrations
            .vrcx
            .set_room_silent_for_test(Some(VrcxRoomContext {
                world_name: "Heart and Mind".into(),
                location: "wrld_abc:2002~region(jp)".into(),
                members: Vec::new(),
            }));
        let resp: Value = client
            .post(format!(
                "{base}/api/mod/conversations/prepare-capture-start"
            ))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["action"], "rotated");
        let convs = resp["catalog"]["conversations"].as_array().unwrap();
        assert_eq!(convs.len(), 2);
        let active = convs.iter().find(|c| c["active"] == true).unwrap();
        let archived = convs.iter().find(|c| c["id"] == first_conv_id).unwrap();
        assert_eq!(active["automatic_title"], "Heart and Mind - 公开");
        assert_eq!(archived["automatic_title"], "Heart and Mind - 好友+");
        assert_eq!(archived["title_generation_status"], "idle");

        // 6) Switch again while new active conversation is empty -> stamped, still only 2 conversations
        handle
            .state
            .integrations
            .vrcx
            .set_room_silent_for_test(Some(VrcxRoomContext {
                world_name: "Next World".into(),
                location: "wrld_xyz:3003~group(grp_1)~groupAccessType(public)".into(),
                members: Vec::new(),
            }));
        let resp: Value = client
            .post(format!(
                "{base}/api/mod/conversations/prepare-capture-start"
            ))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["action"], "stamped");
        let convs = resp["catalog"]["conversations"].as_array().unwrap();
        assert_eq!(convs.len(), 2);
        let active = convs.iter().find(|c| c["active"] == true).unwrap();
        assert_eq!(active["automatic_title"], "Next World - 群组公开");

        // 7) Live background room_marker_recorder rotates automatically when world_tx fires
        {
            let db = handle.state.content.db.lock().unwrap();
            db.add_subtitle(&make_subtitle("Second room utterance"))
                .unwrap();
        }
        handle
            .state
            .integrations
            .vrcx
            .set_room_for_test(Some(VrcxRoomContext {
                world_name: "Live Switch World".into(),
                location: "wrld_live:4004~private(usr_1)~canRequestInvite".into(),
                members: Vec::new(),
            }));
        let mut live_rotated = false;
        for _ in 0..40 {
            let catalog = handle
                .state
                .content
                .db
                .lock()
                .unwrap()
                .conversation_catalog()
                .unwrap();
            if catalog.conversations.len() == 3
                && catalog.conversations.iter().any(|c| {
                    c.active && c.automatic_title.as_deref() == Some("Live Switch World - 邀请+")
                })
            {
                live_rotated = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            live_rotated,
            "expected background room watcher to rotate conversation"
        );

        // Check GET /api/speakers/settings
        let got_settings: Value = client
            .get(format!("{base}/api/speakers/settings"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(got_settings["auto_generate_summary"], true);
        assert_eq!(got_settings["auto_new_conversation"], true);

        handle.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn d09_and_d05_mod_api_end_to_end() {
        let llm_calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&llm_calls);
        let mock = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(body): Json<Value>| {
                let calls = Arc::clone(&calls_ref);
                async move {
                    let count = calls.fetch_add(1, Ordering::SeqCst) + 1;
                    let input = body["messages"][1]["content"].as_str().unwrap_or("");
                    assert!(
                        input.starts_with("<transcript_data>\n")
                            && input.ends_with("</transcript_data>"),
                        "expected sentinel-wrapped transcript data, got: {input}"
                    );
                    assert!(
                        input.contains("Alice"),
                        "expected speaker name in summary prompt, got: {input}"
                    );
                    Json(json!({
                        "choices": [{
                            "message": {
                                "content": format!("第 {count} 次概览总结：Alice 和 Bob 讨论了世界探索计划。")
                            },
                            "finish_reason": "stop"
                        }]
                    }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_addr = listener.local_addr().unwrap();
        let mock_server = tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });

        let mut config = AppConfig::default();
        config.audio.output.mode = "disabled".into();
        config.audio.microphone.mode = "disabled".into();
        let token = "d09-d05-token";
        let (dir, handle) = start_test_core(config, token).await;
        let base = format!("http://{}", handle.address());
        let client = crate::http_client();

        let active_id = handle
            .state
            .content
            .db
            .lock()
            .unwrap()
            .active_conversation_id()
            .unwrap();

        // Validation & error cases for summary generate
        let bad_id = client
            .post(format!(
                "{base}/api/mod/conversations/bad%20id/summary/generate"
            ))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(bad_id.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let missing = client
            .post(format!(
                "{base}/api/mod/conversations/does_not_exist/summary/generate"
            ))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        let empty = client
            .post(format!(
                "{base}/api/mod/conversations/{active_id}/summary/generate"
            ))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(empty.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let empty_json: Value = empty.json().await.unwrap();
        assert_eq!(empty_json["code"], "mod.summary_empty");

        // Add subtitles with voiceprint speakers & shared audio recording
        let (sub1_id, sub2_id) = {
            let db = handle.state.content.db.lock().unwrap();
            let alice = db
                .create_speaker_profile("Alice", None, None, None)
                .unwrap();
            let bob = db.create_speaker_profile("Bob", None, None, None).unwrap();
            let s1 = db
                .add_subtitle(&make_subtitle("Let us visit the rooftop world tonight"))
                .unwrap();
            let s2 = db
                .add_subtitle(&make_subtitle("Sounds great, I will open a portal"))
                .unwrap();
            let s3 = db
                .add_subtitle(&make_subtitle("Alice adds one more note"))
                .unwrap();
            db.attach_subtitle_speaker_profile(
                s1.id.unwrap(),
                &alice.id,
                &SpeakerIdentity {
                    id: format!("sp:{}", alice.id),
                    index: 0,
                    display_name: Some("Alice".into()),
                    user_id: None,
                },
            )
            .unwrap();
            db.attach_subtitle_speaker_profile(
                s3.id.unwrap(),
                &alice.id,
                &SpeakerIdentity {
                    id: format!("sp:{}", alice.id),
                    index: 0,
                    display_name: Some("Alice".into()),
                    user_id: None,
                },
            )
            .unwrap();
            db.attach_subtitle_speaker_profile(
                s2.id.unwrap(),
                &bob.id,
                &SpeakerIdentity {
                    id: format!("sp:{}", bob.id),
                    index: 1,
                    display_name: Some("Bob".into()),
                    user_id: None,
                },
            )
            .unwrap();
            let rec_dir = dir.path().join("recordings");
            let rel = crate::mod_ext::db::speakers::save_utterance_wav(
                &rec_dir,
                &active_id,
                s1.id.unwrap(),
                &[0.1; 160],
                16_000,
            )
            .unwrap();
            db.set_subtitle_audio_path(s1.id.unwrap(), &rel).unwrap();
            db.set_subtitle_audio_path(s2.id.unwrap(), &rel).unwrap();
            (s1.id.unwrap(), s2.id.unwrap())
        };

        // Unconfigured text model -> 422 mod.summary_not_configured
        let uncfg = client
            .post(format!(
                "{base}/api/mod/conversations/{active_id}/summary/generate"
            ))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(uncfg.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let uncfg_json: Value = uncfg.json().await.unwrap();
        assert_eq!(uncfg_json["code"], "mod.summary_not_configured");

        // Configure ONLY model_defaults.text (verify fallback when conversation_titles is unset)
        {
            let mut cfg = handle.state.config.config.write().unwrap();
            cfg.asr.api_profiles.push(ApiProfile {
                id: "default-text-profile".into(),
                name: "Default Text".into(),
                provider: "openai_compatible".into(),
                base_url: Some(format!("http://{mock_addr}/v1")),
                enabled_capabilities: vec![CAPABILITY_TEXT_GENERATION.into()],
                auth_mode: ApiAuthMode::None,
                timeout_ms: 10_000,
                ..Default::default()
            });
            cfg.model_defaults.text.profile_id = Some("default-text-profile".into());
            cfg.model_defaults.text.model = "summary-model".into();
        }

        // Manual generate -> 202 Accepted, then transitions to ready
        let gen_resp = client
            .post(format!(
                "{base}/api/mod/conversations/{active_id}/summary/generate"
            ))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(gen_resp.status(), StatusCode::ACCEPTED);
        let gen_body: Value = gen_resp.json().await.unwrap();
        assert_eq!(gen_body["summary_status"], "pending");
        assert_eq!(gen_body["configured"], true);

        let mut summary_ready = None;
        for _ in 0..40 {
            let s: Value = client
                .get(format!("{base}/api/mod/conversations/{active_id}/summary"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            if s["summary_status"] == "ready" {
                summary_ready = Some(s);
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let summary_ready = summary_ready.expect("summary should reach ready state");
        assert!(
            summary_ready["summary_text"]
                .as_str()
                .unwrap()
                .contains("第 1 次概览总结")
        );
        assert!(summary_ready["summary_updated_at"].as_str().is_some());
        assert_eq!(llm_calls.load(Ordering::SeqCst), 1);

        // Calling capture/stop on already-summarized active conversation must skip duplicate LLM call
        client
            .post(format!("{base}/api/capture/stop"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(llm_calls.load(Ordering::SeqCst), 1);

        // Add another subtitle & archive via POST /api/conversations -> triggers auto summary #2
        handle
            .state
            .content
            .mod_summary
            .enable_upstream_archive_auto_summary_for_test();
        {
            let db = handle.state.content.db.lock().unwrap();
            db.add_subtitle(&make_subtitle("One more message before archiving"))
                .unwrap();
        }
        client
            .post(format!("{base}/api/conversations"))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        for _ in 0..40 {
            if llm_calls.load(Ordering::SeqCst) >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(llm_calls.load(Ordering::SeqCst), 2);

        // Verify GET /api/mod/conversations/meta
        let meta: Value = client
            .get(format!("{base}/api/mod/conversations/meta"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(meta["summary_configured"], true);
        assert_eq!(meta["auto_generate_summary"], true);
        let conv_meta = &meta["items"][&active_id];
        assert_eq!(conv_meta["speakers"], json!(["Alice", "Bob"]));
        assert!(conv_meta.get("avatar").is_none());

        // Verify D05 audio retention & manual keep APIs
        let ret_before: Value = client
            .get(format!(
                "{base}/api/mod/conversations/{active_id}/audio-retention"
            ))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ret_before["retention_days"], 3);
        assert_eq!(
            ret_before["clips"][sub1_id.to_string()],
            json!({ "has_audio": true, "kept": false })
        );
        assert_eq!(
            ret_before["clips"][sub2_id.to_string()],
            json!({ "has_audio": true, "kept": false })
        );

        let keep_resp: Value = client
            .put(format!("{base}/api/mod/subtitles/{sub1_id}/audio-keep"))
            .bearer_auth(token)
            .json(&json!({ "kept": true }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(keep_resp["kept"], true);
        assert_eq!(keep_resp["subtitle_ids"], json!([sub1_id, sub2_id]));

        let ret_after: Value = client
            .get(format!(
                "{base}/api/mod/conversations/{active_id}/audio-retention"
            ))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            ret_after["clips"][sub1_id.to_string()],
            json!({ "has_audio": true, "kept": true })
        );
        assert_eq!(
            ret_after["clips"][sub2_id.to_string()],
            json!({ "has_audio": true, "kept": true })
        );

        let missing_sub = client
            .put(format!("{base}/api/mod/subtitles/999999/audio-keep"))
            .bearer_auth(token)
            .json(&json!({ "kept": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(missing_sub.status(), StatusCode::NOT_FOUND);

        handle.shutdown().await.unwrap();
        mock_server.abort();
    }
}
