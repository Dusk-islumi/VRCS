//! 固定区域游戏字幕 OCR 并发竞速 HTTP API。

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mod_ext::game_ocr::{GameOcrConfig, OcrRegion, encode_preview_bmp};
use crate::ocr::ModelState;
use crate::server::{ApiResult, AppState, api_error};

#[derive(Debug, Default, Deserialize)]
pub(super) struct PreviewCaptureRequest {
    #[serde(default)]
    monitor_index: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub(super) struct ScanOnceRequest {
    #[serde(default)]
    full_screen: bool,
    #[serde(default)]
    region: Option<OcrRegion>,
    #[serde(default)]
    monitor_index: Option<usize>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct TestImageRequest {
    rgba_b64: String,
    width: u32,
    height: u32,
    #[serde(default)]
    region: Option<OcrRegion>,
    /// 可选：模拟同一句语音随后到达 ASR，用于端到端测试 OCR ↔ ASR 并发去重竞速。
    #[serde(default)]
    simulate_asr_text: Option<String>,
}

pub(super) async fn status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let model_ready = state
        .config
        .local_ocr
        .model_status()
        .await
        .is_ok_and(|s| s.state == ModelState::Ready);
    let snap = state.capture.mod_ext.game_ocr.status(model_ready).await;
    Json(json!(snap))
}

pub(super) async fn update_config(
    State(state): State<Arc<AppState>>,
    Json(config): Json<GameOcrConfig>,
) -> Json<Value> {
    let saved = state.capture.mod_ext.game_ocr.update_config(config);
    Json(json!(saved))
}

pub(super) async fn start(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    state
        .capture
        .mod_ext
        .game_ocr
        .start(Arc::clone(&state))
        .await
        .map_err(|detail| api_error(StatusCode::CONFLICT, "game_ocr.start_failed", detail))?;
    Ok(status(State(state)).await)
}

pub(super) async fn stop(State(state): State<Arc<AppState>>) -> Json<Value> {
    state.capture.mod_ext.game_ocr.stop().await;
    status(State(state)).await
}

pub(super) async fn preview_capture(
    State(state): State<Arc<AppState>>,
    body: axum::body::Bytes,
) -> ApiResult<Json<Value>> {
    let req: PreviewCaptureRequest = if body.is_empty() {
        PreviewCaptureRequest::default()
    } else {
        serde_json::from_slice(&body).unwrap_or_default()
    };
    #[cfg(windows)]
    {
        let cfg = state.capture.mod_ext.game_ocr.config();
        let target_monitor = req.monitor_index.or(cfg.monitor_index);
        let (frame, selected_monitor_index, monitors) = tokio::task::spawn_blocking(move || {
            crate::ocr::desktop_capture::capture_monitor(target_monitor, &[])
        })
        .await
        .map_err(|e| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "game_ocr.capture_task_failed",
                e.to_string(),
            )
        })?
        .map_err(|code| {
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                code,
                "Desktop capture failed",
            )
        })?;
        let bmp = encode_preview_bmp(&frame.pixels, frame.width, frame.height, 1440);
        let b64 = base64::engine::general_purpose::STANDARD.encode(bmp);
        Ok(Json(json!({
            "image_data_url": format!("data:image/bmp;base64,{b64}"),
            "width": frame.width,
            "height": frame.height,
            "region": cfg.region,
            "selected_monitor_index": selected_monitor_index,
            "monitors": monitors,
        })))
    }
    #[cfg(not(windows))]
    {
        let _ = (state, req);
        Err(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "game_ocr.unsupported",
            "Desktop capture requires Windows",
        ))
    }
}

pub(super) async fn scan_once(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<ScanOnceRequest>,
) -> ApiResult<Json<Value>> {
    #[cfg(windows)]
    {
        let cfg = state.capture.mod_ext.game_ocr.config();
        let target_monitor = payload.monitor_index.or(cfg.monitor_index);
        let (frame, _, _) = tokio::task::spawn_blocking(move || {
            crate::ocr::desktop_capture::capture_monitor(target_monitor, &[])
        })
        .await
        .map_err(|e| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "game_ocr.capture_task_failed",
                e.to_string(),
            )
        })?
        .map_err(|code| {
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                code,
                "Desktop capture failed",
            )
        })?;
        let region = if payload.full_screen {
            OcrRegion::full_screen()
        } else {
            payload.region.unwrap_or(cfg.region)
        };
        let outcome = if payload.dry_run {
            state
                .capture
                .mod_ext
                .game_ocr
                .dry_run_rgba_region(&state, frame.pixels, frame.width, frame.height, region)
                .await
        } else {
            state
                .capture
                .mod_ext
                .game_ocr
                .scan_rgba_region(
                    &state,
                    frame.pixels,
                    frame.width,
                    frame.height,
                    Some(region),
                )
                .await
        }
        .map_err(|detail| {
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "game_ocr.scan_failed",
                detail,
            )
        })?;
        Ok(Json(json!(outcome)))
    }
    #[cfg(not(windows))]
    {
        let _ = (state, payload);
        Err(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "game_ocr.unsupported",
            "Desktop capture requires Windows",
        ))
    }
}

pub(super) async fn test_image(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<TestImageRequest>,
) -> ApiResult<Json<Value>> {
    let rgba = base64::engine::general_purpose::STANDARD
        .decode(payload.rgba_b64.trim())
        .map_err(|e| {
            api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "game_ocr.invalid_image",
                format!("Invalid base64 RGBA: {e}"),
            )
        })?;
    let outcome = state
        .capture
        .mod_ext
        .game_ocr
        .scan_rgba_region(&state, rgba, payload.width, payload.height, payload.region)
        .await
        .map_err(|detail| {
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "game_ocr.scan_failed",
                detail,
            )
        })?;

    let asr_dedup_linked = payload
        .simulate_asr_text
        .as_deref()
        .and_then(|asr_text| {
            state
                .capture
                .mod_ext
                .game_ocr
                .arbiter()
                .check_asr_against_ocr(asr_text)
        })
        .map(|(sid, _)| sid);

    Ok(Json(json!({
        "outcome": outcome,
        "asr_dedup_linked_subtitle_id": asr_dedup_linked,
    })))
}
