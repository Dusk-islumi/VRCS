//! Optional local Tencent HY-MT1.5-1.8B (GGUF Q4_K_M) translator powered by VRCS's
//! managed `llama-server` in strict 0-VRAM CPU-only mode (`--device none --gpu-layers 0`).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Child;
use tokio::sync::Mutex;

use crate::config::GlossaryEntry;
use crate::llm::llama_server::{
    probe_ready, runtime_command, stop_child as stop_managed, with_diagnostics,
};
use crate::work_priority::{Gate, Permit};

use crate::llm::LlmProgress;
use crate::translation::{RoomTranslationContext, TranslationContextEntry, TranslationError};

pub const HY_MT_MODEL_ID: &str = "hy-mt1.5-1.8b-q4_k_m";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(18);
const MAX_WAITING_REQUESTS: usize = 8;

pub const HY_MT_SUPPORTED_LANGUAGE_CODES: [&str; 33] = [
    "zh-Hans", "zh-Hant", "yue-Hant", "en", "ja", "ko", "fr", "es", "de", "ru", "pt-BR", "pt-PT",
    "it", "nl", "pl", "cs", "tr", "vi", "th", "id", "ms", "fil", "ar", "he", "hi", "uk", "bg",
    "ro", "hu", "sv", "da", "fi", "el",
];

pub fn supports_language(language: &str) -> bool {
    let norm = canonical_tag(language);
    HY_MT_SUPPORTED_LANGUAGE_CODES
        .iter()
        .any(|&code| canonical_tag(code) == norm)
        || matches!(norm.as_str(), "zh" | "pt" | "tl" | "yue")
}

fn canonical_tag(code: &str) -> String {
    let lower = code.trim().replace('_', "-").to_ascii_lowercase();
    match lower.as_str() {
        "zh" | "zh-cn" | "zh-sg" | "zh-hans" => "zh-hans".into(),
        "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" => "zh-hant".into(),
        "yue" | "yue-hant" => "yue-hant".into(),
        _ => lower,
    }
}

fn is_chinese_tag(code: Option<&str>) -> bool {
    code.is_some_and(|c| {
        matches!(
            canonical_tag(c).as_str(),
            "zh-hans" | "zh-hant" | "yue-hant"
        )
    })
}

fn language_names(code: &str) -> (&'static str, &'static str) {
    match canonical_tag(code).as_str() {
        "zh-hans" => ("中文", "Chinese"),
        "zh-hant" => ("繁体中文", "Traditional Chinese"),
        "yue-hant" => ("粤语", "Cantonese"),
        "en" => ("英语", "English"),
        "ja" => ("日语", "Japanese"),
        "ko" => ("韩语", "Korean"),
        "fr" => ("法语", "French"),
        "es" => ("西班牙语", "Spanish"),
        "de" => ("德语", "German"),
        "ru" => ("俄语", "Russian"),
        "pt" | "pt-br" | "pt-pt" => ("葡萄牙语", "Portuguese"),
        "it" => ("意大利语", "Italian"),
        "nl" => ("荷兰语", "Dutch"),
        "pl" => ("波兰语", "Polish"),
        "cs" => ("捷克语", "Czech"),
        "tr" => ("土耳其语", "Turkish"),
        "vi" => ("越南语", "Vietnamese"),
        "th" => ("泰语", "Thai"),
        "id" => ("印尼语", "Indonesian"),
        "ms" => ("马来语", "Malay"),
        "fil" | "tl" => ("菲律宾语", "Filipino"),
        "ar" => ("阿拉伯语", "Arabic"),
        "he" => ("希伯来语", "Hebrew"),
        "hi" => ("印地语", "Hindi"),
        "uk" => ("乌克兰语", "Ukrainian"),
        _ => ("中文", "Chinese"),
    }
}

/// Official Tencent HY-MT1.5-1.8B prompt template builder (supports ZH<=>XX, XX<=>XX, glossary & context).
pub(crate) fn build_prompt(
    text: &str,
    source: Option<&str>,
    target: &str,
    context: &[TranslationContextEntry],
    glossary: &[GlossaryEntry],
    room_context: Option<&RoomTranslationContext>,
) -> String {
    let (target_zh, target_en) = language_names(target);
    let involves_zh = is_chinese_tag(source) || is_chinese_tag(Some(target));

    let glossary_lines: Vec<String> = glossary
        .iter()
        .filter_map(|entry| {
            let s = entry.source.trim();
            let t = entry.target.as_deref()?.trim();
            (!s.is_empty() && !t.is_empty()).then(|| format!("{s} 翻译成 {t}"))
        })
        .take(24)
        .collect();

    let mut ctx_lines: Vec<String> = Vec::new();
    if let Some(room) = room_context {
        if let Some(world) = room
            .world_name
            .as_deref()
            .map(str::trim)
            .filter(|w| !w.is_empty())
        {
            ctx_lines.push(format!("World: {world}"));
        }
    }
    for entry in context.iter().rev().take(4).rev() {
        let trimmed = entry.text.trim();
        if !trimmed.is_empty() {
            ctx_lines.push(trimmed.to_owned());
        }
    }

    let mut prompt = String::new();
    if !glossary_lines.is_empty() {
        prompt.push_str("参考下面的翻译：\n");
        prompt.push_str(&glossary_lines.join("\n"));
        prompt.push_str("\n\n");
    }

    if !ctx_lines.is_empty() && involves_zh {
        prompt.push_str(&ctx_lines.join("\n"));
        prompt.push_str(&format!(
            "\n参考上面的信息，把下面的文本翻译成{target_zh}，注意不需要翻译上文，也不要额外解释：\n{}",
            text.trim()
        ));
    } else if involves_zh {
        prompt.push_str(&format!(
            "将以下文本翻译为{target_zh}，注意只需要输出翻译后的结果，不要额外解释：\n\n{}",
            text.trim()
        ));
    } else {
        prompt.push_str(&format!(
            "Translate the following segment into {target_en}, without additional explanation.\n\n{}",
            text.trim()
        ));
    }
    prompt
}

#[derive(Clone)]
struct Connection {
    origin: String,
    token: String,
    generation: u64,
}

#[derive(Default)]
struct RuntimeState {
    child: Option<Child>,
    model: Option<PathBuf>,
    connection: Option<Connection>,
    generation: u64,
}

pub(crate) struct HyMtRuntime {
    runtime_directory: PathBuf,
    state: Arc<Mutex<RuntimeState>>,
    startup: Mutex<()>,
    slots: Gate,
    http: reqwest::Client,
}

impl HyMtRuntime {
    pub(crate) fn new(runtime_directory: PathBuf) -> Self {
        Self {
            runtime_directory,
            state: Arc::new(Mutex::new(RuntimeState::default())),
            startup: Mutex::new(()),
            slots: Gate::new(2, MAX_WAITING_REQUESTS),
            http: crate::http_client_builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(REQUEST_TIMEOUT)
                .build()
                .expect("static HY-MT1.5 HTTP options are valid"),
        }
    }

    pub(crate) async fn ensure_started(&self, model: &Path) -> Result<(), TranslationError> {
        let model = std::fs::canonicalize(model).map_err(|err| {
            local_error(
                "translation.local_model_missing",
                format!("HY-MT1.5-1.8B GGUF file not found: {err}"),
                false,
            )
        })?;
        let _startup = self.startup.lock().await;
        let generation = {
            let mut state = self.state.lock().await;
            check_child(&mut state)?;
            if state.model.as_ref() == Some(&model) && state.connection.is_some() {
                return Ok(());
            }
            stop_child(&mut state).await.map_err(|detail| {
                local_error("translation.local_runtime_unavailable", detail, true)
            })?;
            state.model = Some(model.clone());
            state.generation = state.generation.wrapping_add(1);
            state.generation
        };

        let executable =
            crate::asr::llama_server_executable_path(&self.runtime_directory).map_err(|detail| {
                local_error(
                    "translation.local_runtime_unavailable",
                    format!("Local llama-server runtime is not installed yet ({detail}). Download it in Local Models."),
                    false,
                )
            })?;
        self.launch(&executable, &model, generation).await
    }

    pub(crate) async fn stop(&self) -> Result<(), String> {
        let mut state = self.state.lock().await;
        state.model = None;
        state.generation = state.generation.wrapping_add(1);
        stop_child(&mut state).await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn translate(
        &self,
        text: &str,
        source: Option<&str>,
        target: &str,
        context: &[TranslationContextEntry],
        glossary: &[GlossaryEntry],
        room_context: Option<&RoomTranslationContext>,
        on_progress: Option<&LlmProgress>,
    ) -> Result<String, TranslationError> {
        let connection = {
            let mut state = self.state.lock().await;
            check_child(&mut state)?;
            state.connection.clone().ok_or_else(|| {
                local_error(
                    "translation.local_runtime_unavailable",
                    "Local HY-MT1.5-1.8B runtime is not loaded",
                    true,
                )
            })?
        };
        let _permit: Permit = tokio::time::timeout(
            REQUEST_TIMEOUT * MAX_WAITING_REQUESTS as u32,
            self.slots.acquire(),
        )
        .await
        .map_err(|_| {
            local_error(
                "translation.timeout",
                "Local HY-MT1.5-1.8B timed out while waiting for slot",
                true,
            )
        })?
        .map_err(|detail| local_error("translation.local_queue_full", detail, true))?;

        let user_prompt = build_prompt(text, source, target, context, glossary, room_context);
        let result = tokio::time::timeout(
            REQUEST_TIMEOUT,
            send_chat_translation(
                &self.http,
                &connection.origin,
                &connection.token,
                &user_prompt,
                on_progress,
            ),
        )
        .await;
        match result {
            Ok(inner) => {
                let mut state = self.state.lock().await;
                check_child(&mut state)?;
                if state.generation != connection.generation {
                    return Err(local_error(
                        "translation.local_runtime_unavailable",
                        "Local HY-MT1.5-1.8B runtime changed during translation",
                        true,
                    ));
                }
                inner
            }
            Err(_) => Err(local_error(
                "translation.timeout",
                "Local HY-MT1.5-1.8B translation timed out",
                true,
            )),
        }
    }

    async fn launch(
        &self,
        executable: &Path,
        model: &Path,
        generation: u64,
    ) -> Result<(), TranslationError> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|err| {
            local_error(
                "translation.local_runtime_unavailable",
                format!("Could not reserve local HY-MT1.5 port: {err}"),
                true,
            )
        })?;
        let port = listener
            .local_addr()
            .map_err(|err| {
                local_error(
                    "translation.local_runtime_unavailable",
                    err.to_string(),
                    true,
                )
            })?
            .port();
        drop(listener);

        let token = uuid::Uuid::new_v4().simple().to_string();
        let threads = std::thread::available_parallelism()
            .map(|n| (n.get() / 2).clamp(2, 6))
            .unwrap_or(4);
        let mut command = runtime_command(executable);
        command
            .args(launch_args(model, port, threads))
            .env("LLAMA_API_KEY", &token)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let diagnostics = Arc::new(StdMutex::new(VecDeque::<String>::new()));
        let mut child = command.spawn().map_err(|err| {
            local_error(
                "translation.local_runtime_unavailable",
                format!("Could not start local HY-MT1.5 runtime: {err}"),
                true,
            )
        })?;
        if let Some(stderr) = child.stderr.take() {
            let diag = Arc::clone(&diagnostics);
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let mut buf = diag.lock().expect("hy-mt diag lock");
                    if buf.len() >= 20 {
                        buf.pop_front();
                    }
                    buf.push_back(line);
                }
            });
        }
        {
            let mut state = self.state.lock().await;
            if state.generation != generation {
                let _ = child.kill().await;
                return Err(local_error(
                    "translation.local_runtime_unavailable",
                    "Local HY-MT1.5 startup was cancelled",
                    false,
                ));
            }
            state.child = Some(child);
        }

        let origin = format!("http://127.0.0.1:{port}");
        let started = Instant::now();
        while started.elapsed() < STARTUP_TIMEOUT {
            {
                let mut state = self.state.lock().await;
                check_child(&mut state)?;
                if state.child.is_none() || state.generation != generation {
                    return Err(local_error(
                        "translation.local_runtime_unavailable",
                        with_diagnostics(
                            "Local HY-MT1.5-1.8B runtime exited during startup".into(),
                            &diagnostics,
                        ),
                        true,
                    ));
                }
            }
            match probe_ready(&self.http, &origin, &token, HY_MT_MODEL_ID, "HY-MT1.5").await {
                Ok(true) => {
                    let mut state = self.state.lock().await;
                    if state.generation == generation {
                        state.connection = Some(Connection {
                            origin,
                            token,
                            generation,
                        });
                    }
                    return Ok(());
                }
                Ok(false) => tokio::time::sleep(Duration::from_millis(120)).await,
                Err(err) => {
                    return Err(local_error(
                        "translation.local_runtime_unavailable",
                        with_diagnostics(err, &diagnostics),
                        true,
                    ));
                }
            }
        }
        Err(local_error(
            "translation.timeout",
            with_diagnostics(
                "Timed out waiting for local HY-MT1.5-1.8B runtime".into(),
                &diagnostics,
            ),
            true,
        ))
    }
}

fn launch_args(model: &Path, port: u16, threads: usize) -> Vec<OsString> {
    vec![
        "--model".into(),
        model.as_os_str().into(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string().into(),
        "--alias".into(),
        HY_MT_MODEL_ID.into(),
        "--no-webui".into(),
        "--cors-origins".into(),
        "localhost".into(),
        "--ctx-size".into(),
        "4096".into(),
        "--parallel".into(),
        "2".into(),
        "--threads".into(),
        threads.to_string().into(),
        "--threads-batch".into(),
        threads.to_string().into(),
        // Strict 0-VRAM pure CPU execution so games/VRChat retain 100% GPU VRAM
        "--device".into(),
        "none".into(),
        "--gpu-layers".into(),
        "0".into(),
        "--no-op-offload".into(),
    ]
}

#[derive(Deserialize)]
struct StreamChunk {
    choices: Vec<StreamChoice>,
}

#[derive(Deserialize)]
struct StreamChoice {
    delta: StreamDelta,
}

#[derive(Deserialize)]
struct StreamDelta {
    #[serde(default)]
    content: Option<String>,
}

async fn send_chat_translation(
    http: &reqwest::Client,
    origin: &str,
    token: &str,
    user_prompt: &str,
    on_progress: Option<&LlmProgress>,
) -> Result<String, TranslationError> {
    let payload = json!({
        "model": HY_MT_MODEL_ID,
        "messages": [
            { "role": "user", "content": user_prompt }
        ],
        "stream": true,
        "temperature": 0.7,
        "top_p": 0.6,
        "top_k": 20,
        "repeat_penalty": 1.05,
        "max_tokens": 512,
    });
    let resp = http
        .post(format!("{origin}/v1/chat/completions"))
        .bearer_auth(token)
        .json(&payload)
        .send()
        .await
        .map_err(|err| {
            local_error(
                "translation.local_runtime_unavailable",
                format!("HY-MT1.5 request failed: {err}"),
                true,
            )
        })?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(local_error(
            "translation.local_runtime_unavailable",
            format!("HY-MT1.5 returned HTTP {status}: {body}"),
            status.is_server_error(),
        ));
    }

    let mut stream = resp.bytes_stream();
    let mut line_buf = String::new();
    let mut output = String::new();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|err| {
            local_error(
                "translation.local_runtime_unavailable",
                format!("HY-MT1.5 stream read failed: {err}"),
                true,
            )
        })?;
        line_buf.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(pos) = line_buf.find('\n') {
            let line = line_buf[..pos].trim().to_owned();
            line_buf.drain(..=pos);
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                break;
            }
            if let Ok(parsed) = serde_json::from_str::<StreamChunk>(data)
                && let Some(delta) = parsed
                    .choices
                    .first()
                    .and_then(|c| c.delta.content.as_deref())
                && !delta.is_empty()
            {
                output.push_str(delta);
                if let Some(cb) = on_progress {
                    cb(&output);
                }
            }
        }
    }
    let cleaned = output.trim().to_owned();
    if cleaned.is_empty() {
        return Err(local_error(
            "translation.invalid_response",
            "Local HY-MT1.5-1.8B returned empty translation",
            true,
        ));
    }
    Ok(cleaned)
}

fn check_child(state: &mut RuntimeState) -> Result<(), TranslationError> {
    if let Some(child) = &mut state.child
        && let Some(_exit) = child.try_wait().map_err(|err| {
            local_error(
                "translation.local_runtime_unavailable",
                err.to_string(),
                true,
            )
        })?
    {
        state.child = None;
        state.connection = None;
    }
    Ok(())
}

async fn stop_child(state: &mut RuntimeState) -> Result<(), String> {
    state.connection = None;
    stop_managed(&mut state.child, "the local HY-MT1.5").await
}

fn local_error(code: &'static str, detail: impl Into<String>, retryable: bool) -> TranslationError {
    TranslationError {
        code,
        detail: detail.into(),
        retryable,
        retry_after: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hy_mt_uses_official_zero_vram_cpu_flags_and_prompt_templates() {
        let args: Vec<String> = launch_args(Path::new("HY-MT1.5-1.8B-Q4_K_M.gguf"), 45678, 4)
            .into_iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(args.windows(2).any(|w| w == ["--device", "none"]));
        assert!(args.windows(2).any(|w| w == ["--gpu-layers", "0"]));
        assert!(args.contains(&"--no-op-offload".into()));

        // JA -> ZH uses official Chinese prompt template
        let p_ja_zh = build_prompt("おかゆの運転怖い。", Some("ja"), "zh-Hans", &[], &[], None);
        assert!(p_ja_zh.contains("将以下文本翻译为中文"));
        assert!(p_ja_zh.contains("おかゆの運転怖い。"));

        // ZH -> JA uses official Chinese prompt template targeting 日语
        let p_zh_ja = build_prompt("今天去玩赛车吧", Some("zh-Hans"), "ja", &[], &[], None);
        assert!(p_zh_ja.contains("将以下文本翻译为日语"));

        // EN -> JA uses official non-ZH English prompt template
        let p_en_ja = build_prompt("It's on the house.", Some("en"), "ja", &[], &[], None);
        assert!(p_en_ja.contains("Translate the following segment into Japanese"));

        // Supported languages cover JA, EN, ZH, DE, RU, KO
        for lang in ["zh-Hans", "zh-Hant", "en", "ja", "ko", "de", "ru"] {
            assert!(supports_language(lang), "should support {lang}");
        }
    }
}
