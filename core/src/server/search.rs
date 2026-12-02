use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use serde_json::Value;

use super::{ApiResult, ContentState, api_error};

const MAX_QUERY_CHARS: usize = 200;
const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 100;
const MAX_OFFSET: u32 = 10_000;

pub(super) async fn subtitles(
    State(state): State<ContentState>,
    Query(input): Query<crate::mod_ext::server::search::SubtitleSearchQuery>,
) -> ApiResult<Json<Value>> {
    let (filter, raw_limit, raw_offset) =
        crate::mod_ext::server::search::parse_filter(input, MAX_QUERY_CHARS)?;
    let limit = parse_bounded(raw_limit.as_deref(), DEFAULT_LIMIT, MAX_LIMIT, "limit")?;
    let offset = parse_bounded(raw_offset.as_deref(), 0, MAX_OFFSET, "offset")?;
    crate::mod_ext::server::search::execute_filtered_search(state, filter, limit, offset).await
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
