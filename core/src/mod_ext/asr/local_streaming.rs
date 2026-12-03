//! Local real-time streaming ASR session backed by `LocalEngineRuntime`
//! (SenseVoice-Small, Fun-ASR-Nano-2512, Parakeet-TDT-0.6B-v2, Moonshine v2 Medium/Small).

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

use crate::asr::{CloudEvent, SegmentationMode, SharedAudio};
use crate::config::AsrConfig;
use crate::mod_ext::local_engine::LocalEngineRuntime;

enum LocalAsrCommand {
    Audio(SharedAudio),
    Commit,
    Reset,
}

pub struct LocalStreamingSession {
    commands: mpsc::Sender<LocalAsrCommand>,
    events: mpsc::Receiver<CloudEvent>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl LocalStreamingSession {
    pub(crate) async fn spawn(
        config: AsrConfig,
        runtime: Arc<LocalEngineRuntime>,
    ) -> Result<Self, String> {
        let ep = runtime.ensure_started().await?;
        let engine = config.local_streaming.engine.trim().to_owned();
        let language =
            effective_local_language(&engine, config.primary_language().unwrap_or("auto"));
        let url = format!(
            "{}/ws/asr?engine={}&language={}&token={}",
            ep.ws_base_url, engine, language, ep.token
        );

        let (mut ws, _) = tokio::time::timeout(
            Duration::from_secs(15),
            tokio_tungstenite::connect_async(&url),
        )
        .await
        .map_err(|_| "Timed out connecting to local streaming ASR engine".to_string())?
        .map_err(|error| format!("Failed to connect to local streaming ASR engine: {error}"))?;

        // Wait for worker "ready" handshake (cold load of larger ONNX models can take ~15s)
        let ready = tokio::time::timeout(Duration::from_secs(120), async {
            while let Some(msg) = ws.next().await {
                let msg = msg.map_err(|error| format!("Local ASR handshake error: {error}"))?;
                if let Message::Text(text) = msg {
                    let val: Value = serde_json::from_str(&text)
                        .map_err(|error| format!("Invalid local ASR handshake JSON: {error}"))?;
                    match val.get("type").and_then(Value::as_str) {
                        Some("ready") => return Ok(()),
                        Some("error") => {
                            let detail = val
                                .get("detail")
                                .and_then(Value::as_str)
                                .unwrap_or("Local ASR model load failed");
                            return Err(detail.to_string());
                        }
                        _ => {}
                    }
                } else if matches!(msg, Message::Close(_)) {
                    return Err("Local ASR worker closed before becoming ready".into());
                }
            }
            Err("Local ASR worker exited before becoming ready".into())
        })
        .await
        .map_err(|_| "Timed out loading local ASR model".to_string())?;
        ready?;

        let (cmd_tx, mut cmd_rx) = mpsc::channel::<LocalAsrCommand>(256);
        let (event_tx, event_rx) = mpsc::channel::<CloudEvent>(128);
        let (stop_tx, mut stop_rx) = watch::channel(false);

        let task = tokio::spawn(async move {
            let (mut sink, mut stream) = ws.split();
            loop {
                tokio::select! {
                    changed = stop_rx.changed() => {
                        let _ = changed;
                        if *stop_rx.borrow() {
                            let _ = sink.send(Message::Text(json!({"type": "commit"}).to_string().into())).await;
                            // Wait briefly for final flush then close
                            let flush_deadline = tokio::time::Instant::now() + Duration::from_millis(800);
                            while tokio::time::Instant::now() < flush_deadline {
                                match tokio::time::timeout(Duration::from_millis(200), stream.next()).await {
                                    Ok(Some(Ok(Message::Text(text)))) => {
                                        if let Some(ev) = parse_worker_event(&text) {
                                            let is_final = matches!(ev, CloudEvent::Final { .. });
                                            let _ = event_tx.send(ev).await;
                                            if is_final {
                                                break;
                                            }
                                        }
                                    }
                                    _ => break,
                                }
                            }
                            let _ = sink.close().await;
                            break;
                        }
                    }
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(LocalAsrCommand::Audio(samples)) => {
                                let mut bytes = Vec::with_capacity(samples.len() * 4);
                                for sample in samples.iter() {
                                    bytes.extend_from_slice(&sample.to_le_bytes());
                                }
                                if let Err(error) = sink.send(Message::Binary(bytes.into())).await {
                                    let _ = event_tx.send(CloudEvent::Failed {
                                        utterance_id: None,
                                        reset_session: true,
                                        code: "asr.local_stream_disconnected".into(),
                                        detail: format!("Local ASR send failed: {error}"),
                                    }).await;
                                    break;
                                }
                            }
                            Some(LocalAsrCommand::Commit) => {
                                if let Err(error) = sink
                                    .send(Message::Text(json!({"type": "commit"}).to_string().into()))
                                    .await
                                {
                                    let _ = event_tx.send(CloudEvent::Failed {
                                        utterance_id: None,
                                        reset_session: true,
                                        code: "asr.local_stream_disconnected".into(),
                                        detail: format!("Local ASR commit failed: {error}"),
                                    }).await;
                                    break;
                                }
                            }
                            Some(LocalAsrCommand::Reset) => {
                                let _ = sink
                                    .send(Message::Text(json!({"type": "reset"}).to_string().into()))
                                    .await;
                            }
                            None => {
                                let _ = sink.close().await;
                                break;
                            }
                        }
                    }
                    incoming = stream.next() => {
                        match incoming {
                            Some(Ok(Message::Text(text))) => {
                                if let Some(ev) = parse_worker_event(&text)
                                    && event_tx.send(ev).await.is_err()
                                {
                                    break;
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => {
                                break;
                            }
                            Some(Err(error)) => {
                                let _ = event_tx.send(CloudEvent::Failed {
                                    utterance_id: None,
                                    reset_session: true,
                                    code: "asr.local_stream_disconnected".into(),
                                    detail: format!("Local ASR socket error: {error}"),
                                }).await;
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }
        });

        Ok(Self {
            commands: cmd_tx,
            events: event_rx,
            stop: stop_tx,
            task,
        })
    }

    pub async fn send(&self, samples: SharedAudio) -> Result<(), String> {
        self.commands
            .send(LocalAsrCommand::Audio(samples))
            .await
            .map_err(|_| "Local streaming ASR session is closed".to_string())
    }

    pub async fn commit(&self, valid_segment: bool) -> Result<(), String> {
        let cmd = if valid_segment {
            LocalAsrCommand::Commit
        } else {
            LocalAsrCommand::Reset
        };
        self.commands
            .send(cmd)
            .await
            .map_err(|_| "Local streaming ASR session is closed".to_string())
    }

    pub fn segmentation_mode(&self) -> SegmentationMode {
        SegmentationMode::LocalCommit
    }

    pub async fn recv(&mut self) -> Option<CloudEvent> {
        self.events.recv().await
    }

    pub(crate) fn cancel(&self) {
        let _ = self.stop.send(true);
    }

    pub async fn stop(self) {
        let _ = self.stop.send(true);
        drop(self.commands);
        let _ = self.task.await;
    }

    pub async fn stop_and_drain(mut self) -> Vec<CloudEvent> {
        let _ = self.stop.send(true);
        drop(self.commands);
        let _ = self.task.await;
        let mut drained = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            drained.push(event);
        }
        drained
    }
}

pub(crate) fn effective_local_language(engine: &str, configured: &str) -> String {
    match engine {
        "parakeet_tdt_en" | "moonshine_v2_small_en" => "en".into(),
        "parakeet_tdt_v3_eu" => "auto".into(),
        "moonshine_v2_small_ja" => "ja".into(),
        "moonshine_v2_medium" => match configured {
            "ja" => "ja".into(),
            "zh" => "zh".into(),
            _ => "en".into(),
        },
        _ => {
            if configured.trim().is_empty() {
                "auto".into()
            } else {
                configured.trim().to_owned()
            }
        }
    }
}

fn parse_worker_event(text: &str) -> Option<CloudEvent> {
    let val: Value = serde_json::from_str(text).ok()?;
    let etype = val.get("type").and_then(Value::as_str)?;
    match etype {
        "partial" => {
            let utterance_id = val.get("utterance_id")?.as_str()?.to_owned();
            let content = val.get("text")?.as_str()?.to_owned();
            let language = val
                .get("language")
                .and_then(Value::as_str)
                .map(str::to_owned);
            Some(CloudEvent::Partial {
                utterance_id,
                text: content,
                language,
            })
        }
        "final" => {
            let utterance_id = val.get("utterance_id")?.as_str()?.to_owned();
            let content = val.get("text")?.as_str()?.to_owned();
            let language = val
                .get("language")
                .and_then(Value::as_str)
                .map(str::to_owned);
            Some(CloudEvent::Final {
                utterance_id,
                text: content,
                language,
            })
        }
        "echo_filtered" => {
            let utterance_id = val.get("utterance_id")?.as_str()?.to_owned();
            Some(CloudEvent::EchoFiltered { utterance_id })
        }
        "error" => {
            let detail = val
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("Local ASR worker error")
                .to_owned();
            Some(CloudEvent::Failed {
                utterance_id: None,
                reset_session: false,
                code: "asr.local_worker_failed".into(),
                detail,
            })
        }
        _ => None,
    }
}
