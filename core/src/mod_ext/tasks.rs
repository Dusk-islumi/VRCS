//! VRCS-mod background task helpers extracted from `core/src/startup/tasks.rs`.

use std::sync::Arc;

use crate::server::{self, AppState};

/// Auto-rotates the active conversation on VRChat world change when enabled.
/// Invoked sequentially before `record_room_marker` so the new world's marker
/// is always recorded inside the newly created conversation.
pub(crate) async fn maybe_rotate_conversation_for_world(
    state: &AppState,
    world_name: Option<&str>,
) {
    let Some(world_title) = world_name.map(str::trim).filter(|w| !w.is_empty()) else {
        return;
    };
    let title = world_title.to_owned();
    let catalog_tx = state.content.conversation_catalog_tx.clone();
    let result = server::db_call(Arc::clone(&state.content.db), move |db| {
        if !db.speaker_settings()?.auto_new_conversation {
            return Ok(());
        }
        if let Some(catalog) = db.rotate_conversation_if_non_empty(Some(&title))? {
            let _ = catalog_tx.send(catalog);
        }
        Ok(())
    })
    .await;
    if let Err(error) = result {
        tracing::warn!(%error, "Could not auto-create conversation on VRChat world change");
    }
}
