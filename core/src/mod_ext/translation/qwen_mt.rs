//! Native Alibaba Cloud DashScope `qwen-mt-*` translation adapter.
//!
//! DashScope's dedicated translation models (`qwen-mt-flash`, `qwen-mt-lite`, `qwen-mt-plus`,
//! `qwen-mt-turbo`) reject `role: "system"` messages and instead require
//! `translation_options: { source_lang, target_lang, terms? }`.

use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header;
use serde_json::{Value, json};

use crate::config::{ApiProfile, GlossaryEntry};
use crate::llm::LlmProgress;

use crate::translation::{
    TranslationError, TranslationResult, error, http_error, invalid, network_error,
};

pub(crate) fn is_qwen_mt_model(model: &str) -> bool {
    model.trim().to_ascii_lowercase().starts_with("qwen-mt")
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn translate(
    http: &reqwest::Client,
    profile: &ApiProfile,
    api_key: &str,
    model: &str,
    text: &str,
    source_language: Option<&str>,
    target_language: &str,
    glossary: &[GlossaryEntry],
    on_progress: Option<&LlmProgress>,
) -> Result<TranslationResult, TranslationError> {
    let base_url = crate::llm::alibaba_base_url(profile).map_err(|err| TranslationError {
        code: err.code,
        detail: err.detail,
        retryable: err.retryable,
        retry_after: err.retry_after,
    })?;
    let endpoint = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let source_lang = source_language.map(map_qwen_mt_language).unwrap_or("auto");
    let target_lang = map_qwen_mt_language(target_language);

    let mut translation_options = json!({
        "source_lang": source_lang,
        "target_lang": target_lang,
    });
    let terms: Vec<Value> = glossary
        .iter()
        .filter_map(|entry| {
            let source = entry.source.trim();
            let target = entry.target.as_deref()?.trim();
            if source.is_empty() || target.is_empty() {
                return None;
            }
            Some(json!({ "source": source, "target": target }))
        })
        .take(100)
        .collect();
    if !terms.is_empty() {
        translation_options["terms"] = json!(terms);
    }

    let stream = on_progress.is_some();
    let body = json!({
        "model": model.trim(),
        "messages": [
            { "role": "user", "content": text }
        ],
        "translation_options": translation_options,
        "stream": stream,
    });

    let response = http
        .post(&endpoint)
        .timeout(Duration::from_millis(profile.timeout_ms))
        .bearer_auth(api_key)
        .json(&body)
        .send()
        .await
        .map_err(network_error)?;

    let status = response.status();
    if !status.is_success() {
        let value = response.json::<Value>().await.unwrap_or_else(|_| json!({}));
        return Err(http_error(status, &value));
    }

    let is_sse = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/event-stream"));

    let translated = if let Some(progress) = on_progress.filter(|_| is_sse) {
        read_sse_translation(response, progress).await?
    } else {
        let value: Value = response
            .json()
            .await
            .map_err(|err| invalid(err.to_string()))?;
        let content = value
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid("Qwen-MT response did not contain translated text"))?
            .to_owned();
        if let Some(progress) = on_progress {
            progress(&content);
        }
        content
    };

    Ok(TranslationResult {
        text: translated,
        source_language: source_language.map(str::to_owned),
        target_language: target_language.to_owned(),
        provider: profile.provider.clone(),
        model: Some(model.trim().to_owned()),
    })
}

async fn read_sse_translation(
    response: reqwest::Response,
    on_progress: &LlmProgress,
) -> Result<String, TranslationError> {
    let mut chunks = response.bytes_stream();
    let mut buffer = Vec::<u8>::new();
    let mut output = String::new();
    while let Some(chunk) = chunks.next().await {
        buffer.extend_from_slice(&chunk.map_err(network_error)?);
        while let Some(nl) = buffer.iter().position(|b| *b == b'\n') {
            let line = buffer.drain(..=nl).collect::<Vec<_>>();
            let line = String::from_utf8_lossy(&line);
            let trimmed = line.trim();
            if let Some(data) = trimmed.strip_prefix("data:").map(str::trim) {
                if data == "[DONE]" {
                    break;
                }
                if let Ok(value) = serde_json::from_str::<Value>(data) {
                    if let Some(err_msg) = value.pointer("/error/message").and_then(Value::as_str) {
                        return Err(error("translation.request_failed", err_msg, false));
                    }
                    if let Some(delta) = value
                        .pointer("/choices/0/delta/content")
                        .and_then(Value::as_str)
                        && !delta.is_empty()
                    {
                        output.push_str(delta);
                        on_progress(&output);
                    }
                }
            }
        }
    }
    let output = output.trim().to_owned();
    if output.is_empty() {
        return Err(invalid("Qwen-MT stream did not contain translated text"));
    }
    Ok(output)
}

pub(crate) fn map_qwen_mt_language(code: &str) -> &'static str {
    let normalized = code.trim().replace('_', "-").to_ascii_lowercase();
    match normalized.as_str() {
        "auto" | "" => "auto",
        "zh" | "zh-hans" | "zh-cn" | "zh-sg" => "Chinese",
        "zh-hant" | "zh-tw" | "zh-hk" | "zh-mo" => "Traditional Chinese",
        "yue" | "yue-hant" => "Cantonese",
        "en" | "en-us" | "en-gb" => "English",
        "ja" | "jp" => "Japanese",
        "ko" => "Korean",
        "fr" => "French",
        "es" => "Spanish",
        "de" => "German",
        "ru" => "Russian",
        "it" => "Italian",
        "pt" | "pt-br" | "pt-pt" => "Portuguese",
        "ar" => "Arabic",
        "th" => "Thai",
        "vi" => "Vietnamese",
        "id" => "Indonesian",
        "ms" => "Malay",
        "nl" => "Dutch",
        "pl" => "Polish",
        "tr" => "Turkish",
        "hi" => "Hindi",
        "cs" => "Czech",
        "da" => "Danish",
        "fi" => "Finnish",
        "el" => "Greek",
        "he" => "Hebrew",
        "hu" => "Hungarian",
        "nb" | "no" => "Norwegian",
        "ro" => "Romanian",
        "sv" => "Swedish",
        "uk" => "Ukrainian",
        "bg" => "Bulgarian",
        "fil" | "tl" => "Filipino",
        _ => "English",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_qwen_mt_model_names() {
        assert!(is_qwen_mt_model("qwen-mt-flash"));
        assert!(is_qwen_mt_model("qwen-mt-lite"));
        assert!(is_qwen_mt_model("qwen-mt-plus"));
        assert!(is_qwen_mt_model("QWEN-MT-TURBO"));
        assert!(!is_qwen_mt_model("qwen3.6-flash"));
        assert!(!is_qwen_mt_model("hy-mt2-lite"));
    }

    #[test]
    fn maps_vrcs_language_tags_to_dashscope_names() {
        assert_eq!(map_qwen_mt_language("zh-Hans"), "Chinese");
        assert_eq!(map_qwen_mt_language("zh-Hant"), "Traditional Chinese");
        assert_eq!(map_qwen_mt_language("en"), "English");
        assert_eq!(map_qwen_mt_language("ja"), "Japanese");
        assert_eq!(map_qwen_mt_language("auto"), "auto");
    }
}
