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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::config::{AppConfig, SCHEMA_VERSION, load_config};

    use super::LOCAL_STREAMING_BACKEND;

    #[test]
    fn migrates_legacy_mod_v46_config_to_v50_preserving_local_streaming_and_hybrid_draft() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");

        // Build from current defaults, then downgrade JSON to realistic legacy mod v46 shape
        let mut raw = serde_json::to_value(AppConfig::default()).unwrap();
        raw["schema_version"] = json!(46);
        raw["storage"]["model_download_source"] = json!("modelscope");
        let asr = raw["asr"].as_object_mut().unwrap();
        asr.remove("speaker_languages");
        asr.remove("microphone_languages");
        asr.insert("backend".into(), json!(LOCAL_STREAMING_BACKEND));
        asr.insert("language".into(), json!("ja"));
        asr.insert(
            "local_streaming".into(),
            json!({
                "engine": "sensevoice_small",
                "threads": 4
            }),
        );
        raw["translation"]["opus_hybrid_draft"] = json!(true);

        std::fs::write(&path, serde_json::to_string_pretty(&raw).unwrap()).unwrap();

        let upgraded = load_config(&path).expect("v46 mod config should migrate cleanly to v50");
        assert_eq!(upgraded.schema_version, SCHEMA_VERSION);
        assert_eq!(upgraded.asr.backend, LOCAL_STREAMING_BACKEND);
        assert_eq!(upgraded.asr.speaker_languages, vec!["ja"]);
        assert_eq!(upgraded.asr.microphone_languages, vec!["ja"]);
        assert_eq!(upgraded.asr.local_streaming.engine, "sensevoice_small");
        assert_eq!(upgraded.asr.local_streaming.threads, 4);
        assert!(upgraded.translation.opus_hybrid_draft);
        assert!(dir.path().join("config.v46.backup.json").is_file());

        // Reloading the persisted v50 file remains lossless
        let reloaded = load_config(&path).expect("migrated v50 config should reload cleanly");
        assert_eq!(reloaded.asr.speaker_languages, vec!["ja"]);
        assert_eq!(reloaded.asr.microphone_languages, vec!["ja"]);
        assert_eq!(reloaded.asr.local_streaming.engine, "sensevoice_small");
        assert_eq!(reloaded.asr.local_streaming.threads, 4);
        assert!(reloaded.translation.opus_hybrid_draft);
    }
}
