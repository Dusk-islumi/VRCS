//! Filtered subtitle search query parsing & execution extracted from `core/src/server/search.rs`.

use std::sync::Arc;

use axum::Json;
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mod_ext::db::search::SubtitleSearchFilter;
use crate::server::{ApiResult, ContentState, api_error, db_call};

#[derive(Debug, Deserialize)]
pub(crate) struct SubtitleSearchQuery {
    #[serde(default)]
    pub(crate) q: String,
    pub(crate) speaker_profile_id: Option<String>,
    pub(crate) speaker_name: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) world_name: Option<String>,
    pub(crate) limit: Option<String>,
    pub(crate) offset: Option<String>,
}

fn clean_opt(value: Option<String>, max_chars: usize) -> Option<String> {
    value.and_then(|raw| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.chars().take(max_chars).collect())
        }
    })
}

pub(crate) fn parse_filter(
    input: SubtitleSearchQuery,
    max_query_chars: usize,
) -> ApiResult<(SubtitleSearchFilter, Option<String>, Option<String>)> {
    let query = input.q.trim().to_string();
    let length = query.chars().count();
    if length > max_query_chars {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "subtitles.search.invalid_query",
            format!("Search query must contain 1 to {max_query_chars} characters"),
        ));
    }
    let source = clean_opt(input.source, 32);
    if let Some(ref src) = source
        && !matches!(
            src.as_str(),
            "microphone" | "speaker" | "game_ocr" | "vrchat_chatbox"
        )
    {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "subtitles.search.invalid_source",
            "Unsupported subtitle source filter",
        ));
    }
    let filter = SubtitleSearchFilter {
        query: (length > 0).then_some(query),
        speaker_profile_id: clean_opt(input.speaker_profile_id, 128),
        speaker_name: clean_opt(input.speaker_name, 128),
        source,
        world_name: clean_opt(input.world_name, 128),
    };
    if filter.query.is_none() && !filter.has_filters() {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "subtitles.search.invalid_query",
            format!("Search query must contain 1 to {max_query_chars} characters"),
        ));
    }
    Ok((filter, input.limit, input.offset))
}

pub(crate) async fn execute_filtered_search(
    state: ContentState,
    filter: SubtitleSearchFilter,
    limit: u32,
    offset: u32,
) -> ApiResult<Json<Value>> {
    let page = db_call(Arc::clone(&state.db), move |db| {
        db.search_subtitles_filtered(&filter, limit, offset)
    })
    .await
    .map_err(|error| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "subtitles.search.failed",
            error.to_string(),
        )
    })?;
    Ok(Json(json!(page)))
}
