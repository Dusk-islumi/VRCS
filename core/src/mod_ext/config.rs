//! VRCS-mod configuration types and constants kept outside `core/src/config/`.

use serde::{Deserialize, Serialize};

pub const LOCAL_STREAMING_BACKEND: &str = "local_streaming_asr";

pub const LOCAL_STREAMING_ENGINES: &[&str] = &[
    "sensevoice_small",
    "funasr_nano",
    "parakeet_tdt_en",
    "parakeet_tdt_v3_eu",
    "moonshine_v2_medium",
    "moonshine_v2_small_en",
    "moonshine_v2_small_ja",
];

pub fn is_supported_local_streaming_engine(engine: &str) -> bool {
    LOCAL_STREAMING_ENGINES.contains(&engine)
}

pub fn is_managed_local_asr(backend: &str) -> bool {
    backend == crate::config::QWEN_MANAGED_BACKEND || backend == LOCAL_STREAMING_BACKEND
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalStreamingAsrConfig {
    #[serde(default = "default_local_streaming_engine")]
    pub engine: String,
    #[serde(default = "default_local_streaming_threads")]
    pub threads: u32,
}

fn default_local_streaming_engine() -> String {
    "sensevoice_small".into()
}

fn default_local_streaming_threads() -> u32 {
    6
}

impl Default for LocalStreamingAsrConfig {
    fn default() -> Self {
        Self {
            engine: default_local_streaming_engine(),
            threads: default_local_streaming_threads(),
        }
    }
}
