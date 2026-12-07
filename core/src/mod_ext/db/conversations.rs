use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::db::conversations::{ConversationCatalog, TitleJob};
use crate::error::AppResult;
use crate::mod_ext::room_format::{
    DetectedVrchatRoom, MAX_WORLD_SESSION_TITLE_CHARS, format_world_title_parts,
    is_same_vrchat_room, normalized_instance_identity, parse_vrchat_location, room_key_strength,
    same_world_name,
};
use crate::models::now_iso8601;

const MAX_HOVER_SPEAKERS: usize = 12;

#[derive(Debug, Clone)]
pub(crate) struct RoomSyncOptions {
    pub(crate) auto_generate_title: bool,
    pub(crate) rotate_on_change: bool,
    pub(crate) title_display_mode: String,
    pub(crate) world_title_parts: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ManualConversationOutcome {
    pub(crate) catalog: ConversationCatalog,
    pub(crate) archived_conversation_id: Option<String>,
    pub(crate) title_job: Option<TitleJob>,
}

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
pub(crate) struct ConversationWorldItem {
    pub(crate) world_name: String,
    pub(crate) room_type: Option<String>,
    pub(crate) region: Option<String>,
    pub(crate) room_number: Option<String>,
    pub(crate) display_label: String,
    pub(crate) first_seen_at: String,
    pub(crate) last_seen_at: String,
    pub(crate) subtitle_count: u64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ConversationMetaItem {
    pub(crate) vrchat_world_name: Option<String>,
    pub(crate) vrchat_room_type: Option<String>,
    pub(crate) pinned_at: Option<String>,
    pub(crate) summary_text: Option<String>,
    pub(crate) summary_status: String,
    pub(crate) summary_error: Option<String>,
    pub(crate) summary_updated_at: Option<String>,
    pub(crate) worlds: Vec<ConversationWorldItem>,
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

    pub(crate) fn recover_interrupted_mod_segments(&self) -> AppResult<usize> {
        let now = now_iso8601();
        let updated = self.conn().execute(
            "UPDATE mod_conversation_segments
             SET status = 'failed',
                 error = 'mod.segments_interrupted',
                 updated_at = ?1
             WHERE status IN ('pending', 'running')",
            params![now],
        )?;
        Ok(updated)
    }

    pub(crate) fn sync_active_conversation_for_vrchat_room(
        &mut self,
        room: &DetectedVrchatRoom,
        auto_generate_title: bool,
    ) -> AppResult<VrchatRoomSyncOutcome> {
        let speaker_settings = self.speaker_settings()?;
        let mod_settings = self.mod_conversation_settings()?;
        let rotate_on_change =
            speaker_settings.auto_new_conversation && mod_settings.title_display_mode == "world";
        self.sync_active_conversation_for_vrchat_room_with_options(
            room,
            RoomSyncOptions {
                auto_generate_title,
                rotate_on_change,
                title_display_mode: mod_settings.title_display_mode,
                world_title_parts: mod_settings.world_title_parts,
            },
        )
    }

    pub(crate) fn sync_active_conversation_for_vrchat_room_with_options(
        &mut self,
        room: &DetectedVrchatRoom,
        options: RoomSyncOptions,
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

            let now = now_iso8601();
            let world_title_mode = options.title_display_mode == "world";
            let existing_meta: Option<(
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
            )> = transaction
                .query_row(
                    "SELECT vrchat_instance_key, vrchat_world_name, vrchat_room_type,
                            vrchat_region, vrchat_room_number, merged_from_conversation_id
                     FROM mod_conversation_meta
                     WHERE conversation_id = ?1",
                    params![&active_id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                        ))
                    },
                )
                .optional()?;

            let stored_key = existing_meta.as_ref().and_then(|m| m.0.as_deref());
            let stored_world = existing_meta.as_ref().and_then(|m| m.1.as_deref());
            let stored_room_type = existing_meta.as_ref().and_then(|m| m.2.as_deref());
            let stored_region = existing_meta.as_ref().and_then(|m| m.3.as_deref());
            let stored_room_num = existing_meta.as_ref().and_then(|m| m.4.as_deref());
            let merged_parent_id = existing_meta.as_ref().and_then(|m| m.5.clone());
            let same_instance = is_same_vrchat_room(stored_key, stored_world, room);

            let tx_action = if same_instance {
                record_conversation_world_tx(&transaction, &active_id, room, &now)?;
                let mut changed = false;
                let incoming_has_stronger_key =
                    room_key_strength(Some(&room.effective_instance_key))
                        > room_key_strength(stored_key);
                let incoming_adds_room_type =
                    stored_room_type.is_none() && room.room_type.is_some();
                let incoming_adds_region = stored_region.is_none() && room.region.is_some();
                let incoming_adds_num = stored_room_num.is_none() && room.room_number.is_some();
                let incoming_world = room
                    .world_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|w| !w.is_empty());
                let incoming_updates_world =
                    incoming_world.is_some_and(|world| !same_world_name(stored_world, Some(world)));

                let next_world = incoming_world.or(stored_world);
                let next_room_type = room.room_type.or(stored_room_type);
                let next_region = room.region.as_deref().or(stored_region);
                let next_room_num = room.room_number.as_deref().or(stored_room_num);

                if incoming_has_stronger_key
                    || incoming_updates_world
                    || incoming_adds_room_type
                    || incoming_adds_region
                    || incoming_adds_num
                {
                    let next_key = if incoming_has_stronger_key {
                        room.effective_instance_key.as_str()
                    } else {
                        stored_key.unwrap_or(room.effective_instance_key.as_str())
                    };
                    upsert_room_meta_tx(
                        &transaction,
                        &active_id,
                        next_key,
                        next_world,
                        next_room_type,
                        next_region,
                        next_room_num,
                    )?;
                }

                if world_title_mode && custom_title.is_none() && summary_title.is_none() {
                    let next_title = compute_world_conversation_title_tx(
                        &transaction,
                        &active_id,
                        Some((next_world, next_room_type, next_region, next_room_num)),
                        &options.world_title_parts,
                        !options.rotate_on_change,
                    )?;
                    if !next_title.is_empty() && automatic_title.as_deref() != Some(&next_title) {
                        changed |= transaction.execute(
                            "UPDATE conversations
                             SET automatic_title = ?1
                             WHERE id = ?2 AND custom_title IS NULL AND summary_title IS NULL",
                            params![next_title, &active_id],
                        )? > 0;
                    }
                }
                TxAction::Continued { changed }
            } else if !options.rotate_on_change {
                record_conversation_world_tx(&transaction, &active_id, room, &now)?;
                upsert_room_meta_tx(
                    &transaction,
                    &active_id,
                    &room.effective_instance_key,
                    room.world_name.as_deref(),
                    room.room_type,
                    room.region.as_deref(),
                    room.room_number.as_deref(),
                )?;
                let mut changed = false;
                if world_title_mode && custom_title.is_none() && summary_title.is_none() {
                    let next_title = compute_world_conversation_title_tx(
                        &transaction,
                        &active_id,
                        Some((
                            room.world_name.as_deref(),
                            room.room_type,
                            room.region.as_deref(),
                            room.room_number.as_deref(),
                        )),
                        &options.world_title_parts,
                        true,
                    )?;
                    if !next_title.is_empty() && automatic_title.as_deref() != Some(&next_title) {
                        changed = transaction.execute(
                            "UPDATE conversations
                             SET automatic_title = ?1
                             WHERE id = ?2 AND custom_title IS NULL AND summary_title IS NULL",
                            params![next_title, &active_id],
                        )? > 0;
                    }
                }
                TxAction::Continued { changed: changed || true }
            } else {
                let real_count: u64 = transaction.query_row(
                    "SELECT COUNT(*) FROM subtitles
                     WHERE conversation_id = ?1 AND source <> 'world'",
                    params![&active_id],
                    |row| row.get(0),
                )?;

                if real_count > 0 {
                    transaction.execute(
                        "UPDATE conversations SET ended_at = ?1 WHERE id = ?2",
                        params![&now, &active_id],
                    )?;
                    let title_job = if options.auto_generate_title {
                        queue_ai_title_job_tx(&transaction, &active_id)?
                    } else {
                        None
                    };

                    let new_id = format!("conversation-{}", uuid::Uuid::new_v4().simple());
                    let new_title = world_title_mode
                        .then(|| {
                            format_world_title_parts(
                                room.world_name.as_deref(),
                                room.room_type,
                                room.region.as_deref(),
                                room.room_number.as_deref(),
                                &options.world_title_parts,
                            )
                        })
                        .filter(|t| !t.is_empty());
                    transaction.execute(
                        "INSERT INTO conversations(
                             id, started_at, ended_at, automatic_title, custom_title, icon,
                             updated_at, provisional
                         ) VALUES (?1, ?2, NULL, ?3, NULL, NULL, ?2, 0)",
                        params![&new_id, &now, new_title],
                    )?;
                    record_conversation_world_tx(&transaction, &new_id, room, &now)?;
                    transaction.execute(
                        "INSERT INTO mod_conversation_meta(
                             conversation_id, vrchat_instance_key, vrchat_world_name, vrchat_room_type,
                             vrchat_region, vrchat_room_number, merged_from_conversation_id
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![
                            &new_id,
                            &room.effective_instance_key,
                            room.world_name.as_deref(),
                            room.room_type,
                            room.region.as_deref(),
                            room.room_number.as_deref(),
                            &active_id,
                        ],
                    )?;

                    TxAction::Rotated {
                        archived_conversation_id: active_id,
                        title_job,
                    }
                } else {
                    // Active conversation had 0 real subtitles!
                    // If it was auto-rotated from a parent conversation A (`merged_from_conversation_id`),
                    // merge the empty world B trail + world marker into A (leaving A's title unchanged,
                    // showing B in gray on A's hover card) and reuse this active shell for world C.
                    if let Some(ref parent_id) = merged_parent_id {
                        merge_empty_worlds_into_parent_tx(&transaction, &active_id, parent_id)?;
                    }
                    let new_title = world_title_mode
                        .then(|| {
                            format_world_title_parts(
                                room.world_name.as_deref(),
                                room.room_type,
                                room.region.as_deref(),
                                room.room_number.as_deref(),
                                &options.world_title_parts,
                            )
                        })
                        .filter(|t| !t.is_empty());
                    if custom_title.is_none() && summary_title.is_none() {
                        transaction.execute(
                            "UPDATE conversations
                             SET automatic_title = ?1, started_at = ?2, updated_at = ?2
                             WHERE id = ?3 AND custom_title IS NULL AND summary_title IS NULL",
                            params![new_title, &now, &active_id],
                        )?;
                    }
                    record_conversation_world_tx(&transaction, &active_id, room, &now)?;
                    upsert_room_meta_tx(
                        &transaction,
                        &active_id,
                        &room.effective_instance_key,
                        room.world_name.as_deref(),
                        room.room_type,
                        room.region.as_deref(),
                        room.room_number.as_deref(),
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

    /// Collapses a trailing 0-subtitle auto-rotated VRChat world shell back into its parent
    /// conversation when capture stops, leaving zero empty ghost conversations in the sidebar.
    pub(crate) fn collapse_trailing_empty_world_active(
        &mut self,
    ) -> AppResult<Option<ConversationCatalog>> {
        let collapsed = {
            let transaction = self
                .conn_mut()
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let row: Option<(String, Option<String>)> = transaction
                .query_row(
                    "SELECT c.id, m.merged_from_conversation_id
                     FROM conversations c
                     LEFT JOIN mod_conversation_meta m ON m.conversation_id = c.id
                     WHERE c.ended_at IS NULL",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((active_id, Some(parent_id))) = row else {
                return Ok(None);
            };
            let real_count: u64 = transaction.query_row(
                "SELECT COUNT(*) FROM subtitles WHERE conversation_id = ?1 AND source <> 'world'",
                params![&active_id],
                |r| r.get(0),
            )?;
            if real_count > 0 {
                return Ok(None);
            }
            let parent_exists: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
                params![&parent_id],
                |r| r.get(0),
            )?;
            if !parent_exists {
                return Ok(None);
            }
            merge_empty_worlds_into_parent_tx(&transaction, &active_id, &parent_id)?;
            transaction.execute(
                "DELETE FROM conversations WHERE id = ?1",
                params![&active_id],
            )?;
            transaction.execute(
                "UPDATE conversations SET ended_at = NULL WHERE id = ?1",
                params![&parent_id],
            )?;
            transaction.commit()?;
            true
        };
        if collapsed {
            Ok(Some(self.conversation_catalog()?))
        } else {
            Ok(None)
        }
    }

    /// Manual "Start New Conversation" (`+` button):
    /// - Collapses any trailing 0-subtitle auto-rotated world shell into its parent first.
    /// - Archives the active conversation if it has real subtitles or stale title/date.
    /// - Creates a fresh active conversation; when `title_display_mode == "world"` and VRChat has
    ///   an active detected room, immediately stamps the room's formatted world title (PDF Page 5).
    ///   When VRChat is not running or has no world data, leaves `automatic_title = None` ("新建对话").
    pub(crate) fn create_manual_mod_conversation(
        &mut self,
        current_room: Option<&DetectedVrchatRoom>,
        ai_title_configured: bool,
    ) -> AppResult<ManualConversationOutcome> {
        let mod_settings = self.mod_conversation_settings()?;
        let world_mode = mod_settings.title_display_mode == "world";
        let auto_ai_title = mod_settings.title_display_mode == "ai" && ai_title_configured;

        let (archived_conversation_id, title_job) = {
            let transaction = self
                .conn_mut()
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (active_id, automatic_title, custom_title, summary_title, started_at): (
                String,
                Option<String>,
                Option<String>,
                Option<String>,
                String,
            ) = transaction.query_row(
                "SELECT id, automatic_title, custom_title, summary_title, started_at
                 FROM conversations WHERE ended_at IS NULL",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
            let merged_parent_id: Option<String> = transaction
                .query_row(
                    "SELECT merged_from_conversation_id FROM mod_conversation_meta WHERE conversation_id = ?1",
                    params![&active_id],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten();
            let real_count: u64 = transaction.query_row(
                "SELECT COUNT(*) FROM subtitles WHERE conversation_id = ?1 AND source <> 'world'",
                params![&active_id],
                |r| r.get(0),
            )?;
            let now = now_iso8601();

            let mut archived_id = None;
            let mut title_job = None;

            let target_active_id = if real_count == 0 && let Some(ref parent_id) = merged_parent_id {
                let parent_exists: bool = transaction.query_row(
                    "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
                    params![parent_id],
                    |r| r.get(0),
                )?;
                if parent_exists {
                    merge_empty_worlds_into_parent_tx(&transaction, &active_id, parent_id)?;
                }
                transaction.execute(
                    "DELETE FROM subtitles WHERE conversation_id = ?1",
                    params![&active_id],
                )?;
                transaction.execute(
                    "DELETE FROM mod_conversation_meta WHERE conversation_id = ?1",
                    params![&active_id],
                )?;
                transaction.execute(
                    "UPDATE conversations
                     SET started_at = ?1, updated_at = ?1, automatic_title = NULL,
                         custom_title = NULL, summary_title = NULL, icon = NULL
                     WHERE id = ?2",
                    params![&now, &active_id],
                )?;
                active_id
            } else {
                let is_stale_empty = real_count == 0
                    && (automatic_title.is_some()
                        || custom_title.is_some()
                        || summary_title.is_some()
                        || !started_on_local_today(&started_at));
                if real_count > 0 || is_stale_empty {
                    transaction.execute(
                        "UPDATE conversations SET ended_at = ?1 WHERE id = ?2",
                        params![&now, &active_id],
                    )?;
                    if real_count > 0 {
                        archived_id = Some(active_id.clone());
                        if auto_ai_title {
                            title_job = queue_ai_title_job_tx(&transaction, &active_id)?;
                        }
                    }
                    let new_id = format!("conversation-{}", uuid::Uuid::new_v4().simple());
                    transaction.execute(
                        "INSERT INTO conversations(
                             id, started_at, ended_at, automatic_title, custom_title, icon,
                             updated_at, provisional
                         ) VALUES (?1, ?2, NULL, NULL, NULL, NULL, ?2, 0)",
                        params![&new_id, &now],
                    )?;
                    new_id
                } else {
                    active_id
                }
            };

            if let Some(room) = current_room {
                record_conversation_world_tx(&transaction, &target_active_id, room, &now)?;
                upsert_room_meta_tx(
                    &transaction,
                    &target_active_id,
                    &room.effective_instance_key,
                    room.world_name.as_deref(),
                    room.room_type,
                    room.region.as_deref(),
                    room.room_number.as_deref(),
                )?;
                if world_mode {
                    let formatted = format_world_title_parts(
                        room.world_name.as_deref(),
                        room.room_type,
                        room.region.as_deref(),
                        room.room_number.as_deref(),
                        &mod_settings.world_title_parts,
                    );
                    if !formatted.is_empty() {
                        transaction.execute(
                            "UPDATE conversations SET automatic_title = ?1 WHERE id = ?2",
                            params![formatted, &target_active_id],
                        )?;
                    }
                }
            }

            transaction.commit()?;
            (archived_id, title_job)
        };

        let catalog = self.conversation_catalog()?;
        Ok(ManualConversationOutcome {
            catalog,
            archived_conversation_id,
            title_job,
        })
    }

    /// Returns hover & summary metadata for all conversations, including deduplicated voiceprint
    /// speaker names (ordered by utterance count DESC, capped at 12, without avatars) and world trail.
    pub(crate) fn all_conversations_mod_meta(
        &self,
    ) -> AppResult<BTreeMap<String, ConversationMetaItem>> {
        let mod_settings = self.mod_conversation_settings()?;
        let mut items = BTreeMap::new();
        {
            let mut stmt = self.conn().prepare(
                "SELECT c.id, m.vrchat_world_name, m.vrchat_room_type, m.pinned_at,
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
                        pinned_at: row.get(3)?,
                        summary_text: row.get(4)?,
                        summary_status: row.get(5)?,
                        summary_error: row.get(6)?,
                        summary_updated_at: row.get(7)?,
                        worlds: Vec::new(),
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

        let mut world_counts: HashMap<(String, String), u64> = HashMap::new();
        {
            let mut cnt_stmt = self.conn().prepare(
                "SELECT conversation_id, world_name, COUNT(*)
                 FROM subtitles
                 WHERE source <> 'world'
                   AND world_name IS NOT NULL
                   AND trim(world_name) <> ''
                 GROUP BY conversation_id, world_name",
            )?;
            let rows = cnt_stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, u64>(2)?,
                ))
            })?;
            for row in rows {
                let (conv_id, world_name, cnt) = row?;
                *world_counts
                    .entry((conv_id, world_name.trim().to_lowercase()))
                    .or_insert(0) += cnt;
            }
        }

        let mut seen_worlds_per_conv: HashMap<String, HashSet<String>> = HashMap::new();
        {
            let mut world_stmt = self.conn().prepare(
                "SELECT conversation_id, world_name, room_type, region, room_number,
                        instance_key, first_seen_at, last_seen_at
                 FROM mod_conversation_worlds
                 ORDER BY conversation_id ASC, first_seen_at ASC, rowid ASC",
            )?;
            let rows = world_stmt.query_map([], |row| {
                let conv_id: String = row.get(0)?;
                let world_name: String = row.get(1)?;
                let raw_rt: String = row.get(2)?;
                let raw_reg: String = row.get(3)?;
                let raw_num: String = row.get(4)?;
                let inst_key: String = row.get(5)?;
                let first_seen_at: String = row.get(6)?;
                let last_seen_at: String = row.get(7)?;
                Ok((
                    conv_id,
                    world_name,
                    raw_rt,
                    raw_reg,
                    raw_num,
                    inst_key,
                    first_seen_at,
                    last_seen_at,
                ))
            })?;
            for row in rows {
                let (
                    conv_id,
                    world_name,
                    raw_rt,
                    raw_reg,
                    raw_num,
                    inst_key,
                    first_seen_at,
                    last_seen_at,
                ) = row?;
                let seen = seen_worlds_per_conv.entry(conv_id.clone()).or_default();
                if !seen.insert(world_name.trim().to_lowercase()) {
                    continue;
                }
                let subtitle_count = world_counts
                    .get(&(conv_id.clone(), world_name.trim().to_lowercase()))
                    .copied()
                    .unwrap_or(0);
                let item = build_world_item(
                    world_name,
                    &raw_rt,
                    &raw_reg,
                    &raw_num,
                    &inst_key,
                    first_seen_at,
                    last_seen_at,
                    subtitle_count,
                    &mod_settings.world_title_parts,
                );
                if let Some(entry) = items.get_mut(&conv_id) {
                    entry.worlds.push(item);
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

    /// Samples up to 200 real subtitles with stable IDs for AI segmentation.
    pub(crate) fn conversation_segments_input(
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
             SELECT s.id, s.created_at, substr(s.source, 1, 16),
                    p.display_name,
                    CASE WHEN json_valid(s.speaker)
                              AND json_type(s.speaker, '$.display_name') = 'text'
                         THEN json_extract(s.speaker, '$.display_name') END,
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
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, String>(5)?,
                ))
            },
        )?;
        let mut input = String::new();
        for row in rows {
            let (id, created_at, source, profile_name, json_name, text) = row?;
            if text.trim().is_empty() {
                continue;
            }
            let source_clean = source.split_whitespace().collect::<Vec<_>>().join(" ");
            let speaker = profile_name
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .or_else(|| {
                    json_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                })
                .map(|name| format!(" {}", name.split_whitespace().collect::<Vec<_>>().join(" ")))
                .unwrap_or_default();
            let prefix = format!("#{id} {created_at} [{source_clean}{speaker}] ");
            let text_budget = line_budget.saturating_sub(prefix.chars().count() + 1);
            input.push_str(&prefix);
            input.extend(text.chars().take(text_budget));
            input.push('\n');
        }
        Ok((input, max_id))
    }

    pub(crate) fn conversation_world_trail(
        &self,
        conversation_id: &str,
    ) -> AppResult<Vec<ConversationWorldItem>> {
        let mod_settings = self.mod_conversation_settings()?;
        let mut counts_by_world: HashMap<String, u64> = HashMap::new();
        {
            let mut cnt_stmt = self.conn().prepare(
                "SELECT world_name, COUNT(*)
                 FROM subtitles
                 WHERE conversation_id = ?1
                   AND source <> 'world'
                   AND world_name IS NOT NULL
                   AND trim(world_name) <> ''
                 GROUP BY world_name",
            )?;
            let rows = cnt_stmt.query_map(params![conversation_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
            })?;
            for row in rows {
                let (w, cnt) = row?;
                *counts_by_world.entry(w.trim().to_lowercase()).or_insert(0) += cnt;
            }
        }
        let mut statement = self.conn().prepare(
            "SELECT world_name, room_type, region, room_number, instance_key, first_seen_at, last_seen_at
             FROM mod_conversation_worlds
             WHERE conversation_id = ?1
             ORDER BY first_seen_at ASC, rowid ASC",
        )?;
        let rows = statement.query_map(params![conversation_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
            ))
        })?;
        let mut worlds = Vec::new();
        let mut seen = HashSet::new();
        for row in rows {
            let (world_name, raw_rt, raw_reg, raw_num, inst_key, first_seen_at, last_seen_at) = row?;
            let key = world_name.trim().to_lowercase();
            if !seen.insert(key.clone()) {
                continue;
            }
            let subtitle_count = counts_by_world.get(&key).copied().unwrap_or(0);
            worlds.push(build_world_item(
                world_name,
                &raw_rt,
                &raw_reg,
                &raw_num,
                &inst_key,
                first_seen_at,
                last_seen_at,
                subtitle_count,
                &mod_settings.world_title_parts,
            ));
        }
        Ok(worlds)
    }

    pub(crate) fn set_conversation_pinned(
        &self,
        conversation_id: &str,
        pinned: bool,
    ) -> AppResult<bool> {
        let exists: bool = self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
            params![conversation_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(false);
        }
        let pinned_at = pinned.then(now_iso8601);
        self.conn().execute(
            "INSERT INTO mod_conversation_meta(conversation_id, pinned_at)
             VALUES (?1, ?2)
             ON CONFLICT(conversation_id) DO UPDATE SET pinned_at = excluded.pinned_at",
            params![conversation_id, pinned_at],
        )?;
        if pinned && self.mod_conversation_settings()?.retain_pinned_audio {
            self.conn().execute(
                "UPDATE subtitles
                 SET audio_kept = 1
                 WHERE conversation_id = ?1
                   AND audio_path IS NOT NULL
                   AND trim(audio_path) <> ''",
                params![conversation_id],
            )?;
        }
        Ok(true)
    }

    pub(crate) fn conversation_timeline(
        &self,
        conversation_id: &str,
    ) -> AppResult<Option<ConversationTimeline>> {
        let exists: bool = self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
            params![conversation_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(None);
        }
        let worlds = self.conversation_world_trail(conversation_id)?;
        let record: Option<(String, Option<String>, Option<String>, Option<String>)> = self
            .conn()
            .query_row(
                "SELECT status, error, segments_json, updated_at
                 FROM mod_conversation_segments WHERE conversation_id = ?1",
                params![conversation_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let (status, error, raw_segments, updated_at) =
            record.unwrap_or_else(|| ("idle".into(), None, None, None));
        let segments = raw_segments
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Vec<ConversationSegment>>(raw).ok())
            .unwrap_or_default();
        Ok(Some(ConversationTimeline {
            conversation_id: conversation_id.to_owned(),
            worlds,
            segments,
            segments_status: status,
            segments_error: error,
            segments_updated_at: updated_at,
        }))
    }

    pub(crate) fn prepare_segments_generation(
        &mut self,
        conversation_id: &str,
        force: bool,
    ) -> AppResult<SegmentsPrepareOutcome> {
        let transaction = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
            params![conversation_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(SegmentsPrepareOutcome::NotFound);
        }
        let latest_max_id: Option<i64> = transaction.query_row(
            "SELECT MAX(id) FROM subtitles
             WHERE conversation_id = ?1
               AND source <> 'world'
               AND trim(text, char(9, 10, 13, 32)) <> ''",
            params![conversation_id],
            |row| row.get(0),
        )?;
        let Some(latest_max_id) = latest_max_id else {
            return Ok(SegmentsPrepareOutcome::Empty);
        };
        if !force {
            let current: Option<(String, Option<i64>)> = transaction
                .query_row(
                    "SELECT status, source_max_subtitle_id
                     FROM mod_conversation_segments WHERE conversation_id = ?1",
                    params![conversation_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some((status, source_max_id)) = current {
                if matches!(status.as_str(), "pending" | "running") {
                    return Ok(SegmentsPrepareOutcome::AlreadyUpToDateOrBusy);
                }
                if status == "ready" && source_max_id == Some(latest_max_id) {
                    return Ok(SegmentsPrepareOutcome::AlreadyUpToDateOrBusy);
                }
            }
        }
        transaction.execute(
            "INSERT INTO mod_conversation_segments(conversation_id, status, error)
             VALUES (?1, 'pending', NULL)
             ON CONFLICT(conversation_id) DO UPDATE SET
                 status = 'pending', error = NULL",
            params![conversation_id],
        )?;
        transaction.commit()?;
        Ok(SegmentsPrepareOutcome::Queued)
    }

    pub(crate) fn cancel_pending_segments(&self, conversation_id: &str) -> AppResult<()> {
        self.conn().execute(
            "UPDATE mod_conversation_segments
             SET status = CASE WHEN segments_json IS NULL THEN 'idle' ELSE 'ready' END,
                 error = NULL
             WHERE conversation_id = ?1 AND status = 'pending'",
            params![conversation_id],
        )?;
        Ok(())
    }

    pub(crate) fn mark_segments_running(&self, conversation_id: &str) -> AppResult<bool> {
        let updated = self.conn().execute(
            "UPDATE mod_conversation_segments
             SET status = 'running', error = NULL
             WHERE conversation_id = ?1",
            params![conversation_id],
        )?;
        Ok(updated > 0)
    }

    pub(crate) fn finish_segments_generation(
        &self,
        conversation_id: &str,
        result: Result<(&str, i64), &str>,
    ) -> AppResult<bool> {
        let now = now_iso8601();
        let updated = match result {
            Ok((segments_json, max_subtitle_id)) => self.conn().execute(
                "INSERT INTO mod_conversation_segments(
                     conversation_id, status, error, segments_json, source_max_subtitle_id, updated_at
                 ) VALUES (?1, 'ready', NULL, ?2, ?3, ?4)
                 ON CONFLICT(conversation_id) DO UPDATE SET
                     status = 'ready',
                     error = NULL,
                     segments_json = excluded.segments_json,
                     source_max_subtitle_id = excluded.source_max_subtitle_id,
                     updated_at = excluded.updated_at",
                params![conversation_id, segments_json, max_subtitle_id, now],
            )?,
            Err(error_code) => self.conn().execute(
                "INSERT INTO mod_conversation_segments(conversation_id, status, error, updated_at)
                 VALUES (?1, 'failed', ?2, ?3)
                 ON CONFLICT(conversation_id) DO UPDATE SET
                     status = 'failed',
                     error = excluded.error,
                     updated_at = excluded.updated_at",
                params![conversation_id, error_code, now],
            )?,
        };
        Ok(updated > 0)
    }
}

fn queue_ai_title_job_tx(conn: &Connection, conversation_id: &str) -> AppResult<Option<TitleJob>> {
    let request_id = format!("title-{}", uuid::Uuid::new_v4().simple());
    let updated = conn.execute(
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
        params![conversation_id, &request_id],
    )?;
    Ok((updated > 0).then(|| TitleJob {
        conversation_id: conversation_id.to_owned(),
        request_id,
    }))
}

fn upsert_room_meta_tx(
    conn: &Connection,
    conversation_id: &str,
    instance_key: &str,
    world_name: Option<&str>,
    room_type: Option<&str>,
    region: Option<&str>,
    room_number: Option<&str>,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO mod_conversation_meta(
             conversation_id, vrchat_instance_key, vrchat_world_name, vrchat_room_type,
             vrchat_region, vrchat_room_number
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(conversation_id) DO UPDATE SET
             vrchat_instance_key = excluded.vrchat_instance_key,
             vrchat_world_name = excluded.vrchat_world_name,
             vrchat_room_type = excluded.vrchat_room_type,
             vrchat_region = excluded.vrchat_region,
             vrchat_room_number = excluded.vrchat_room_number",
        params![
            conversation_id,
            instance_key,
            world_name,
            room_type,
            region,
            room_number
        ],
    )?;
    Ok(())
}

fn merge_empty_worlds_into_parent_tx(
    conn: &Connection,
    empty_conv_id: &str,
    parent_conv_id: &str,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO mod_conversation_worlds(
             conversation_id, world_name, room_type, region, room_number,
             instance_key, first_seen_at, last_seen_at
         )
         SELECT ?1, world_name, room_type, region, room_number,
                instance_key, first_seen_at, last_seen_at
         FROM mod_conversation_worlds
         WHERE conversation_id = ?2
         ON CONFLICT(conversation_id, world_name, instance_key) DO UPDATE SET
             last_seen_at = excluded.last_seen_at",
        params![parent_conv_id, empty_conv_id],
    )?;
    conn.execute(
        "UPDATE subtitles
         SET conversation_id = ?1
         WHERE conversation_id = ?2 AND source = 'world'",
        params![parent_conv_id, empty_conv_id],
    )?;
    conn.execute(
        "DELETE FROM mod_conversation_worlds WHERE conversation_id = ?1",
        params![empty_conv_id],
    )?;
    Ok(())
}

fn record_conversation_world_tx(
    conn: &Connection,
    conversation_id: &str,
    room: &DetectedVrchatRoom,
    seen_at: &str,
) -> AppResult<()> {
    let Some(world_name) = room
        .world_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(());
    };
    let incoming_identity = normalized_instance_identity(&room.effective_instance_key);
    let existing_rowid: Option<(i64, bool)> = {
        let mut statement = conn.prepare(
            "SELECT rowid, world_name, instance_key FROM mod_conversation_worlds
             WHERE conversation_id = ?1 ORDER BY first_seen_at ASC, rowid ASC",
        )?;
        let rows = statement.query_map(params![conversation_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let mut matched = None;
        for row in rows {
            let (rowid, stored_world, stored_key) = row?;
            if incoming_identity.is_some()
                && normalized_instance_identity(&stored_key) == incoming_identity
            {
                matched = Some((rowid, false));
                break;
            }
            if is_same_vrchat_room(Some(&stored_key), Some(&stored_world), room) {
                let upgrade_key = room_key_strength(Some(&room.effective_instance_key))
                    > room_key_strength(Some(&stored_key));
                matched = Some((rowid, upgrade_key));
                break;
            }
        }
        matched
    };
    if let Some((rowid, upgrade_key)) = existing_rowid {
        if upgrade_key {
            conn.execute(
                "UPDATE mod_conversation_worlds
                 SET world_name = ?1,
                     instance_key = ?2,
                     room_type = CASE WHEN ?3 <> '' THEN ?3 ELSE room_type END,
                     region = CASE WHEN ?4 <> '' THEN ?4 ELSE region END,
                     room_number = CASE WHEN ?5 <> '' THEN ?5 ELSE room_number END,
                     last_seen_at = ?6
                 WHERE rowid = ?7",
                params![
                    world_name,
                    room.effective_instance_key,
                    room.room_type.unwrap_or_default(),
                    room.region.as_deref().unwrap_or_default(),
                    room.room_number.as_deref().unwrap_or_default(),
                    seen_at,
                    rowid
                ],
            )?;
        } else {
            conn.execute(
                "UPDATE mod_conversation_worlds
                 SET world_name = ?1,
                     room_type = CASE WHEN ?2 <> '' THEN ?2 ELSE room_type END,
                     region = CASE WHEN ?3 <> '' THEN ?3 ELSE region END,
                     room_number = CASE WHEN ?4 <> '' THEN ?4 ELSE room_number END,
                     last_seen_at = ?5
                 WHERE rowid = ?6",
                params![
                    world_name,
                    room.room_type.unwrap_or_default(),
                    room.region.as_deref().unwrap_or_default(),
                    room.room_number.as_deref().unwrap_or_default(),
                    seen_at,
                    rowid
                ],
            )?;
        }
        return Ok(());
    }
    conn.execute(
        "INSERT INTO mod_conversation_worlds(
             conversation_id, world_name, room_type, region, room_number,
             instance_key, first_seen_at, last_seen_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
         ON CONFLICT(conversation_id, world_name, instance_key) DO UPDATE SET
             room_type = CASE WHEN excluded.room_type <> '' THEN excluded.room_type ELSE mod_conversation_worlds.room_type END,
             region = CASE WHEN excluded.region <> '' THEN excluded.region ELSE mod_conversation_worlds.region END,
             room_number = CASE WHEN excluded.room_number <> '' THEN excluded.room_number ELSE mod_conversation_worlds.room_number END,
             last_seen_at = excluded.last_seen_at",
        params![
            conversation_id,
            world_name,
            room.room_type.unwrap_or_default(),
            room.region.as_deref().unwrap_or_default(),
            room.room_number.as_deref().unwrap_or_default(),
            room.effective_instance_key,
            seen_at
        ],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_world_item(
    world_name: String,
    raw_rt: &str,
    raw_reg: &str,
    raw_num: &str,
    inst_key: &str,
    first_seen_at: String,
    last_seen_at: String,
    subtitle_count: u64,
    parts: &[String],
) -> ConversationWorldItem {
    let fallback = parse_vrchat_location(inst_key);
    let room_type = (!raw_rt.trim().is_empty())
        .then(|| raw_rt.trim().to_owned())
        .or_else(|| fallback.room_type.map(str::to_owned));
    let region = (!raw_reg.trim().is_empty())
        .then(|| raw_reg.trim().to_owned())
        .or(fallback.region);
    let room_number = (!raw_num.trim().is_empty())
        .then(|| raw_num.trim().to_owned())
        .or(fallback.room_number);
    let display_label = format_world_title_parts(
        Some(&world_name),
        room_type.as_deref(),
        region.as_deref(),
        room_number.as_deref(),
        parts,
    );
    let display_label = if display_label.is_empty() {
        world_name.clone()
    } else {
        display_label
    };
    ConversationWorldItem {
        world_name,
        room_type,
        region,
        room_number,
        display_label,
        first_seen_at,
        last_seen_at,
        subtitle_count,
    }
}

fn compute_world_conversation_title_tx(
    conn: &Connection,
    conversation_id: &str,
    fallback_room: Option<(Option<&str>, Option<&str>, Option<&str>, Option<&str>)>,
    parts: &[String],
    include_multi_world_suffix: bool,
) -> AppResult<String> {
    let mut statement = conn.prepare(
        "SELECT world_name, room_type, region, room_number, instance_key
         FROM mod_conversation_worlds
         WHERE conversation_id = ?1
         ORDER BY first_seen_at ASC, rowid ASC",
    )?;
    let rows = statement.query_map(params![conversation_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;
    let mut distinct_worlds: Vec<(String, String, String, String, String)> = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let tuple = row?;
        if seen.insert(tuple.0.trim().to_lowercase()) {
            distinct_worlds.push(tuple);
        }
    }

    let base = if let Some((w, rt, reg, num, inst)) = distinct_worlds.first() {
        let fb = parse_vrchat_location(inst);
        let rt_opt = (!rt.trim().is_empty())
            .then_some(rt.trim())
            .or(fb.room_type);
        let reg_opt = (!reg.trim().is_empty())
            .then_some(reg.trim())
            .or(fb.region.as_deref());
        let num_opt = (!num.trim().is_empty())
            .then_some(num.trim())
            .or(fb.room_number.as_deref());
        format_world_title_parts(Some(w), rt_opt, reg_opt, num_opt, parts)
    } else if let Some((w, rt, reg, num)) = fallback_room {
        format_world_title_parts(w, rt, reg, num, parts)
    } else {
        String::new()
    };

    if base.is_empty() {
        return Ok(String::new());
    }
    if include_multi_world_suffix && distinct_worlds.len() > 1 {
        let suffix = format!(" +{}", distinct_worlds.len() - 1);
        let max_base = MAX_WORLD_SESSION_TITLE_CHARS.saturating_sub(suffix.chars().count());
        let clipped: String = base.chars().take(max_base).collect::<String>().trim_end().to_owned();
        return Ok(format!("{clipped}{suffix}"));
    }
    Ok(base)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ConversationSegment {
    pub(crate) title: String,
    pub(crate) subtitle_id: Option<i64>,
    pub(crate) started_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ConversationTimeline {
    pub(crate) conversation_id: String,
    pub(crate) worlds: Vec<ConversationWorldItem>,
    pub(crate) segments: Vec<ConversationSegment>,
    pub(crate) segments_status: String,
    pub(crate) segments_error: Option<String>,
    pub(crate) segments_updated_at: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) enum SegmentsPrepareOutcome {
    NotFound,
    Empty,
    AlreadyUpToDateOrBusy,
    Queued,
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
