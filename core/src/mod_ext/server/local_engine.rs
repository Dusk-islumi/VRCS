//! HTTP management endpoints for the managed local streaming ASR & OPUS-MT engine.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::Value;

use crate::server::{ApiResult, CaptureContext, api_error};

#[derive(Default, Deserialize)]
pub(super) struct DownloadLocalModelInput {
    #[serde(default)]
    language: Option<String>,
}

pub(super) async fn status(State(state): State<CaptureContext>) -> Json<Value> {
    Json(state.capture.mod_ext.local_engine.status().await)
}

pub(super) async fn list_models(State(state): State<CaptureContext>) -> ApiResult<Json<Value>> {
    state
        .capture
        .mod_ext
        .local_engine
        .list_models()
        .await
        .map(Json)
        .map_err(|detail| {
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "local_engine.unavailable",
                detail,
            )
        })
}

pub(super) async fn download_model(
    State(state): State<CaptureContext>,
    Path(model_id): Path<String>,
    body: Option<Json<DownloadLocalModelInput>>,
) -> ApiResult<Json<Value>> {
    let language = body.and_then(|Json(input)| input.language);
    state
        .capture
        .mod_ext
        .local_engine
        .start_download(&model_id, language.as_deref())
        .await
        .map(Json)
        .map_err(|detail| api_error(StatusCode::CONFLICT, "local_engine.download_failed", detail))
}

pub(super) async fn delete_model(
    State(state): State<CaptureContext>,
    Path(model_id): Path<String>,
) -> ApiResult<Json<Value>> {
    state
        .capture
        .mod_ext
        .local_engine
        .delete_model(&model_id)
        .await
        .map(Json)
        .map_err(|detail| api_error(StatusCode::CONFLICT, "local_engine.delete_failed", detail))
}
