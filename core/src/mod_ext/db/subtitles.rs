use rusqlite::{OptionalExtension, params};

use crate::db::Database;
use crate::error::AppResult;
use crate::models::SpeakerIdentity;

impl Database {
    pub(crate) fn set_subtitle_scene_context(
        &self,
        subtitle_id: i64,
        world_name: Option<&str>,
        room_members_json: Option<&str>,
    ) -> AppResult<()> {
        self.conn().execute(
            "UPDATE subtitles SET world_name = ?1, room_members = ?2 WHERE id = ?3",
            params![world_name, room_members_json, subtitle_id],
        )?;
        Ok(())
    }

    pub(crate) fn attach_subtitle_speaker_profile(
        &self,
        subtitle_id: i64,
        profile_id: &str,
        speaker: &SpeakerIdentity,
    ) -> AppResult<()> {
        let speaker_json = serde_json::to_string(speaker).expect("serializable speaker identity");
        self.conn().execute(
            "UPDATE subtitles SET speaker_profile_id = ?1, speaker = ?2 WHERE id = ?3",
            params![profile_id, speaker_json, subtitle_id],
        )?;
        Ok(())
    }

    pub(crate) fn set_subtitle_audio_path(
        &self,
        subtitle_id: i64,
        audio_path: &str,
    ) -> AppResult<()> {
        self.conn().execute(
            "UPDATE subtitles SET audio_path = ?1 WHERE id = ?2",
            params![audio_path, subtitle_id],
        )?;
        Ok(())
    }

    pub(crate) fn subtitle_audio_path(&self, subtitle_id: i64) -> AppResult<Option<String>> {
        self.conn()
            .query_row(
                "SELECT audio_path FROM subtitles WHERE id = ?1",
                params![subtitle_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(Into::into)
    }
}
