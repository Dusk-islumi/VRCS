use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use crate::error::{AppError, AppResult};

/// Upstream SQLite schema version that legacy VRCS-mod v12..=16 migrations branched from.
const UPSTREAM_BASE_SCHEMA_VERSION: u32 = 11;
const LEGACY_MOD_MIN_USER_VERSION: u32 = 12;
const LEGACY_MOD_MAX_USER_VERSION: u32 = 16;

/// Independent VRCS-mod schema version tracked in `mod_schema_version`, completely
/// decoupled from upstream `PRAGMA user_version`.
pub(crate) const LATEST_MOD_SCHEMA_VERSION: u32 = 10;

const MOD_SCHEMA_VERSION_DDL: &str = "
CREATE TABLE IF NOT EXISTS mod_schema_version (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    version INTEGER NOT NULL
);
INSERT OR IGNORE INTO mod_schema_version(singleton, version) VALUES (1, 0);
";

/// Reconciles legacy VRCS-mod databases whose `PRAGMA user_version` was previously bumped
/// into `12..=16` back to upstream `user_version = 11`, recording their corresponding
/// version (`1..=5`) in `mod_schema_version`.
///
/// Safety guarantees:
/// 1. Once `mod_schema_version` exists, dual-version decoupling is complete and
///    `PRAGMA user_version` is 100% owned by upstream — never downgrade again.
/// 2. For databases without `mod_schema_version`, strictly requires exact progressive mod
///    schema signatures for `user_version`, ensuring a future pure upstream v12+ database
///    is never misidentified or downgraded.
/// 3. Re-validates inside a `TransactionBehavior::Immediate` transaction to prevent TOCTOU
///    races on concurrent startup.
pub(crate) fn reconcile_legacy_mod_user_version(conn: &mut Connection) -> AppResult<()> {
    let user_version: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if !(LEGACY_MOD_MIN_USER_VERSION..=LEGACY_MOD_MAX_USER_VERSION).contains(&user_version) {
        return Ok(());
    }
    if table_exists(conn, "mod_schema_version")? {
        return Ok(());
    }
    if !matches_legacy_mod_signature(conn, user_version)? {
        return Ok(());
    }

    let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let tx_user_version: u32 =
        transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if !(LEGACY_MOD_MIN_USER_VERSION..=LEGACY_MOD_MAX_USER_VERSION).contains(&tx_user_version)
        || table_exists(&transaction, "mod_schema_version")?
        || !matches_legacy_mod_signature(&transaction, tx_user_version)?
    {
        return Ok(());
    }

    let inferred_mod_version = tx_user_version - UPSTREAM_BASE_SCHEMA_VERSION;
    transaction.execute_batch(MOD_SCHEMA_VERSION_DDL)?;
    transaction.execute(
        "UPDATE mod_schema_version
         SET version = MAX(version, ?1)
         WHERE singleton = 1",
        params![inferred_mod_version],
    )?;
    transaction.pragma_update(None, "user_version", UPSTREAM_BASE_SCHEMA_VERSION)?;
    transaction.commit()?;
    Ok(())
}

/// Applies all idempotent VRCS-mod schema migrations tracked in `mod_schema_version`.
/// Never modifies `PRAGMA user_version`.
pub(crate) fn migrate_mod_schema(conn: &mut Connection) -> AppResult<()> {
    // Fast read-only path: avoid write transactions on every startup once up to date.
    if table_exists(conn, "mod_schema_version")? {
        use rusqlite::OptionalExtension;
        if let Some(existing) = conn
            .query_row(
                "SELECT version FROM mod_schema_version WHERE singleton = 1",
                [],
                |row| row.get::<_, u32>(0),
            )
            .optional()?
        {
            if existing == LATEST_MOD_SCHEMA_VERSION {
                return Ok(());
            }
            if existing > LATEST_MOD_SCHEMA_VERSION {
                return Err(AppError::internal(format!(
                    "Mod database schema version {existing} is newer than supported version {LATEST_MOD_SCHEMA_VERSION}"
                )));
            }
        }
    }

    conn.execute_batch(MOD_SCHEMA_VERSION_DDL)?;
    let version: u32 = conn.query_row(
        "SELECT version FROM mod_schema_version WHERE singleton = 1",
        [],
        |row| row.get(0),
    )?;
    if version > LATEST_MOD_SCHEMA_VERSION {
        return Err(AppError::internal(format!(
            "Mod database schema version {version} is newer than supported version {LATEST_MOD_SCHEMA_VERSION}"
        )));
    }

    // Mod v1 (equivalent to legacy user_version 12)
    if version < 1 {
        let transaction = conn.transaction()?;
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS speaker_profiles (
                 id TEXT PRIMARY KEY,
                 display_name TEXT NOT NULL,
                 vrchat_user_id TEXT,
                 notes TEXT NOT NULL DEFAULT '',
                 color TEXT NOT NULL DEFAULT '#60a5fa',
                 embedding BLOB,
                 sample_count INTEGER NOT NULL DEFAULT 0,
                 last_world_name TEXT,
                 created_at TEXT NOT NULL,
                 updated_at TEXT NOT NULL,
                 last_seen_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS speaker_settings (
                 singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
                 enabled INTEGER NOT NULL DEFAULT 1,
                 match_threshold REAL NOT NULL DEFAULT 0.42
             );
             INSERT OR IGNORE INTO speaker_settings(singleton, enabled, match_threshold)
                 VALUES (1, 1, 0.42);",
        )?;
        ensure_column(&transaction, "subtitles", "speaker_profile_id", "TEXT")?;
        ensure_column(&transaction, "subtitles", "world_name", "TEXT")?;
        ensure_column(&transaction, "subtitles", "room_members", "TEXT")?;
        transaction.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_subtitles_speaker_profile
                 ON subtitles(speaker_profile_id, id DESC);
             CREATE INDEX IF NOT EXISTS idx_subtitles_world_name
                 ON subtitles(world_name, id DESC);
             CREATE INDEX IF NOT EXISTS idx_speaker_profiles_vrchat_uid
                 ON speaker_profiles(vrchat_user_id)
                 WHERE vrchat_user_id IS NOT NULL;",
        )?;
        set_mod_version(&transaction, 1)?;
        transaction.commit()?;
    }

    // Mod v2 (equivalent to legacy user_version 13)
    if version < 2 {
        let transaction = conn.transaction()?;
        ensure_column(&transaction, "subtitles", "audio_path", "TEXT")?;
        ensure_column(
            &transaction,
            "speaker_settings",
            "save_audio_recordings",
            "INTEGER NOT NULL DEFAULT 1",
        )?;
        ensure_column(
            &transaction,
            "speaker_settings",
            "auto_new_conversation",
            "INTEGER NOT NULL DEFAULT 1",
        )?;
        set_mod_version(&transaction, 2)?;
        transaction.commit()?;
    }

    // Mod v3 (equivalent to legacy user_version 14)
    if version < 3 {
        let transaction = conn.transaction()?;
        ensure_column(
            &transaction,
            "speaker_settings",
            "microphone_asr_engine",
            "TEXT NOT NULL DEFAULT 'auto_chinese'",
        )?;
        set_mod_version(&transaction, 3)?;
        transaction.commit()?;
    }

    // Mod v4 (equivalent to legacy user_version 15)
    if version < 4 {
        let transaction = conn.transaction()?;
        // 旧默认阈值 (0.50 / 0.56 / 0.64) 对 3D-Speaker CAM++ 在真实游戏/短句音频下偏严，
        // 会把同一人的短句拆成多个「发言人 #N」；一次性校准到实测最优默认阈值 0.42。
        transaction.execute(
            "UPDATE speaker_settings
             SET match_threshold = 0.42
             WHERE singleton = 1 AND match_threshold >= 0.49",
            [],
        )?;
        set_mod_version(&transaction, 4)?;
        transaction.commit()?;
    }

    // Mod v5 (equivalent to legacy user_version 16)
    if version < 5 {
        let transaction = conn.transaction()?;
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS osc_relay_settings (
                 singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
                 settings_json TEXT NOT NULL
             );",
        )?;
        set_mod_version(&transaction, 5)?;
        transaction.commit()?;
    }

    // Mod v6: D05 audio retention keep flag, D09 auto-summary toggle & conversation metadata
    if version < 6 {
        let transaction = conn.transaction()?;
        ensure_column(
            &transaction,
            "subtitles",
            "audio_kept",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        ensure_column(
            &transaction,
            "speaker_settings",
            "auto_generate_summary",
            "INTEGER NOT NULL DEFAULT 1",
        )?;
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS mod_conversation_meta (
                 conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
                 vrchat_instance_key TEXT,
                 vrchat_world_name TEXT,
                 vrchat_room_type TEXT,
                 summary_text TEXT,
                 summary_status TEXT NOT NULL DEFAULT 'idle',
                 summary_error TEXT,
                 summary_source_max_subtitle_id INTEGER,
                 summary_updated_at TEXT
             );
             CREATE INDEX IF NOT EXISTS idx_subtitles_conv_speaker
                 ON subtitles(conversation_id, speaker_profile_id)
                 WHERE source <> 'world';",
        )?;
        set_mod_version(&transaction, 6)?;
        transaction.commit()?;
    }

    // Mod v7: conversation pinning, multi-world trail, AI segmentation, and conversation settings
    if version < 7 {
        let transaction = conn.transaction()?;
        ensure_column(&transaction, "mod_conversation_meta", "pinned_at", "TEXT")?;
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS mod_conversation_worlds (
                 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                 world_name TEXT NOT NULL,
                 room_type TEXT NOT NULL DEFAULT '',
                 instance_key TEXT NOT NULL DEFAULT '',
                 first_seen_at TEXT NOT NULL,
                 last_seen_at TEXT NOT NULL,
                 PRIMARY KEY (conversation_id, world_name, instance_key)
             );
             CREATE INDEX IF NOT EXISTS idx_mod_conversation_worlds_conv
                 ON mod_conversation_worlds(conversation_id, first_seen_at);
             CREATE TABLE IF NOT EXISTS mod_conversation_segments (
                 conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
                 status TEXT NOT NULL DEFAULT 'idle',
                 error TEXT,
                 segments_json TEXT,
                 source_max_subtitle_id INTEGER,
                 updated_at TEXT
             );
             CREATE TABLE IF NOT EXISTS mod_conversation_settings (
                 singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
                 settings_json TEXT NOT NULL
             );",
        )?;
        set_mod_version(&transaction, 7)?;
        transaction.commit()?;
    }

    // Mod v8: independent microphone ASR provider/service/model/context/device override
    if version < 8 {
        let transaction = conn.transaction()?;
        ensure_column(&transaction, "speaker_settings", "microphone_asr_json", "TEXT")?;
        set_mod_version(&transaction, 8)?;
        transaction.commit()?;
    }

    // Mod v9: persist region/room_number on world trail + empty-world merge lineage
    if version < 9 {
        let transaction = conn.transaction()?;
        ensure_column(
            &transaction,
            "mod_conversation_worlds",
            "region",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        ensure_column(
            &transaction,
            "mod_conversation_worlds",
            "room_number",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        ensure_column(
            &transaction,
            "mod_conversation_meta",
            "vrchat_region",
            "TEXT",
        )?;
        ensure_column(
            &transaction,
            "mod_conversation_meta",
            "vrchat_room_number",
            "TEXT",
        )?;
        ensure_column(
            &transaction,
            "mod_conversation_meta",
            "merged_from_conversation_id",
            "TEXT",
        )?;
        set_mod_version(&transaction, 9)?;
        transaction.commit()?;
    }

    // Mod v10: two-tier speaker library (`saved` / `passerby` / `ignored_world`) and
    // privacy-first configurable encrypted audio retention (`0 | 1 | 3 | 7` days, default 3).
    if version < 10 {
        let transaction = conn.transaction()?;
        ensure_column(
            &transaction,
            "speaker_profiles",
            "tier",
            "TEXT NOT NULL DEFAULT 'passerby'",
        )?;
        transaction.execute(
            "UPDATE speaker_profiles
             SET tier = 'saved'
             WHERE vrchat_user_id IS NOT NULL
                OR TRIM(notes) <> ''
                OR (
                    display_name NOT GLOB '发言人 #[0-9]*'
                    AND display_name NOT GLOB '路人 #[0-9]*'
                    AND LOWER(display_name) NOT GLOB 'speaker #[0-9]*'
                )",
            [],
        )?;
        ensure_column(
            &transaction,
            "speaker_settings",
            "audio_retention_days",
            "INTEGER NOT NULL DEFAULT 3",
        )?;
        transaction.execute(
            "UPDATE speaker_settings
             SET audio_retention_days = CASE WHEN save_audio_recordings = 0 THEN 0 ELSE 3 END
             WHERE singleton = 1",
            [],
        )?;
        transaction.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_speaker_profiles_tier
                 ON speaker_profiles(tier, last_seen_at DESC);",
        )?;
        set_mod_version(&transaction, 10)?;
        transaction.commit()?;
    }

    Ok(())
}

#[cfg(test)]
pub(crate) fn current_mod_schema_version(conn: &Connection) -> AppResult<Option<u32>> {
    use rusqlite::OptionalExtension;
    if !table_exists(conn, "mod_schema_version")? {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            "SELECT version FROM mod_schema_version WHERE singleton = 1",
            [],
            |row| row.get::<_, u32>(0),
        )
        .optional()?)
}

fn matches_legacy_mod_signature(conn: &Connection, user_version: u32) -> AppResult<bool> {
    // Every legacy mod DB (v12..=16) ran legacy v12 atomically.
    let has_v12 = table_exists(conn, "speaker_profiles")?
        && table_exists(conn, "speaker_settings")?
        && column_exists(conn, "subtitles", "speaker_profile_id")?
        && column_exists(conn, "subtitles", "world_name")?
        && column_exists(conn, "subtitles", "room_members")?;
    if !has_v12 {
        return Ok(false);
    }
    if user_version >= 13 {
        let has_v13 = column_exists(conn, "subtitles", "audio_path")?
            && column_exists(conn, "speaker_settings", "save_audio_recordings")?
            && column_exists(conn, "speaker_settings", "auto_new_conversation")?;
        if !has_v13 {
            return Ok(false);
        }
    }
    if user_version >= 14 && !column_exists(conn, "speaker_settings", "microphone_asr_engine")? {
        return Ok(false);
    }
    if user_version >= 16 && !table_exists(conn, "osc_relay_settings")? {
        return Ok(false);
    }
    Ok(true)
}

fn table_exists(conn: &Connection, name: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
        [name],
        |row| row.get::<_, bool>(0),
    )?)
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> AppResult<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let exists = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .any(|name| name.as_deref() == Ok(column));
    Ok(exists)
}

fn ensure_column(
    transaction: &Transaction<'_>,
    table: &str,
    column: &str,
    definition: &str,
) -> AppResult<()> {
    let exists = transaction
        .prepare(&format!("PRAGMA table_info({table})"))?
        .query_map([], |row| row.get::<_, String>(1))?
        .any(|name| name.as_deref() == Ok(column));
    if !exists {
        transaction.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
            [],
        )?;
    }
    Ok(())
}

fn set_mod_version(transaction: &Transaction<'_>, version: u32) -> AppResult<()> {
    transaction.execute(
        "UPDATE mod_schema_version SET version = ?1 WHERE singleton = 1",
        params![version],
    )?;
    Ok(())
}
