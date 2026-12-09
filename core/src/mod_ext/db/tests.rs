use rusqlite::{Connection, params};

use crate::db::Database;
use crate::mod_ext::db::migrations::{LATEST_MOD_SCHEMA_VERSION, current_mod_schema_version};
use crate::models::{Subtitle, now_iso8601};

const EXPECTED_UPSTREAM_SCHEMA_VERSION: u32 = 14;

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
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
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
    let saved = db
        .add_subtitle(&make_subtitle("Hello upstream v11"))
        .unwrap();
    let conv_id = saved.conversation_id.clone().unwrap();
    let sub_id = saved.id.unwrap();
    drop(db);

    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "DROP INDEX IF EXISTS idx_subtitles_speaker_profile;
         DROP INDEX IF EXISTS idx_subtitles_world_name;
         DROP INDEX IF EXISTS idx_speaker_profiles_vrchat_uid;
         DROP INDEX IF EXISTS idx_subtitles_conv_speaker;
         DROP TABLE IF EXISTS mod_schema_version;
         DROP TABLE IF EXISTS speaker_profiles;
         DROP TABLE IF EXISTS speaker_settings;
         DROP TABLE IF EXISTS osc_relay_settings;
         DROP TABLE IF EXISTS mod_conversation_meta;
         ALTER TABLE subtitles DROP COLUMN speaker_profile_id;
         ALTER TABLE subtitles DROP COLUMN world_name;
         ALTER TABLE subtitles DROP COLUMN room_members;
         ALTER TABLE subtitles DROP COLUMN audio_path;
         ALTER TABLE subtitles DROP COLUMN audio_kept;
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
fn fresh_database_sets_upstream_latest_and_latest_mod_schema_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fresh.db");
    let db = Database::open(&path).unwrap();

    assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
    assert_eq!(LATEST_MOD_SCHEMA_VERSION, 10);
    assert_eq!(
        current_mod_schema_version(db.conn()).unwrap(),
        Some(LATEST_MOD_SCHEMA_VERSION)
    );
    assert!(table_exists(db.conn(), "speaker_profiles"));
    assert!(column_exists(db.conn(), "speaker_profiles", "tier"));
    assert!(table_exists(db.conn(), "speaker_settings"));
    assert!(column_exists(
        db.conn(),
        "speaker_settings",
        "audio_retention_days"
    ));
    assert!(table_exists(db.conn(), "osc_relay_settings"));
    assert!(table_exists(db.conn(), "mod_conversation_meta"));
    assert!(column_exists(db.conn(), "subtitles", "speaker_profile_id"));
    assert!(column_exists(db.conn(), "subtitles", "world_name"));
    assert!(column_exists(db.conn(), "subtitles", "room_members"));
    assert!(column_exists(db.conn(), "subtitles", "audio_path"));
    assert!(column_exists(db.conn(), "subtitles", "audio_kept"));
    assert!(column_exists(
        db.conn(),
        "speaker_settings",
        "save_audio_recordings"
    ));
    assert!(column_exists(
        db.conn(),
        "speaker_settings",
        "auto_new_conversation"
    ));
    assert!(column_exists(
        db.conn(),
        "speaker_settings",
        "microphone_asr_engine"
    ));
    assert!(column_exists(
        db.conn(),
        "speaker_settings",
        "auto_generate_summary"
    ));
    assert!(db.speaker_settings().unwrap().auto_generate_summary);
    let has_conv_speaker_idx: bool = db
        .conn()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'index' AND name = 'idx_subtitles_conv_speaker')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(has_conv_speaker_idx);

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
    assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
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
fn pure_upstream_v14_database_upgrades_to_mod_without_downgrade() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("upstream_v14.db");
    let (conv_id, sub_id) = create_pure_upstream_v11_db(&path);
    {
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", 14).unwrap();
    }

    let db = Database::open(&path).unwrap();
    assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
    assert_eq!(
        current_mod_schema_version(db.conn()).unwrap(),
        Some(LATEST_MOD_SCHEMA_VERSION)
    );
    assert!(table_exists(db.conn(), "speaker_profiles"));
    let loaded = db.subtitle(sub_id).unwrap().unwrap();
    assert_eq!(loaded.text, "Hello upstream v11");
    assert_eq!(loaded.conversation_id.as_deref(), Some(conv_id.as_str()));
}

#[test]
fn legacy_mod_v12_database_reconciles_and_upgrades_to_latest_upstream_and_mod_schema() {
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
    assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
    assert_eq!(
        current_mod_schema_version(db.conn()).unwrap(),
        Some(LATEST_MOD_SCHEMA_VERSION)
    );
    assert!(column_exists(db.conn(), "subtitles", "audio_path"));
    assert!(column_exists(
        db.conn(),
        "speaker_settings",
        "save_audio_recordings"
    ));
    assert!(column_exists(
        db.conn(),
        "speaker_settings",
        "auto_new_conversation"
    ));
    assert!(column_exists(
        db.conn(),
        "speaker_settings",
        "microphone_asr_engine"
    ));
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
        assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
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
        assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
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
        assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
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
    assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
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
fn simulated_future_pure_upstream_v15_database_is_not_downgraded_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("future_upstream_v15.db");
    let _ = create_pure_upstream_v11_db(&path);

    {
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", 15).unwrap();
    }

    let err = match Database::open(&path) {
        Ok(_) => panic!("future pure upstream v15 database must not be silently downgraded"),
        Err(err) => err.to_string(),
    };
    assert!(
        err.contains("schema version 15 is newer than supported version 14"),
        "unexpected error: {err}"
    );

    let conn = Connection::open(&path).unwrap();
    assert_eq!(read_user_version(&conn), 15);
    assert!(!table_exists(&conn, "mod_schema_version"));
    assert!(!table_exists(&conn, "speaker_profiles"));
}

#[test]
fn decoupled_mod_database_upgraded_to_future_upstream_v15_or_v16_is_never_downgraded() {
    for future_version in [15u32, 16u32] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join(format!("decoupled_upstream_v{future_version}.db"));

        // Create a modern Phase 1+ DB that already has mod_schema_version and all mod tables/columns
        {
            let db = Database::open(&path).unwrap();
            assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
            assert_eq!(
                current_mod_schema_version(db.conn()).unwrap(),
                Some(LATEST_MOD_SCHEMA_VERSION)
            );
        }

        // Simulate a future upstream upgrade bumping PRAGMA user_version to 15 or 16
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
                "schema version {future_version} is newer than supported version {EXPECTED_UPSTREAM_SCHEMA_VERSION}"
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
        assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
        assert_eq!(
            current_mod_schema_version(db.conn()).unwrap(),
            Some(LATEST_MOD_SCHEMA_VERSION)
        );
    }

    for _ in 0..2 {
        let db = Database::open(&path).unwrap();
        assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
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
        assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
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

    // Verify open_read_only() can read v6 metadata endpoints without writing,
    // and also refuses to run migrations on a v5 database.
    let meta = ro.all_conversations_mod_meta().unwrap();
    assert!(!meta.is_empty());
    let active_id = ro.active_conversation_id().unwrap();
    assert!(
        ro.conversation_summary_record(&active_id)
            .unwrap()
            .is_some()
    );
    assert!(
        ro.conversation_audio_retention(&active_id)
            .unwrap()
            .is_some()
    );
    drop(ro);

    // Downgrade to mod v5 and confirm open_read_only() never runs write migrations.
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "DROP TABLE mod_conversation_meta;
             ALTER TABLE subtitles DROP COLUMN audio_kept;
             ALTER TABLE speaker_settings DROP COLUMN auto_generate_summary;
             UPDATE mod_schema_version SET version = 5 WHERE singleton = 1;",
        )
        .unwrap();
    }
    let ro_v5 = Database::open_read_only(&path).unwrap();
    assert_eq!(current_mod_schema_version(ro_v5.conn()).unwrap(), Some(5));
    assert!(!table_exists(ro_v5.conn(), "mod_conversation_meta"));
    assert_eq!(read_user_version(ro_v5.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
}

#[test]
fn mod_v5_database_upgrades_to_v6_idempotently_without_touching_user_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mod_v5_to_v6.db");
    let sub_id = {
        let db = Database::open(&path).unwrap();
        let saved = db
            .add_subtitle(&make_subtitle("Persisted v5 text"))
            .unwrap();
        db.conn()
            .execute(
                "UPDATE speaker_settings SET match_threshold = 0.45, auto_new_conversation = 0 WHERE singleton = 1",
                [],
            )
            .unwrap();
        saved.id.unwrap()
    };

    // Simulate a mod v5 database before v6 migration existed.
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "DROP TABLE mod_conversation_meta;
             ALTER TABLE subtitles DROP COLUMN audio_kept;
             ALTER TABLE speaker_settings DROP COLUMN auto_generate_summary;
             UPDATE mod_schema_version SET version = 5 WHERE singleton = 1;",
        )
        .unwrap();
        assert_eq!(read_user_version(&conn), EXPECTED_UPSTREAM_SCHEMA_VERSION);
        assert_eq!(current_mod_schema_version(&conn).unwrap(), Some(5));
    }

    for _ in 0..2 {
        let db = Database::open(&path).unwrap();
        assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
        assert_eq!(
            current_mod_schema_version(db.conn()).unwrap(),
            Some(LATEST_MOD_SCHEMA_VERSION)
        );
        assert!(table_exists(db.conn(), "mod_conversation_meta"));
        assert!(column_exists(db.conn(), "subtitles", "audio_kept"));
        assert!(column_exists(
            db.conn(),
            "speaker_settings",
            "auto_generate_summary"
        ));

        let settings = db.speaker_settings().unwrap();
        assert!((settings.match_threshold - 0.45).abs() < 1e-4);
        assert!(!settings.auto_new_conversation);
        assert!(settings.auto_generate_summary);
        assert_eq!(
            db.subtitle(sub_id).unwrap().unwrap().text,
            "Persisted v5 text"
        );
    }
}

#[test]
fn d05_audio_retention_cleans_expired_unkept_and_preserves_text_kept_fresh_and_shared_wavs() {
    use crate::models::SubtitleTranslation;
    use chrono::{Duration, Utc};

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("d05.db");
    let rec_dir = dir.path().join("recordings");
    let mut db = Database::open(&db_path).unwrap();

    let expired_ts =
        (Utc::now() - Duration::days(9)).to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
    let fresh_ts =
        (Utc::now() - Duration::days(2)).to_rfc3339_opts(chrono::SecondsFormat::Micros, true);

    let make_timed_subtitle = |text: &str, created_at: &str| Subtitle {
        id: None,
        conversation_id: None,
        text: text.into(),
        speaker: None,
        language: Some("en".into()),
        started_at: None,
        ended_at: None,
        source: "speaker".into(),
        created_at: created_at.to_owned(),
        translations: Vec::new(),
    };

    // 1) Expired & unkept -> WAV deleted, audio_path cleared, text + translation preserved
    let s_expired = db
        .add_subtitle(&make_timed_subtitle("Expired unkept line", &expired_ts))
        .unwrap();
    let s_expired_id = s_expired.id.unwrap();
    db.save_translation(
        s_expired_id,
        &SubtitleTranslation {
            source_group: None,
            text: "过期未保留的翻译".into(),
            source_language: Some("en".into()),
            target_language: "zh-Hans".into(),
            provider: "test".into(),
            model: None,
            created_at: expired_ts.clone(),
        },
    )
    .unwrap();
    let rel_expired = crate::mod_ext::db::speakers::save_utterance_wav(
        &rec_dir,
        "conv_expired_only",
        s_expired_id,
        &[0.1; 160],
        16_000,
    )
    .unwrap();
    db.set_subtitle_audio_path(s_expired_id, &rel_expired)
        .unwrap();

    // 2) Expired & kept (shared across two split sentences) -> both marked kept, WAV preserved
    let s_kept_a = db
        .add_subtitle(&make_timed_subtitle("Kept split part A", &expired_ts))
        .unwrap();
    let s_kept_b = db
        .add_subtitle(&make_timed_subtitle("Kept split part B", &expired_ts))
        .unwrap();
    let rel_kept = crate::mod_ext::db::speakers::save_utterance_wav(
        &rec_dir,
        "conv_kept",
        s_kept_a.id.unwrap(),
        &[0.2; 160],
        16_000,
    )
    .unwrap();
    db.set_subtitle_audio_path(s_kept_a.id.unwrap(), &rel_kept)
        .unwrap();
    db.set_subtitle_audio_path(s_kept_b.id.unwrap(), &rel_kept)
        .unwrap();
    let kept_update = db
        .set_subtitle_audio_kept(s_kept_a.id.unwrap(), true)
        .unwrap()
        .unwrap();
    assert!(kept_update.kept);
    assert_eq!(
        kept_update.subtitle_ids,
        vec![s_kept_a.id.unwrap(), s_kept_b.id.unwrap()]
    );

    // 3) Shared WAV where one row is expired+unkept and sibling is fresh -> WAV MUST NOT be deleted
    let s_shared_old = db
        .add_subtitle(&make_timed_subtitle("Shared old row", &expired_ts))
        .unwrap();
    let s_shared_fresh = db
        .add_subtitle(&make_timed_subtitle("Shared fresh row", &fresh_ts))
        .unwrap();
    let rel_shared = crate::mod_ext::db::speakers::save_utterance_wav(
        &rec_dir,
        "conv_shared",
        s_shared_old.id.unwrap(),
        &[0.3; 160],
        16_000,
    )
    .unwrap();
    db.set_subtitle_audio_path(s_shared_old.id.unwrap(), &rel_shared)
        .unwrap();
    db.set_subtitle_audio_path(s_shared_fresh.id.unwrap(), &rel_shared)
        .unwrap();

    // 4) Fresh (< 7 days) unkept -> WAV preserved
    let s_fresh = db
        .add_subtitle(&make_timed_subtitle("Fresh unkept line", &fresh_ts))
        .unwrap();
    let rel_fresh = crate::mod_ext::db::speakers::save_utterance_wav(
        &rec_dir,
        "conv_fresh",
        s_fresh.id.unwrap(),
        &[0.4; 160],
        16_000,
    )
    .unwrap();
    db.set_subtitle_audio_path(s_fresh.id.unwrap(), &rel_fresh)
        .unwrap();

    // 5) Unsafe path traversal -> must never delete outside recordings_dir
    let outside_file = dir.path().join("outside_secret.wav");
    std::fs::write(&outside_file, b"do-not-delete").unwrap();
    let s_traversal = db
        .add_subtitle(&make_timed_subtitle("Traversal row", &expired_ts))
        .unwrap();
    db.set_subtitle_audio_path(s_traversal.id.unwrap(), "../outside_secret.wav")
        .unwrap();

    // Attach speaker profile to kept row to verify SpeakerTimelineItem.audio_kept
    let alice = db
        .create_speaker_profile("Alice", None, None, None)
        .unwrap();
    let identity = crate::models::SpeakerIdentity {
        id: format!("sp:{}", alice.id),
        index: 0,
        display_name: Some("Alice".into()),
        user_id: None,
    };
    db.attach_subtitle_speaker_profile(s_kept_a.id.unwrap(), &alice.id, &identity)
        .unwrap();
    let timeline = db
        .speaker_timeline(&alice.id, None, None, 20, None)
        .unwrap()
        .unwrap();
    assert_eq!(timeline.items.len(), 1);
    assert!(timeline.items[0].has_audio);
    assert!(timeline.items[0].audio_kept);

    let report = db.cleanup_expired_audio_recordings(&rec_dir, 7).unwrap();
    assert_eq!(report.cleared_subtitles, 3); // s_expired + s_shared_old + s_traversal
    assert_eq!(report.deleted_files, 1); // only rel_expired
    assert_eq!(report.retained_shared_files, 1); // rel_shared still referenced by s_shared_fresh

    // Expired unkept: file & empty subdir removed, audio_path cleared, text & translation intact!
    assert!(!rec_dir.join(&rel_expired).exists());
    assert!(!rec_dir.join("conv_expired_only").exists());
    assert_eq!(db.subtitle_audio_path(s_expired_id).unwrap(), None);
    let preserved = db.subtitle(s_expired_id).unwrap().unwrap();
    assert_eq!(preserved.text, "Expired unkept line");
    assert_eq!(preserved.translations.len(), 1);
    assert_eq!(preserved.translations[0].text, "过期未保留的翻译");

    // Kept > 7d: both rows and file preserved
    assert!(rec_dir.join(&rel_kept).exists());
    assert_eq!(
        db.subtitle_audio_path(s_kept_a.id.unwrap())
            .unwrap()
            .as_deref(),
        Some(rel_kept.as_str())
    );
    assert_eq!(
        db.subtitle_audio_path(s_kept_b.id.unwrap())
            .unwrap()
            .as_deref(),
        Some(rel_kept.as_str())
    );

    // Shared WAV: old row's audio_path cleared, fresh row & physical file preserved
    assert!(rec_dir.join(&rel_shared).exists());
    assert_eq!(
        db.subtitle_audio_path(s_shared_old.id.unwrap()).unwrap(),
        None
    );
    assert_eq!(
        db.subtitle_audio_path(s_shared_fresh.id.unwrap())
            .unwrap()
            .as_deref(),
        Some(rel_shared.as_str())
    );

    // Fresh < 7d: preserved
    assert!(rec_dir.join(&rel_fresh).exists());
    assert_eq!(
        db.subtitle_audio_path(s_fresh.id.unwrap())
            .unwrap()
            .as_deref(),
        Some(rel_fresh.as_str())
    );

    // Outside file untouched
    assert!(outside_file.exists());
}

#[test]
fn d09_summary_meta_lifecycle_deduplication_and_hover_speakers() {
    use crate::mod_ext::db::conversations::SummaryPrepareOutcome;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d09_meta.db");
    let mut db = Database::open(&path).unwrap();

    let conv_id = db.active_conversation_id().unwrap();
    assert!(matches!(
        db.prepare_summary_generation(&conv_id, false).unwrap(),
        SummaryPrepareOutcome::Empty
    ));

    // Add world marker (must be excluded from real text & speakers)
    let mut world_marker = make_subtitle("Heart and Mind");
    world_marker.source = "world".into();
    db.add_subtitle(&world_marker).unwrap();
    assert!(matches!(
        db.prepare_summary_generation(&conv_id, false).unwrap(),
        SummaryPrepareOutcome::Empty
    ));

    let alice = db
        .create_speaker_profile("Alice", None, None, None)
        .unwrap();
    let bob = db.create_speaker_profile("Bob", None, None, None).unwrap();
    let alice_id = crate::models::SpeakerIdentity {
        id: format!("sp:{}", alice.id),
        index: 0,
        display_name: Some("Alice".into()),
        user_id: None,
    };
    let bob_id = crate::models::SpeakerIdentity {
        id: format!("sp:{}", bob.id),
        index: 1,
        display_name: Some("Bob".into()),
        user_id: None,
    };

    // Bob speaks twice, Alice once -> hover speaker order must be ["Bob", "Alice"]
    let s1 = db.add_subtitle(&make_subtitle("Hello from Alice")).unwrap();
    db.attach_subtitle_speaker_profile(s1.id.unwrap(), &alice.id, &alice_id)
        .unwrap();
    let s2 = db.add_subtitle(&make_subtitle("Bob line 1")).unwrap();
    db.attach_subtitle_speaker_profile(s2.id.unwrap(), &bob.id, &bob_id)
        .unwrap();
    let s3 = db.add_subtitle(&make_subtitle("Bob line 2")).unwrap();
    db.attach_subtitle_speaker_profile(s3.id.unwrap(), &bob.id, &bob_id)
        .unwrap();

    // State flow: idle -> pending -> running -> ready
    let queued = db.prepare_summary_generation(&conv_id, false).unwrap();
    assert!(
        matches!(queued, SummaryPrepareOutcome::Queued(ref r) if r.summary_status == "pending")
    );
    // Duplicate auto trigger while pending is skipped
    assert!(matches!(
        db.prepare_summary_generation(&conv_id, false).unwrap(),
        SummaryPrepareOutcome::AlreadyUpToDateOrBusy
    ));

    assert!(db.mark_summary_running(&conv_id).unwrap());
    assert!(matches!(
        db.prepare_summary_generation(&conv_id, false).unwrap(),
        SummaryPrepareOutcome::AlreadyUpToDateOrBusy
    ));

    assert!(
        db.finish_summary_generation(&conv_id, Ok(("Bob 和 Alice 互相打招呼。", s3.id.unwrap())))
            .unwrap()
    );
    // Already ready for latest MAX(id) -> auto trigger skips!
    assert!(matches!(
        db.prepare_summary_generation(&conv_id, false).unwrap(),
        SummaryPrepareOutcome::AlreadyUpToDateOrBusy
    ));
    // Manual force=true always queues
    assert!(matches!(
        db.prepare_summary_generation(&conv_id, true).unwrap(),
        SummaryPrepareOutcome::Queued(_)
    ));
    // Failure preserves previous summary_text
    assert!(
        db.finish_summary_generation(&conv_id, Err("mod.summary_timeout"))
            .unwrap()
    );
    let rec = db.conversation_summary_record(&conv_id).unwrap().unwrap();
    assert_eq!(rec.summary_status, "failed");
    assert_eq!(rec.summary_error.as_deref(), Some("mod.summary_timeout"));
    assert_eq!(
        rec.summary_text.as_deref(),
        Some("Bob 和 Alice 互相打招呼。")
    );

    // Check hover metadata & speakers ordering (no avatar field in serialized JSON)
    let all_meta = db.all_conversations_mod_meta().unwrap();
    let item = all_meta.get(&conv_id).unwrap();
    assert_eq!(item.speakers, vec!["Bob".to_owned(), "Alice".to_owned()]);
    let serialized = serde_json::to_value(item).unwrap();
    assert!(serialized.get("avatar").is_none());
    assert!(serialized.get("avatars").is_none());

    // Recover interrupted summaries marks pending/running as failed
    let _ = db.prepare_summary_generation(&conv_id, true).unwrap();
    assert_eq!(db.recover_interrupted_mod_summaries().unwrap(), 1);
    let recovered = db.conversation_summary_record(&conv_id).unwrap().unwrap();
    assert_eq!(recovered.summary_status, "failed");
    assert_eq!(
        recovered.summary_error.as_deref(),
        Some("mod.summary_interrupted")
    );
}

#[test]
fn p1_1_vrcx_disconnect_reconnect_and_late_location_never_split_active_conversation() {
    use crate::mod_ext::db::conversations::VrchatRoomSyncOutcome;
    use crate::mod_ext::room_format::resolve_vrchat_room;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p1_1.db");
    let mut db = Database::open(&path).unwrap();

    let vrcx_room = resolve_vrchat_room(
        Some("Heart and Mind".into()),
        Some("wrld_abc:1001~hidden(usr_1)~region(jp)".into()),
        None,
        None,
        None,
    )
    .unwrap();
    let log_fallback =
        resolve_vrchat_room(None, None, Some("Heart and Mind".into()), None, Some(77)).unwrap();

    // Stamp empty active conversation with VRCX canonical room and add a real utterance
    assert!(matches!(
        db.sync_active_conversation_for_vrchat_room(&vrcx_room, false)
            .unwrap(),
        VrchatRoomSyncOutcome::Stamped { .. }
    ));
    let conv_id = db
        .add_subtitle(&make_subtitle("Talking in Friends+ room"))
        .unwrap()
        .conversation_id
        .unwrap();

    // VRCX disconnects -> falls back to log_session token only -> MUST continue, not rotate!
    let outcome = db
        .sync_active_conversation_for_vrchat_room(&log_fallback, false)
        .unwrap();
    assert!(matches!(outcome, VrchatRoomSyncOutcome::Continued { .. }));
    assert_eq!(db.conversation_catalog().unwrap().conversations.len(), 1);
    assert_eq!(db.active_conversation_id().unwrap(), conv_id);
    // Stored canonical wrld_ key and room_type must NOT be downgraded!
    let (stored_key, stored_rt): (Option<String>, Option<String>) = db
        .conn()
        .query_row(
            "SELECT vrchat_instance_key, vrchat_room_type FROM mod_conversation_meta WHERE conversation_id = ?1",
            [&conv_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        stored_key.as_deref(),
        Some("wrld_abc:1001~hidden(usr_1)~region(jp)")
    );
    assert_eq!(stored_rt.as_deref(), Some("好友+"));

    // VRCX reconnects to the same instance -> MUST continue, still 1 conversation!
    let outcome = db
        .sync_active_conversation_for_vrchat_room(&vrcx_room, false)
        .unwrap();
    assert!(matches!(outcome, VrchatRoomSyncOutcome::Continued { .. }));
    assert_eq!(db.conversation_catalog().unwrap().conversations.len(), 1);

    // Late location arrival on a fresh DB: log world_name arrives first, subtitle written,
    // then canonical wrld_ location arrives -> MUST continue and upgrade title/meta in place.
    let path2 = dir.path().join("p1_1_late.db");
    let mut db2 = Database::open(&path2).unwrap();
    let world_only =
        resolve_vrchat_room(None, None, Some("Heart and Mind".into()), None, None).unwrap();
    assert!(matches!(
        db2.sync_active_conversation_for_vrchat_room(&world_only, false)
            .unwrap(),
        VrchatRoomSyncOutcome::Stamped { .. }
    ));
    let conv2 = db2
        .add_subtitle(&make_subtitle("Early line before location"))
        .unwrap()
        .conversation_id
        .unwrap();
    let outcome = db2
        .sync_active_conversation_for_vrchat_room(&vrcx_room, false)
        .unwrap();
    assert!(matches!(
        outcome,
        VrchatRoomSyncOutcome::Continued { changed: true, .. }
    ));
    assert_eq!(db2.conversation_catalog().unwrap().conversations.len(), 1);
    let title: Option<String> = db2
        .conn()
        .query_row(
            "SELECT automatic_title FROM conversations WHERE id = ?1",
            [&conv2],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(title.as_deref(), Some("Heart and Mind - 好友+"));

    // P2-2: Stamped must not overwrite automatic_title if summary_title is already present.
    let path3 = dir.path().join("p2_2.db");
    let mut db3 = Database::open(&path3).unwrap();
    let empty_id = db3.active_conversation_id().unwrap();
    db3.conn()
        .execute(
            "UPDATE conversations SET automatic_title = 'Original', summary_title = 'AI Summary Title' WHERE id = ?1",
            [&empty_id],
        )
        .unwrap();
    assert!(matches!(
        db3.sync_active_conversation_for_vrchat_room(&vrcx_room, false)
            .unwrap(),
        VrchatRoomSyncOutcome::Stamped { .. }
    ));
    let auto_after: Option<String> = db3
        .conn()
        .query_row(
            "SELECT automatic_title FROM conversations WHERE id = ?1",
            [&empty_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(auto_after.as_deref(), Some("Original"));
}

#[test]
fn p2_3_and_p2_5_malformed_timestamps_fail_safe_and_two_step_cleanup_deletes_outside_lock() {
    use crate::mod_ext::db::subtitles::delete_unreferenced_audio_files;
    use chrono::{Duration, Utc};

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("p2_3_5.db");
    let rec_dir = dir.path().join("recordings");
    let mut db = Database::open(&db_path).unwrap();

    let make_raw = |text: &str, created_at: &str| Subtitle {
        id: None,
        conversation_id: None,
        text: text.into(),
        speaker: None,
        language: Some("en".into()),
        started_at: None,
        ended_at: None,
        source: "speaker".into(),
        created_at: created_at.to_owned(),
        translations: Vec::new(),
    };

    let s_empty = db.add_subtitle(&make_raw("Empty timestamp", "")).unwrap();
    let s_bad = db
        .add_subtitle(&make_raw("Malformed timestamp", "not-a-timestamp"))
        .unwrap();
    let expired_ts =
        (Utc::now() - Duration::days(10)).to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
    let s_expired = db
        .add_subtitle(&make_raw("Valid expired timestamp", &expired_ts))
        .unwrap();

    let rel_empty = crate::mod_ext::db::speakers::save_utterance_wav(
        &rec_dir,
        "conv_keep_empty",
        s_empty.id.unwrap(),
        &[0.1; 160],
        16_000,
    )
    .unwrap();
    let rel_bad = crate::mod_ext::db::speakers::save_utterance_wav(
        &rec_dir,
        "conv_keep_bad",
        s_bad.id.unwrap(),
        &[0.2; 160],
        16_000,
    )
    .unwrap();
    let rel_expired = crate::mod_ext::db::speakers::save_utterance_wav(
        &rec_dir,
        "conv_del",
        s_expired.id.unwrap(),
        &[0.3; 160],
        16_000,
    )
    .unwrap();
    db.set_subtitle_audio_path(s_empty.id.unwrap(), &rel_empty)
        .unwrap();
    db.set_subtitle_audio_path(s_bad.id.unwrap(), &rel_bad)
        .unwrap();
    db.set_subtitle_audio_path(s_expired.id.unwrap(), &rel_expired)
        .unwrap();

    // Step 1: DB-only clear leaves disk untouched while holding DB lock
    let plan = db.clear_expired_audio_references(7).unwrap();
    assert_eq!(plan.cleared_subtitles, 1);
    assert_eq!(plan.files_to_delete, vec![rel_expired.clone()]);
    assert!(rec_dir.join(&rel_expired).exists());

    // Malformed / empty timestamps must fail-safe (NOT cleared)
    assert_eq!(
        db.subtitle_audio_path(s_empty.id.unwrap())
            .unwrap()
            .as_deref(),
        Some(rel_empty.as_str())
    );
    assert_eq!(
        db.subtitle_audio_path(s_bad.id.unwrap())
            .unwrap()
            .as_deref(),
        Some(rel_bad.as_str())
    );

    // Step 2: Physical deletion outside DB lock removes only expired unreferenced WAV
    let deleted = delete_unreferenced_audio_files(&rec_dir, &plan.files_to_delete);
    assert_eq!(deleted, 1);
    assert!(!rec_dir.join(&rel_expired).exists());
    assert!(!rec_dir.join("conv_del").exists());
    assert!(rec_dir.join(&rel_empty).exists());
    assert!(rec_dir.join(&rel_bad).exists());
}

#[test]
fn p1_3_continue_corrects_world_name_and_title_without_overwriting_custom_or_summary_title() {
    use crate::mod_ext::db::conversations::VrchatRoomSyncOutcome;
    use crate::mod_ext::room_format::resolve_vrchat_room;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p1_3.db");
    let mut db = Database::open(&path).unwrap();

    let room_a = resolve_vrchat_room(
        Some("A".into()),
        Some("wrld_abc:1001".into()),
        None,
        None,
        None,
    )
    .unwrap();
    assert!(matches!(
        db.sync_active_conversation_for_vrchat_room(&room_a, false)
            .unwrap(),
        VrchatRoomSyncOutcome::Stamped { .. }
    ));
    let conv_id = db
        .add_subtitle(&make_subtitle("Utterance in room"))
        .unwrap()
        .conversation_id
        .unwrap();

    // Sync same instance with corrected world name "B" -> Continue + meta & automatic_title updated
    let room_b = resolve_vrchat_room(
        Some("B".into()),
        Some("wrld_abc:1001~region(jp)".into()),
        None,
        None,
        None,
    )
    .unwrap();
    let outcome = db
        .sync_active_conversation_for_vrchat_room(&room_b, false)
        .unwrap();
    assert!(matches!(
        outcome,
        VrchatRoomSyncOutcome::Continued { changed: true, .. }
    ));
    assert_eq!(db.conversation_catalog().unwrap().conversations.len(), 1);
    let (auto_title, meta_world): (Option<String>, Option<String>) = db
        .conn()
        .query_row(
            "SELECT c.automatic_title, m.vrchat_world_name
             FROM conversations AS c
             JOIN mod_conversation_meta AS m ON m.conversation_id = c.id
             WHERE c.id = ?1",
            [&conv_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(auto_title.as_deref(), Some("B - 公开"));
    assert_eq!(meta_world.as_deref(), Some("B"));

    // Custom title must NOT be overwritten when world name changes on Continue
    db.conn()
        .execute(
            "UPDATE conversations SET custom_title = 'User Custom' WHERE id = ?1",
            [&conv_id],
        )
        .unwrap();
    let room_c = resolve_vrchat_room(
        Some("C".into()),
        Some("wrld_abc:1001".into()),
        None,
        None,
        None,
    )
    .unwrap();
    assert!(matches!(
        db.sync_active_conversation_for_vrchat_room(&room_c, false)
            .unwrap(),
        VrchatRoomSyncOutcome::Continued { changed: false, .. }
    ));
    let (auto_after_custom, custom_after, meta_world_c): (
        Option<String>,
        Option<String>,
        Option<String>,
    ) = db
        .conn()
        .query_row(
            "SELECT c.automatic_title, c.custom_title, m.vrchat_world_name
             FROM conversations AS c
             JOIN mod_conversation_meta AS m ON m.conversation_id = c.id
             WHERE c.id = ?1",
            [&conv_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(auto_after_custom.as_deref(), Some("B - 公开"));
    assert_eq!(custom_after.as_deref(), Some("User Custom"));
    assert_eq!(meta_world_c.as_deref(), Some("C"));

    // Summary title must NOT be overwritten when world name changes on Continue
    db.conn()
        .execute(
            "UPDATE conversations SET custom_title = NULL, summary_title = 'AI Summary' WHERE id = ?1",
            [&conv_id],
        )
        .unwrap();
    let room_d = resolve_vrchat_room(
        Some("D".into()),
        Some("wrld_abc:1001".into()),
        None,
        None,
        None,
    )
    .unwrap();
    assert!(matches!(
        db.sync_active_conversation_for_vrchat_room(&room_d, false)
            .unwrap(),
        VrchatRoomSyncOutcome::Continued { changed: false, .. }
    ));
    let (auto_after_summary, summary_after, meta_world_d): (
        Option<String>,
        Option<String>,
        Option<String>,
    ) = db
        .conn()
        .query_row(
            "SELECT c.automatic_title, c.summary_title, m.vrchat_world_name
             FROM conversations AS c
             JOIN mod_conversation_meta AS m ON m.conversation_id = c.id
             WHERE c.id = ?1",
            [&conv_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(auto_after_summary.as_deref(), Some("B - 公开"));
    assert_eq!(summary_after.as_deref(), Some("AI Summary"));
    assert_eq!(meta_world_d.as_deref(), Some("D"));
}

/// 点「开启新对话」时，被 mod 盖章写入 VRChat 世界名（或跨天残留）的空 active 会话
/// 必须被归档并新建一个干净会话，否则界面会停留在昨天的世界标题里。
#[test]
fn new_conversation_rotates_stale_empty_active_conversation() {
    use crate::mod_ext::db::conversations::should_archive_empty_active;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stale-empty-active.db");
    let mut db = Database::open(&path).unwrap();

    let first_id = db
        .conversation_catalog()
        .unwrap()
        .conversations
        .into_iter()
        .find(|conversation| conversation.active)
        .unwrap()
        .id;

    // 刚创建、干净的空会话不应被轮换（保持上游原有行为）。
    assert!(!should_archive_empty_active(db.conn(), &first_id).unwrap());
    let (reused, _) = db.create_conversation_with_title(false).unwrap();
    assert_eq!(
        reused
            .conversations
            .iter()
            .find(|conversation| conversation.active)
            .unwrap()
            .id,
        first_id
    );

    // 模拟 mod 在进入世界时把世界名写进 automatic_title。
    db.conn()
        .execute(
            "UPDATE conversations SET automatic_title = 'High FPS Hangout' WHERE id = ?1",
            params![first_id.as_str()],
        )
        .unwrap();
    assert!(should_archive_empty_active(db.conn(), &first_id).unwrap());

    let (rotated, _) = db.create_conversation_with_title(false).unwrap();
    let active = rotated
        .conversations
        .iter()
        .find(|conversation| conversation.active)
        .unwrap();
    assert_ne!(active.id, first_id);
    assert!(active.automatic_title.is_none());
    assert_eq!(active.subtitle_count, 0);
    assert!(
        rotated
            .conversations
            .iter()
            .find(|conversation| conversation.id == first_id)
            .unwrap()
            .ended_at
            .is_some()
    );

    // 没有标题但跨天残留的空会话同样要轮换。
    let new_id = active.id.clone();
    let three_days_ago = (chrono::Local::now() - chrono::Duration::days(3)).to_rfc3339();
    db.conn()
        .execute(
            "UPDATE conversations
                SET automatic_title = NULL, custom_title = NULL, summary_title = NULL,
                    started_at = ?1, updated_at = ?1
              WHERE id = ?2",
            params![three_days_ago.as_str(), new_id.as_str()],
        )
        .unwrap();
    assert!(should_archive_empty_active(db.conn(), &new_id).unwrap());
}

#[test]
fn mod_v8_database_upgrades_to_v9_and_adds_missing_region_room_and_merge_columns() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mod_v8_to_v9.db");
    {
        let db = Database::open(&path).unwrap();
        db.add_subtitle(&make_subtitle("Persisted v8 text")).unwrap();
    }
    // Simulate a database created under yesterday's mod v8 before v9 columns existed.
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "ALTER TABLE mod_conversation_worlds DROP COLUMN region;
             ALTER TABLE mod_conversation_worlds DROP COLUMN room_number;
             ALTER TABLE mod_conversation_meta DROP COLUMN vrchat_region;
             ALTER TABLE mod_conversation_meta DROP COLUMN vrchat_room_number;
             ALTER TABLE mod_conversation_meta DROP COLUMN merged_from_conversation_id;
             UPDATE mod_schema_version SET version = 8 WHERE singleton = 1;",
        )
        .unwrap();
        assert_eq!(current_mod_schema_version(&conn).unwrap(), Some(8));
        assert!(!column_exists(&conn, "mod_conversation_worlds", "region"));
        assert!(!column_exists(
            &conn,
            "mod_conversation_meta",
            "merged_from_conversation_id"
        ));
    }

    for _ in 0..2 {
        let db = Database::open(&path).unwrap();
        assert_eq!(read_user_version(db.conn()), EXPECTED_UPSTREAM_SCHEMA_VERSION);
        assert_eq!(
            current_mod_schema_version(db.conn()).unwrap(),
            Some(LATEST_MOD_SCHEMA_VERSION)
        );
        assert!(column_exists(db.conn(), "mod_conversation_worlds", "region"));
        assert!(column_exists(
            db.conn(),
            "mod_conversation_worlds",
            "room_number"
        ));
        assert!(column_exists(
            db.conn(),
            "mod_conversation_meta",
            "vrchat_region"
        ));
        assert!(column_exists(
            db.conn(),
            "mod_conversation_meta",
            "vrchat_room_number"
        ));
        assert!(column_exists(
            db.conn(),
            "mod_conversation_meta",
            "merged_from_conversation_id"
        ));
    }
}

#[test]
fn empty_world_merge_world_title_format_manual_new_and_pin_audio_retention() {
    use crate::mod_ext::db::conversation_settings::ModConversationSettings;
    use crate::mod_ext::db::conversations::{SegmentsPrepareOutcome, VrchatRoomSyncOutcome};
    use crate::mod_ext::room_format::resolve_vrchat_room;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("world_merge.db");
    let rec_dir = dir.path().join("recordings");
    let mut db = Database::open(&path).unwrap();

    // Configure full world title format: world + room_type + region + room_number, plus retain_pinned_audio
    db.save_mod_conversation_settings(ModConversationSettings {
        title_display_mode: "world".into(),
        world_title_parts: vec![
            "world".into(),
            "room_type".into(),
            "region".into(),
            "room_number".into(),
        ],
        retain_pinned_audio: true,
        local_draft_engine: "opus_mt".into(),
        ..ModConversationSettings::default()
    })
    .unwrap();

    let room_a = resolve_vrchat_room(
        Some("World Alpha".into()),
        Some("wrld_alpha:12345~hidden(usr_1)~region(jp)".into()),
        None,
        None,
        None,
    )
    .unwrap();
    let room_b = resolve_vrchat_room(
        Some("World Beta Empty".into()),
        Some("wrld_beta:67890~region(us)".into()),
        None,
        None,
        None,
    )
    .unwrap();
    let room_c = resolve_vrchat_room(
        Some("World Gamma".into()),
        Some("wrld_gamma:55555~friends(usr_1)~region(jp)".into()),
        None,
        None,
        None,
    )
    .unwrap();
    let room_d = resolve_vrchat_room(
        Some("World Delta Trailing".into()),
        Some("wrld_delta:99999~region(eu)".into()),
        None,
        None,
        None,
    )
    .unwrap();

    // 1) Enter World A and speak
    assert!(matches!(
        db.sync_active_conversation_for_vrchat_room(&room_a, false)
            .unwrap(),
        VrchatRoomSyncOutcome::Stamped { .. }
    ));
    let conv_a = db.active_conversation_id().unwrap();
    let mut sub_a = make_subtitle("Hello inside Alpha");
    sub_a.conversation_id = Some(conv_a.clone());
    let saved_a = db.add_subtitle(&sub_a).unwrap();
    db.set_subtitle_scene_context(saved_a.id.unwrap(), Some("World Alpha"), None)
        .unwrap();
    let wav_a = crate::mod_ext::db::speakers::save_utterance_wav(
        &rec_dir,
        &conv_a,
        saved_a.id.unwrap(),
        &[0.1; 160],
        16_000,
    )
    .unwrap();
    db.set_subtitle_audio_path(saved_a.id.unwrap(), &wav_a)
        .unwrap();

    let title_a: Option<String> = db
        .conn()
        .query_row(
            "SELECT automatic_title FROM conversations WHERE id = ?1",
            [&conv_a],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(title_a.as_deref(), Some("World Alpha - 好友+ - JP - #12345"));

    // 2) Switch to World B (0 subtitles) -> rotates to conv_b temporarily
    assert!(matches!(
        db.sync_active_conversation_for_vrchat_room(&room_b, false)
            .unwrap(),
        VrchatRoomSyncOutcome::Rotated { .. }
    ));
    let conv_b = db.active_conversation_id().unwrap();
    assert_ne!(conv_b, conv_a);

    // 3) Switch to World C without speaking in B -> B merges into A as 0-subtitle world, C becomes active!
    let outcome_c = db
        .sync_active_conversation_for_vrchat_room(&room_c, false)
        .unwrap();
    assert!(matches!(outcome_c, VrchatRoomSyncOutcome::Stamped { .. }));
    let conv_c = db.active_conversation_id().unwrap();
    // Only conv_a and conv_c exist; conv_b was reused/merged cleanly without leaving an empty ghost session!
    let catalog = db.conversation_catalog().unwrap();
    assert_eq!(catalog.conversations.len(), 2);

    // Speak in C
    let mut sub_c = make_subtitle("Speaking in Gamma");
    sub_c.conversation_id = Some(conv_c.clone());
    let saved_c = db.add_subtitle(&sub_c).unwrap();
    db.set_subtitle_scene_context(saved_c.id.unwrap(), Some("World Gamma"), None)
        .unwrap();

    // Verify conv_a kept its own title AND has World Beta Empty in its world trail with subtitle_count == 0
    let title_a_after: Option<String> = db
        .conn()
        .query_row(
            "SELECT automatic_title FROM conversations WHERE id = ?1",
            [&conv_a],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        title_a_after.as_deref(),
        Some("World Alpha - 好友+ - JP - #12345")
    );
    let meta = db.all_conversations_mod_meta().unwrap();
    let meta_a = meta.get(&conv_a).unwrap();
    assert_eq!(meta_a.worlds.len(), 2);
    assert_eq!(meta_a.worlds[0].world_name, "World Alpha");
    assert_eq!(meta_a.worlds[0].subtitle_count, 1);
    assert_eq!(meta_a.worlds[1].world_name, "World Beta Empty");
    assert_eq!(meta_a.worlds[1].subtitle_count, 0);
    assert_eq!(
        meta_a.worlds[1].display_label,
        "World Beta Empty - 公开 - US - #67890"
    );

    // 4) Switch to World D (0 subtitles) then stop capture -> collapse_trailing_empty_world_active merges D into C!
    assert!(matches!(
        db.sync_active_conversation_for_vrchat_room(&room_d, false)
            .unwrap(),
        VrchatRoomSyncOutcome::Rotated { .. }
    ));
    assert_eq!(db.conversation_catalog().unwrap().conversations.len(), 3);
    let collapsed = db.collapse_trailing_empty_world_active().unwrap();
    assert!(collapsed.is_some());
    assert_eq!(db.conversation_catalog().unwrap().conversations.len(), 2);
    assert_eq!(db.active_conversation_id().unwrap(), conv_c);
    let meta_c = db.all_conversations_mod_meta().unwrap();
    let worlds_c = &meta_c.get(&conv_c).unwrap().worlds;
    assert_eq!(worlds_c.len(), 2);
    assert_eq!(worlds_c[0].world_name, "World Gamma");
    assert_eq!(worlds_c[0].subtitle_count, 1);
    assert_eq!(worlds_c[1].world_name, "World Delta Trailing");
    assert_eq!(worlds_c[1].subtitle_count, 0);

    // 5) Manual `+` in World D stamps World D's formatted title immediately
    let manual = db
        .create_manual_mod_conversation(Some(&room_d), false)
        .unwrap();
    assert_eq!(manual.archived_conversation_id.as_deref(), Some(conv_c.as_str()));
    let active_manual = manual
        .catalog
        .conversations
        .iter()
        .find(|c| c.active)
        .unwrap();
    assert_eq!(
        active_manual.automatic_title.as_deref(),
        Some("World Delta Trailing - 公开 - EU - #99999")
    );

    // 6) Pinning conv_a marks its audio clips as kept when retain_pinned_audio == true
    assert!(db.set_conversation_pinned(&conv_a, true).unwrap());
    let retention = db.conversation_audio_retention(&conv_a).unwrap().unwrap();
    assert!(retention.get(&saved_a.id.unwrap()).unwrap().kept);

    // 7) Segments lifecycle on conv_a
    let seg_prep = db.prepare_segments_generation(&conv_a, false).unwrap();
    assert!(matches!(seg_prep, SegmentsPrepareOutcome::Queued));
    assert!(db.mark_segments_running(&conv_a).unwrap());
    assert_eq!(db.recover_interrupted_mod_segments().unwrap(), 1);
}
