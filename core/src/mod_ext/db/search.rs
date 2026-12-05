use std::collections::HashMap;

use rusqlite::{params_from_iter, types::Value as SqlValue};
use serde::Serialize;

use crate::db::Database;
use crate::error::AppResult;
use crate::models::Subtitle;

#[derive(Debug, Clone, Default)]
pub struct SubtitleSearchFilter {
    pub query: Option<String>,
    pub speaker_profile_id: Option<String>,
    pub speaker_name: Option<String>,
    pub source: Option<String>,
    pub world_name: Option<String>,
}

impl SubtitleSearchFilter {
    pub fn has_filters(&self) -> bool {
        self.speaker_profile_id.is_some()
            || self.speaker_name.is_some()
            || self.source.is_some()
            || self.world_name.is_some()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModSubtitleSearchPage {
    pub items: Vec<ModSubtitleSearchHit>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModSubtitleSearchHit {
    pub subtitle: Subtitle,
    pub matched_field: &'static str,
    pub matched_text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub world_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker_profile_id: Option<String>,
}

impl Database {
    pub fn search_subtitles_filtered(
        &self,
        filter: &SubtitleSearchFilter,
        limit: u32,
        offset: u32,
    ) -> AppResult<ModSubtitleSearchPage> {
        let query = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty());
        if !filter.has_filters() {
            return match query {
                Some(q) => {
                    let base = self.search_subtitles(q, limit, offset)?;
                    let subtitle_ids: Vec<i64> = base
                        .items
                        .iter()
                        .filter_map(|hit| hit.subtitle.id)
                        .collect();
                    let mut meta = self.subtitle_search_meta_by_ids(&subtitle_ids)?;
                    let items = base
                        .items
                        .into_iter()
                        .map(|hit| {
                            let (world_name, speaker_profile_id) = hit
                                .subtitle
                                .id
                                .and_then(|id| meta.remove(&id))
                                .unwrap_or((None, None));
                            ModSubtitleSearchHit {
                                subtitle: hit.subtitle,
                                matched_field: hit.matched_field,
                                matched_text: hit.matched_text,
                                world_name,
                                speaker_profile_id,
                            }
                        })
                        .collect();
                    Ok(ModSubtitleSearchPage {
                        items,
                        has_more: base.has_more,
                    })
                }
                None => Ok(ModSubtitleSearchPage {
                    items: Vec::new(),
                    has_more: false,
                }),
            };
        }
        let candidates = self.search_filtered_candidates(filter, query, limit, offset)?;
        self.hydrate_filtered_search_page(candidates, limit)
    }

    fn hydrate_filtered_search_page(
        &self,
        candidates: Vec<(i64, i64)>,
        limit: u32,
    ) -> AppResult<ModSubtitleSearchPage> {
        let has_more = candidates.len() > limit as usize;
        let page: Vec<(i64, i64)> = candidates.into_iter().take(limit as usize).collect();
        let subtitle_ids: Vec<i64> = page.iter().map(|&(subtitle_id, _)| subtitle_id).collect();
        let mut subtitles = self.load_subtitles_by_ids(&subtitle_ids)?;
        let mut meta = self.subtitle_search_meta_by_ids(&subtitle_ids)?;
        let translation_ids: Vec<i64> = page
            .iter()
            .filter_map(|&(_, search_rowid)| {
                (search_rowid % 2 != 0).then_some((search_rowid - 1) / 2)
            })
            .collect();
        let mut translation_texts = self.mod_translation_texts_by_ids(&translation_ids)?;
        let mut items = Vec::with_capacity(page.len());
        for (subtitle_id, search_rowid) in page {
            let Some(subtitle) = subtitles.remove(&subtitle_id) else {
                continue;
            };
            let (world_name, speaker_profile_id) =
                meta.remove(&subtitle_id).unwrap_or((None, None));
            let (matched_field, matched_text) = if search_rowid % 2 == 0 {
                ("original", subtitle.text.clone())
            } else {
                let translation_id = (search_rowid - 1) / 2;
                let text = translation_texts.remove(&translation_id);
                ("translation", text.unwrap_or_else(|| subtitle.text.clone()))
            };
            items.push(ModSubtitleSearchHit {
                subtitle,
                matched_field,
                matched_text,
                world_name,
                speaker_profile_id,
            });
        }
        Ok(ModSubtitleSearchPage { items, has_more })
    }

    fn subtitle_search_meta_by_ids(
        &self,
        ids: &[i64],
    ) -> AppResult<HashMap<i64, (Option<String>, Option<String>)>> {
        let mut out = HashMap::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = format!(
                "SELECT id, world_name, speaker_profile_id FROM subtitles WHERE id IN ({placeholders})"
            );
            let mut statement = self.conn().prepare(&sql)?;
            let mut rows = statement.query(params_from_iter(chunk))?;
            while let Some(row) = rows.next()? {
                out.insert(row.get(0)?, (row.get(1)?, row.get(2)?));
            }
        }
        Ok(out)
    }

    fn mod_translation_texts_by_ids(&self, ids: &[i64]) -> AppResult<HashMap<i64, String>> {
        let mut texts = HashMap::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql =
                format!("SELECT id, text FROM subtitle_translations WHERE id IN ({placeholders})");
            let mut statement = self.conn().prepare(&sql)?;
            let mut rows = statement.query(params_from_iter(chunk))?;
            while let Some(row) = rows.next()? {
                texts.insert(row.get(0)?, row.get(1)?);
            }
        }
        Ok(texts)
    }

    fn search_filtered_candidates(
        &self,
        filter: &SubtitleSearchFilter,
        query: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> AppResult<Vec<(i64, i64)>> {
        let (where_sql, filter_values) = build_filter_where_clause(filter);
        let fetch_limit = limit.saturating_add(1) as i64;
        let offset_val = offset as i64;

        if let Some(q) = query {
            let pattern = format!("%{}%", escape_like(q));
            let mut values = Vec::with_capacity(filter_values.len() * 2 + 4);
            values.extend(filter_values.iter().cloned());
            values.push(SqlValue::Text(pattern.clone()));
            values.extend(filter_values);
            values.push(SqlValue::Text(pattern));
            values.push(SqlValue::Integer(fetch_limit));
            values.push(SqlValue::Integer(offset_val));

            let sql = format!(
                "WITH matches AS (
                    SELECT s.id AS subtitle_id, s.id * 2 AS search_rowid, 0 AS match_priority
                    FROM subtitles AS s
                    WHERE {where_sql} AND s.text LIKE ? ESCAPE '\\'
                    UNION ALL
                    SELECT s.id AS subtitle_id, t.id * 2 + 1 AS search_rowid, 1 AS match_priority
                    FROM subtitles AS s
                    INNER JOIN subtitle_translations AS t ON t.subtitle_id = s.id
                    WHERE {where_sql} AND t.text LIKE ? ESCAPE '\\'
                 ), ranked AS (
                    SELECT subtitle_id, search_rowid,
                        ROW_NUMBER() OVER (
                            PARTITION BY subtitle_id ORDER BY match_priority, search_rowid
                        ) AS match_order
                    FROM matches
                 )
                 SELECT subtitle_id, search_rowid
                 FROM ranked
                 WHERE match_order = 1
                 ORDER BY subtitle_id DESC
                 LIMIT ? OFFSET ?"
            );
            let mut statement = self.conn().prepare(&sql)?;
            let candidates = statement
                .query_map(params_from_iter(values), |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(candidates);
        }

        let mut values = filter_values;
        values.push(SqlValue::Integer(fetch_limit));
        values.push(SqlValue::Integer(offset_val));
        let sql = format!(
            "SELECT s.id, s.id * 2
             FROM subtitles AS s
             WHERE {where_sql}
             ORDER BY s.id DESC
             LIMIT ? OFFSET ?"
        );
        let mut statement = self.conn().prepare(&sql)?;
        let candidates = statement
            .query_map(params_from_iter(values), |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(candidates)
    }
}

fn build_filter_where_clause(filter: &SubtitleSearchFilter) -> (String, Vec<SqlValue>) {
    let mut clauses = Vec::new();
    let mut values = Vec::new();

    if let Some(profile_id) = filter
        .speaker_profile_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        clauses.push(
            "(s.speaker_profile_id = ? OR (s.speaker IS NOT NULL AND json_valid(s.speaker) AND json_extract(s.speaker, '$.id') = ?))",
        );
        values.push(SqlValue::Text(profile_id.to_owned()));
        values.push(SqlValue::Text(profile_id.to_owned()));
    }

    if let Some(speaker_name) = filter
        .speaker_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let pat = format!("%{}%", escape_like(speaker_name));
        clauses.push(
            "((s.speaker IS NOT NULL AND json_valid(s.speaker) AND (json_extract(s.speaker, '$.display_name') LIKE ? ESCAPE '\\' OR json_extract(s.speaker, '$.user_id') LIKE ? ESCAPE '\\')) OR EXISTS(SELECT 1 FROM speaker_profiles AS sp WHERE sp.id = s.speaker_profile_id AND (sp.display_name LIKE ? ESCAPE '\\' OR sp.vrchat_user_id LIKE ? ESCAPE '\\')))",
        );
        values.push(SqlValue::Text(pat.clone()));
        values.push(SqlValue::Text(pat.clone()));
        values.push(SqlValue::Text(pat.clone()));
        values.push(SqlValue::Text(pat));
    }

    if let Some(source) = filter
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        clauses.push("s.source = ?");
        values.push(SqlValue::Text(source.to_owned()));
    }

    if let Some(world_name) = filter
        .world_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let pat = format!("%{}%", escape_like(world_name));
        clauses.push("s.world_name LIKE ? ESCAPE '\\'");
        values.push(SqlValue::Text(pat));
    }

    if clauses.is_empty() {
        ("1 = 1".into(), values)
    } else {
        (clauses.join(" AND "), values)
    }
}

fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{SpeakerIdentity, SubtitleTranslation, now_iso8601};

    fn make_sub(source: &str, text: &str) -> Subtitle {
        Subtitle {
            id: None,
            conversation_id: None,
            text: text.into(),
            speaker: None,
            language: Some("en".into()),
            started_at: None,
            ended_at: None,
            source: source.into(),
            created_at: now_iso8601(),
            translations: Vec::new(),
        }
    }

    #[test]
    fn filtered_search_finds_what_a_specific_speaker_said_across_original_and_translation() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("search.db")).unwrap();

        let alice = db
            .create_speaker_profile(
                "Alice",
                Some("usr_00000000-0000-4000-8000-0000000000a1"),
                None,
                None,
            )
            .unwrap();
        let bob = db
            .create_speaker_profile(
                "Bob",
                Some("usr_00000000-0000-4000-8000-0000000000b2"),
                None,
                None,
            )
            .unwrap();

        let s1 = db
            .add_subtitle(&make_sub("speaker", "Let's watch a movie tonight"))
            .unwrap();
        db.attach_subtitle_speaker_profile(
            s1.id.unwrap(),
            &alice.id,
            &SpeakerIdentity {
                id: alice.id.clone(),
                index: 1,
                display_name: Some("Alice".into()),
                user_id: alice.vrchat_user_id.clone(),
            },
        )
        .unwrap();
        db.set_subtitle_scene_context(s1.id.unwrap(), Some("Cinema World"), None)
            .unwrap();
        db.save_translation(
            s1.id.unwrap(),
            &SubtitleTranslation {
                source_group: None,
                text: "今晚我们去看电影吧".into(),
                source_language: Some("en".into()),
                target_language: "zh-Hans".into(),
                provider: "local".into(),
                model: None,
                created_at: now_iso8601(),
            },
        )
        .unwrap();

        let s2 = db
            .add_subtitle(&make_sub("speaker", "Movie starts in five minutes"))
            .unwrap();
        db.attach_subtitle_speaker_profile(
            s2.id.unwrap(),
            &bob.id,
            &SpeakerIdentity {
                id: bob.id.clone(),
                index: 2,
                display_name: Some("Bob".into()),
                user_id: bob.vrchat_user_id.clone(),
            },
        )
        .unwrap();

        // Did Alice ever say "电影" (matched in translation)?
        let page = db
            .search_subtitles_filtered(
                &SubtitleSearchFilter {
                    query: Some("电影".into()),
                    speaker_profile_id: Some(alice.id.clone()),
                    ..Default::default()
                },
                20,
                0,
            )
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].subtitle.id, s1.id);
        assert_eq!(page.items[0].matched_field, "translation");
        assert_eq!(page.items[0].world_name.as_deref(), Some("Cinema World"));
        assert_eq!(
            page.items[0].speaker_profile_id.as_deref(),
            Some(alice.id.as_str())
        );

        // Unfiltered keyword search also enriches world_name & speaker_profile_id
        let unfiltered = db
            .search_subtitles_filtered(
                &SubtitleSearchFilter {
                    query: Some("电影".into()),
                    ..Default::default()
                },
                20,
                0,
            )
            .unwrap();
        assert_eq!(unfiltered.items.len(), 1);
        assert_eq!(
            unfiltered.items[0].world_name.as_deref(),
            Some("Cinema World")
        );
        assert_eq!(
            unfiltered.items[0].speaker_profile_id.as_deref(),
            Some(alice.id.as_str())
        );

        // Did Bob ever say "电影"? -> No!
        let bob_page = db
            .search_subtitles_filtered(
                &SubtitleSearchFilter {
                    query: Some("电影".into()),
                    speaker_profile_id: Some(bob.id.clone()),
                    ..Default::default()
                },
                20,
                0,
            )
            .unwrap();
        assert!(bob_page.items.is_empty());

        // Speaker-only browse without keyword lists Bob's utterances
        let bob_all = db
            .search_subtitles_filtered(
                &SubtitleSearchFilter {
                    speaker_profile_id: Some(bob.id.clone()),
                    ..Default::default()
                },
                20,
                0,
            )
            .unwrap();
        assert_eq!(bob_all.items.len(), 1);
        assert_eq!(bob_all.items[0].subtitle.id, s2.id);
    }
}
