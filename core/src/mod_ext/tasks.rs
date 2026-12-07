//! VRCS-mod background task helpers extracted from `core/src/startup/tasks.rs`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::conversation_titles;
use crate::mod_ext::db::conversations::{RoomSyncOptions, VrchatRoomSyncOutcome};
use crate::mod_ext::db::subtitles::{AUDIO_RETENTION_DAYS, delete_unreferenced_audio_files};
use crate::mod_ext::room_format::DetectedVrchatRoom;
use crate::mod_ext::segments;
use crate::mod_ext::summary;
use crate::server::{self, AppState, ServiceContext};

const AUDIO_CLEANUP_INITIAL_DELAY: Duration = Duration::from_secs(15);
const AUDIO_CLEANUP_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// Auto-rotates or stamps the active conversation on VRChat room/instance change when enabled.
/// Invoked sequentially before `record_room_marker` so the new world's marker is always recorded
/// inside the newly created conversation.
pub(crate) async fn maybe_rotate_conversation_for_world(
    state: &AppState,
    room: Option<DetectedVrchatRoom>,
) {
    let Some(room) = room else {
        return;
    };
    let ai_title_configured = {
        let config = state.config.config.read().expect("config lock");
        config.conversation_titles.auto_generate
            && conversation_titles::configuration(&config).is_some()
    };
    let capture_active = state
        .capture
        .capture_requested
        .load(std::sync::atomic::Ordering::SeqCst)
        || state
            .capture
            .network_capture_requested
            .load(std::sync::atomic::Ordering::SeqCst);
    let catalog_tx = state.content.conversation_catalog_tx.clone();
    let result = server::db_call(Arc::clone(&state.content.db), move |db| {
        let speaker_settings = db.speaker_settings()?;
        let mod_settings = db.mod_conversation_settings()?;
        let rotate_on_change =
            speaker_settings.auto_new_conversation && mod_settings.title_display_mode == "world";
        if !rotate_on_change && !capture_active {
            return Ok(None);
        }
        let auto_generate_title =
            mod_settings.title_display_mode == "ai" && ai_title_configured;
        let outcome = db.sync_active_conversation_for_vrchat_room_with_options(
            &room,
            RoomSyncOptions {
                auto_generate_title,
                rotate_on_change,
                title_display_mode: mod_settings.title_display_mode,
                world_title_parts: mod_settings.world_title_parts,
            },
        )?;
        Ok(Some(outcome))
    })
    .await;

    match result {
        Ok(Some(VrchatRoomSyncOutcome::Continued { catalog, changed })) => {
            if changed {
                let _ = catalog_tx.send(catalog);
            }
        }
        Ok(Some(VrchatRoomSyncOutcome::Stamped { catalog })) => {
            let _ = catalog_tx.send(catalog);
        }
        Ok(Some(VrchatRoomSyncOutcome::Rotated {
            catalog,
            archived_conversation_id,
            title_job,
        })) => {
            let _ = catalog_tx.send(catalog);
            let service = ServiceContext::from_app(state);
            if let Some(job) = title_job {
                conversation_titles::spawn(service.clone(), job, true);
            }
            summary::maybe_spawn_auto_summary_for_conversation(
                service.clone(),
                archived_conversation_id.clone(),
            );
            segments::maybe_spawn_auto_for_conversation(service, archived_conversation_id);
        }
        Ok(None) => {}
        Err(error) => {
            tracing::warn!(%error, "Could not auto-sync conversation on VRChat room change");
        }
    }
}

/// D05 background audio retention task: runs once ~15s after startup and then every 6 hours,
/// removing unkept `.wav` recordings older than 7 days while preserving all subtitle text and
/// translations.
pub(crate) fn spawn_audio_retention_cleanup(
    state: Arc<AppState>,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    let recordings_dir: PathBuf = state
        .config
        .config_path
        .parent()
        .map(|p| p.join("recordings"))
        .unwrap_or_else(|| PathBuf::from("recordings"));
    tokio::spawn(async move {
        tokio::select! {
            _ = tokio::time::sleep(AUDIO_CLEANUP_INITIAL_DELAY) => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
        }
        run_audio_cleanup_once(&state, &recordings_dir).await;

        let mut interval = tokio::time::interval(AUDIO_CLEANUP_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Consume the immediate first tick since we just ran the initial pass.
        interval.tick().await;
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    run_audio_cleanup_once(&state, &recordings_dir).await;
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
        }
    })
}

async fn run_audio_cleanup_once(state: &AppState, recordings_dir: &std::path::Path) {
    let plan = match server::db_call(Arc::clone(&state.content.db), move |db| {
        db.clear_expired_audio_references(AUDIO_RETENTION_DAYS)
    })
    .await
    {
        Ok(plan) => plan,
        Err(error) => {
            tracing::warn!(%error, "Expired audio retention cleanup failed");
            return;
        }
    };
    let deleted_files = if plan.files_to_delete.is_empty() {
        0
    } else {
        let dir = recordings_dir.to_path_buf();
        let files = plan.files_to_delete;
        match tokio::task::spawn_blocking(move || delete_unreferenced_audio_files(&dir, &files))
            .await
        {
            Ok(count) => count,
            Err(error) => {
                tracing::warn!(%error, "Expired audio file deletion task failed");
                0
            }
        }
    };
    if plan.cleared_subtitles > 0 || deleted_files > 0 {
        tracing::info!(
            cleared_subtitles = plan.cleared_subtitles,
            deleted_files,
            retained_shared_files = plan.retained_shared_files,
            retention_days = AUDIO_RETENTION_DAYS,
            "Cleaned up expired audio recordings"
        );
    }
}
