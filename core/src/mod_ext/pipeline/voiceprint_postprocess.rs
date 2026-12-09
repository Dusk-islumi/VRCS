use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::db::Database;
use crate::mod_ext::db::speakers::SceneMember;
use crate::mod_ext::local_engine::LocalEngineRuntime;
use crate::mod_ext::output_router;
use crate::models::SpeakerIdentity;
use crate::subtitle_output::SubtitleLifecyclePublisher;

const SPEAKER_SETTINGS_CACHE_TTL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
struct CachedSpeakerFlags {
    db_key: usize,
    voiceprint_enabled: bool,
    save_audio_recordings: bool,
    fetched_at: Instant,
}

static SPEAKER_FLAGS_CACHE: OnceLock<Mutex<Option<CachedSpeakerFlags>>> = OnceLock::new();

fn cached_speaker_flags(db_key: usize, now: Instant) -> Option<(bool, bool)> {
    let cache = SPEAKER_FLAGS_CACHE.get_or_init(|| Mutex::new(None));
    let guard = cache.lock().ok()?;
    let entry = (*guard)?;
    if entry.db_key == db_key && now.saturating_duration_since(entry.fetched_at) < SPEAKER_SETTINGS_CACHE_TTL {
        Some((entry.voiceprint_enabled, entry.save_audio_recordings))
    } else {
        None
    }
}

fn store_speaker_flags(
    db_key: usize,
    voiceprint_enabled: bool,
    save_audio_recordings: bool,
    now: Instant,
) {
    output_router::set_voiceprint_matching_enabled(voiceprint_enabled);
    let cache = SPEAKER_FLAGS_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(CachedSpeakerFlags {
            db_key,
            voiceprint_enabled,
            save_audio_recordings,
            fetched_at: now,
        });
    }
}

pub(crate) fn invalidate_speaker_flags_cache() {
    let cache = SPEAKER_FLAGS_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = cache.lock() {
        *guard = None;
    }
}

async fn load_speaker_flags(database: &Arc<Mutex<Database>>) -> (bool, bool) {
    let db_key = Arc::as_ptr(database) as usize;
    let now = Instant::now();
    if let Some(flags) = cached_speaker_flags(db_key, now) {
        return flags;
    }
    let db = Arc::clone(database);
    let settings = tokio::task::spawn_blocking(move || {
        db.lock()
            .ok()
            .map(|guard| {
                guard.sync_output_router_speaker_policies();
                guard.speaker_settings().unwrap_or_default()
            })
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    store_speaker_flags(
        db_key,
        settings.enabled,
        settings.save_audio_recordings,
        Instant::now(),
    );
    (settings.enabled, settings.save_audio_recordings)
}

pub(crate) async fn check_utterance_blacklisted(
    database: &Arc<Mutex<Database>>,
    engine: Option<&Arc<LocalEngineRuntime>>,
    known_speaker: Option<&SpeakerIdentity>,
    utterance_audio: Option<&(Vec<f32>, u32)>,
) -> (bool, Option<Vec<f32>>) {
    if output_router::is_blacklisted_speaker(known_speaker) {
        return (true, None);
    }
    let (voiceprint_enabled, _) = load_speaker_flags(database).await;
    if !voiceprint_enabled || !output_router::has_blacklist_profiles() {
        return (false, None);
    }
    let known_uid = known_speaker.and_then(|s| s.user_id.clone());
    let has_enough_for_voiceprint = utterance_audio
        .is_some_and(|(samples, sr)| *sr > 0 && samples.len() * 20 >= (*sr as usize) * 9);
    let embedding = if has_enough_for_voiceprint
        && let Some(engine) = engine
        && let Some((samples, sr)) = utterance_audio
    {
        engine.extract_speaker_embedding(samples, *sr).await.ok().flatten()
    } else {
        None
    };
    if embedding.is_none() && known_uid.as_deref().is_none_or(|u| u.trim().is_empty()) {
        return (false, None);
    }
    let db = Arc::clone(database);
    let emb_for_check = embedding.clone();
    let blocked = tokio::task::spawn_blocking(move || {
        db.lock()
            .ok()
            .and_then(|guard| {
                guard
                    .is_speaker_blacklisted(emb_for_check.as_deref(), known_uid.as_deref())
                    .ok()
            })
            .unwrap_or(false)
    })
    .await
    .unwrap_or(false);
    (blocked, if blocked { None } else { embedding })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_audio_and_voiceprint_postprocess_many(
    database: Arc<Mutex<Database>>,
    engine: Option<Arc<LocalEngineRuntime>>,
    output: SubtitleLifecyclePublisher,
    recordings_dir: Option<PathBuf>,
    subtitle_ids: Vec<i64>,
    conversation_id: Option<String>,
    run_voiceprint: bool,
    known_speaker: Option<SpeakerIdentity>,
    world_name: Option<String>,
    room_members: Vec<SceneMember>,
    utterance_audio: Option<(Vec<f32>, u32)>,
    precomputed_embedding: Option<Vec<f32>>,
) {
    if subtitle_ids.is_empty() {
        return;
    }
    let primary_subtitle_id = subtitle_ids[0];
    let has_known_uid = run_voiceprint
        && known_speaker
            .as_ref()
            .and_then(|s| s.user_id.as_deref())
            .is_some_and(|uid| !uid.trim().is_empty());
    let has_audio = utterance_audio
        .as_ref()
        .is_some_and(|(samples, sr)| *sr > 0 && !samples.is_empty());
    // 支持低至 0.45 秒的短句提取声纹（适配 0.2s–0.4s 极速断句）
    let has_enough_for_voiceprint = run_voiceprint
        && utterance_audio
            .as_ref()
            .is_some_and(|(samples, sr)| *sr > 0 && samples.len() * 20 >= (*sr as usize) * 9);

    // Synchronously hint OSC to skip the 320ms VOICEPRINT_GRACE when no voiceprint match can occur
    // (short < 0.45s clip, missing engine, or voiceprint disabled).
    if known_speaker.is_none() {
        let db_key = Arc::as_ptr(&database) as usize;
        let voiceprint_disabled = !output_router::is_voiceprint_matching_enabled()
            || cached_speaker_flags(db_key, Instant::now())
                .is_some_and(|(vp_enabled, _)| !vp_enabled);
        let cannot_extract_voiceprint =
            !run_voiceprint || !has_enough_for_voiceprint || engine.is_none() || voiceprint_disabled;
        if cannot_extract_voiceprint {
            for &sid in &subtitle_ids {
                output_router::mark_subtitle_no_voiceprint(sid);
            }
        }
    }

    if !has_audio && !has_known_uid {
        return;
    }
    let shared_audio = utterance_audio.map(Arc::new);
    tokio::spawn(async move {
        let (voiceprint_enabled, save_audio_recordings) = load_speaker_flags(&database).await;

        // 1) Launch pure-disk WAV write concurrently without touching the SQLite lock,
        //    so CAM++ voiceprint extraction never waits behind disk I/O or a WAV DB lock.
        let mut wav_task = if save_audio_recordings
            && let Some(rec_dir) = recordings_dir
            && let Some(ref audio) = shared_audio
            && audio.0.len() * 10 >= audio.1 as usize * 2
        {
            let conv = conversation_id.unwrap_or_else(|| "default".into());
            let audio_for_wav = Arc::clone(audio);
            Some(tokio::task::spawn_blocking(move || {
                crate::mod_ext::db::speakers::save_utterance_wav(
                    &rec_dir,
                    &conv,
                    primary_subtitle_id,
                    &audio_for_wav.0,
                    audio_for_wav.1,
                )
                .ok()
            }))
        } else {
            None
        };

        // 2) Run CAM++ voiceprint extraction immediately (in parallel with WAV disk write)
        //    so `subtitles_speaker_updated` completes well inside OSC `VOICEPRINT_GRACE` (320ms).
        if run_voiceprint && voiceprint_enabled {
            let audio_duration_sec = shared_audio.as_ref().and_then(|audio| {
                (audio.1 > 0 && !audio.0.is_empty()).then(|| audio.0.len() as f32 / audio.1 as f32)
            });
            let embedding = if precomputed_embedding.is_some() {
                precomputed_embedding
            } else if has_enough_for_voiceprint
                && let Some(engine) = engine
                && let Some(ref audio) = shared_audio
            {
                match engine
                    .extract_speaker_embedding(&audio.0, audio.1)
                    .await
                {
                    Ok(vec) => vec,
                    Err(error) => {
                        tracing::debug!(%error, "Speaker voiceprint extraction skipped");
                        None
                    }
                }
            } else {
                None
            };

            if embedding.is_some() || has_known_uid {
                // If WAV disk write already finished while CAM++ ran, piggyback its DB path update
                // into the exact same SQLite lock so we only lock the DB once.
                let finished_wav_path = if wav_task
                    .as_ref()
                    .is_some_and(tokio::task::JoinHandle::is_finished)
                {
                    wav_task.take().unwrap().await.ok().flatten()
                } else {
                    None
                };

                let known_uid = known_speaker.as_ref().and_then(|s| s.user_id.clone());
                let known_name = known_speaker.as_ref().and_then(|s| s.display_name.clone());
                let room_member_user_ids: Vec<String> = room_members
                    .iter()
                    .filter(|m| !m.is_self)
                    .filter_map(|m| m.user_id.clone())
                    .collect();
                let friend_user_ids: Vec<String> = room_members
                    .iter()
                    .filter(|m| !m.is_self && m.is_friend)
                    .filter_map(|m| m.user_id.clone())
                    .collect();
                let known_is_friend = known_uid
                    .as_deref()
                    .is_some_and(|uid| friend_user_ids.iter().any(|f| f.eq_ignore_ascii_case(uid)));
                let db = Arc::clone(&database);
                let ids_for_sp = subtitle_ids.clone();
                let matched = tokio::task::spawn_blocking(move || {
                    let guard = db
                        .lock()
                        .map_err(|_| "Database lock unavailable".to_string())?;
                    if let Some(ref rel_path) = finished_wav_path {
                        for &sid in &ids_for_sp {
                            let _ = guard.set_subtitle_audio_path(sid, rel_path);
                        }
                    }
                    let result = guard
                        .match_or_enroll_speaker_with_context(
                            embedding.as_deref(),
                            known_uid.as_deref(),
                            known_name.as_deref(),
                            known_is_friend,
                            world_name.as_deref(),
                            &room_member_user_ids,
                            &friend_user_ids,
                            audio_duration_sec,
                        )
                        .map_err(|e| e.to_string())?;
                    if let Some(ref matched) = result {
                        if matched.matched_by == "ignored_world" {
                            let world_json = serde_json::to_string(&matched.identity)
                                .expect("serializable world identity");
                            for sid in ids_for_sp {
                                let _ = guard.conn().execute(
                                    "UPDATE subtitles
                                     SET source = 'world', speaker_profile_id = NULL, speaker = ?1
                                     WHERE id = ?2",
                                    rusqlite::params![&world_json, sid],
                                );
                            }
                        } else {
                            for sid in ids_for_sp {
                                let _ = guard.attach_subtitle_speaker_profile(
                                    sid,
                                    &matched.profile.id,
                                    &matched.identity,
                                );
                            }
                        }
                    }
                    Ok::<_, String>(result)
                })
                .await;

                if let Ok(Ok(Some(matched))) = matched {
                    tracing::debug!(
                        subtitle_id = primary_subtitle_id,
                        speaker = %matched.profile.display_name,
                        matched_by = matched.matched_by,
                        confidence = matched.confidence,
                        "Attached voiceprint speaker profile"
                    );
                    let _ = &output;
                    #[cfg(any(windows, target_os = "linux", test))]
                    output.subtitles_speaker_updated(&subtitle_ids, &matched.identity);
                }
            }
        }

        // 3) Persist the WAV relative path if it was not already piggybacked into step 2.
        if let Some(handle) = wav_task
            && let Ok(Some(rel_path)) = handle.await
        {
            let db = Arc::clone(&database);
            let ids_for_wav = subtitle_ids;
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(guard) = db.lock() {
                    for sid in ids_for_wav {
                        let _ = guard.set_subtitle_audio_path(sid, &rel_path);
                    }
                }
            })
            .await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    struct RestoreVoiceprintFlag;
    impl Drop for RestoreVoiceprintFlag {
        fn drop(&mut self) {
            output_router::set_voiceprint_matching_enabled(true);
            invalidate_speaker_flags_cache();
        }
    }

    #[test]
    fn invalidate_speaker_flags_cache_clears_entry_and_syncs_atomic() {
        let _vp_guard = output_router::VOICEPRINT_FLAG_TEST_LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let _restore = RestoreVoiceprintFlag;
        let now = Instant::now();
        let synthetic_db_key = 0xDEAD_BEEFusize;

        // Simulate cached disabled state -> then user enables voiceprint in settings.
        store_speaker_flags(synthetic_db_key, false, false, now);
        assert_eq!(cached_speaker_flags(synthetic_db_key, now), Some((false, false)));
        assert!(!output_router::is_voiceprint_matching_enabled());

        invalidate_speaker_flags_cache();
        output_router::set_voiceprint_matching_enabled(true);
        assert_eq!(cached_speaker_flags(synthetic_db_key, now), None);
        assert!(output_router::is_voiceprint_matching_enabled());

        // Simulate cached enabled state -> then user disables voiceprint in settings.
        store_speaker_flags(synthetic_db_key, true, true, now);
        assert_eq!(cached_speaker_flags(synthetic_db_key, now), Some((true, true)));
        assert!(output_router::is_voiceprint_matching_enabled());

        invalidate_speaker_flags_cache();
        output_router::set_voiceprint_matching_enabled(false);
        assert_eq!(cached_speaker_flags(synthetic_db_key, now), None);
        assert!(!output_router::is_voiceprint_matching_enabled());
    }
}
