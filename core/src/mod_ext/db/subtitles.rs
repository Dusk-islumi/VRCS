use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::Serialize;

use crate::db::Database;
use crate::error::AppResult;
use crate::models::SpeakerIdentity;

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
pub(crate) struct ExpiredAudioClearPlan {
    pub(crate) cleared_subtitles: usize,
    pub(crate) files_to_delete: Vec<String>,
    pub(crate) retained_shared_files: usize,
}

#[cfg(test)]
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

/// Fail-safe cutoff comparison: empty or malformed (non-RFC3339) timestamps return `false` so
/// retention cleanup never accidentally deletes audio due to an unparseable timestamp.
fn is_older_than_cutoff(created_at: &str, cutoff: DateTime<Utc>) -> bool {
    let trimmed = created_at.trim();
    if trimmed.is_empty() {
        return false;
    }
    DateTime::parse_from_rfc3339(trimmed)
        .map(|parsed| parsed.with_timezone(&Utc) < cutoff)
        .unwrap_or(false)
}

/// Deletes unreferenced recording files outside the SQLite Mutex lock, enforcing both lexical
/// path validation and canonicalized symlink containment under `recordings_dir`.
///
/// Safety invariant for the two-step lock-free cleanup: utterance WAV filenames follow
/// `utt_<monotonic_subtitle_id>.wav` where `subtitles.id` is `INTEGER PRIMARY KEY AUTOINCREMENT`,
/// so a concurrent write between `clear_expired_audio_references` and this function can never
/// reuse an unreferenced expired filename.
pub(crate) fn delete_unreferenced_audio_files(
    recordings_dir: &Path,
    files_to_delete: &[String],
) -> usize {
    if files_to_delete.is_empty() {
        return 0;
    }
    let Ok(canonical_root) = std::fs::canonicalize(recordings_dir) else {
        return 0;
    };

    let mut deleted_files = 0usize;
    for rel_path in files_to_delete {
        let Some(full_path) = safe_recording_path(recordings_dir, rel_path) else {
            tracing::warn!(
                audio_path = %rel_path,
                "Skipping unsafe audio recording path during retention cleanup"
            );
            continue;
        };
        let meta = match std::fs::symlink_metadata(&full_path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                cleanup_empty_parent_dir(&full_path, &canonical_root);
                continue;
            }
            Err(error) => {
                tracing::warn!(
                    path = %full_path.display(),
                    %error,
                    "Could not inspect expired audio recording before deletion"
                );
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            tracing::warn!(
                path = %full_path.display(),
                "Refusing to delete symlinked audio recording path"
            );
            continue;
        }
        let Ok(canonical_file) = std::fs::canonicalize(&full_path) else {
            continue;
        };
        let Some(parent) = full_path.parent() else {
            continue;
        };
        let Ok(canonical_parent) = std::fs::canonicalize(parent) else {
            continue;
        };
        if !canonical_file.starts_with(&canonical_root)
            || !canonical_parent.starts_with(&canonical_root)
        {
            tracing::warn!(
                path = %full_path.display(),
                "Refusing to delete audio recording escaping recordings root"
            );
            continue;
        }

        match std::fs::remove_file(&canonical_file) {
            Ok(()) => {
                deleted_files += 1;
                cleanup_empty_parent_dir(&full_path, &canonical_root);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                cleanup_empty_parent_dir(&full_path, &canonical_root);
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
    deleted_files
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
        // Once a conversation receives a real subtitle in its world, clear any temporary
        // empty-world merge lineage so this conversation permanently stands on its own.
        if world_name.is_some() {
            let conv_row: Option<(String, String)> = self
                .conn()
                .query_row(
                    "SELECT conversation_id, source FROM subtitles WHERE id = ?1",
                    params![subtitle_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some((conversation_id, source)) = conv_row && source != "world" {
                let _ = self.conn().execute(
                    "UPDATE mod_conversation_meta
                     SET merged_from_conversation_id = NULL
                     WHERE conversation_id = ?1 AND merged_from_conversation_id IS NOT NULL",
                    params![&conversation_id],
                );
            }
        }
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

        let mut stmt = transaction
            .prepare("SELECT id FROM subtitles WHERE audio_path = ?1 ORDER BY id ASC")?;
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

    /// Step 1 of D05 audio retention cleanup (DB-only, no disk I/O while holding the DB lock):
    /// clears `audio_path = NULL` for expired unkept subtitles while preserving all subtitle text
    /// and translations, and returns unreferenced relative WAV paths to unlink outside the lock.
    pub(crate) fn clear_expired_audio_references(
        &mut self,
        retention_days: i64,
    ) -> AppResult<ExpiredAudioClearPlan> {
        let expire_all = retention_days <= 0;
        let cutoff = Utc::now() - Duration::days(retention_days.max(1));
        let retain_pinned_audio = self.mod_conversation_settings()?.retain_pinned_audio;

        let transaction = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let query = if retain_pinned_audio && !expire_all {
            "SELECT id, audio_path, created_at
             FROM subtitles
             WHERE audio_path IS NOT NULL
               AND trim(audio_path) <> ''
               AND COALESCE(audio_kept, 0) = 0
               AND conversation_id NOT IN (
                   SELECT conversation_id FROM mod_conversation_meta
                   WHERE pinned_at IS NOT NULL
               )"
        } else {
            "SELECT id, audio_path, created_at
             FROM subtitles
             WHERE audio_path IS NOT NULL
               AND trim(audio_path) <> ''
               AND COALESCE(audio_kept, 0) = 0"
        };
        let mut stmt = transaction.prepare(query)?;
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
            if expire_all || is_older_than_cutoff(&created_at, cutoff) {
                expired_ids.push(id);
                let trimmed = audio_path.trim().to_owned();
                if !trimmed.is_empty() {
                    candidate_paths.insert(trimmed);
                }
            }
        }

        if expired_ids.is_empty() {
            return Ok(ExpiredAudioClearPlan::default());
        }

        let mut cleared_subtitles = 0usize;
        {
            let mut clear_stmt = transaction.prepare(
                "UPDATE subtitles
                 SET audio_path = NULL
                 WHERE id = ?1 AND COALESCE(audio_kept, 0) = 0",
            )?;
            for id in &expired_ids {
                cleared_subtitles += clear_stmt.execute(params![id])?;
            }
        }

        let mut files_to_delete = Vec::new();
        let mut retained_shared_files = 0usize;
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
                    files_to_delete.push(rel_path);
                } else {
                    retained_shared_files += 1;
                }
            }
        }

        transaction.commit()?;
        Ok(ExpiredAudioClearPlan {
            cleared_subtitles,
            files_to_delete,
            retained_shared_files,
        })
    }

    /// Privacy purge helper: clears ALL cached audio references (including kept flags) while
    /// keeping every voiceprint embedding, speaker profile, subtitle text, and translation intact.
    pub(crate) fn clear_all_cached_audio_references(&mut self) -> AppResult<ExpiredAudioClearPlan> {
        let transaction = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut stmt = transaction.prepare(
            "SELECT id, audio_path
             FROM subtitles
             WHERE audio_path IS NOT NULL AND trim(audio_path) <> ''",
        )?;
        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        if rows.is_empty() {
            return Ok(ExpiredAudioClearPlan::default());
        }
        let mut candidate_paths = HashSet::new();
        for (_, audio_path) in &rows {
            let trimmed = audio_path.trim();
            if !trimmed.is_empty() {
                candidate_paths.insert(trimmed.to_owned());
            }
        }
        let cleared_subtitles = transaction.execute(
            "UPDATE subtitles SET audio_path = NULL, audio_kept = 0
             WHERE audio_path IS NOT NULL AND trim(audio_path) <> ''",
            [],
        )?;
        transaction.commit()?;
        Ok(ExpiredAudioClearPlan {
            cleared_subtitles,
            files_to_delete: candidate_paths.into_iter().collect(),
            retained_shared_files: 0,
        })
    }

    /// Convenience helper combining DB reference clearing and physical WAV deletion (used in tests).
    #[cfg(test)]
    pub(crate) fn cleanup_expired_audio_recordings(
        &mut self,
        recordings_dir: &Path,
        retention_days: i64,
    ) -> AppResult<AudioCleanupReport> {
        let plan = self.clear_expired_audio_references(retention_days)?;
        let deleted_files = delete_unreferenced_audio_files(recordings_dir, &plan.files_to_delete);
        Ok(AudioCleanupReport {
            cleared_subtitles: plan.cleared_subtitles,
            deleted_files,
            retained_shared_files: plan.retained_shared_files,
        })
    }
}

fn cleanup_empty_parent_dir(file_path: &Path, canonical_root: &Path) {
    let Some(parent) = file_path.parent() else {
        return;
    };
    let Ok(canonical_parent) = std::fs::canonicalize(parent) else {
        return;
    };
    if canonical_parent == canonical_root || !canonical_parent.starts_with(canonical_root) {
        return;
    }
    let is_empty = std::fs::read_dir(&canonical_parent)
        .ok()
        .is_some_and(|mut entries| entries.next().is_none());
    if is_empty {
        let _ = std::fs::remove_dir(&canonical_parent);
    }
}
