//! Mod-only conversation & draft settings stored in SQLite so upstream `AppConfig`
//! (`core/src/config/schema.rs`) remains completely untouched.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::{AppError, AppResult};

pub(crate) const TITLE_DISPLAY_MODES: [&str; 3] = ["none", "world", "ai"];
pub(crate) const WORLD_TITLE_PARTS: [&str; 4] = ["world", "room_type", "region", "room_number"];
pub(crate) const TIMELINE_MODES: [&str; 2] = ["world", "ai"];
pub(crate) const LOCAL_DRAFT_ENGINES: [&str; 3] = ["auto", "opus_mt", "nllb"];

fn default_title_display_mode() -> String {
    "world".into()
}

fn default_world_title_parts() -> Vec<String> {
    vec!["world".into(), "room_type".into()]
}

fn default_summary_max_chars() -> u32 {
    500
}

fn default_timeline_mode() -> String {
    "world".into()
}

fn default_timeline_fallback_ai() -> bool {
    true
}

fn default_local_draft_engine() -> String {
    "auto".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ModConversationSettings {
    pub(crate) title_display_mode: String,
    pub(crate) world_title_parts: Vec<String>,
    pub(crate) retain_pinned_audio: bool,
    pub(crate) summary_prompt: String,
    pub(crate) summary_max_chars: u32,
    pub(crate) timeline_mode: String,
    #[serde(default = "default_timeline_fallback_ai")]
    pub(crate) timeline_fallback_ai: bool,
    pub(crate) auto_generate_segments: bool,
    pub(crate) segments_prompt: String,
    pub(crate) segments_profile_id: Option<String>,
    pub(crate) segments_model: String,
    #[serde(default = "default_local_draft_engine")]
    pub(crate) local_draft_engine: String,
}

impl Default for ModConversationSettings {
    fn default() -> Self {
        Self {
            title_display_mode: default_title_display_mode(),
            world_title_parts: default_world_title_parts(),
            retain_pinned_audio: false,
            summary_prompt: String::new(),
            summary_max_chars: default_summary_max_chars(),
            timeline_mode: default_timeline_mode(),
            timeline_fallback_ai: true,
            auto_generate_segments: false,
            segments_prompt: String::new(),
            segments_profile_id: None,
            segments_model: String::new(),
            local_draft_engine: default_local_draft_engine(),
        }
    }
}

fn clean_prompt(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
        .take(4000)
        .collect()
}

fn clean_model(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(256)
        .collect()
}

impl ModConversationSettings {
    pub(crate) fn sanitized(mut self) -> Self {
        if !TITLE_DISPLAY_MODES.contains(&self.title_display_mode.as_str()) {
            self.title_display_mode = default_title_display_mode();
        }
        let mut parts: Vec<String> = Vec::new();
        for part in self.world_title_parts {
            let part = part.trim().to_ascii_lowercase();
            if WORLD_TITLE_PARTS.contains(&part.as_str()) && !parts.contains(&part) {
                parts.push(part);
            }
        }
        self.world_title_parts = if parts.is_empty() {
            default_world_title_parts()
        } else {
            parts
        };
        self.summary_prompt = clean_prompt(&self.summary_prompt);
        self.summary_max_chars = self.summary_max_chars.clamp(120, 2_000);
        if !TIMELINE_MODES.contains(&self.timeline_mode.as_str()) {
            self.timeline_mode = default_timeline_mode();
        }
        self.segments_prompt = clean_prompt(&self.segments_prompt);
        self.segments_model = clean_model(&self.segments_model);
        self.segments_profile_id = self
            .segments_profile_id
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty() && id.len() <= 128);
        if !LOCAL_DRAFT_ENGINES.contains(&self.local_draft_engine.as_str()) {
            self.local_draft_engine = default_local_draft_engine();
        }
        self
    }
}

impl Database {
    pub(crate) fn mod_conversation_settings(&self) -> AppResult<ModConversationSettings> {
        let raw: Option<String> = self
            .conn()
            .query_row(
                "SELECT settings_json FROM mod_conversation_settings WHERE singleton = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(raw
            .and_then(|json| serde_json::from_str::<ModConversationSettings>(&json).ok())
            .unwrap_or_default()
            .sanitized())
    }

    pub(crate) fn save_mod_conversation_settings(
        &self,
        settings: ModConversationSettings,
    ) -> AppResult<ModConversationSettings> {
        let cleaned = settings.sanitized();
        let json = serde_json::to_string(&cleaned).map_err(|err| {
            AppError::internal(format!("Could not serialize mod conversation settings: {err}"))
        })?;
        self.conn().execute(
            "INSERT INTO mod_conversation_settings(singleton, settings_json)
             VALUES (1, ?1)
             ON CONFLICT(singleton) DO UPDATE SET settings_json = excluded.settings_json",
            params![json],
        )?;
        Ok(cleaned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_sanitize_unknown_values_and_clamp_limits() {
        let cleaned = ModConversationSettings {
            title_display_mode: "bogus".into(),
            world_title_parts: vec![
                "world".into(),
                "world".into(),
                "bogus".into(),
                "region".into(),
            ],
            summary_max_chars: 9,
            timeline_mode: "bogus".into(),
            segments_model: "  m\nodel  ".into(),
            local_draft_engine: "unknown".into(),
            ..ModConversationSettings::default()
        }
        .sanitized();
        assert_eq!(cleaned.title_display_mode, "world");
        assert_eq!(cleaned.world_title_parts, vec!["world", "region"]);
        assert_eq!(cleaned.summary_max_chars, 120);
        assert_eq!(cleaned.timeline_mode, "world");
        assert_eq!(cleaned.segments_model, "model");
        assert_eq!(cleaned.local_draft_engine, "auto");
    }
}
