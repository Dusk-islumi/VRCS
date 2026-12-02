//! VRCS-mod SQLite extensions: independent mod schema migrations, speaker voiceprint
//! repository, extended subtitle search, and conversation/subtitle metadata helpers.

pub(crate) mod conversations;
pub(crate) mod migrations;
pub(crate) mod search;
pub(crate) mod speakers;
pub(crate) mod subtitles;

pub(crate) use migrations::{migrate_mod_schema, reconcile_legacy_mod_user_version};

#[cfg(test)]
mod tests;
