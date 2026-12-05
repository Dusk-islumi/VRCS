use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;

use crate::db::Database;
use crate::db::conversations::{ConversationCatalog, TitleJob};
use crate::error::AppResult;
use crate::mod_ext::room_format::{
    DetectedVrchatRoom, format_world_session_title, is_same_vrchat_room, room_key_strength,
    same_world_name,
};
use crate::models::now_iso8601;

const MAX_HOVER_SPEAKERS: usize = 12;

#[derive(Debug, Clone)]
pub(crate) enum VrchatRoomSyncOutcome {
    Continued {
        catalog: ConversationCatalog,
        changed: bool,
    },
    Stamped {
        catalog: ConversationCatalog,
    },
    Rotated {
        catalog: ConversationCatalog,
        archived_conversation_id: String,
        title_job: Option<TitleJob>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ConversationMetaItem {
    pub(crate) vrchat_world_name: Option<String>,
    pub(crate) vrchat_room_type: Option<String>,
    pub(crate) summary_text: Option<String>,
    pub(crate) summary_status: String,
    pub(crate) summary_error: Option<String>,
    pub(crate) summary_updated_at: Option<String>,
    pub(crate) speakers: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ConversationSummaryRecord {
    pub(crate) conversation_id: String,
    pub(crate) summary_text: Option<String>,
    pub(crate) summary_status: String,
    pub(crate) summary_error: Option<String>,
    pub(crate) summary_updated_at: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) enum SummaryPrepareOutcome {
    NotFound,
    Empty,
    AlreadyUpToDateOrBusy,
    Queued(ConversationSummaryRecord),
}

impl Database {
    pub(crate) fn active_conversation_id(&self) -> AppResult<String> {
        Ok(self.conn().query_row(
            "SELECT id FROM conversations WHERE ended_at IS NULL",
            [],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn recover_interrupted_mod_summaries(&self) -> AppResult<usize> {
        let now = now_iso8601();
        let updated = self.conn().execute(
            "UPDATE mod_conversation_meta
             SET summary_status = 'failed',
                 summary_error = 'mod.summary_interrupted',
                 summary_updated_at = ?1
             WHERE summary_status IN ('pending', 'running')",
            params![now],
        )?;
        Ok(updated)
    }

    /// Synchronizes the active conversation with the detected VRChat room according to D10:
    /// - Same instance key: continue active conversation, backfilling missing title/meta only.
    /// - Different instance key & active conversation has real subtitles (`source <> 'world'`):
    ///   archive old conversation (optionally registering an upstream AI title job only if
    ///   `auto_generate_title` is enabled), create new active conversation stamped with
    ///   `"{world} - {room_type}"` and `mod_conversation_meta`.
    /// - Different instance key & active conversation is empty: reuse the empty conversation,
    ///   updating `automatic_title` (when `custom_title IS NULL`) and `mod_conversation_meta`.
    pub(crate) fn sync_active_conversation_for_vrchat_room(
        &mut self,
        room: &DetectedVrchatRoom,
        auto_generate_title: bool,
    ) -> AppResult<VrchatRoomSyncOutcome> {
        enum TxAction {
            Continued {
                changed: bool,
            },
            Stamped,
            Rotated {
                archived_conversation_id: String,
                title_job: Option<TitleJob>,
            },
        }

        let action = {
            let transaction = self
                .conn_mut()
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (active_id, automatic_title, custom_title, summary_title): (
                String,
                Option<String>,
                Option<String>,
                Option<String>,
            ) = transaction.query_row(
                "SELECT id, automatic_title, custom_title, summary_title
                 FROM conversations
                 WHERE ended_at IS NULL",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;

            let existing_meta: Option<(Option<String>, Option<String>, Option<String>)> =
                transaction
                    .query_row(
                        "SELECT vrchat_instance_key, vrchat_world_name, vrchat_room_type
                         FROM mod_conversation_meta
                         WHERE conversation_id = ?1",
                        params![&active_id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()?;

            let stored_key = existing_meta.as_ref().and_then(|(k, _, _)| k.as_deref());
            let stored_world = existing_meta.as_ref().and_then(|(_, w, _)| w.as_deref());
            let stored_room_type = existing_meta.as_ref().and_then(|(_, _, rt)| rt.as_deref());
            let same_instance = is_same_vrchat_room(stored_key, stored_world, room);

            let tx_action = if same_instance {
                let mut changed = false;
                let incoming_has_stronger_key =
                    room_key_strength(Some(&room.effective_instance_key))
                        > room_key_strength(stored_key);
                let incoming_adds_room_type =
                    stored_room_type.is_none() && room.room_type.is_some();
                let incoming_world = room
                    .world_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|w| !w.is_empty());
                let incoming_updates_world =
                    incoming_world.is_some_and(|world| !same_world_name(stored_world, Some(world)));

                let next_world = incoming_world.or(stored_world);
                let next_room_type = room.room_type.or(stored_room_type);
                let effective_title = next_world
                    .map(|world| format_world_session_title(world, next_room_type))
                    .filter(|title| !title.is_empty());

                if custom_title.is_none()
                    && summary_title.is_none()
                    && (automatic_title.is_none()
                        || incoming_adds_room_type
                        || incoming_updates_world)
                    && let Some(title) = effective_title.as_deref()
                    && automatic_title.as_deref() != Some(title)
                {
                    changed |= transaction.execute(
                        "UPDATE conversations
                         SET automatic_title = ?1
                         WHERE id = ?2 AND custom_title IS NULL AND summary_title IS NULL",
                        params![title, &active_id],
                    )? > 0;
                }

                if incoming_has_stronger_key || incoming_updates_world || incoming_adds_room_type {
                    let next_key = if incoming_has_stronger_key {
                        room.effective_instance_key.as_str()
                    } else {
                        stored_key.unwrap_or(room.effective_instance_key.as_str())
                    };
                    transaction.execute(
                        "INSERT INTO mod_conversation_meta(
                             conversation_id, vrchat_instance_key, vrchat_world_name, vrchat_room_type
                         ) VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(conversation_id) DO UPDATE SET
                             vrchat_instance_key = excluded.vrchat_instance_key,
                             vrchat_world_name = excluded.vrchat_world_name,
                             vrchat_room_type = excluded.vrchat_room_type",
                        params![&active_id, next_key, next_world, next_room_type],
                    )?;
                }
                TxAction::Continued { changed }
            } else {
                let real_count: u64 = transaction.query_row(
                    "SELECT COUNT(*) FROM subtitles
                     WHERE conversation_id = ?1 AND source <> 'world'",
                    params![&active_id],
                    |row| row.get(0),
                )?;

                if real_count > 0 {
                    let now = now_iso8601();
                    transaction.execute(
                        "UPDATE conversations SET ended_at = ?1 WHERE id = ?2",
                        params![&now, &active_id],
                    )?;
                    let title_job = if auto_generate_title {
                        let request_id = format!("title-{}", uuid::Uuid::new_v4().simple());
                        let updated = transaction.execute(
                            "UPDATE conversations
                             SET title_generation_status = 'pending',
                                 title_generation_error_code = NULL,
                                 title_generation_request_id = ?2
                             WHERE id = ?1
                               AND ended_at IS NOT NULL
                               AND custom_title IS NULL
                               AND summary_title IS NULL
                               AND title_generation_status NOT IN ('pending', 'running')
                               AND EXISTS(SELECT 1 FROM subtitles
                                   WHERE conversation_id = ?1
                                     AND source <> 'world'
                                     AND trim(text, char(9, 10, 13, 32)) <> '')",
                            params![&active_id, &request_id],
                        )?;
                        (updated > 0).then(|| TitleJob {
                            conversation_id: active_id.clone(),
                            request_id,
                        })
                    } else {
                        None
                    };

                    let new_id = format!("conversation-{}", uuid::Uuid::new_v4().simple());
                    transaction.execute(
                        "INSERT INTO conversations(
                             id, started_at, ended_at, automatic_title, custom_title, icon,
                             updated_at, provisional
                         ) VALUES (?1, ?2, NULL, ?3, NULL, NULL, ?2, 0)",
                        params![&new_id, &now, room.formatted_title.as_deref()],
                    )?;
                    transaction.execute(
                        "INSERT INTO mod_conversation_meta(
                             conversation_id, vrchat_instance_key, vrchat_world_name, vrchat_room_type
                         ) VALUES (?1, ?2, ?3, ?4)",
                        params![
                            &new_id,
                            &room.effective_instance_key,
                            room.world_name.as_deref(),
                            room.room_type,
                        ],
                    )?;

                    TxAction::Rotated {
                        archived_conversation_id: active_id,
                        title_job,
                    }
                } else {
                    if custom_title.is_none()
                        && summary_title.is_none()
                        && let Some(title) = room.formatted_title.as_deref()
                    {
                        transaction.execute(
                            "UPDATE conversations
                             SET automatic_title = ?1
                             WHERE id = ?2 AND custom_title IS NULL AND summary_title IS NULL",
                            params![title, &active_id],
                        )?;
                    }
                    transaction.execute(
                        "INSERT INTO mod_conversation_meta(
                             conversation_id, vrchat_instance_key, vrchat_world_name, vrchat_room_type
                         ) VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(conversation_id) DO UPDATE SET
                             vrchat_instance_key = excluded.vrchat_instance_key,
                             vrchat_world_name = excluded.vrchat_world_name,
                             vrchat_room_type = excluded.vrchat_room_type",
                        params![
                            &active_id,
                            &room.effective_instance_key,
                            room.world_name.as_deref(),
                            room.room_type,
                        ],
                    )?;
                    TxAction::Stamped
                }
            };

            transaction.commit()?;
            tx_action
        };

        let catalog = self.conversation_catalog()?;
        Ok(match action {
            TxAction::Continued { changed } => {
                VrchatRoomSyncOutcome::Continued { catalog, changed }
            }
            TxAction::Stamped => VrchatRoomSyncOutcome::Stamped { catalog },
            TxAction::Rotated {
                archived_conversation_id,
                title_job,
            } => VrchatRoomSyncOutcome::Rotated {
                catalog,
                archived_conversation_id,
                title_job,
            },
        })
    }

    /// Returns hover & summary metadata for all conversations, including deduplicated voiceprint
    /// speaker names (ordered by utterance count DESC, capped at 12, without avatars).
    pub(crate) fn all_conversations_mod_meta(
        &self,
    ) -> AppResult<BTreeMap<String, ConversationMetaItem>> {
        let mut items = BTreeMap::new();
        {
            let mut stmt = self.conn().prepare(
                "SELECT c.id, m.vrchat_world_name, m.vrchat_room_type,
                        m.summary_text, COALESCE(m.summary_status, 'idle'),
                        m.summary_error, m.summary_updated_at
                 FROM conversations AS c
                 LEFT JOIN mod_conversation_meta AS m ON m.conversation_id = c.id",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    ConversationMetaItem {
                        vrchat_world_name: row.get(1)?,
                        vrchat_room_type: row.get(2)?,
                        summary_text: row.get(3)?,
                        summary_status: row.get(4)?,
                        summary_error: row.get(5)?,
                        summary_updated_at: row.get(6)?,
                        speakers: Vec::new(),
                    },
                ))
            })?;
            for row in rows {
                let (id, item) = row?;
                items.insert(id, item);
            }
        }

        let mut seen_per_conv: HashMap<String, HashSet<String>> = HashMap::new();
        {
            let mut sp_stmt = self.conn().prepare(
                "SELECT s.conversation_id, p.display_name, COUNT(*) AS cnt
                 FROM subtitles AS s
                 INNER JOIN speaker_profiles AS p ON p.id = s.speaker_profile_id
                 WHERE s.source <> 'world'
                   AND trim(p.display_name) <> ''
                 GROUP BY s.conversation_id, p.id
                 ORDER BY s.conversation_id ASC, cnt DESC, p.display_name ASC",
            )?;
            let rows = sp_stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (conv_id, raw_name) = row?;
                let name = raw_name.trim().to_owned();
                if name.is_empty() {
                    continue;
                }
                if let Some(entry) = items.get_mut(&conv_id) {
                    if entry.speakers.len() >= MAX_HOVER_SPEAKERS {
                        continue;
                    }
                    let seen = seen_per_conv.entry(conv_id).or_default();
                    if seen.insert(name.to_lowercase()) {
                        entry.speakers.push(name);
                    }
                }
            }
        }

        Ok(items)
    }

    pub(crate) fn conversation_summary_record(
        &self,
        conversation_id: &str,
    ) -> AppResult<Option<ConversationSummaryRecord>> {
        self.conn()
            .query_row(
                "SELECT c.id, m.summary_text, COALESCE(m.summary_status, 'idle'),
                        m.summary_error, m.summary_updated_at
                 FROM conversations AS c
                 LEFT JOIN mod_conversation_meta AS m ON m.conversation_id = c.id
                 WHERE c.id = ?1",
                params![conversation_id],
                |row| {
                    Ok(ConversationSummaryRecord {
                        conversation_id: row.get(0)?,
                        summary_text: row.get(1)?,
                        summary_status: row.get(2)?,
                        summary_error: row.get(3)?,
                        summary_updated_at: row.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    /// Transitions a conversation summary to `pending` when eligible.
    /// - When `force == false` (automatic trigger): skips if `pending`/`running` or already
    ///   `ready` for the current latest real subtitle ID.
    /// - When `force == true` (manual regenerate): always queues if the conversation exists and
    ///   has real non-empty subtitles.
    pub(crate) fn prepare_summary_generation(
        &mut self,
        conversation_id: &str,
        force: bool,
    ) -> AppResult<SummaryPrepareOutcome> {
        let transaction = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
            params![conversation_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(SummaryPrepareOutcome::NotFound);
        }

        let latest_max_id: Option<i64> = transaction.query_row(
            "SELECT MAX(id)
             FROM subtitles
             WHERE conversation_id = ?1
               AND source <> 'world'
               AND trim(text, char(9, 10, 13, 32)) <> ''",
            params![conversation_id],
            |row| row.get(0),
        )?;
        let Some(latest_max_id) = latest_max_id else {
            return Ok(SummaryPrepareOutcome::Empty);
        };

        if !force {
            let current: Option<(String, Option<i64>)> = transaction
                .query_row(
                    "SELECT summary_status, summary_source_max_subtitle_id
                     FROM mod_conversation_meta
                     WHERE conversation_id = ?1",
                    params![conversation_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some((status, source_max_id)) = current {
                if matches!(status.as_str(), "pending" | "running") {
                    return Ok(SummaryPrepareOutcome::AlreadyUpToDateOrBusy);
                }
                if status == "ready" && source_max_id == Some(latest_max_id) {
                    return Ok(SummaryPrepareOutcome::AlreadyUpToDateOrBusy);
                }
            }
        }

        transaction.execute(
            "INSERT INTO mod_conversation_meta(conversation_id, summary_status, summary_error)
             VALUES (?1, 'pending', NULL)
             ON CONFLICT(conversation_id) DO UPDATE SET
                 summary_status = 'pending',
                 summary_error = NULL",
            params![conversation_id],
        )?;

        let record = transaction.query_row(
            "SELECT conversation_id, summary_text, summary_status, summary_error, summary_updated_at
             FROM mod_conversation_meta
             WHERE conversation_id = ?1",
            params![conversation_id],
            |row| {
                Ok(ConversationSummaryRecord {
                    conversation_id: row.get(0)?,
                    summary_text: row.get(1)?,
                    summary_status: row.get(2)?,
                    summary_error: row.get(3)?,
                    summary_updated_at: row.get(4)?,
                })
            },
        )?;
        transaction.commit()?;
        Ok(SummaryPrepareOutcome::Queued(record))
    }

    pub(crate) fn conversation_has_real_text(
        &self,
        conversation_id: &str,
    ) -> AppResult<Option<bool>> {
        let exists: bool = self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
            params![conversation_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(None);
        }
        let has_text: bool = self.conn().query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM subtitles
                 WHERE conversation_id = ?1
                   AND source <> 'world'
                   AND trim(text, char(9, 10, 13, 32)) <> ''
             )",
            params![conversation_id],
            |row| row.get(0),
        )?;
        Ok(Some(has_text))
    }

    pub(crate) fn cancel_pending_summary(&self, conversation_id: &str) -> AppResult<()> {
        self.conn().execute(
            "UPDATE mod_conversation_meta
             SET summary_status = CASE WHEN summary_text IS NULL THEN 'idle' ELSE 'ready' END,
                 summary_error = NULL
             WHERE conversation_id = ?1 AND summary_status = 'pending'",
            params![conversation_id],
        )?;
        Ok(())
    }

    pub(crate) fn mark_summary_running(&self, conversation_id: &str) -> AppResult<bool> {
        let exists: bool = self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
            params![conversation_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(false);
        }
        let updated = self.conn().execute(
            "UPDATE mod_conversation_meta
             SET summary_status = 'running', summary_error = NULL
             WHERE conversation_id = ?1",
            params![conversation_id],
        )?;
        Ok(updated > 0)
    }

    pub(crate) fn finish_summary_generation(
        &self,
        conversation_id: &str,
        result: Result<(&str, i64), &str>,
    ) -> AppResult<bool> {
        let exists: bool = self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
            params![conversation_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(false);
        }
        let now = now_iso8601();
        let updated = match result {
            Ok((text, max_subtitle_id)) => self.conn().execute(
                "INSERT INTO mod_conversation_meta(
                     conversation_id, summary_text, summary_status, summary_error,
                     summary_source_max_subtitle_id, summary_updated_at
                 ) VALUES (?1, ?2, 'ready', NULL, ?3, ?4)
                 ON CONFLICT(conversation_id) DO UPDATE SET
                     summary_text = excluded.summary_text,
                     summary_status = 'ready',
                     summary_error = NULL,
                     summary_source_max_subtitle_id = excluded.summary_source_max_subtitle_id,
                     summary_updated_at = excluded.summary_updated_at",
                params![conversation_id, text, max_subtitle_id, now],
            )?,
            Err(error_code) => self.conn().execute(
                "INSERT INTO mod_conversation_meta(
                     conversation_id, summary_status, summary_error, summary_updated_at
                 ) VALUES (?1, 'failed', ?2, ?3)
                 ON CONFLICT(conversation_id) DO UPDATE SET
                     summary_status = 'failed',
                     summary_error = excluded.summary_error,
                     summary_updated_at = excluded.summary_updated_at",
                params![conversation_id, error_code, now],
            )?,
        };
        Ok(updated > 0)
    }

    /// Samples up to 200 evenly-spaced real subtitles with voiceprint/speaker names for
    /// background overview summary generation, returning `(prompt_input, max_subtitle_id)`.
    pub(crate) fn conversation_summary_input(
        &self,
        conversation_id: &str,
    ) -> AppResult<(String, Option<i64>)> {
        let (count, max_id): (i64, Option<i64>) = self.conn().query_row(
            "SELECT COUNT(*), MAX(id)
             FROM subtitles
             WHERE conversation_id = ?1
               AND source <> 'world'
               AND trim(text, char(9, 10, 13, 32)) <> ''",
            params![conversation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if count == 0 || max_id.is_none() {
            return Ok((String::new(), None));
        }

        let samples = count.min(200);
        let line_budget = 24_000 / samples as usize;
        let mut statement = self.conn().prepare(
            "WITH RECURSIVE samples(n) AS (
                 VALUES(0) UNION ALL SELECT n + 1 FROM samples WHERE n + 1 < ?2
             ), ranked AS (
                 SELECT id, ROW_NUMBER() OVER (ORDER BY id) - 1 AS rank
                 FROM subtitles
                 WHERE conversation_id = ?1
                   AND source <> 'world'
                   AND trim(text, char(9, 10, 13, 32)) <> ''
             )
             SELECT substr(s.source, 1, 16),
                    p.display_name,
                    CASE WHEN json_valid(s.speaker)
                              AND json_type(s.speaker, '$.display_name') = 'text'
                         THEN json_extract(s.speaker, '$.display_name') END,
                    CASE WHEN json_valid(s.speaker)
                              AND json_type(s.speaker, '$.index') = 'integer'
                              AND json_extract(s.speaker, '$.index') >= 0
                         THEN json_extract(s.speaker, '$.index') END,
                    substr(s.text, 1, ?4)
             FROM subtitles AS s
             JOIN ranked AS r ON r.id = s.id
             LEFT JOIN speaker_profiles AS p ON p.id = s.speaker_profile_id
             WHERE r.rank IN (SELECT n * (?3 - 1) / max(?2 - 1, 1) FROM samples)
             ORDER BY s.id",
        )?;
        let rows = statement.query_map(
            params![conversation_id, samples, count, line_budget],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<u64>>(3)?,
                    row.get::<_, String>(4)?,
                ))
            },
        )?;
        let mut input = String::new();
        for row in rows {
            let (source, profile_name, json_name, speaker_idx, text) = row?;
            if text.trim().is_empty() {
                continue;
            }
            let source_clean = source.split_whitespace().collect::<Vec<_>>().join(" ");
            let speaker_label = profile_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    json_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .map(|name| format!(" {}", name.split_whitespace().collect::<Vec<_>>().join(" ")))
                .or_else(|| {
                    speaker_idx.map(|index| format!(" speaker-{}", index.saturating_add(1)))
                })
                .unwrap_or_default();
            let prefix = format!("[{source_clean}{speaker_label}] ");
            let text_budget = line_budget.saturating_sub(prefix.chars().count() + 1);
            input.push_str(&prefix);
            input.extend(text.chars().take(text_budget));
            input.push('\n');
        }
        Ok((input, max_id))
    }
}

/// 判断当前 active 会话是否为「陈旧的空会话」：没有任何字幕，却已经被写入标题
/// （mod 在进入 VRChat 世界时会把世界名写进 automatic_title），或者不是今天创建的。
///
/// 上游 `create_conversation_with_title` 只在 active 会话有字幕时才归档并新建；
/// 直接复用这类空会话会让「开启新对话」看起来没有生效——界面仍停留在昨天的
/// 世界标题与时间上。判定逻辑集中在这里，上游只增加一行条件调用。
pub fn should_archive_empty_active(conn: &Connection, id: &str) -> AppResult<bool> {
    let row = conn
        .query_row(
            "SELECT automatic_title, custom_title, summary_title, started_at
               FROM conversations
              WHERE id = ?1
                AND ended_at IS NULL
                AND NOT EXISTS (
                    SELECT 1 FROM subtitles
                     WHERE subtitles.conversation_id = conversations.id
                )",
            params![id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((automatic_title, custom_title, summary_title, started_at)) = row else {
        return Ok(false);
    };
    if automatic_title.is_some() || custom_title.is_some() || summary_title.is_some() {
        return Ok(true);
    }
    Ok(!started_on_local_today(&started_at))
}

fn started_on_local_today(started_at: &str) -> bool {
    let Ok(started) = chrono::DateTime::parse_from_rfc3339(started_at) else {
        // 时间格式异常时保守处理：当作今天的会话，避免误归档。
        return true;
    };
    started.with_timezone(&chrono::Local).date_naive() == chrono::Local::now().date_naive()
}
