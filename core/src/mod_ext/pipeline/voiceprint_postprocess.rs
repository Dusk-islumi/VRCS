use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::db::Database;
use crate::mod_ext::local_engine::LocalEngineRuntime;
use crate::models::SpeakerIdentity;
use crate::subtitle_output::SubtitleLifecyclePublisher;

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
    utterance_audio: Option<(Vec<f32>, u32)>,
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
    if !has_audio && !has_known_uid {
        return;
    }
    tokio::spawn(async move {
        let settings = {
            let db = Arc::clone(&database);
            tokio::task::spawn_blocking(move || {
                db.lock()
                    .ok()
                    .and_then(|guard| guard.speaker_settings().ok())
                    .unwrap_or_default()
            })
            .await
            .unwrap_or_default()
        };

        // 1) 后台保存原始 16kHz PCM16 WAV 录音，并关联到同一轮拆分出的全部句子
        if settings.save_audio_recordings
            && let Some(rec_dir) = recordings_dir
            && let Some((ref samples, sample_rate)) = utterance_audio
            && samples.len() * 10 >= sample_rate as usize * 2
        {
            let conv = conversation_id.unwrap_or_else(|| "default".into());
            let samples_clone = samples.clone();
            let ids_for_wav = subtitle_ids.clone();
            let db = Arc::clone(&database);
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(rel_path) = crate::mod_ext::db::speakers::save_utterance_wav(
                    &rec_dir,
                    &conv,
                    primary_subtitle_id,
                    &samples_clone,
                    sample_rate,
                ) && let Ok(guard) = db.lock()
                {
                    for sid in ids_for_wav {
                        let _ = guard.set_subtitle_audio_path(sid, &rel_path);
                    }
                }
            })
            .await;
        }

        // 2) 后台声纹提取与聚类绑定（仅 speaker 轨道）
        if !run_voiceprint || !settings.enabled {
            return;
        }
        let audio_duration_sec = utterance_audio.as_ref().and_then(|(samples, sr)| {
            (*sr > 0 && !samples.is_empty()).then(|| samples.len() as f32 / *sr as f32)
        });
        let embedding = if has_enough_for_voiceprint
            && let Some(engine) = engine
            && let Some((samples, sample_rate)) = utterance_audio
        {
            match engine
                .extract_speaker_embedding(&samples, sample_rate)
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
        if embedding.is_none() && !has_known_uid {
            return;
        }
        let known_uid = known_speaker.as_ref().and_then(|s| s.user_id.clone());
        let known_name = known_speaker.as_ref().and_then(|s| s.display_name.clone());
        let db = Arc::clone(&database);
        let ids_for_sp = subtitle_ids.clone();
        let matched = tokio::task::spawn_blocking(move || {
            let guard = db
                .lock()
                .map_err(|_| "Database lock unavailable".to_string())?;
            let result = guard
                .match_or_enroll_speaker_with_duration(
                    embedding.as_deref(),
                    known_uid.as_deref(),
                    known_name.as_deref(),
                    world_name.as_deref(),
                    audio_duration_sec,
                )
                .map_err(|e| e.to_string())?;
            if let Some(ref matched) = result {
                for sid in ids_for_sp {
                    let _ = guard.attach_subtitle_speaker_profile(
                        sid,
                        &matched.profile.id,
                        &matched.identity,
                    );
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
    });
}
