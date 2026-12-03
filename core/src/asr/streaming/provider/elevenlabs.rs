use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderValue, Request};

use crate::config::{ApiProfile, AsrConfig};
use crate::providers::{self, SERVICE_ELEVENLABS_REALTIME};

use super::{
    CloudEvent, InitializationEvent, NormalizationState, append_pcm16_base64, event_language,
    service_settings,
};

const DEFAULT_HTTP_BASE_URL: &str = "https://api.elevenlabs.io/v1";

fn ws_base_url(profile: &ApiProfile) -> String {
    let raw = providers::effective_base_url(profile)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_HTTP_BASE_URL.to_owned());
    let trimmed = raw.trim().trim_end_matches('/');
    if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if trimmed.starts_with("wss://") || trimmed.starts_with("ws://") {
        trimmed.to_owned()
    } else {
        format!("wss://{trimmed}")
    }
}

fn elevenlabs_language_code(configured: &str) -> Option<&str> {
    let normalized = configured.trim();
    if normalized.is_empty() || normalized.eq_ignore_ascii_case("auto") {
        return None;
    }
    Some(match normalized {
        "zh-Hans" | "zh-Hant" => "zh",
        other => other,
    })
}

/// Build an ultra-low-latency ElevenLabs Scribe Realtime WebSocket request.
///
/// Latency & stability optimizations:
/// 1. Uses `commit_strategy=manual` paired with VRCS local Silero ONNX VAD (`LocalCommit`),
///    avoiding ElevenLabs server-VAD stalling up to its 36s hard limit when game/video background
///    audio is present.
/// 2. Passes `language_code` when a fixed language is selected (saves ~180ms on first partial).
/// 3. Streams native 16kHz PCM16 in 80ms frames (1,280 samples) with zero resampling overhead.
pub(super) fn build_request(
    config: &AsrConfig,
    profile: &ApiProfile,
    _silence_seconds: f64,
    key: &str,
) -> Result<Request<()>, String> {
    let settings = service_settings(config, SERVICE_ELEVENLABS_REALTIME)?;
    let model = if settings.model.trim().is_empty() {
        "scribe_v3_live"
    } else {
        settings.model.trim()
    };
    let base = ws_base_url(profile);
    let mut url = format!(
        "{base}/speech-to-text/realtime?model_id={model}&audio_format=pcm_16000&commit_strategy=manual"
    );
    if let Some(lang) = elevenlabs_language_code(config.primary_language().unwrap_or("auto")) {
        url.push_str("&language_code=");
        url.push_str(lang);
    }

    let mut request = url
        .into_client_request()
        .map_err(|error| format!("Invalid ElevenLabs recognition URL: {error}"))?;
    request.headers_mut().insert(
        "xi-api-key",
        HeaderValue::from_str(key)
            .map_err(|_| "ElevenLabs API key contains invalid characters".to_string())?,
    );
    Ok(request)
}

pub(super) fn initialization_event(value: &Value) -> InitializationEvent {
    let kind = value
        .get("message_type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if kind == "session_started" {
        return InitializationEvent::Ready;
    }
    if kind.contains("error") {
        let detail = value
            .get("error")
            .or_else(|| value.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("ElevenLabs realtime recognition initialization failed");
        return InitializationEvent::Failed(detail.to_owned());
    }
    InitializationEvent::Pending
}

pub(super) fn normalize_event(
    config: &AsrConfig,
    value: &Value,
    state: &mut NormalizationState,
) -> Result<Option<CloudEvent>, String> {
    let kind = value
        .get("message_type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if kind == "session_started" || kind == "commit_throttled" {
        return Ok(None);
    }
    if kind.contains("error") {
        let detail = value
            .get("error")
            .or_else(|| value.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("ElevenLabs realtime recognition failed");
        let utterance_id = state.fail(value);
        return Ok(Some(CloudEvent::Failed {
            reset_session: utterance_id.is_none(),
            utterance_id,
            code: "asr.cloud_error".into(),
            detail: detail.to_owned(),
        }));
    }

    let text = value
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if text.is_empty() {
        return Ok(None);
    }
    let language = value
        .get("language_code")
        .and_then(Value::as_str)
        .filter(|code| !code.is_empty())
        .map(str::to_owned)
        .or_else(|| event_language(config, value));

    if kind == "partial_transcript" {
        let id = state.snapshot_id(value);
        state.remember_snapshot(&id);
        return Ok(Some(CloudEvent::Partial {
            utterance_id: id,
            text: text.to_owned(),
            language,
        }));
    }

    if kind == "committed_transcript" || kind == "committed_transcript_with_timestamps" {
        let id = state.final_id(value);
        state.complete(&id);
        return Ok(Some(CloudEvent::Final {
            utterance_id: id,
            text: text.to_owned(),
            language,
        }));
    }

    Ok(None)
}

pub(super) fn audio_message(samples: &[f32]) -> Message {
    let b64_len = (samples.len() * 2).div_ceil(3) * 4;
    let mut out = String::with_capacity(96 + b64_len);
    out.push_str("{\"message_type\":\"input_audio_chunk\",\"audio_base_64\":\"");
    append_pcm16_base64(samples, &mut out);
    out.push_str("\",\"commit\":false,\"sample_rate\":16000}");
    Message::Text(out.into())
}

pub(super) fn commit_message() -> Message {
    Message::Text(
        json!({
            "message_type": "input_audio_chunk",
            "audio_base_64": "",
            "commit": true,
            "sample_rate": 16000
        })
        .to_string()
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::ELEVENLABS_PROVIDER;

    #[test]
    fn builds_low_latency_elevenlabs_request_with_xi_api_key() {
        let mut config = AsrConfig::default();
        config.preferred_languages = vec!["en".into()];
        let profile = ApiProfile {
            provider: ELEVENLABS_PROVIDER.into(),
            base_url: Some("https://api.elevenlabs.io/v1".into()),
            ..ApiProfile::default()
        };
        let req = build_request(&config, &profile, 0.4, "sk_test_123").unwrap();
        let uri = req.uri().to_string();
        assert!(uri.starts_with("wss://api.elevenlabs.io/v1/speech-to-text/realtime?"));
        assert!(uri.contains("model_id=scribe_v3_live"));
        assert!(uri.contains("commit_strategy=manual"));
        assert!(uri.contains("language_code=en"));
        assert_eq!(req.headers().get("xi-api-key").unwrap(), "sk_test_123");
    }

    #[test]
    fn normalizes_partial_and_committed_transcripts() {
        let config = AsrConfig::default();
        let mut state = NormalizationState::default();
        assert!(matches!(
            initialization_event(&json!({"message_type": "session_started", "session_id": "abc"})),
            InitializationEvent::Ready
        ));
        let partial = normalize_event(
            &config,
            &json!({"message_type": "partial_transcript", "text": "Hey guys"}),
            &mut state,
        )
        .unwrap()
        .unwrap();
        let uid = match partial {
            CloudEvent::Partial {
                utterance_id, text, ..
            } => {
                assert_eq!(text, "Hey guys");
                utterance_id
            }
            other => panic!("expected partial, got {other:?}"),
        };
        let final_ev = normalize_event(
            &config,
            &json!({
                "message_type": "committed_transcript",
                "text": "Hey guys, welcome!",
                "language_code": "en"
            }),
            &mut state,
        )
        .unwrap()
        .unwrap();
        match final_ev {
            CloudEvent::Final {
                utterance_id,
                text,
                language,
            } => {
                assert_eq!(utterance_id, uid);
                assert_eq!(text, "Hey guys, welcome!");
                assert_eq!(language.as_deref(), Some("en"));
            }
            other => panic!("expected final, got {other:?}"),
        }
    }
}
