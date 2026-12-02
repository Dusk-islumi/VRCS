//! Local streaming ASR branches extracted from `core/src/asr/question.rs`.

use std::time::Duration;

use crate::asr::{CloudEvent, share_audio};

use super::LocalStreamingSession;

const MIN_SPEECH_POWER: f64 = 1e-8;

pub(crate) async fn recognize_live(
    local: &mut LocalStreamingSession,
    mut reader: crate::vision::QuestionAudioReader,
    mut on_event: impl FnMut(&CloudEvent),
) -> Result<Vec<CloudEvent>, String> {
    let mut power_sum = 0.0_f64;
    let mut sample_count = 0usize;
    while let Some(chunk) = reader.next().await? {
        for &sample in chunk.iter() {
            if !sample.is_finite() {
                return Err("Question audio contains non-finite samples".into());
            }
            power_sum += f64::from(sample).powi(2);
        }
        sample_count += chunk.len();
        local.send(share_audio(chunk)).await?;
    }
    if sample_count == 0 {
        return Err("Question audio is empty".into());
    }
    if power_sum / sample_count as f64 <= MIN_SPEECH_POWER {
        return Err("Question audio is silent".into());
    }
    local.commit(true).await?;
    let mut events = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(5), local.recv()).await {
            Ok(Some(event)) => {
                on_event(&event);
                let done = matches!(
                    event,
                    CloudEvent::Final { .. } | CloudEvent::Failed { .. }
                );
                events.push(event);
                if done {
                    break;
                }
            }
            _ => break,
        }
    }
    Ok(events)
}

#[cfg(test)]
pub(crate) async fn recognize_batch(
    local: &mut LocalStreamingSession,
    samples: crate::asr::SharedAudio,
) -> Result<Vec<CloudEvent>, String> {
    local.send(samples).await?;
    local.commit(true).await?;
    let mut events = Vec::new();
    while let Some(event) = local.recv().await {
        let done = matches!(
            event,
            CloudEvent::Final { .. } | CloudEvent::Failed { .. }
        );
        events.push(event);
        if done {
            break;
        }
    }
    Ok(events)
}
