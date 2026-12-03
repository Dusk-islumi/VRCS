//! VRCS-mod runtime bundle attached to `CaptureRuntime` as a single field.

use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::{Mutex as AsyncMutex, watch};

use crate::mod_ext::game_ocr::GameSubtitleOcrController;
use crate::mod_ext::local_engine::LocalEngineRuntime;
use crate::mod_ext::pipeline::PlayerVoiceActivityGate;
use crate::pipeline::TranscriptionPipeline;
use crate::smart_turn::SmartTurnRuntime;
use crate::vad::{VadPreparer, VadRuntimeState};

pub(crate) struct ModCaptureRuntime {
    pub(crate) local_engine: Arc<LocalEngineRuntime>,
    pub(crate) game_ocr: Arc<GameSubtitleOcrController>,
    pub(crate) world_audio_pipeline: AsyncMutex<TranscriptionPipeline>,
    pub(crate) player_voice_gate: Arc<PlayerVoiceActivityGate>,
}

impl ModCaptureRuntime {
    pub(crate) fn new(
        local_engine: Arc<LocalEngineRuntime>,
        vad_model_path: PathBuf,
        vad_runtime: VadRuntimeState,
        vad_preparer: VadPreparer,
        smart_turn_runtime: SmartTurnRuntime,
        shutdown: watch::Receiver<bool>,
    ) -> Arc<Self> {
        Arc::new(Self {
            local_engine,
            game_ocr: GameSubtitleOcrController::new(),
            world_audio_pipeline: AsyncMutex::new(TranscriptionPipeline::new(
                crate::audio::CaptureSource::Speaker,
                "speaker",
                vad_model_path,
                vad_runtime,
                vad_preparer,
                smart_turn_runtime,
                shutdown,
            )),
            player_voice_gate: Arc::new(PlayerVoiceActivityGate::default()),
        })
    }

    pub(crate) async fn shutdown(&self) {
        self.game_ocr.stop().await;
        self.local_engine.stop().await;
    }

    pub(crate) async fn on_model_dir_changed(&self, dir: PathBuf) {
        self.local_engine.set_models_dir(dir);
        self.local_engine.stop().await;
    }
}
