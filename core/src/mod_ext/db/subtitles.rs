use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::Serialize;

use crate::db::Database;
use crate::error::AppResult;
use crate::models::SpeakerIdentity;

pub(crate) const AUDIO_RETENTION_DAYS: i64 = 7;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AudioKeepUpdate {
    pub(crate) subtitle_ids: Vec<i64>,
    pub(crate) kept: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AudioKeepError {
    SubtitleNotFound,
    AudioMissing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AudioRetentionClip {
    pub(crate) has_audio: bool,
    pub(crate) kept: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AudioCleanupReport {
    pub(crate) cleared_subtitles: usize,
    pub(crate) deleted_files: usize,
    pub(crate) retained_shared_files: usize,
}

pub(crate) fn safe_recording_path(recordings_dir: &Path, rel_path: &str) -> Option<PathBuf> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains("..")
    {
        return None;
    }
    let rel = Path::new(trimmed);
    let mut has_component = false;
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => has_component = true,
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => return None,
        }
    }
    has_component.then(|| recordings_dir.join(rel))
}

fn is_older_than_cutoff(created_at: &str, cutoff: DateTime<Utc>, cutoff_iso: &str) -> bool {
    let trimmed = created_at.trim();
    if let Ok(parsed) = DateTime::parse_from_rfc3339(trimmed) {
        parsed.with_timezone(&Utc) < cutoff
    } else {
        trimmed < cutoff_iso
    }
}

impl Database {
    pub(crate) fn set_subtitle_scene_context(
        &self,
        subtitle_id: i64,
        world_name: Option<&str>,
        room_members_json: Option<&str>,
    ) -> AppResult<()> {
        self.conn().execute(
            "UPDATE subtitles SET world_name = ?1, room_members = ?2 WHERE id = ?3",
            params![world_name, room_members_json, subtitle_id],
        )?;
        Ok(())
    }

    pub(crate) fn attach_subtitle_speaker_profile(
        &self,
        subtitle_id: i64,
        profile_id: &str,
        speaker: &SpeakerIdentity,
    ) -> AppResult<()> {
        let speaker_json = serde_json::to_string(speaker).expect("serializable speaker identity");
        self.conn().execute(
            "UPDATE subtitles SET speaker_profile_id = ?1, speaker = ?2 WHERE id = ?3",
            params![profile_id, speaker_json, subtitle_id],
        )?;
        Ok(())
    }

    pub(crate) fn set_subtitle_audio_path(
        &self,
        subtitle_id: i64,
        audio_path: &str,
    ) -> AppResult<()> {
        self.conn().execute(
            "UPDATE subtitles SET audio_path = ?1 WHERE id = ?2",
            params![audio_path, subtitle_id],
        )?;
        Ok(())
    }

    pub(crate) fn subtitle_audio_path(&self, subtitle_id: i64) -> AppResult<Option<String>> {
        self.conn()
            .query_row(
                "SELECT audio_path FROM subtitles WHERE id = ?1",
                params![subtitle_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(Into::into)
    }

    /// Marks the subtitle and all sibling split-sentence subtitles sharing the same `audio_path`
    /// as kept (or not kept) for D05 7-day audio retention.
    pub(crate) fn set_subtitle_audio_kept(
        &mut self,
        subtitle_id: i64,
        kept: bool,
    ) -> AppResult<Result<AudioKeepUpdate, AudioKeepError>> {
        let transaction = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<Option<String>> = transaction
            .query_row(
                "SELECT audio_path FROM subtitles WHERE id = ?1",
                params![subtitle_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        let Some(audio_path) = existing else {
            return Ok(Err(AudioKeepError::SubtitleNotFound));
        };
        let Some(audio_path) = audio_path.filter(|p| !p.trim().is_empty()) else {
            return Ok(Err(AudioKeepError::AudioMissing));
        };

        let mut stmt = transaction.prepare(
            "SELECT id FROM subtitles WHERE audio_path = ?1 ORDER BY id ASC",
        )?;
        let subtitle_ids = stmt
            .query_map(params![&audio_path], |row| row.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        transaction.execute(
            "UPDATE subtitles SET audio_kept = ?1 WHERE audio_path = ?2",
            params![i64::from(kept), &audio_path],
        )?;
        transaction.commit()?;

        Ok(Ok(AudioKeepUpdate { subtitle_ids, kept }))
    }

    /// Returns a map of `subtitle_id -> { has_audio: true, kept }` for all subtitles with an
    /// active audio recording in the given conversation. Returns `None` if the conversation does
    /// not exist.
    pub(crate) fn conversation_audio_retention(
        &self,
        conversation_id: &str,
    ) -> AppResult<Option<BTreeMap<i64, AudioRetentionClip>>> {
        let exists: bool = self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
            params![conversation_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(None);
        }
        let mut stmt = self.conn().prepare(
            "SELECT id, COALESCE(audio_kept, 0)
             FROM subtitles
             WHERE conversation_id = ?1
               AND audio_path IS NOT NULL
               AND trim(audio_path) <> ''
             ORDER BY id ASC",
        )?;
        let mut clips = BTreeMap::new();
        let rows = stmt.query_map(params![conversation_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)? != 0))
        })?;
        for row in rows {
            let (id, kept) = row?;
            clips.insert(
                id,
                AudioRetentionClip {
                    has_audio: true,
                    kept,
                },
            );
        }
        Ok(Some(clips))
    }

    /// Cleans up expired (`created_at < now - retention_days`), unkept audio recordings.
    ///
    /// Guarantees:
    /// - Never deletes subtitle rows or translations; only sets `audio_path = NULL` on expired,
    ///   unkept subtitles.
    /// - Only unlinks a physical `.wav` file when zero remaining subtitle rows reference it
    ///   (protecting shared WAVs when any sibling row is kept or still within retention).
    /// - Validates relative paths against directory traversal before touching disk and removes
    ///   now-empty conversation recording subdirectories.
    pub(crate) fn cleanup_expired_audio_recordings(
        &mut self,
        recordings_dir: &Path,
        retention_days: i64,
    ) -> AppResult<AudioCleanupReport> {
        let cutoff = Utc::now() - Duration::days(retention_days.max(1));
        let cutoff_iso = cutoff.to_rfc3339_opts(chrono::SecondsFormat::Micros, true);

        let (cleared_subtitles, files_to_delete, retained_shared_files) = {
            let transaction = self
                .conn_mut()
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut stmt = transaction.prepare(
                "SELECT id, audio_path, created_at
                 FROM subtitles
                 WHERE audio_path IS NOT NULL
                   AND trim(audio_path) <> ''
                   AND COALESCE(audio_kept, 0) = 0",
            )?;
            let candidates = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            drop(stmt);

            let mut expired_ids = Vec::new();
            let mut candidate_paths = HashSet::new();
            for (id, audio_path, created_at) in candidates {
                if is_older_than_cutoff(&created_at, cutoff, &cutoff_iso) {
                    expired_ids.push(id);
                    let trimmed = audio_path.trim().to_owned();
                    if !trimmed.is_empty() {
                        candidate_paths.insert(trimmed);
                    }
                }
            }

            if expired_ids.is_empty() {
                return Ok(AudioCleanupReport::default());
            }

            let mut cleared = 0usize;
            {
                let mut clear_stmt = transaction.prepare(
                    "UPDATE subtitles
                     SET audio_path = NULL
                     WHERE id = ?1 AND COALESCE(audio_kept, 0) = 0",
                )?;
                for id in &expired_ids {
                    cleared += clear_stmt.execute(params![id])?;
                }
            }

            let mut to_delete = Vec::new();
            let mut retained_shared = 0usize;
            {
                let mut ref_stmt = transaction.prepare(
                    "SELECT COUNT(*)
                     FROM subtitles
                     WHERE audio_path IS NOT NULL AND trim(audio_path) = ?1",
                )?;
                for rel_path in candidate_paths {
                    let remaining_refs: i64 =
                        ref_stmt.query_row(params![&rel_path], |row| row.get(0))?;
                    if remaining_refs == 0 {
                        to_delete.push(rel_path);
                    } else {
                        retained_shared += 1;
                    }
                }
            }

            transaction.commit()?;
            (cleared, to_delete, retained_shared)
        };

        let mut deleted_files = 0usize;
        for rel_path in &files_to_delete {
            let Some(full_path) = safe_recording_path(recordings_dir, rel_path) else {
                tracing::warn!(
                    audio_path = %rel_path,
                    "Skipping unsafe audio recording path during retention cleanup"
                );
                continue;
            };
            match std::fs::remove_file(&full_path) {
                Ok(()) => {
                    deleted_files += 1;
                    cleanup_empty_parent_dir(&full_path, recordings_dir);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    cleanup_empty_parent_dir(&full_path, recordings_dir);
                }
                Err(error) => {
                    tracing::warn!(
                        path = %full_path.display(),
                        %error,
                        "Failed to remove expired audio recording"
                    );
                }
            }
        }

        Ok(AudioCleanupReport {
            cleared_subtitles,
            deleted_files,
            retained_shared_files,
        })
    }
}

fn cleanup_empty_parent_dir(file_path: &Path, recordings_dir: &Path) {
    let Some(parent) = file_path.parent() else {
        return;
    };
    if parent == recordings_dir || !parent.starts_with(recordings_dir) {
        return;
    }
    let is_empty = std::fs::read_dir(parent)
        .ok()
        .is_some_and(|mut entries| entries.next().is_none());
    if is_empty {
        let _ = std::fs::remove_dir(parent);
    }
}
