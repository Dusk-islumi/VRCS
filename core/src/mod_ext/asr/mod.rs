//! Local streaming ASR session and question-mode helpers kept outside `core/src/asr/`.

pub(crate) mod local_streaming;
pub(crate) mod question;

use std::sync::Arc;

use crate::asr::CloudRecognitionSession;
use crate::config::AsrConfig;
use crate::mod_ext::local_engine::LocalEngineRuntime;

pub(crate) use local_streaming::LocalStreamingSession;

pub(crate) async fn spawn_local_streaming_session(
    config: AsrConfig,
    runtime: Arc<LocalEngineRuntime>,
) -> Result<CloudRecognitionSession, String> {
    LocalStreamingSession::spawn(config, runtime)
        .await
        .map(CloudRecognitionSession::LocalStream)
}
