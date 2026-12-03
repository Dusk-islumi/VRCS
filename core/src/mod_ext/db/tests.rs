use rusqlite::{Connection, params};

use crate::db::Database;
use crate::mod_ext::db::migrations::{LATEST_MOD_SCHEMA_VERSION, current_mod_schema_version};
use crate::models::{Subtitle, now_iso8601};

fn read_user_version(conn: &Connection) -> u32 {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap()
}

fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get(0),
    )
    .unwrap()
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> bool {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})")).unwrap();
    stmt.query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .any(|name| name.as_deref() == Ok(column))
}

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

/// Strips all mod-only tables/columns from a freshly initialized DB so it represents a
/// genuine pure upstream v11 database with real business rows.
fn create_pure_upstream_v11_db(path: &std::path::Path) -> (String, i64) {
    let db = Database::open(path).unwrap();
    let saved = db.add_subtitle(&make_subtitle("Hello upstream v11")).unwrap();
    let conv_id = saved.conversation_id.clone().unwrap();
    let sub_id = saved.id.unwrap();
    drop(db);

    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "DROP INDEX IF EXISTS idx_subtitles_speaker_profile;
         DROP INDEX IF EXISTS idx_subtitles_world_name;
         DROP INDEX IF EXISTS idx_speaker_profiles_vrchat_uid;
         DROP TABLE IF EXISTS mod_schema_version;
         DROP TABLE IF EXISTS speaker_profiles;
         DROP TABLE IF EXISTS speaker_settings;
         DROP TABLE IF EXISTS osc_relay_settings;
         ALTER TABLE subtitles DROP COLUMN speaker_profile_id;
         ALTER TABLE subtitles DROP COLUMN world_name;
         ALTER TABLE subtitles DROP COLUMN room_members;
         ALTER TABLE subtitles DROP COLUMN audio_path;
         PRAGMA user_version = 11;",
    )
    .unwrap();
    assert_eq!(read_user_version(&conn), 11);
    assert!(!table_exists(&conn, "speaker_profiles"));
    assert!(!table_exists(&conn, "mod_schema_version"));
    (conv_id, sub_id)
}

/// Applies legacy mod v12 schema (including all 3 original indexes) on top of a pure v11 DB.
fn apply_legacy_v12_schema(conn: &Connection, threshold: f64) {
    conn.execute_batch(&format!(
        "CREATE TABLE speaker_profiles (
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
         CREATE TABLE speaker_settings (
             singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
             enabled INTEGER NOT NULL DEFAULT 1,
             match_threshold REAL NOT NULL DEFAULT {threshold}
         );
         INSERT INTO speaker_settings(singleton, enabled, match_threshold) VALUES (1, 1, {threshold});
         ALTER TABLE subtitles ADD COLUMN speaker_profile_id TEXT;
         ALTER TABLE subtitles ADD COLUMN world_name TEXT;
         ALTER TABLE subtitles ADD COLUMN room_members TEXT;
         CREATE INDEX idx_subtitles_speaker_profile
             ON subtitles(speaker_profile_id, id DESC);
         CREATE INDEX idx_subtitles_world_name
             ON subtitles(world_name, id DESC);
         CREATE INDEX idx_speaker_profiles_vrchat_uid
             ON speaker_profiles(vrchat_user_id)
             WHERE vrchat_user_id IS NOT NULL;
         PRAGMA user_version = 12;"
    ))
    .unwrap();
}

#[test]
fn fresh_database_sets_upstream_v11_and_latest_mod_schema_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fresh.db");
    let db = Database::open(&path).unwrap();

    assert_eq!(read_user_version(db.conn()), 11);
    assert_eq!(
        current_mod_schema_version(db.conn()).unwrap(),
        Some(LATEST_MOD_SCHEMA_VERSION)
    );
    assert!(table_exists(db.conn(), "speaker_profiles"));
    assert!(table_exists(db.conn(), "speaker_settings"));
    assert!(table_exists(db.conn(), "osc_relay_settings"));
    assert!(column_exists(db.conn(), "subtitles", "speaker_profile_id"));
    assert!(column_exists(db.conn(), "subtitles", "world_name"));
    assert!(column_exists(db.conn(), "subtitles", "room_members"));
    assert!(column_exists(db.conn(), "subtitles", "audio_path"));
    assert!(column_exists(db.conn(), "speaker_settings", "save_audio_recordings"));
    assert!(column_exists(db.conn(), "speaker_settings", "auto_new_conversation"));
    assert!(column_exists(db.conn(), "speaker_settings", "microphone_asr_engine"));

    let profile = db
        .create_speaker_profile("Fresh User", None, None, None)
        .unwrap();
    assert_eq!(profile.display_name, "Fresh User");
}

#[test]
fn pure_upstream_v11_database_upgrades_without_losing_existing_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("upstream_v11.db");
    let (conv_id, sub_id) = create_pure_upstream_v11_db(&path);

    let db = Database::open(&path).unwrap();
    assert_eq!(read_user_version(db.conn()), 11);
    assert_eq!(
        current_mod_schema_version(db.conn()).unwrap(),
        Some(LATEST_MOD_SCHEMA_VERSION)
    );
    assert!(table_exists(db.conn(), "speaker_profiles"));
    assert!(table_exists(db.conn(), "osc_relay_settings"));
    assert!(column_exists(db.conn(), "subtitles", "audio_path"));

    let loaded = db.subtitle(sub_id).unwrap().unwrap();
    assert_eq!(loaded.text, "Hello upstream v11");
    assert_eq!(loaded.conversation_id.as_deref(), Some(conv_id.as_str()));
}

#[test]
fn legacy_mod_v12_database_reconciles_to_v11_and_applies_remaining_mod_migrations() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy_v12.db");
    let (_conv_id, sub_id) = create_pure_upstream_v11_db(&path);

    {
        let conn = Connection::open(&path).unwrap();
        let now = now_iso8601();
        apply_legacy_v12_schema(&conn, 0.56);
        conn.execute(
            "INSERT INTO speaker_profiles(id, display_name, vrchat_user_id, notes, color, sample_count, created_at, updated_at, last_seen_at)
             VALUES (?1, ?2, ?3, '', '#60a5fa', 1, ?4, ?4, ?4)",
            params!["spk_legacy12", "LegacyTwelve", "usr_00000000-0000-4000-8000-000000000012", now],
        )
        .unwrap();
        conn.execute(
            "UPDATE subtitles SET speaker_profile_id = 'spk_legacy12', world_name = 'Legacy World' WHERE id = ?1",
            [sub_id],
        )
        .unwrap();
    }

    let db = Database::open(&path).unwrap();
    assert_eq!(read_user_version(db.conn()), 11);
    assert_eq!(
        current_mod_schema_version(db.conn()).unwrap(),
        Some(LATEST_MOD_SCHEMA_VERSION)
    );
    assert!(column_exists(db.conn(), "subtitles", "audio_path"));
    assert!(column_exists(db.conn(), "speaker_settings", "save_audio_recordings"));
    assert!(column_exists(db.conn(), "speaker_settings", "auto_new_conversation"));
    assert!(column_exists(db.conn(), "speaker_settings", "microphone_asr_engine"));
    assert!(table_exists(db.conn(), "osc_relay_settings"));

    let settings = db.speaker_settings().unwrap();
    assert!((settings.match_threshold - 0.42).abs() < 1e-4);
    assert_eq!(settings.microphone_asr_engine, "auto_chinese");

    let loaded = db.subtitle(sub_id).unwrap().unwrap();
    assert_eq!(loaded.text, "Hello upstream v11");
    let profiles = db.list_speaker_profiles(None).unwrap();
    assert!(
        profiles
            .iter()
            .any(|p| p.id == "spk_legacy12" && p.display_name == "LegacyTwelve")
    );
}

#[test]
fn legacy_mod_v13_v14_and_v15_databases_reconcile_accurately() {
    // 1) Legacy v13: has v12 + v13 columns, old 0.56 threshold -> must calibrate to 0.42 and add v14/v16
    {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy_v13.db");
        let (_conv_id, sub_id) = create_pure_upstream_v11_db(&path);
        {
            let conn = Connection::open(&path).unwrap();
            apply_legacy_v12_schema(&conn, 0.56);
            conn.execute_batch(
                "ALTER TABLE subtitles ADD COLUMN audio_path TEXT;
                 ALTER TABLE speaker_settings ADD COLUMN save_audio_recordings INTEGER NOT NULL DEFAULT 1;
                 ALTER TABLE speaker_settings ADD COLUMN auto_new_conversation INTEGER NOT NULL DEFAULT 1;
                 PRAGMA user_version = 13;",
            )
            .unwrap();
            conn.execute(
                "UPDATE subtitles SET audio_path = 'c/v13.wav' WHERE id = ?1",
                [sub_id],
            )
            .unwrap();
        }
        let db = Database::open(&path).unwrap();
        assert_eq!(read_user_version(db.conn()), 11);
        assert_eq!(
            current_mod_schema_version(db.conn()).unwrap(),
            Some(LATEST_MOD_SCHEMA_VERSION)
        );
        let settings = db.speaker_settings().unwrap();
        assert!((settings.match_threshold - 0.42).abs() < 1e-4);
        assert_eq!(settings.microphone_asr_engine, "auto_chinese");
        assert!(table_exists(db.conn(), "osc_relay_settings"));
        assert_eq!(
            db.subtitle_audio_path(sub_id).unwrap().as_deref(),
            Some("c/v13.wav")
        );
    }

    // 2) Legacy v14: has v12 + v13 + v14 columns, old 0.56 threshold -> must calibrate to 0.42 and add v16
    {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy_v14.db");
        let _ = create_pure_upstream_v11_db(&path);
        {
            let conn = Connection::open(&path).unwrap();
            apply_legacy_v12_schema(&conn, 0.56);
            conn.execute_batch(
                "ALTER TABLE subtitles ADD COLUMN audio_path TEXT;
                 ALTER TABLE speaker_settings ADD COLUMN save_audio_recordings INTEGER NOT NULL DEFAULT 1;
                 ALTER TABLE speaker_settings ADD COLUMN auto_new_conversation INTEGER NOT NULL DEFAULT 1;
                 ALTER TABLE speaker_settings ADD COLUMN microphone_asr_engine TEXT NOT NULL DEFAULT 'auto_chinese';
                 UPDATE speaker_settings SET microphone_asr_engine = 'sensevoice_small' WHERE singleton = 1;
                 PRAGMA user_version = 14;",
            )
            .unwrap();
        }
        let db = Database::open(&path).unwrap();
        assert_eq!(read_user_version(db.conn()), 11);
        assert_eq!(
            current_mod_schema_version(db.conn()).unwrap(),
            Some(LATEST_MOD_SCHEMA_VERSION)
        );
        let settings = db.speaker_settings().unwrap();
        assert!((settings.match_threshold - 0.42).abs() < 1e-4);
        assert_eq!(settings.microphone_asr_engine, "sensevoice_small");
        assert!(table_exists(db.conn(), "osc_relay_settings"));
    }

    // 3) Legacy v15: already passed v15 calibration; user manually chose 0.50 -> must preserve 0.50 and add osc_relay_settings
    {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy_v15.db");
        let _ = create_pure_upstream_v11_db(&path);
        {
            let conn = Connection::open(&path).unwrap();
            apply_legacy_v12_schema(&conn, 0.50);
            conn.execute_batch(
                "ALTER TABLE subtitles ADD COLUMN audio_path TEXT;
                 ALTER TABLE speaker_settings ADD COLUMN save_audio_recordings INTEGER NOT NULL DEFAULT 1;
                 ALTER TABLE speaker_settings ADD COLUMN auto_new_conversation INTEGER NOT NULL DEFAULT 1;
                 ALTER TABLE speaker_settings ADD COLUMN microphone_asr_engine TEXT NOT NULL DEFAULT 'auto_chinese';
                 PRAGMA user_version = 15;",
            )
            .unwrap();
        }
        let db = Database::open(&path).unwrap();
        assert_eq!(read_user_version(db.conn()), 11);
        assert_eq!(
            current_mod_schema_version(db.conn()).unwrap(),
            Some(LATEST_MOD_SCHEMA_VERSION)
        );
        let settings = db.speaker_settings().unwrap();
        assert!((settings.match_threshold - 0.50).abs() < 1e-4);
        assert!(table_exists(db.conn(), "osc_relay_settings"));
    }
}

#[test]
fn legacy_mod_v16_database_reconciles_to_v11_and_preserves_all_data_and_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy_v16.db");
    let (sub_id, profile_id) = {
        let db = Database::open(&path).unwrap();
        let saved = db
            .add_subtitle(&make_subtitle("Existing v16 utterance"))
            .unwrap();
        let profile = db
            .create_speaker_profile(
                "Alice V16",
                Some("usr_00000000-0000-4000-8000-000000000016"),
                None,
                None,
            )
            .unwrap();
        db.set_subtitle_audio_path(saved.id.unwrap(), "conv/1.wav")
            .unwrap();
        db.conn()
            .execute(
                "UPDATE speaker_settings SET match_threshold = 0.50, microphone_asr_engine = 'funasr_nano' WHERE singleton = 1",
                [],
            )
            .unwrap();
        let mut relay = crate::osc::OscRelaySettings::default();
        relay.enabled = true;
        relay.world_prefix = "[V16]".into();
        db.save_osc_relay_settings(&relay).unwrap();
        (saved.id.unwrap(), profile.id)
    };

    // Simulate legacy mod v16 state (no mod_schema_version table, user_version = 16)
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("DROP TABLE mod_schema_version; PRAGMA user_version = 16;")
            .unwrap();
    }

    let db = Database::open(&path).unwrap();
    assert_eq!(read_user_version(db.conn()), 11);
    assert_eq!(
        current_mod_schema_version(db.conn()).unwrap(),
        Some(LATEST_MOD_SCHEMA_VERSION)
    );

    assert_eq!(
        db.subtitle(sub_id).unwrap().unwrap().text,
        "Existing v16 utterance"
    );
    assert_eq!(
        db.subtitle_audio_path(sub_id).unwrap().as_deref(),
        Some("conv/1.wav")
    );
    let profiles = db.list_speaker_profiles(None).unwrap();
    assert!(
        profiles
            .iter()
            .any(|p| p.id == profile_id && p.display_name == "Alice V16")
    );
    let settings = db.speaker_settings().unwrap();
    assert!((settings.match_threshold - 0.50).abs() < 1e-4);
    assert_eq!(settings.microphone_asr_engine, "funasr_nano");
    let relay = db.osc_relay_settings().unwrap();
    assert!(relay.enabled);
    assert_eq!(relay.world_prefix, "[V16]");
}

#[test]
fn simulated_future_pure_upstream_v12_database_is_not_downgraded_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("future_upstream_v12.db");
    let _ = create_pure_upstream_v11_db(&path);

    {
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", 12).unwrap();
    }

    let err = match Database::open(&path) {
        Ok(_) => panic!("future pure upstream v12 database must not be silently downgraded"),
        Err(err) => err.to_string(),
    };
    assert!(
        err.contains("schema version 12 is newer than supported version 11"),
        "unexpected error: {err}"
    );

    let conn = Connection::open(&path).unwrap();
    assert_eq!(read_user_version(&conn), 12);
    assert!(!table_exists(&conn, "mod_schema_version"));
    assert!(!table_exists(&conn, "speaker_profiles"));
}

#[test]
fn decoupled_mod_database_upgraded_to_future_upstream_v12_or_v16_is_never_downgraded() {
    for future_version in [12u32, 16u32] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("decoupled_upstream_v{future_version}.db"));

        // Create a modern Phase 1+ DB that already has mod_schema_version = 5 and all mod tables/columns
        {
            let db = Database::open(&path).unwrap();
            assert_eq!(read_user_version(db.conn()), 11);
            assert_eq!(
                current_mod_schema_version(db.conn()).unwrap(),
                Some(LATEST_MOD_SCHEMA_VERSION)
            );
        }

        // Simulate a future upstream upgrade bumping PRAGMA user_version to 12 or 16
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", future_version)
                .unwrap();
        }

        let err = match Database::open(&path) {
            Ok(_) => panic!(
                "decoupled DB with future upstream user_version={future_version} must fail instead of downgrading"
            ),
            Err(err) => err.to_string(),
        };
        assert!(
            err.contains(&format!(
                "schema version {future_version} is newer than supported version 11"
            )),
            "unexpected error for v{future_version}: {err}"
        );

        let conn = Connection::open(&path).unwrap();
        assert_eq!(read_user_version(&conn), future_version);
        assert_eq!(
            current_mod_schema_version(&conn).unwrap(),
            Some(LATEST_MOD_SCHEMA_VERSION)
        );
    }
}

#[test]
fn reopening_database_is_idempotent_for_both_schema_versions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("idempotent.db");

    {
        let db = Database::open(&path).unwrap();
        db.add_subtitle(&make_subtitle("First open")).unwrap();
        assert_eq!(read_user_version(db.conn()), 11);
        assert_eq!(
            current_mod_schema_version(db.conn()).unwrap(),
            Some(LATEST_MOD_SCHEMA_VERSION)
        );
    }

    for _ in 0..2 {
        let db = Database::open(&path).unwrap();
        assert_eq!(read_user_version(db.conn()), 11);
        assert_eq!(
            current_mod_schema_version(db.conn()).unwrap(),
            Some(LATEST_MOD_SCHEMA_VERSION)
        );
        let history = db.subtitle_history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].text, "First open");
    }
}

#[test]
fn open_read_only_skips_mod_migrations_and_supports_filtered_search() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("readonly_mod.db");

    {
        let db = Database::open(&path).unwrap();
        db.add_subtitle(&make_subtitle("Hello readonly search"))
            .unwrap();
        assert_eq!(read_user_version(db.conn()), 11);
        assert_eq!(
            current_mod_schema_version(db.conn()).unwrap(),
            Some(LATEST_MOD_SCHEMA_VERSION)
        );
    }

    let ro = Database::open_read_only(&path).unwrap();
    let filter = crate::mod_ext::db::search::SubtitleSearchFilter {
        query: Some("readonly".into()),
        speaker_profile_id: None,
        speaker_name: None,
        source: Some("speaker".into()),
        world_name: None,
    };
    let page = ro.search_subtitles_filtered(&filter, 10, 0).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].subtitle.text, "Hello readonly search");
}
