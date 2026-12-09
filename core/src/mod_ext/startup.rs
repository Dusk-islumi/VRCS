//! VRCS-mod startup hooks extracted from `core/src/startup/assembly.rs`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::db::Database;
use crate::mod_ext::local_engine::LocalEngineRuntime;
use crate::mod_ext::translation::{HyMtRuntime, ModTranslationBackends};
use crate::osc::OscChatboxDispatcher;

pub(crate) fn on_database_opened(database: &mut Database) {
    // D10: Do not blindly rotate conversations on startup (avoids splitting an ongoing VRChat
    // room session when VRCS restarts). Only clean up interrupted mod summary & segment jobs.
    if let Err(error) = database.recover_interrupted_mod_summaries() {
        tracing::warn!(%error, "Could not recover interrupted mod conversation summaries");
    }
    if let Err(error) = database.recover_interrupted_mod_segments() {
        tracing::warn!(%error, "Could not recover interrupted mod conversation segments");
    }
}

pub(crate) fn load_osc_relay(db: &Mutex<Database>, osc: &OscChatboxDispatcher) {
    let guard = db.lock().expect("database lock");
    if let Ok(relay) = guard.osc_relay_settings() {
        osc.update_relay(relay);
    }
    if let Ok(speaker_settings) = guard.speaker_settings() {
        crate::mod_ext::output_router::set_voiceprint_matching_enabled(speaker_settings.enabled);
    }
}

pub(crate) fn sync_local_engine_settings(
    db: &Mutex<Database>,
    local_engine: &LocalEngineRuntime,
) {
    if let Ok(settings) = db
        .lock()
        .expect("database lock")
        .mod_conversation_settings()
    {
        local_engine.set_draft_engine_pref(&settings.local_draft_engine);
    }
}

pub(crate) fn assemble_mod_backends(
    asr_model_dir: PathBuf,
    qwen_runtime_dir: PathBuf,
) -> (Arc<LocalEngineRuntime>, Arc<ModTranslationBackends>) {
    let hy_mt_runtime = Arc::new(HyMtRuntime::new(qwen_runtime_dir));
    let local_engine = LocalEngineRuntime::new(asr_model_dir);
    let mod_translation = Arc::new(ModTranslationBackends::new(
        hy_mt_runtime,
        Arc::clone(&local_engine),
    ));
    (local_engine, mod_translation)
}
