//! VRCS-mod startup hooks extracted from `core/src/startup/assembly.rs`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::db::Database;
use crate::mod_ext::local_engine::LocalEngineRuntime;
use crate::mod_ext::translation::{HyMtRuntime, ModTranslationBackends};
use crate::osc::OscChatboxDispatcher;

pub(crate) fn on_database_opened(database: &mut Database) {
    // 每次新启动 VRCS 时，若上一次活跃对话已有发言内容且开启了自动新对话，则开启干净的新会话。
    #[cfg(not(test))]
    if database
        .speaker_settings()
        .map(|s| s.auto_new_conversation)
        .unwrap_or(true)
        && let Err(error) = database.rotate_conversation_if_non_empty(None)
    {
        tracing::warn!(%error, "Could not auto-start a fresh conversation on startup");
    }
    #[cfg(test)]
    let _ = database;
}

pub(crate) fn load_osc_relay(db: &Mutex<Database>, osc: &OscChatboxDispatcher) {
    if let Ok(relay) = db.lock().expect("database lock").osc_relay_settings() {
        osc.update_relay(relay);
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
