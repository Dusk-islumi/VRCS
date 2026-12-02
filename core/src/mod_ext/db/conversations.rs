use rusqlite::params;

use crate::db::Database;
use crate::db::conversations::ConversationCatalog;
use crate::error::AppResult;
use crate::models::now_iso8601;

impl Database {
    /// 当当前活跃会话包含真实对话（非 world 标记）时结束旧会话并自动新建一个新会话；
    /// 若提供了新世界名称，会将其记为新会话的初始自动标题。
    pub(crate) fn rotate_conversation_if_non_empty(
        &mut self,
        initial_title: Option<&str>,
    ) -> AppResult<Option<ConversationCatalog>> {
        let clean_title = initial_title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(64).collect::<String>());
        let changed = {
            let transaction = self.conn_mut().transaction()?;
            let active_id: String = transaction.query_row(
                "SELECT id FROM conversations WHERE ended_at IS NULL",
                [],
                |row| row.get(0),
            )?;
            let real_count: u64 = transaction.query_row(
                "SELECT COUNT(*) FROM subtitles WHERE conversation_id = ?1 AND source <> 'world'",
                [&active_id],
                |row| row.get(0),
            )?;
            let changed = if real_count > 0 {
                let now = now_iso8601();
                transaction.execute(
                    "UPDATE conversations SET ended_at = ?1 WHERE id = ?2",
                    params![now, active_id],
                )?;
                let new_id = format!("conversation-{}", uuid::Uuid::new_v4().simple());
                transaction.execute(
                    "INSERT INTO conversations(
                        id, started_at, ended_at, automatic_title, custom_title, icon,
                        updated_at, provisional
                     ) VALUES (?1, ?2, NULL, NULL, NULL, NULL, ?2, 0)",
                    params![new_id, now],
                )?;
                if let Some(title) = clean_title {
                    transaction.execute(
                        "UPDATE conversations SET automatic_title = ?1 WHERE id = ?2",
                        params![title, new_id],
                    )?;
                }
                true
            } else if let Some(title) = clean_title {
                transaction.execute(
                    "UPDATE conversations SET automatic_title = ?1 WHERE id = ?2 AND automatic_title IS NULL",
                    params![title, active_id],
                )? > 0
            } else {
                false
            };
            transaction.commit()?;
            changed
        };
        if changed {
            Ok(Some(self.conversation_catalog()?))
        } else {
            Ok(None)
        }
    }
}
