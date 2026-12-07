//! Managed local Python sidecar runtime for real-time local ASR (6 models)
//! and ultra-fast local OPUS-MT (en->zh) translation.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex as AsyncMutex;

use crate::translation::TranslationError;

#[derive(Clone, Debug)]
pub(crate) struct LocalEngineEndpoint {
    pub(crate) base_url: String,
    pub(crate) ws_base_url: String,
    pub(crate) token: String,
}

struct RunningEngine {
    endpoint: LocalEngineEndpoint,
    child: Child,
}

pub(crate) struct LocalEngineRuntime {
    models_dir: RwLock<PathBuf>,
    draft_engine_pref: RwLock<String>,
    http: reqwest::Client,
    running: AsyncMutex<Option<RunningEngine>>,
}

impl LocalEngineRuntime {
    pub(crate) fn new(models_dir: PathBuf) -> Arc<Self> {
        let http = crate::http_client_builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("local engine HTTP client");
        Arc::new(Self {
            models_dir: RwLock::new(models_dir),
            draft_engine_pref: RwLock::new("auto".into()),
            http,
            running: AsyncMutex::new(None),
        })
    }

    pub(crate) fn set_draft_engine_pref(&self, pref: &str) {
        let normalized = match pref.trim() {
            "opus_mt" => "opus_mt",
            "nllb" => "nllb",
            _ => "auto",
        };
        *self
            .draft_engine_pref
            .write()
            .expect("draft_engine_pref lock") = normalized.into();
    }

    pub(crate) fn draft_engine_pref(&self) -> String {
        self.draft_engine_pref
            .read()
            .expect("draft_engine_pref lock")
            .clone()
    }

    pub(crate) fn set_models_dir(&self, dir: PathBuf) {
        *self.models_dir.write().expect("models_dir lock") = dir;
    }

    pub(crate) fn models_dir(&self) -> PathBuf {
        self.models_dir.read().expect("models_dir lock").clone()
    }

    pub(crate) fn is_runtime_available(&self) -> bool {
        resolve_engine_paths().is_ok()
    }

    pub(crate) async fn ensure_started(&self) -> Result<LocalEngineEndpoint, String> {
        let mut guard = self.running.lock().await;
        if let Some(engine) = guard.as_mut() {
            if engine
                .child
                .try_wait()
                .map_err(|error| format!("Failed to inspect local engine process: {error}"))?
                .is_none()
            {
                return Ok(engine.endpoint.clone());
            }
            tracing::warn!("Local streaming engine exited unexpectedly; restarting");
            *guard = None;
        }

        let (python_exe, server_script) = resolve_engine_paths()?;
        let port = pick_ephemeral_port()?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let models_dir = self.models_dir();
        let _ = std::fs::create_dir_all(&models_dir);

        tracing::info!(
            python = %python_exe.display(),
            script = %server_script.display(),
            models_dir = %models_dir.display(),
            port,
            "Starting VRCS local streaming engine"
        );

        let mut cmd = Command::new(&python_exe);
        cmd.arg("-u")
            .arg(&server_script)
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(port.to_string())
            .arg("--models-dir")
            .arg(&models_dir)
            .arg("--threads")
            .arg("6")
            .arg("--token")
            .arg(&token)
            .arg("--parent-pid")
            .arg(std::process::id().to_string())
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);

        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|error| {
            format!(
                "Failed to spawn local engine ({}): {error}",
                python_exe.display()
            )
        })?;

        if let Some(stdout) = child.stdout.take() {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(target: "local_engine", "{line}");
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::warn!(target: "local_engine", "{line}");
                }
            });
        }

        let endpoint = LocalEngineEndpoint {
            base_url: format!("http://127.0.0.1:{port}"),
            ws_base_url: format!("ws://127.0.0.1:{port}"),
            token,
        };

        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = child
                .try_wait()
                .map_err(|error| format!("Failed to inspect local engine startup: {error}"))?
            {
                return Err(format!(
                    "Local streaming engine exited prematurely with status {status}"
                ));
            }
            if let Ok(resp) = self
                .http
                .get(format!("{}/health", endpoint.base_url))
                .timeout(Duration::from_millis(800))
                .send()
                .await
                && resp.status().is_success()
            {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                let _ = child.kill().await;
                return Err("Timed out waiting for local streaming engine health check".into());
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }

        tracing::info!(port, "VRCS local streaming engine is ready");
        *guard = Some(RunningEngine {
            endpoint: endpoint.clone(),
            child,
        });
        Ok(endpoint)
    }

    pub(crate) async fn stop(&self) {
        let mut guard = self.running.lock().await;
        if let Some(mut engine) = guard.take() {
            let _ = engine.child.kill().await;
            let _ = engine.child.wait().await;
        }
    }

    pub(crate) async fn status(&self) -> Value {
        let available = self.is_runtime_available();
        let running = {
            let mut guard = self.running.lock().await;
            match guard.as_mut() {
                Some(engine) => engine.child.try_wait().ok().flatten().is_none(),
                None => false,
            }
        };
        let models_dir = self.models_dir();
        if !available {
            return json!({
                "available": false,
                "running": false,
                "models_dir": models_dir.to_string_lossy(),
                "opus_mt_installed": false,
            });
        }
        match self.ensure_started().await {
            Ok(ep) => match self
                .http
                .get(format!("{}/health", ep.base_url))
                .timeout(Duration::from_secs(3))
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    let mut body = resp.json::<Value>().await.unwrap_or_else(|_| json!({}));
                    if let Some(obj) = body.as_object_mut() {
                        obj.insert("available".into(), json!(true));
                        obj.insert("running".into(), json!(true));
                    }
                    body
                }
                _ => json!({
                    "available": true,
                    "running": running,
                    "models_dir": models_dir.to_string_lossy(),
                    "opus_mt_installed": false,
                }),
            },
            Err(error) => json!({
                "available": false,
                "running": false,
                "models_dir": models_dir.to_string_lossy(),
                "opus_mt_installed": false,
                "error": error,
            }),
        }
    }

    pub(crate) async fn list_models(&self) -> Result<Value, String> {
        let ep = self.ensure_started().await?;
        let resp = self
            .http
            .get(format!("{}/v1/models", ep.base_url))
            .bearer_auth(&ep.token)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|error| format!("Failed to query local engine models: {error}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "Local engine model list returned HTTP {}",
                resp.status()
            ));
        }
        resp.json::<Value>()
            .await
            .map_err(|error| format!("Invalid local engine model response: {error}"))
    }

    pub(crate) async fn is_model_installed(&self, model_id: &str) -> Result<bool, String> {
        let list = self.list_models().await?;
        let installed = list
            .get("models")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items.iter().any(|item| {
                    item.get("id").and_then(Value::as_str) == Some(model_id)
                        && item.get("status").and_then(Value::as_str) == Some("installed")
                })
            });
        Ok(installed)
    }

    pub(crate) async fn start_download(
        &self,
        model_id: &str,
        language: Option<&str>,
    ) -> Result<Value, String> {
        let ep = self.ensure_started().await?;
        let body = match language {
            Some(lang) => json!({ "language": lang }),
            None => json!({}),
        };
        let resp = self
            .http
            .post(format!("{}/v1/models/{model_id}/download", ep.base_url))
            .bearer_auth(&ep.token)
            .json(&body)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|error| format!("Failed to start local model download: {error}"))?;
        let status = resp.status();
        let value = resp
            .json::<Value>()
            .await
            .unwrap_or_else(|_| json!({ "error": "Invalid response" }));
        if !status.is_success() {
            let detail = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Local model download failed");
            return Err(detail.to_string());
        }
        Ok(value)
    }

    pub(crate) async fn delete_model(&self, model_id: &str) -> Result<Value, String> {
        let ep = self.ensure_started().await?;
        let resp = self
            .http
            .delete(format!("{}/v1/models/{model_id}", ep.base_url))
            .bearer_auth(&ep.token)
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(|error| format!("Failed to delete local model: {error}"))?;
        let status = resp.status();
        let value = resp
            .json::<Value>()
            .await
            .unwrap_or_else(|_| json!({ "error": "Invalid response" }));
        if !status.is_success() {
            let detail = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Local model deletion failed");
            return Err(detail.to_string());
        }
        Ok(value)
    }

    #[allow(dead_code)]
    pub(crate) async fn translate_opus_mt(
        &self,
        text: &str,
        beam_size: u8,
    ) -> Result<(String, f64), TranslationError> {
        let (translated, elapsed_ms, _) = self
            .translate_local_fast(text, Some("en"), "zh-Hans", beam_size, "opus_mt")
            .await?;
        Ok((translated, elapsed_ms))
    }

    /// 零显存纯 CPU 多语种极速本地翻译路由：
    /// - 英→中自动走 OPUS-MT (~26ms)
    /// - 日/韩/德/俄/法/西↔中 及 中→英/日 自动走 NLLB-200-distilled-600M CT2 INT8 (~60-120ms)
    pub(crate) async fn translate_local_fast(
        &self,
        text: &str,
        source_language: Option<&str>,
        target_language: &str,
        beam_size: u8,
        engine_pref: &str,
    ) -> Result<(String, f64, Option<String>), TranslationError> {
        let ep = self
            .ensure_started()
            .await
            .map_err(|detail| TranslationError {
                code: "translation.local_runtime_unavailable",
                detail,
                retryable: false,
                retry_after: None,
            })?;
        let resp = self
            .http
            .post(format!("{}/v1/local-mt/translate", ep.base_url))
            .bearer_auth(&ep.token)
            .json(&json!({
                "text": text,
                "source_language": source_language,
                "target_language": target_language,
                "beam_size": beam_size,
                "engine": engine_pref,
            }))
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .map_err(|error| TranslationError {
                code: "translation.local_runtime_unavailable",
                detail: format!("Local fast MT request failed: {error}"),
                retryable: true,
                retry_after: None,
            })?;
        let status = resp.status();
        let value: Value = resp.json().await.map_err(|error| TranslationError {
            code: "translation.invalid_response",
            detail: format!("Invalid local fast MT response: {error}"),
            retryable: false,
            retry_after: None,
        })?;
        if !status.is_success() {
            let err_code = value.get("code").and_then(Value::as_str);
            let code = match err_code {
                Some("opus_mt.not_installed" | "nllb_200.not_installed") => {
                    "translation.local_model_missing"
                }
                Some("opus_mt.unsupported_language") => "translation.invalid_target_language",
                _ => "translation.local_runtime_unavailable",
            };
            let detail = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Local fast translation failed")
                .to_string();
            return Err(TranslationError {
                code,
                detail,
                retryable: false,
                retry_after: None,
            });
        }
        let translated = value
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let elapsed_ms = value
            .get("elapsed_ms")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let model = value
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if translated.is_empty() {
            return Err(TranslationError {
                code: "translation.invalid_response",
                detail: "Local fast translator returned empty translation".into(),
                retryable: false,
                retry_after: None,
            });
        }
        Ok((translated, elapsed_ms, model))
    }

    /// 定位已下载的腾讯 HY-MT1.5-1.8B GGUF 模型文件路径（与 local-engine model_registry 目录保持一致）。
    pub(crate) fn find_hy_mt_model_path(&self) -> Option<PathBuf> {
        let mut bases = vec![self.models_dir()];
        if let Ok(env_dir) = std::env::var("VRCS_LOCAL_MODELS_DIR")
            && !env_dir.trim().is_empty()
        {
            bases.push(PathBuf::from(env_dir.trim()));
        }
        if let Ok((_, server_script)) = resolve_engine_paths()
            && let Some(dir) = server_script.parent()
        {
            bases.push(dir.join("models"));
            if let Some(p1) = dir.parent() {
                bases.push(p1.join("models"));
                if let Some(p2) = p1.parent() {
                    bases.push(p2.join("models"));
                }
            }
        }
        if let Ok(local_app) = std::env::var("LOCALAPPDATA")
            && !local_app.trim().is_empty()
        {
            let root = PathBuf::from(local_app.trim()).join("VRCS").join("models");
            bases.push(root.join("local_streaming"));
            bases.push(root);
        }
        for base in bases {
            for sub in [
                base.join("hy-mt1.5-1.8b-gguf"),
                base.join("local_streaming").join("hy-mt1.5-1.8b-gguf"),
            ] {
                let preferred = sub.join("HY-MT1.5-1.8B-Q4_K_M.gguf");
                if preferred
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() > 200_000_000)
                {
                    return Some(preferred);
                }
                if let Ok(entries) = std::fs::read_dir(&sub) {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if p.extension().and_then(|e| e.to_str()) == Some("gguf")
                            && p.metadata()
                                .is_ok_and(|m| m.is_file() && m.len() > 200_000_000)
                        {
                            return Some(p);
                        }
                    }
                }
            }
        }
        None
    }

    pub(crate) async fn extract_speaker_embedding(
        &self,
        samples: &[f32],
        sample_rate: u32,
    ) -> Result<Option<Vec<f32>>, String> {
        // Require at least 0.45s of audio (matching Python CAM++ extractor & pipeline postprocess)
        if sample_rate == 0 || samples.len() * 20 < (sample_rate as usize) * 9 {
            return Ok(None);
        }
        let endpoint = self.ensure_started().await?;
        let mut bytes = Vec::with_capacity(samples.len() * 4);
        for &s in samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        let url = format!(
            "{}/v1/speaker/embed?sample_rate={sample_rate}",
            endpoint.base_url
        );
        let resp = self
            .http
            .post(url)
            .bearer_auth(&endpoint.token)
            .header("Content-Type", "application/octet-stream")
            .body(bytes)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|error| format!("Speaker embedding request failed: {error}"))?;
        let status = resp.status();
        let value: Value = resp
            .json()
            .await
            .map_err(|error| format!("Invalid speaker embedding response: {error}"))?;
        if !status.is_success() {
            if value.get("code").and_then(Value::as_str) == Some("speaker_id.not_installed") {
                return Ok(None);
            }
            let detail = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Speaker embedding extraction failed");
            return Err(detail.to_owned());
        }
        if value
            .get("too_short")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Ok(None);
        }
        let Some(arr) = value.get("embedding").and_then(Value::as_array) else {
            return Ok(None);
        };
        let vec: Vec<f32> = arr
            .iter()
            .filter_map(|v| v.as_f64().map(|x| x as f32))
            .collect();
        if vec.is_empty() {
            return Ok(None);
        }
        Ok(Some(vec))
    }
}

fn pick_ephemeral_port() -> Result<u16, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("Failed to bind local engine port: {error}"))?;
    listener
        .local_addr()
        .map(|addr| addr.port())
        .map_err(|error| format!("Failed to read local engine port: {error}"))
}

fn find_script_in(base: &Path) -> Option<PathBuf> {
    let candidates = [
        base.join("engine_server.py"),
        base.join("local-engine").join("engine_server.py"),
        base.join("resources")
            .join("local-engine")
            .join("engine_server.py"),
        base.join("VRCS-mod")
            .join("local-engine")
            .join("engine_server.py"),
    ];
    candidates.into_iter().find(|path| path.is_file())
}

fn find_python_for(engine_dir: &Path) -> Option<PathBuf> {
    if let Ok(env_py) = std::env::var("VRCS_LOCAL_PYTHON") {
        let path = PathBuf::from(env_py.trim());
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates = vec![
        engine_dir.join("python").join("python.exe"),
        engine_dir.join("python").join("python3"),
        engine_dir.join(".venv").join("Scripts").join("python.exe"),
    ];
    for ancestor in engine_dir.ancestors().take(5) {
        candidates.push(ancestor.join(".venv").join("Scripts").join("python.exe"));
        candidates.push(ancestor.join("python").join("python.exe"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors().take(4) {
            candidates.push(ancestor.join(".venv").join("Scripts").join("python.exe"));
        }
    }
    if let Some(found) = candidates.into_iter().find(|path| path.is_file()) {
        return Some(found);
    }
    // Fallback to PATH
    Some(PathBuf::from(if cfg!(windows) {
        "python.exe"
    } else {
        "python3"
    }))
}

pub(crate) fn resolve_engine_paths() -> Result<(PathBuf, PathBuf), String> {
    if let Ok(env_dir) = std::env::var("VRCS_LOCAL_ENGINE_DIR") {
        let base = PathBuf::from(env_dir.trim());
        if let Some(script) = find_script_in(&base) {
            let dir = script.parent().unwrap_or(&base);
            let python = find_python_for(dir).ok_or("Local engine Python runtime not found")?;
            return Ok((python, script));
        }
    }

    let mut search_roots = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().take(6) {
            search_roots.push(ancestor.to_path_buf());
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors().take(4) {
            search_roots.push(ancestor.to_path_buf());
        }
    }

    for root in search_roots {
        if let Some(script) = find_script_in(&root) {
            let dir = script.parent().unwrap_or(&root);
            let python = find_python_for(dir).ok_or("Local engine Python runtime not found")?;
            return Ok((python, script));
        }
    }

    Err("Local streaming engine (local-engine/engine_server.py) was not found".into())
}
