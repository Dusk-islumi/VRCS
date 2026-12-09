//! 声纹说话人档案 + VRCX-0 场景记忆 REST API。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mod_ext::db::speakers::{SceneMember, SpeakerProfilePatch, SpeakerSettings};
use crate::mod_ext::pipeline::capture_scene_context;
use crate::models::{Subtitle, SubtitleTranslation, now_iso8601};

use crate::server::{ApiResult, CaptureContext, api_domain_error, api_error, db_call};

const SPEAKER_MODEL_ID: &str = "speaker_campplus_zh_en";

#[derive(Debug, Deserialize)]
pub(super) struct SearchQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    tier: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct CreateSpeakerRequest {
    display_name: String,
    #[serde(default)]
    vrchat_user_id: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    color: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct MergeSpeakersRequest {
    source_id: String,
    target_id: String,
}

#[derive(Debug, Deserialize, Default)]
pub(super) struct ConsolidateSpeakersRequest {
    #[serde(default)]
    threshold: Option<f32>,
}

#[derive(Debug, Deserialize)]
pub(super) struct AssignSubtitleRequest {
    #[serde(default)]
    profile_id: Option<String>,
    #[serde(default)]
    vrchat_user_id: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    sync_similar: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TimelineQuery {
    #[serde(default)]
    world: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default = "default_timeline_limit")]
    limit: u32,
    #[serde(default)]
    before_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub(super) struct WorldTimelineQuery {
    world: String,
    #[serde(default)]
    q: Option<String>,
    #[serde(default = "default_timeline_limit")]
    limit: u32,
    #[serde(default)]
    before_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub(super) struct IdentifyTestRequest {
    pcm_b64: String,
    #[serde(default = "default_sample_rate")]
    sample_rate: u32,
    #[serde(default = "default_pcm_format")]
    format: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    translation: Option<String>,
    #[serde(default)]
    target_language: Option<String>,
    #[serde(default)]
    world_name: Option<String>,
    #[serde(default)]
    room_members: Option<Vec<SceneMember>>,
    #[serde(default)]
    known_vrchat_user_id: Option<String>,
    #[serde(default)]
    known_display_name: Option<String>,
    #[serde(default = "default_true")]
    save_subtitle: bool,
}

fn default_timeline_limit() -> u32 {
    80
}

fn default_sample_rate() -> u32 {
    16_000
}

fn default_pcm_format() -> String {
    "i16".into()
}

fn default_true() -> bool {
    true
}

pub(super) async fn list_speakers(
    State(state): State<CaptureContext>,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<Value>> {
    let q = query.q;
    let tier = query.tier;
    let (profiles, counts, settings) = db_call(Arc::clone(&state.content.db), move |db| {
        let profiles = db.list_speaker_profiles_by_tier(q.as_deref(), tier.as_deref())?;
        let counts = db.speaker_tier_counts()?;
        let settings = db.speaker_settings()?;
        Ok((profiles, counts, settings))
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.list_failed"))?;

    let model_installed = state
        .capture
        .mod_ext
        .local_engine
        .is_model_installed(SPEAKER_MODEL_ID)
        .await
        .unwrap_or(false);

    let vrcx_status = state.integrations.vrcx.status();
    let room_snapshot = state.capture.room_context.reader().snapshot();
    let (world_name, members) =
        capture_scene_context(Some(&state.integrations.vrcx), &room_snapshot);

    Ok(Json(json!({
        "profiles": profiles,
        "counts": counts,
        "settings": settings,
        "model_id": SPEAKER_MODEL_ID,
        "model_installed": model_installed,
        "scene": {
            "vrcx_state": vrcx_status.state,
            "world_name": world_name,
            "members": members,
        }
    })))
}

pub(super) async fn get_settings(State(state): State<CaptureContext>) -> ApiResult<Json<Value>> {
    let settings = state
        .content
        .db_read_call(|db| db.speaker_settings())
        .await
        .map_err(|error| api_domain_error(error, "speakers.settings_read_failed"))?;
    Ok(Json(json!(settings)))
}

pub(super) async fn update_settings(
    State(state): State<CaptureContext>,
    Json(payload): Json<SpeakerSettings>,
) -> ApiResult<Json<Value>> {
    let (mic_changed, should_cleanup_audio, mut updated) =
        db_call(Arc::clone(&state.content.db), move |db| {
            let prev = db.speaker_settings()?;
            let next = db.update_speaker_settings(payload)?;
            let changed = prev.microphone_asr_engine != next.microphone_asr_engine
                || prev.microphone_asr != next.microphone_asr;
            let cleanup = next.audio_retention_days < prev.audio_retention_days
                || (next.audio_retention_days == 0 && prev.audio_retention_days != 0);
            Ok((changed, cleanup, next))
        })
        .await
        .map_err(|error| api_domain_error(error, "speakers.settings_update_failed"))?;
    crate::mod_ext::pipeline::invalidate_speaker_flags_cache();
    crate::mod_ext::output_router::set_voiceprint_matching_enabled(updated.enabled);
    if should_cleanup_audio {
        let db = Arc::clone(&state.content.db);
        let rec_dir = recordings_root(&state);
        tokio::spawn(async move {
            let _ = crate::mod_ext::tasks::cleanup_expired_audio_now(db, rec_dir).await;
        });
    }
    if mic_changed
        && let Err((_, Json(body))) = crate::mod_ext::capture::reload_microphone_pipeline(&state).await
    {
        let detail = body
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or("Failed to apply microphone recognition settings")
            .to_owned();
        tracing::warn!(
            %detail,
            "Hot-reloading microphone pipeline after ASR settings change failed"
        );
        updated.microphone_asr_apply_error = Some(detail);
    }
    Ok(Json(json!(updated)))
}

pub(super) async fn create_speaker(
    State(state): State<CaptureContext>,
    Json(payload): Json<CreateSpeakerRequest>,
) -> ApiResult<Json<Value>> {
    let profile = db_call(Arc::clone(&state.content.db), move |db| {
        db.create_speaker_profile(
            &payload.display_name,
            payload.vrchat_user_id.as_deref(),
            payload.notes.as_deref(),
            payload.color.as_deref(),
        )
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.create_failed"))?;
    Ok(Json(json!(profile)))
}

pub(super) async fn update_speaker(
    State(state): State<CaptureContext>,
    Path(id): Path<String>,
    Json(patch): Json<SpeakerProfilePatch>,
) -> ApiResult<Json<Value>> {
    let updated = db_call(Arc::clone(&state.content.db), move |db| {
        let Some((profile, identity)) = db.update_speaker_profile(&id, patch)? else {
            return Ok(None);
        };
        let recent_ids = db.recent_profile_subtitle_ids(&profile.id, 120)?;
        Ok(Some((profile, identity, recent_ids)))
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.update_failed"))?;
    let Some((profile, identity, recent_ids)) = updated else {
        return Err(api_error(
            StatusCode::NOT_FOUND,
            "speakers.not_found",
            "Speaker profile not found",
        ));
    };
    #[cfg(any(windows, target_os = "linux", test))]
    state
        .content
        .subtitle_output
        .subtitles_speaker_updated(&recent_ids, &identity);
    Ok(Json(json!(profile)))
}

pub(super) async fn delete_speaker(
    State(state): State<CaptureContext>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let deleted = db_call(Arc::clone(&state.content.db), move |db| {
        db.delete_speaker_profile(&id)
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.delete_failed"))?;
    if !deleted {
        return Err(api_error(
            StatusCode::NOT_FOUND,
            "speakers.not_found",
            "Speaker profile not found",
        ));
    }
    Ok(Json(json!({ "deleted": true })))
}

pub(super) async fn merge_speakers(
    State(state): State<CaptureContext>,
    Json(payload): Json<MergeSpeakersRequest>,
) -> ApiResult<Json<Value>> {
    let (profile, identity, recent_ids) = db_call(Arc::clone(&state.content.db), move |db| {
        let (profile, identity) =
            db.merge_speaker_profiles(&payload.source_id, &payload.target_id)?;
        let recent_ids = db.recent_profile_subtitle_ids(&profile.id, 120)?;
        Ok((profile, identity, recent_ids))
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.merge_failed"))?;
    #[cfg(any(windows, target_os = "linux", test))]
    state
        .content
        .subtitle_output
        .subtitles_speaker_updated(&recent_ids, &identity);
    Ok(Json(json!(profile)))
}

pub(super) async fn consolidate_speakers(
    State(state): State<CaptureContext>,
    payload: Option<Json<ConsolidateSpeakersRequest>>,
) -> ApiResult<Json<Value>> {
    let threshold = payload.and_then(|Json(p)| p.threshold);
    let report = db_call(Arc::clone(&state.content.db), move |db| {
        db.consolidate_duplicate_speakers(threshold)
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.consolidate_failed"))?;
    Ok(Json(json!(report)))
}

pub(super) async fn speaker_timeline(
    State(state): State<CaptureContext>,
    Path(id): Path<String>,
    Query(query): Query<TimelineQuery>,
) -> ApiResult<Json<Value>> {
    let timeline = db_call(Arc::clone(&state.content.db), move |db| {
        db.speaker_timeline(
            &id,
            query.world.as_deref(),
            query.q.as_deref(),
            query.limit,
            query.before_id,
        )
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.timeline_failed"))?;
    let Some(timeline) = timeline else {
        return Err(api_error(
            StatusCode::NOT_FOUND,
            "speakers.not_found",
            "Speaker profile not found",
        ));
    };
    Ok(Json(json!(timeline)))
}

#[derive(Debug, Deserialize)]
pub(super) struct ReassignConversationSpeakerRequest {
    from_key: String,
    #[serde(default)]
    to_profile_id: Option<String>,
    #[serde(default)]
    vrchat_user_id: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub(super) struct MarkSubtitleWorldRequest {
    #[serde(default = "default_true")]
    ignore_cluster: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct MarkConversationWorldRequest {
    from_key: String,
}

fn recordings_root(state: &CaptureContext) -> std::path::PathBuf {
    state
        .config
        .config_path
        .parent()
        .map(|p| p.join("recordings"))
        .unwrap_or_else(|| std::path::PathBuf::from("recordings"))
}

fn safe_rel_recording_path(root: &std::path::Path, rel_path: &str) -> Option<std::path::PathBuf> {
    if rel_path.is_empty()
        || rel_path.contains("..")
        || rel_path.starts_with('/')
        || rel_path.starts_with('\\')
    {
        return None;
    }
    Some(root.join(rel_path))
}

/// 从已保存的 WAV 录音中提取声纹并实时同步进目标人物档案（让后续实时识别立刻认出此人）。
async fn sync_wav_voiceprints_into_profile(
    state: &CaptureContext,
    profile_id: &str,
    rel_paths: &[String],
) -> (bool, Option<i64>) {
    if rel_paths.is_empty() {
        return (false, None);
    }
    let rec_root = recordings_root(state);
    let mut synced_any = false;
    let mut latest_count: Option<i64> = None;

    for rel in rel_paths.iter().take(6) {
        let Some(full_path) = safe_rel_recording_path(&rec_root, rel) else {
            continue;
        };
        let Ok(Ok((samples, sample_rate))) = tokio::task::spawn_blocking(move || {
            crate::mod_ext::db::speakers::read_wav_pcm_f32(&full_path)
        })
        .await
        else {
            continue;
        };
        let Ok(Some(embedding)) = state
            .capture
            .mod_ext
            .local_engine
            .extract_speaker_embedding(&samples, sample_rate)
            .await
        else {
            continue;
        };
        let pid = profile_id.to_owned();
        if let Ok(Some(updated)) = db_call(Arc::clone(&state.content.db), move |db| {
            db.enroll_embedding_into_profile(&pid, &embedding)
        })
        .await
        {
            synced_any = true;
            latest_count = Some(updated.sample_count);
        }
    }
    (synced_any, latest_count)
}

pub(super) async fn assign_subtitle(
    State(state): State<CaptureContext>,
    Path(subtitle_id): Path<i64>,
    Json(payload): Json<AssignSubtitleRequest>,
) -> ApiResult<Json<Value>> {
    let sync_similar = payload.sync_similar.unwrap_or(true);
    let world_name = state
        .integrations
        .vrcx
        .room_snapshot()
        .map(|r| r.world_name)
        .filter(|w| !w.trim().is_empty());
    let (identity, target_profile_id, target_vrchat_user_id, conv_id, audio_rel, mut affected_ids) =
        db_call(Arc::clone(&state.content.db), move |db| {
            let Some((conv_id, existing_pid, audio_rel)) =
                db.subtitle_speaker_and_conversation(subtitle_id)?
            else {
                return Err(crate::error::AppError::validation("Subtitle not found"));
            };
            let resolved = db.resolve_or_create_profile_for_assignment(
                payload.profile_id.as_deref(),
                payload.vrchat_user_id.as_deref(),
                payload.display_name.as_deref(),
                world_name.as_deref(),
                existing_pid.as_deref(),
            )?;
            let (target_pid, target_vrc_uid, updated_group) = match resolved {
                Some((profile, _, updated_group)) => {
                    (Some(profile.id), profile.vrchat_user_id, updated_group)
                }
                None => (None, None, false),
            };
            let identity = db.assign_subtitle_speaker(subtitle_id, target_pid.as_deref())?;
            let mut affected = vec![subtitle_id];
            if updated_group && let Some(ref pid) = target_pid {
                for sid in db.profile_subtitle_ids_in_conversation(&conv_id, pid)? {
                    if !affected.contains(&sid) {
                        affected.push(sid);
                    }
                }
            }
            Ok((
                identity,
                target_pid,
                target_vrc_uid,
                conv_id,
                audio_rel,
                affected,
            ))
        })
        .await
        .map_err(|error| api_domain_error(error, "speakers.assign_failed"))?;

    let (voiceprint_synced, mut sample_count) = match (target_profile_id.as_deref(), audio_rel) {
        (Some(pid), Some(rel)) if !rel.trim().is_empty() => {
            sync_wav_voiceprints_into_profile(&state, pid, &[rel]).await
        }
        _ => (false, None),
    };

    // 同步完该句声纹后，顺带回溯匹配同一对话中近期尚未归属的同声纹字幕，立即一起更新显示名！
    if voiceprint_synced
        && sync_similar
        && let Some(ref pid) = target_profile_id
        && let Some(ref speaker_identity) = identity
    {
        let pid_q = pid.clone();
        let conv_q = conv_id.clone();
        if let Ok((Some(centroid), threshold, candidates)) =
            db_call(Arc::clone(&state.content.db), move |db| {
                let (emb, thr) = db.profile_embedding_and_threshold(&pid_q)?;
                let cands = db.unassigned_speaker_subtitles_with_audio(&conv_q, subtitle_id, 12)?;
                Ok((emb, thr, cands))
            })
            .await
            && !candidates.is_empty()
        {
            let mut by_path: Vec<(String, Vec<i64>)> = Vec::new();
            for (sid, rel) in candidates {
                if let Some((_, ids)) = by_path.iter_mut().find(|(p, _)| p == &rel) {
                    ids.push(sid);
                } else {
                    by_path.push((rel, vec![sid]));
                }
            }
            let rec_root = recordings_root(&state);
            for (rel, sids) in by_path.into_iter().take(8) {
                let Some(full_path) = safe_rel_recording_path(&rec_root, &rel) else {
                    continue;
                };
                let Ok(Ok((samples, sample_rate))) = tokio::task::spawn_blocking(move || {
                    crate::mod_ext::db::speakers::read_wav_pcm_f32(&full_path)
                })
                .await
                else {
                    continue;
                };
                let Ok(Some(emb)) = state
                    .capture
                    .mod_ext
                    .local_engine
                    .extract_speaker_embedding(&samples, sample_rate)
                    .await
                else {
                    continue;
                };
                let Some(norm_emb) = crate::mod_ext::db::speakers::l2_normalize(&emb) else {
                    continue;
                };
                if crate::mod_ext::db::speakers::cosine_similarity(&centroid, &norm_emb)
                    >= threshold
                {
                    let pid_m = pid.clone();
                    let id_m = speaker_identity.clone();
                    let sids_m = sids.clone();
                    if let Ok(Some(updated)) = db_call(Arc::clone(&state.content.db), move |db| {
                        for sid in &sids_m {
                            let _ = db.attach_subtitle_speaker_profile(*sid, &pid_m, &id_m);
                        }
                        db.enroll_embedding_into_profile(&pid_m, &norm_emb)
                    })
                    .await
                    {
                        sample_count = Some(updated.sample_count);
                        for sid in sids {
                            if !affected_ids.contains(&sid) {
                                affected_ids.push(sid);
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(ref identity) = identity {
        #[cfg(any(windows, target_os = "linux", test))]
        state
            .content
            .subtitle_output
            .subtitles_speaker_updated(&affected_ids, identity);
    }
    Ok(Json(json!({
        "assigned": true,
        "speaker": identity,
        "profile_id": target_profile_id,
        "vrchat_user_id": target_vrchat_user_id,
        "voiceprint_synced": voiceprint_synced,
        "sample_count": sample_count,
        "updated_subtitle_ids": affected_ids,
    })))
}

pub(super) async fn conversation_audio_summary(
    State(state): State<CaptureContext>,
    Path(conversation_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let summary = db_call(Arc::clone(&state.content.db), move |db| {
        db.conversation_audio_summary(&conversation_id)
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.conversation_audio_summary_failed"))?;
    Ok(Json(json!(summary)))
}

pub(super) async fn reassign_conversation_speaker(
    State(state): State<CaptureContext>,
    Path(conversation_id): Path<String>,
    Json(payload): Json<ReassignConversationSpeakerRequest>,
) -> ApiResult<Json<Value>> {
    let world_name = state
        .integrations
        .vrcx
        .room_snapshot()
        .map(|r| r.world_name)
        .filter(|w| !w.trim().is_empty());
    let (updated_ids, audio_paths, identity, target_pid) =
        db_call(Arc::clone(&state.content.db), move |db| {
            let existing_from = (payload.from_key != "unassigned"
                && payload.from_key != "microphone")
                .then_some(payload.from_key.as_str());
            let (profile, resolved_identity, _) = db
                .resolve_or_create_profile_for_assignment(
                    payload.to_profile_id.as_deref(),
                    payload.vrchat_user_id.as_deref(),
                    payload.display_name.as_deref(),
                    world_name.as_deref(),
                    existing_from,
                )?
                .ok_or_else(|| {
                    crate::error::AppError::validation("Missing target speaker profile or name")
                })?;
            let pid = profile.id;
            if payload.from_key == pid {
                let ids = db.profile_subtitle_ids_in_conversation(&conversation_id, &pid)?;
                let (_, paths) = db
                    .conversation_audio_paths(&conversation_id, Some(std::slice::from_ref(&pid)))?;
                Ok((ids, paths, resolved_identity, pid))
            } else {
                let (ids, paths, identity) =
                    db.reassign_conversation_speaker(&conversation_id, &payload.from_key, &pid)?;
                Ok((ids, paths, identity, pid))
            }
        })
        .await
        .map_err(|error| api_domain_error(error, "speakers.reassign_failed"))?;

    let (voiceprint_synced, sample_count) =
        sync_wav_voiceprints_into_profile(&state, &target_pid, &audio_paths).await;
    #[cfg(any(windows, target_os = "linux", test))]
    state
        .content
        .subtitle_output
        .subtitles_speaker_updated(&updated_ids, &identity);
    Ok(Json(json!({
        "updated_count": updated_ids.len(),
        "profile_id": target_pid,
        "speaker": identity,
        "voiceprint_synced": voiceprint_synced,
        "sample_count": sample_count,
    })))
}

pub(super) async fn subtitle_picker_context(
    State(state): State<CaptureContext>,
    Path(subtitle_id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let room_snapshot = state.capture.room_context.reader().snapshot();
    let (_, live_members) = capture_scene_context(Some(&state.integrations.vrcx), &room_snapshot);
    let model_installed = state
        .capture
        .mod_ext
        .local_engine
        .is_model_installed(SPEAKER_MODEL_ID)
        .await
        .unwrap_or(false);

    let context = db_call(Arc::clone(&state.content.db), move |db| {
        let active_id: Option<String> = db
            .conn()
            .query_row(
                "SELECT id FROM conversations WHERE ended_at IS NULL LIMIT 1",
                [],
                |row| row.get(0),
            )
            .ok();
        db.subtitle_picker_context(subtitle_id, &live_members, active_id.as_deref())
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.picker_context_failed"))?;

    let Some(context) = context else {
        return Err(api_error(
            StatusCode::NOT_FOUND,
            "speakers.subtitle_not_found",
            "Subtitle not found",
        ));
    };

    Ok(Json(json!({
        "subtitle_id": context.subtitle_id,
        "conversation_id": context.conversation_id,
        "current_source": context.current_source,
        "world_name": context.world_name,
        "current_profile": context.current_profile,
        "session_members": context.session_members,
        "saved_profiles": context.saved_profiles,
        "model_id": SPEAKER_MODEL_ID,
        "model_installed": model_installed,
    })))
}

pub(super) async fn mark_subtitle_world(
    State(state): State<CaptureContext>,
    Path(subtitle_id): Path<i64>,
    payload: Option<Json<MarkSubtitleWorldRequest>>,
) -> ApiResult<Json<Value>> {
    let ignore_cluster = payload.map(|Json(p)| p.ignore_cluster).unwrap_or(true);
    let outcome = db_call(Arc::clone(&state.content.db), move |db| {
        db.mark_subtitle_as_world(subtitle_id, ignore_cluster)
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.mark_world_failed"))?;

    let mut ignored_profile_id = outcome.ignored_profile_id.clone();
    if ignore_cluster
        && ignored_profile_id.is_none()
        && let Some(ref rel) = outcome.audio_path
        && let Some(full_path) = safe_rel_recording_path(&recordings_root(&state), rel)
        && let Ok(Ok((samples, sample_rate))) = tokio::task::spawn_blocking(move || {
            crate::mod_ext::db::speakers::read_wav_pcm_f32(&full_path)
        })
        .await
        && let Ok(Some(embedding)) = state
            .capture
            .mod_ext
            .local_engine
            .extract_speaker_embedding(&samples, sample_rate)
            .await
    {
        let world_name = outcome.world_name.clone();
        if let Ok(Some(pid)) = db_call(Arc::clone(&state.content.db), move |db| {
            db.record_ignored_world_embedding(&embedding, world_name.as_deref())
        })
        .await
        {
            ignored_profile_id = Some(pid);
        }
    }

    #[cfg(any(windows, target_os = "linux", test))]
    state
        .content
        .subtitle_output
        .subtitles_speaker_updated(&outcome.affected_subtitle_ids, &outcome.identity);

    Ok(Json(json!({
        "marked_world": true,
        "speaker": outcome.identity,
        "ignored_profile_id": ignored_profile_id,
        "updated_subtitle_ids": outcome.affected_subtitle_ids,
    })))
}

pub(super) async fn conversation_session_members(
    State(state): State<CaptureContext>,
    Path(conversation_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let room_snapshot = state.capture.room_context.reader().snapshot();
    let (_, live_members) = capture_scene_context(Some(&state.integrations.vrcx), &room_snapshot);
    let members = db_call(Arc::clone(&state.content.db), move |db| {
        let active_id: Option<String> = db
            .conn()
            .query_row(
                "SELECT id FROM conversations WHERE ended_at IS NULL LIMIT 1",
                [],
                |row| row.get(0),
            )
            .ok();
        let include_live = active_id.as_deref() == Some(conversation_id.as_str());
        db.conversation_session_members(
            &conversation_id,
            None,
            if include_live { &live_members } else { &[] },
        )
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.conversation_members_failed"))?;
    Ok(Json(json!({ "members": members })))
}

pub(super) async fn mark_conversation_speaker_world(
    State(state): State<CaptureContext>,
    Path(conversation_id): Path<String>,
    Json(payload): Json<MarkConversationWorldRequest>,
) -> ApiResult<Json<Value>> {
    let outcome = db_call(Arc::clone(&state.content.db), move |db| {
        db.mark_conversation_speaker_as_world(&conversation_id, &payload.from_key)
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.mark_world_failed"))?;

    let mut ignored_profile_id = outcome.ignored_profile_id.clone();
    if ignored_profile_id.is_none()
        && let Some(ref rel) = outcome.audio_path
        && let Some(full_path) = safe_rel_recording_path(&recordings_root(&state), rel)
        && let Ok(Ok((samples, sample_rate))) = tokio::task::spawn_blocking(move || {
            crate::mod_ext::db::speakers::read_wav_pcm_f32(&full_path)
        })
        .await
        && let Ok(Some(embedding)) = state
            .capture
            .mod_ext
            .local_engine
            .extract_speaker_embedding(&samples, sample_rate)
            .await
    {
        let world_name = outcome.world_name.clone();
        if let Ok(Some(pid)) = db_call(Arc::clone(&state.content.db), move |db| {
            db.record_ignored_world_embedding(&embedding, world_name.as_deref())
        })
        .await
        {
            ignored_profile_id = Some(pid);
        }
    }

    #[cfg(any(windows, target_os = "linux", test))]
    state
        .content
        .subtitle_output
        .subtitles_speaker_updated(&outcome.affected_subtitle_ids, &outcome.identity);

    Ok(Json(json!({
        "marked_world": true,
        "updated_count": outcome.affected_subtitle_ids.len(),
        "speaker": outcome.identity,
        "ignored_profile_id": ignored_profile_id,
    })))
}

pub(super) async fn clear_passerby_speakers(
    State(state): State<CaptureContext>,
) -> ApiResult<Json<Value>> {
    let removed = db_call(Arc::clone(&state.content.db), |db| {
        db.clear_passerby_profiles()
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.clear_passerby_failed"))?;
    Ok(Json(json!({ "removed_count": removed })))
}

pub(super) async fn purge_cached_audio(
    State(state): State<CaptureContext>,
) -> ApiResult<Json<Value>> {
    let (cleared_subtitles, deleted_files) = crate::mod_ext::tasks::purge_all_cached_audio_now(
        Arc::clone(&state.content.db),
        recordings_root(&state),
    )
    .await
    .map_err(|error| api_domain_error(error, "speakers.audio_purge_failed"))?;
    Ok(Json(json!({
        "cleared_subtitles": cleared_subtitles,
        "deleted_files": deleted_files,
    })))
}

pub(super) async fn subtitle_audio(
    State(state): State<CaptureContext>,
    Path(subtitle_id): Path<i64>,
) -> ApiResult<impl IntoResponse> {
    let rel_path = db_call(Arc::clone(&state.content.db), move |db| {
        db.subtitle_audio_path(subtitle_id)
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.audio_lookup_failed"))?;

    let Some(rel_path) = rel_path.filter(|p| !p.trim().is_empty()) else {
        return Err(api_error(
            StatusCode::NOT_FOUND,
            "speakers.audio_not_found",
            "No audio recording is stored for this subtitle",
        ));
    };
    if rel_path.contains("..") || rel_path.starts_with('/') || rel_path.starts_with('\\') {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "speakers.audio_invalid_path",
            "Invalid audio recording path",
        ));
    }
    let recordings_dir = recordings_root(&state);
    let full_path = recordings_dir.join(&rel_path);
    let disk_bytes = tokio::fs::read(&full_path).await.map_err(|_| {
        api_error(
            StatusCode::NOT_FOUND,
            "speakers.audio_file_missing",
            "Audio recording file is missing on disk",
        )
    })?;
    let wav_bytes = tokio::task::spawn_blocking(move || {
        crate::mod_ext::db::audio_vault::open_audio_bytes(&recordings_dir, &disk_bytes)
    })
    .await
    .map_err(|_| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "speakers.audio_decrypt_failed",
            "Audio playback decrypt task failed",
        )
    })?
    .map_err(|_| {
        api_error(
            StatusCode::NOT_FOUND,
            "speakers.audio_decrypt_failed",
            "Audio recording could not be decrypted",
        )
    })?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        wav_bytes,
    ))
}

pub(super) async fn list_worlds(
    State(state): State<CaptureContext>,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<Value>> {
    let worlds = db_call(Arc::clone(&state.content.db), move |db| {
        db.list_recorded_worlds(query.q.as_deref())
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.worlds_failed"))?;
    Ok(Json(json!({ "worlds": worlds })))
}

pub(super) async fn world_timeline(
    State(state): State<CaptureContext>,
    Query(query): Query<WorldTimelineQuery>,
) -> ApiResult<Json<Value>> {
    let timeline = db_call(Arc::clone(&state.content.db), move |db| {
        db.world_timeline(
            &query.world,
            query.q.as_deref(),
            query.limit,
            query.before_id,
        )
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.world_timeline_failed"))?;
    Ok(Json(json!(timeline)))
}

pub(super) async fn identify_test(
    State(state): State<CaptureContext>,
    Json(payload): Json<IdentifyTestRequest>,
) -> ApiResult<Json<Value>> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(payload.pcm_b64.trim())
        .map_err(|error| {
            api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "speakers.invalid_audio",
                format!("Invalid base64 PCM: {error}"),
            )
        })?;
    let samples: Vec<f32> = if payload.format.eq_ignore_ascii_case("f32") {
        if !raw.len().is_multiple_of(4) {
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "speakers.invalid_audio",
                "f32 PCM length must be a multiple of 4 bytes",
            ));
        }
        raw.chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect()
    } else {
        if !raw.len().is_multiple_of(2) {
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "speakers.invalid_audio",
                "i16 PCM length must be a multiple of 2 bytes",
            ));
        }
        raw.chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
            .collect()
    };

    let started = std::time::Instant::now();
    let embedding = state
        .capture
        .mod_ext
        .local_engine
        .extract_speaker_embedding(&samples, payload.sample_rate)
        .await
        .map_err(|detail| {
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "speakers.embedding_failed",
                detail,
            )
        })?;
    let embed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let embedding_dim = embedding.as_ref().map(Vec::len);

    let room_snapshot = state.capture.room_context.reader().snapshot();
    let (live_world, live_members) =
        capture_scene_context(Some(&state.integrations.vrcx), &room_snapshot);
    let world_name = payload.world_name.or(live_world);
    let room_members = payload.room_members.unwrap_or(live_members);
    let room_members_json = (!room_members.is_empty())
        .then(|| serde_json::to_string(&room_members).ok())
        .flatten();
    let text = payload.text;
    let language = payload.language;
    let translation_text = payload.translation;
    let target_language = payload.target_language.unwrap_or_else(|| "zh-Hans".into());
    let known_uid = payload.known_vrchat_user_id;
    let known_name = payload.known_display_name;
    let save_subtitle = payload.save_subtitle;
    let recordings_dir = state
        .config
        .config_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("recordings");
    let sample_rate = payload.sample_rate;

    let (matched, subtitle_id) = db_call(Arc::clone(&state.content.db), move |db| {
        let matched = db.match_or_enroll_speaker(
            embedding.as_deref(),
            known_uid.as_deref(),
            known_name.as_deref(),
            world_name.as_deref(),
        )?;
        let mut subtitle_id = None;
        if save_subtitle
            && let Some(text) = text.as_deref().map(str::trim).filter(|t| !t.is_empty())
        {
            let subtitle = Subtitle {
                id: None,
                conversation_id: None,
                text: text.to_owned(),
                speaker: matched.as_ref().map(|m| m.identity.clone()),
                language,
                started_at: None,
                ended_at: None,
                source: "speaker".into(),
                created_at: now_iso8601(),
                translations: Vec::new(),
            };
            let saved = db.add_subtitle(&subtitle)?;
            let sid = saved.id.expect("saved subtitle id");
            if db.speaker_settings()?.save_audio_recordings
                && let Ok(rel_path) = crate::mod_ext::db::speakers::save_utterance_wav(
                    &recordings_dir,
                    saved.conversation_id.as_deref().unwrap_or("default"),
                    sid,
                    &samples,
                    sample_rate,
                )
            {
                let _ = db.set_subtitle_audio_path(sid, &rel_path);
            }
            if world_name.is_some() || room_members_json.is_some() {
                db.set_subtitle_scene_context(
                    sid,
                    world_name.as_deref(),
                    room_members_json.as_deref(),
                )?;
            }
            if let Some(ref m) = matched {
                db.attach_subtitle_speaker_profile(sid, &m.profile.id, &m.identity)?;
            }
            if let Some(tr) = translation_text
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                let record = SubtitleTranslation {
                    source_group: None,
                    text: tr.to_owned(),
                    source_language: saved.language.clone(),
                    target_language,
                    provider: "voiceprint_test".into(),
                    model: None,
                    created_at: now_iso8601(),
                };
                let _ = db.save_translation(sid, &record);
            }
            subtitle_id = Some(sid);
        }
        Ok((matched, subtitle_id))
    })
    .await
    .map_err(|error| api_domain_error(error, "speakers.identify_failed"))?;

    Ok(Json(json!({
        "match": matched,
        "subtitle_id": subtitle_id,
        "embed_ms": (embed_ms * 10.0).round() / 10.0,
        "embedding_dim": embedding_dim,
    })))
}
