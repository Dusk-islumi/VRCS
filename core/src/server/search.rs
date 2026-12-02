use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiResult, ContentState, api_error, db_call};

const MAX_QUERY_CHARS: usize = 200;
const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 100;
const MAX_OFFSET: u32 = 10_000;

#[derive(Debug, Deserialize)]
pub(super) struct SubtitleSearchQuery {
    #[serde(default)]
    q: String,
    speaker_profile_id: Option<String>,
    speaker_name: Option<String>,
    source: Option<String>,
    world_name: Option<String>,
    limit: Option<String>,
    offset: Option<String>,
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

pub(super) async fn subtitles(
    State(state): State<ContentState>,
    Query(input): Query<SubtitleSearchQuery>,
) -> ApiResult<Json<Value>> {
    let query = input.q.trim().to_string();
    let length = query.chars().count();
    if length > MAX_QUERY_CHARS {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "subtitles.search.invalid_query",
            format!("Search query must contain 1 to {MAX_QUERY_CHARS} characters"),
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
    let filter = crate::mod_ext::db::search::SubtitleSearchFilter {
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
            format!("Search query must contain 1 to {MAX_QUERY_CHARS} characters"),
        ));
    }
    let limit = parse_bounded(input.limit.as_deref(), DEFAULT_LIMIT, MAX_LIMIT, "limit")?;
    let offset = parse_bounded(input.offset.as_deref(), 0, MAX_OFFSET, "offset")?;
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

fn parse_bounded(
    value: Option<&str>,
    default: u32,
    max: u32,
    name: &str,
) -> Result<u32, (StatusCode, Json<Value>)> {
    match value {
        None => Ok(default),
        Some(value) => value
            .parse::<u32>()
            .ok()
            .filter(|parsed| *parsed <= max && (name != "limit" || *parsed > 0))
            .ok_or_else(|| {
                api_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "subtitles.search.invalid_pagination",
                    format!("{name} is outside the supported range"),
                )
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pagination_validation_enforces_public_limits() {
        assert_eq!(
            parse_bounded(None, DEFAULT_LIMIT, MAX_LIMIT, "limit").unwrap(),
            50
        );
        assert_eq!(
            parse_bounded(Some("100"), DEFAULT_LIMIT, MAX_LIMIT, "limit").unwrap(),
            100
        );
        assert!(parse_bounded(Some("0"), DEFAULT_LIMIT, MAX_LIMIT, "limit").is_err());
        assert!(parse_bounded(Some("101"), DEFAULT_LIMIT, MAX_LIMIT, "limit").is_err());
        assert_eq!(
            parse_bounded(Some("0"), 0, MAX_OFFSET, "offset").unwrap(),
            0
        );
    }
}
