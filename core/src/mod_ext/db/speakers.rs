//! 本地声纹说话人档案 + VRChat/VRCX-0 场景记忆仓储。

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::config::{ManagedQwenConfig, RecognitionServiceSettings};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::mod_ext::config::{
    LOCAL_STREAMING_BACKEND, LocalStreamingAsrConfig, is_supported_local_streaming_engine,
};
use crate::models::{SpeakerIdentity, SubtitleTranslation, now_iso8601};

const SPEAKER_COLORS: [&str; 8] = [
    "#60a5fa", // sky blue
    "#34d399", // emerald
    "#f472b6", // pink
    "#fbbf24", // amber
    "#a78bfa", // violet
    "#fb7185", // rose
    "#2dd4bf", // teal
    "#fb923c", // orange
];

pub(crate) const DEFAULT_MATCH_THRESHOLD: f32 = 0.42;
pub(crate) const MIN_MATCH_THRESHOLD: f32 = 0.28;
pub(crate) const MAX_MATCH_THRESHOLD: f32 = 0.75;

pub(crate) const TIER_SAVED: &str = "saved";
pub(crate) const TIER_SAVED_NO_RELAY: &str = "saved_no_relay";
pub(crate) const TIER_PASSERBY: &str = "passerby";
pub(crate) const TIER_IGNORED_WORLD: &str = "ignored_world";

pub(crate) const DEFAULT_AUDIO_RETENTION_DAYS: i64 = 3;

pub(crate) fn is_saved_tier(tier: &str) -> bool {
    tier == TIER_SAVED || tier == TIER_SAVED_NO_RELAY
}

pub(crate) fn sanitize_speaker_tier(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "saved" => TIER_SAVED,
        "saved_no_relay" => TIER_SAVED_NO_RELAY,
        "ignored_world" => TIER_IGNORED_WORLD,
        _ => TIER_PASSERBY,
    }
}

pub(crate) fn sanitize_audio_retention_days(days: i64) -> i64 {
    if days <= 0 {
        0
    } else if days <= 1 {
        1
    } else if days <= 4 {
        3
    } else {
        7
    }
}

fn default_audio_retention_days() -> i64 {
    DEFAULT_AUDIO_RETENTION_DAYS
}

#[derive(Debug, Clone, Serialize)]
pub struct ConsolidateSpeakersReport {
    pub merged_count: usize,
    pub removed_empty_count: usize,
    pub remaining_count: usize,
    pub threshold_used: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneMember {
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default)]
    pub is_self: bool,
    #[serde(default)]
    pub is_friend: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MicrophoneAsrOverride {
    pub backend: String,
    #[serde(default)]
    pub active_profile_id: Option<String>,
    #[serde(default)]
    pub service_settings: BTreeMap<String, RecognitionServiceSettings>,
    #[serde(default)]
    pub managed_qwen: ManagedQwenConfig,
    #[serde(default)]
    pub local_streaming: LocalStreamingAsrConfig,
}

impl MicrophoneAsrOverride {
    pub(crate) fn sanitized(mut self) -> Self {
        if self.backend == LOCAL_STREAMING_BACKEND
            && (!is_supported_local_streaming_engine(&self.local_streaming.engine)
                || self.local_streaming.engine == "parakeet_tdt_v3_eu")
        {
            self.local_streaming.engine = "sensevoice_small".into();
        }
        self.local_streaming.threads = self.local_streaming.threads.clamp(1, 32);
        self
    }
}

fn default_true() -> bool {
    true
}

fn default_mic_asr_engine() -> String {
    "auto_chinese".to_owned()
}

pub(crate) fn sanitize_mic_asr_engine(raw: &str) -> String {
    match raw.trim() {
        "follow" => "follow",
        "funasr_nano" => "funasr_nano",
        "sensevoice_small" => "sensevoice_small",
        "moonshine_v2_medium" => "moonshine_v2_medium",
        _ => "auto_chinese",
    }
    .to_owned()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakerSettings {
    pub enabled: bool,
    pub match_threshold: f32,
    #[serde(default = "default_true")]
    pub save_audio_recordings: bool,
    #[serde(default = "default_audio_retention_days")]
    pub audio_retention_days: i64,
    #[serde(default = "default_true")]
    pub auto_new_conversation: bool,
    #[serde(default = "default_mic_asr_engine")]
    pub microphone_asr_engine: String,
    #[serde(default)]
    pub microphone_asr: Option<MicrophoneAsrOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microphone_asr_apply_error: Option<String>,
    #[serde(default = "default_true")]
    pub auto_generate_summary: bool,
}

impl Default for SpeakerSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            match_threshold: DEFAULT_MATCH_THRESHOLD,
            save_audio_recordings: true,
            audio_retention_days: DEFAULT_AUDIO_RETENTION_DAYS,
            auto_new_conversation: true,
            microphone_asr_engine: default_mic_asr_engine(),
            microphone_asr: None,
            microphone_asr_apply_error: None,
            auto_generate_summary: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeakerProfileSummary {
    pub id: String,
    pub display_name: String,
    pub vrchat_user_id: Option<String>,
    pub notes: String,
    pub color: String,
    pub tier: String,
    pub sample_count: i64,
    pub has_voiceprint: bool,
    pub utterance_count: i64,
    pub world_count: i64,
    pub last_world_name: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub last_seen_at: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SpeakerTierCounts {
    pub saved: usize,
    pub passerby: usize,
    pub ignored_world: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionMemberCandidate {
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    pub is_friend: bool,
    pub already_matched: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_profile_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubtitlePickerContext {
    pub subtitle_id: i64,
    pub conversation_id: String,
    pub current_source: String,
    pub world_name: Option<String>,
    pub current_profile: Option<SpeakerProfileSummary>,
    pub session_members: Vec<SessionMemberCandidate>,
    pub saved_profiles: Vec<SpeakerProfileSummary>,
}

#[derive(Debug, Clone)]
pub struct MarkWorldOutcome {
    pub affected_subtitle_ids: Vec<i64>,
    pub ignored_profile_id: Option<String>,
    pub identity: SpeakerIdentity,
    pub audio_path: Option<String>,
    pub world_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpeakerMatchResult {
    pub profile: SpeakerProfileSummary,
    pub confidence: f32,
    pub created: bool,
    pub matched_by: &'static str,
    pub identity: SpeakerIdentity,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SpeakerProfilePatch {
    pub display_name: Option<String>,
    /// 空字符串会清空已绑定的 VRChat User ID。
    pub vrchat_user_id: Option<String>,
    pub notes: Option<String>,
    pub color: Option<String>,
    /// 可选切换声纹层级：`saved`（熟人库）/ `passerby`（路人池）/ `ignored_world`（世界/视频屏蔽）。
    #[serde(default)]
    pub tier: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpeakerWorldStat {
    pub world_name: String,
    pub utterance_count: i64,
    pub last_seen_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpeakerCoPresentStat {
    pub display_name: String,
    pub user_id: Option<String>,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpeakerTimelineItem {
    pub subtitle_id: i64,
    pub conversation_id: String,
    pub conversation_title: Option<String>,
    pub text: String,
    pub language: Option<String>,
    pub source: String,
    pub created_at: String,
    pub speaker_profile_id: Option<String>,
    pub speaker_name: Option<String>,
    pub speaker_color: Option<String>,
    pub world_name: Option<String>,
    pub room_members: Vec<SceneMember>,
    pub has_audio: bool,
    pub audio_kept: bool,
    pub translations: Vec<SubtitleTranslation>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpeakerTimelineResponse {
    pub profile: SpeakerProfileSummary,
    pub worlds: Vec<SpeakerWorldStat>,
    pub co_present: Vec<SpeakerCoPresentStat>,
    pub items: Vec<SpeakerTimelineItem>,
    pub has_more: bool,
    pub next_before_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorldSummary {
    pub world_name: String,
    pub utterance_count: i64,
    pub speaker_count: i64,
    pub speakers: Vec<String>,
    pub last_seen_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorldTimelineResponse {
    pub world_name: String,
    pub items: Vec<SpeakerTimelineItem>,
    pub has_more: bool,
    pub next_before_id: Option<i64>,
}

struct RawProfile {
    id: String,
    display_name: String,
    vrchat_user_id: Option<String>,
    notes: String,
    tier: String,
    embedding: Option<Vec<f32>>,
    sample_count: i64,
    last_world_name: Option<String>,
    recent_seconds: Option<i64>,
}

pub(crate) fn l2_normalize(vec: &[f32]) -> Option<Vec<f32>> {
    if vec.is_empty() {
        return None;
    }
    let norm_sq: f64 = vec
        .iter()
        .map(|&v| {
            let v = if v.is_finite() { v as f64 } else { 0.0 };
            v * v
        })
        .sum();
    let norm = norm_sq.sqrt();
    if norm <= 1e-8 {
        return None;
    }
    Some(
        vec.iter()
            .map(|&v| {
                let v = if v.is_finite() { v as f64 } else { 0.0 };
                (v / norm) as f32
            })
            .collect(),
    )
}

pub(crate) fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return -1.0;
    }
    let dot: f64 = a
        .iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x as f64) * (y as f64))
        .sum();
    dot.clamp(-1.0, 1.0) as f32
}

fn encode_embedding(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for &v in vec {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
}

fn decode_embedding(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4);
    for chunk in bytes.chunks_exact(4) {
        out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    l2_normalize(&out)
}

fn blend_centroid(existing: &[f32], sample_count: i64, incoming: &[f32]) -> Vec<f32> {
    if existing.len() != incoming.len() {
        return l2_normalize(incoming).unwrap_or_else(|| incoming.to_vec());
    }
    let effective_count = sample_count.clamp(1, 20) as f32;
    let alpha = 1.0 / (effective_count + 1.0);
    let keep = 1.0 - alpha;
    let blended: Vec<f32> = existing
        .iter()
        .zip(incoming.iter())
        .map(|(&e, &n)| e * keep + n * alpha)
        .collect();
    l2_normalize(&blended).unwrap_or(blended)
}

fn merge_centroids(
    a: Option<&[f32]>,
    count_a: i64,
    b: Option<&[f32]>,
    count_b: i64,
) -> Option<Vec<f32>> {
    match (a, b) {
        (Some(va), Some(vb)) if va.len() == vb.len() => {
            let wa = count_a.max(1) as f32;
            let wb = count_b.max(1) as f32;
            let total = wa + wb;
            let combined: Vec<f32> = va
                .iter()
                .zip(vb.iter())
                .map(|(&x, &y)| (x * wa + y * wb) / total)
                .collect();
            l2_normalize(&combined)
        }
        (Some(va), _) => l2_normalize(va),
        (_, Some(vb)) => l2_normalize(vb),
        (None, None) => None,
    }
}

fn is_auto_generated_name(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.starts_with("发言人 #")
        || trimmed.starts_with("路人 #")
        || trimmed.starts_with("Speaker #")
}

fn clean_opt_text(value: Option<&str>, max_chars: usize) -> Option<String> {
    value.and_then(|raw| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.chars().take(max_chars).collect())
        }
    })
}

fn wire_vrchat_user_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() != 40 {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    if &bytes[..4] != b"usr_" {
        return None;
    }
    for (idx, &b) in bytes[4..].iter().enumerate() {
        let is_dash = matches!(idx, 8 | 13 | 18 | 23);
        if is_dash {
            if b != b'-' {
                return None;
            }
        } else if !b.is_ascii_hexdigit() {
            return None;
        }
    }
    Some(lower)
}

fn normalize_vrchat_user_id(value: Option<&str>) -> Option<String> {
    let cleaned = clean_opt_text(value, 128)?;
    Some(wire_vrchat_user_id(&cleaned).unwrap_or(cleaned))
}

fn identity_for_profile(
    id: &str,
    display_name: &str,
    vrchat_user_id: Option<&str>,
    ordinal: u64,
) -> SpeakerIdentity {
    SpeakerIdentity {
        id: id.to_owned(),
        index: ordinal,
        display_name: Some(display_name.to_owned()),
        user_id: vrchat_user_id.and_then(wire_vrchat_user_id),
    }
}

fn parse_room_members(raw: Option<String>) -> Vec<SceneMember> {
    raw.and_then(|json| serde_json::from_str::<Vec<SceneMember>>(&json).ok())
        .unwrap_or_default()
}

#[derive(Debug, Clone, Serialize)]
pub struct ConversationAudioSpeaker {
    pub key: String,
    pub profile_id: Option<String>,
    pub display_name: String,
    pub color: String,
    pub tier: Option<String>,
    pub is_self: bool,
    pub clip_count: usize,
    pub utterance_count: usize,
    pub has_voiceprint: bool,
    pub sample_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConversationAudioSummary {
    pub conversation_id: String,
    pub conversation_title: String,
    pub total_clips: usize,
    pub speakers: Vec<ConversationAudioSpeaker>,
}

pub(crate) fn encode_pcm16_wav_bytes(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let byte_rate = sample_rate.saturating_mul(2);
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &sample in samples {
        let clamped = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        wav.extend_from_slice(&clamped.to_le_bytes());
    }
    wav
}

/// 读取本地保存的加密 `.vrcsa`（或旧版明文 PCM16 WAV）录音为单声道 f32 采样与采样率。
pub(crate) fn read_wav_pcm_f32(path: &std::path::Path) -> std::io::Result<(Vec<f32>, u32)> {
    let bytes = super::audio_vault::read_decrypted_wav_bytes(None, path)?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Not a valid RIFF/WAVE file",
        ));
    }
    let mut pos = 12usize;
    let mut channels = 1u16;
    let mut sample_rate = 16_000u32;
    let mut bits_per_sample = 16u16;
    let mut audio_format = 1u16;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let data_start = pos + 8;
        let data_end = data_start.saturating_add(chunk_size).min(bytes.len());
        if chunk_id == b"fmt " && data_end - data_start >= 16 {
            audio_format = u16::from_le_bytes([bytes[data_start], bytes[data_start + 1]]);
            channels = u16::from_le_bytes([bytes[data_start + 2], bytes[data_start + 3]]).max(1);
            sample_rate = u32::from_le_bytes([
                bytes[data_start + 4],
                bytes[data_start + 5],
                bytes[data_start + 6],
                bytes[data_start + 7],
            ])
            .max(1);
            bits_per_sample = u16::from_le_bytes([bytes[data_start + 14], bytes[data_start + 15]]);
        } else if chunk_id == b"data" {
            data_slice = Some(&bytes[data_start..data_end]);
            break;
        }
        pos = data_start.saturating_add(chunk_size + (chunk_size % 2));
    }

    let raw = data_slice.ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "WAV missing data chunk")
    })?;
    if audio_format != 1 || bits_per_sample != 16 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Only PCM16 WAV recordings are supported",
        ));
    }
    let ch = channels as usize;
    let frame_bytes = ch * 2;
    let frame_count = raw.len() / frame_bytes;
    let mut samples = Vec::with_capacity(frame_count);
    for i in 0..frame_count {
        let base = i * frame_bytes;
        let mut acc = 0.0f32;
        for c in 0..ch {
            let off = base + c * 2;
            let v = i16::from_le_bytes([raw[off], raw[off + 1]]);
            acc += v as f32 / 32768.0;
        }
        samples.push(acc / ch as f32);
    }
    Ok((samples, sample_rate))
}

#[cfg(test)]
fn linear_resample(samples: &[f32], src_sr: u32, dst_sr: u32) -> Vec<f32> {
    if samples.is_empty() || src_sr == dst_sr || src_sr == 0 || dst_sr == 0 {
        return samples.to_vec();
    }
    let out_len = ((samples.len() as u64 * dst_sr as u64) / src_sr as u64).max(1) as usize;
    let mut out = Vec::with_capacity(out_len);
    let ratio = src_sr as f64 / dst_sr as f64;
    for i in 0..out_len {
        let src_pos = i as f64 * ratio;
        let idx = (src_pos.floor() as usize).min(samples.len() - 1);
        let next = (idx + 1).min(samples.len() - 1);
        let frac = (src_pos - idx as f64) as f32;
        out.push(samples[idx] * (1.0 - frac) + samples[next] * frac);
    }
    out
}

/// 仅用于测试验证多段音频解码拼接（生产环境已出于隐私移除录音导出）。
#[cfg(test)]
pub(crate) fn stitch_wav_files(
    paths: &[std::path::PathBuf],
    target_sr: u32,
    gap_ms: u32,
) -> std::io::Result<Vec<u8>> {
    let sr = target_sr.max(8_000);
    let gap_samples = ((sr as u64 * gap_ms.min(2_000) as u64) / 1000) as usize;
    let mut merged: Vec<f32> = Vec::new();
    let mut included = 0usize;

    for path in paths {
        let Ok((samples, file_sr)) = read_wav_pcm_f32(path) else {
            continue;
        };
        if samples.is_empty() {
            continue;
        }
        if included > 0 && gap_samples > 0 {
            merged.resize(merged.len() + gap_samples, 0.0);
        }
        if file_sr == sr {
            merged.extend_from_slice(&samples);
        } else {
            merged.extend_from_slice(&linear_resample(&samples, file_sr, sr));
        }
        included += 1;
    }

    if merged.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "No playable audio recordings found to export",
        ));
    }
    Ok(encode_pcm16_wav_bytes(&merged, sr))
}

/// 将短时缓存的原声以本机 ChaCha20-Poly1305 轻量加密为 `.vrcsa` 存入本地目录（仅软件内回听与声纹校准，到期自动删除）。
pub(crate) fn save_utterance_wav(
    recordings_dir: &std::path::Path,
    conversation_id: &str,
    subtitle_id: i64,
    samples: &[f32],
    sample_rate: u32,
) -> std::io::Result<String> {
    if samples.is_empty() || sample_rate == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "empty audio",
        ));
    }
    let safe_conv: String = conversation_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir = recordings_dir.join(&safe_conv);
    std::fs::create_dir_all(&dir)?;
    let filename = format!("utt_{subtitle_id}.vrcsa");
    let full_path = dir.join(&filename);
    let wav = encode_pcm16_wav_bytes(samples, sample_rate);
    let sealed = super::audio_vault::seal_audio_bytes(recordings_dir, &wav)?;
    std::fs::write(&full_path, sealed)?;
    Ok(format!("{safe_conv}/{filename}"))
}

impl Database {
    pub fn speaker_settings(&self) -> AppResult<SpeakerSettings> {
        let row = self
            .conn()
            .query_row(
                "SELECT enabled, match_threshold, save_audio_recordings, auto_new_conversation,
                        microphone_asr_engine, auto_generate_summary, microphone_asr_json,
                        audio_retention_days
                 FROM speaker_settings WHERE singleton = 1",
                [],
                |row| {
                    let raw_mic: String = row.get(4)?;
                    let raw_override: Option<String> = row.get(6)?;
                    let raw_days: i64 = row.get(7)?;
                    let retention_days = sanitize_audio_retention_days(raw_days);
                    Ok(SpeakerSettings {
                        enabled: row.get::<_, i64>(0)? != 0,
                        match_threshold: (row.get::<_, f64>(1)? as f32)
                            .clamp(MIN_MATCH_THRESHOLD, MAX_MATCH_THRESHOLD),
                        save_audio_recordings: retention_days > 0,
                        audio_retention_days: retention_days,
                        auto_new_conversation: row.get::<_, i64>(3)? != 0,
                        microphone_asr_engine: sanitize_mic_asr_engine(&raw_mic),
                        microphone_asr: raw_override
                            .and_then(|json| serde_json::from_str::<MicrophoneAsrOverride>(&json).ok())
                            .map(MicrophoneAsrOverride::sanitized),
                        microphone_asr_apply_error: None,
                        auto_generate_summary: row.get::<_, i64>(5)? != 0,
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or_default())
    }

    pub fn update_speaker_settings(&self, settings: SpeakerSettings) -> AppResult<SpeakerSettings> {
        let prev = self.speaker_settings().unwrap_or_default();
        let incoming_days = sanitize_audio_retention_days(settings.audio_retention_days);
        let effective_days = if incoming_days != prev.audio_retention_days {
            incoming_days
        } else if settings.save_audio_recordings != prev.save_audio_recordings {
            if settings.save_audio_recordings {
                if prev.audio_retention_days > 0 {
                    prev.audio_retention_days
                } else {
                    DEFAULT_AUDIO_RETENTION_DAYS
                }
            } else {
                0
            }
        } else {
            incoming_days
        };
        let clamped = SpeakerSettings {
            enabled: settings.enabled,
            match_threshold: settings
                .match_threshold
                .clamp(MIN_MATCH_THRESHOLD, MAX_MATCH_THRESHOLD),
            save_audio_recordings: effective_days > 0,
            audio_retention_days: effective_days,
            auto_new_conversation: settings.auto_new_conversation,
            microphone_asr_engine: sanitize_mic_asr_engine(&settings.microphone_asr_engine),
            microphone_asr: settings.microphone_asr.map(MicrophoneAsrOverride::sanitized),
            microphone_asr_apply_error: None,
            auto_generate_summary: settings.auto_generate_summary,
        };
        let override_json = clamped
            .microphone_asr
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|err| AppError::internal(format!("Could not serialize microphone ASR override: {err}")))?;
        self.conn().execute(
            "INSERT INTO speaker_settings(singleton, enabled, match_threshold, save_audio_recordings, auto_new_conversation, microphone_asr_engine, auto_generate_summary, microphone_asr_json, audio_retention_days)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(singleton) DO UPDATE SET
                 enabled = excluded.enabled,
                 match_threshold = excluded.match_threshold,
                 save_audio_recordings = excluded.save_audio_recordings,
                 auto_new_conversation = excluded.auto_new_conversation,
                 microphone_asr_engine = excluded.microphone_asr_engine,
                 auto_generate_summary = excluded.auto_generate_summary,
                 microphone_asr_json = excluded.microphone_asr_json,
                 audio_retention_days = excluded.audio_retention_days",
            params![
                i64::from(clamped.enabled),
                clamped.match_threshold as f64,
                i64::from(clamped.save_audio_recordings),
                i64::from(clamped.auto_new_conversation),
                clamped.microphone_asr_engine,
                i64::from(clamped.auto_generate_summary),
                override_json,
                clamped.audio_retention_days,
            ],
        )?;
        Ok(clamped)
    }

    pub fn osc_relay_settings(&self) -> AppResult<crate::osc::OscRelaySettings> {
        let raw: Option<String> = self
            .conn()
            .query_row(
                "SELECT settings_json FROM osc_relay_settings WHERE singleton = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(raw
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default())
    }

    pub fn save_osc_relay_settings(
        &self,
        settings: &crate::osc::OscRelaySettings,
    ) -> AppResult<crate::osc::OscRelaySettings> {
        let cleaned = settings.sanitized();
        let json = serde_json::to_string(&cleaned).map_err(|err| {
            AppError::internal(format!("Could not serialize OSC relay settings: {err}"))
        })?;
        self.conn().execute(
            "INSERT INTO osc_relay_settings(singleton, settings_json)
             VALUES (1, ?1)
             ON CONFLICT(singleton) DO UPDATE SET settings_json = excluded.settings_json",
            params![json],
        )?;
        Ok(cleaned)
    }

    pub fn list_speaker_profiles(
        &self,
        query: Option<&str>,
    ) -> AppResult<Vec<SpeakerProfileSummary>> {
        self.list_speaker_profiles_by_tier(query, None)
    }

    pub fn list_speaker_profiles_by_tier(
        &self,
        query: Option<&str>,
        tier: Option<&str>,
    ) -> AppResult<Vec<SpeakerProfileSummary>> {
        let filter = query
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| format!("%{}%", q.to_lowercase()));
        let tier_filter = tier.map(str::trim).filter(|t| !t.is_empty() && *t != "all");
        let tier_clause = match tier_filter {
            Some(TIER_SAVED) => "p.tier IN ('saved', 'saved_no_relay')",
            Some(TIER_SAVED_NO_RELAY) => "p.tier = 'saved_no_relay'",
            Some(TIER_PASSERBY) => "p.tier = 'passerby'",
            Some(TIER_IGNORED_WORLD) => "p.tier = 'ignored_world'",
            _ => "p.tier <> 'ignored_world'",
        };

        let sql = if filter.is_some() {
            format!(
                "SELECT p.id, p.display_name, p.vrchat_user_id, p.notes, p.color, p.tier,
                        p.sample_count, p.embedding IS NOT NULL,
                        COALESCE(stats.utterance_count, 0),
                        COALESCE(stats.world_count, 0),
                        COALESCE(p.last_world_name, stats.latest_world),
                        p.created_at, p.updated_at, p.last_seen_at
                 FROM speaker_profiles AS p
                 LEFT JOIN (
                     SELECT speaker_profile_id,
                            COUNT(*) AS utterance_count,
                            COUNT(DISTINCT world_name) AS world_count,
                            MAX(world_name) AS latest_world
                     FROM subtitles
                     WHERE speaker_profile_id IS NOT NULL
                     GROUP BY speaker_profile_id
                 ) AS stats ON stats.speaker_profile_id = p.id
                 WHERE {tier_clause}
                   AND (lower(p.display_name) LIKE ?1
                        OR lower(COALESCE(p.vrchat_user_id, '')) LIKE ?1
                        OR lower(p.notes) LIKE ?1
                        OR lower(COALESCE(p.last_world_name, '')) LIKE ?1)
                 ORDER BY p.last_seen_at DESC, p.created_at DESC"
            )
        } else {
            format!(
                "SELECT p.id, p.display_name, p.vrchat_user_id, p.notes, p.color, p.tier,
                        p.sample_count, p.embedding IS NOT NULL,
                        COALESCE(stats.utterance_count, 0),
                        COALESCE(stats.world_count, 0),
                        COALESCE(p.last_world_name, stats.latest_world),
                        p.created_at, p.updated_at, p.last_seen_at
                 FROM speaker_profiles AS p
                 LEFT JOIN (
                     SELECT speaker_profile_id,
                            COUNT(*) AS utterance_count,
                            COUNT(DISTINCT world_name) AS world_count,
                            MAX(world_name) AS latest_world
                     FROM subtitles
                     WHERE speaker_profile_id IS NOT NULL
                     GROUP BY speaker_profile_id
                 ) AS stats ON stats.speaker_profile_id = p.id
                 WHERE {tier_clause}
                 ORDER BY p.last_seen_at DESC, p.created_at DESC"
            )
        };

        let mut stmt = self.conn().prepare(&sql)?;
        let mapper = |row: &rusqlite::Row<'_>| {
            Ok(SpeakerProfileSummary {
                id: row.get(0)?,
                display_name: row.get(1)?,
                vrchat_user_id: row.get(2)?,
                notes: row.get(3)?,
                color: row.get(4)?,
                tier: row.get(5)?,
                sample_count: row.get(6)?,
                has_voiceprint: row.get::<_, i64>(7)? != 0,
                utterance_count: row.get(8)?,
                world_count: row.get(9)?,
                last_world_name: row.get(10)?,
                created_at: row.get(11)?,
                updated_at: row.get(12)?,
                last_seen_at: row.get(13)?,
            })
        };
        let rows = if let Some(pattern) = filter {
            stmt.query_map(params![pattern], mapper)?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            stmt.query_map([], mapper)?.collect::<Result<Vec<_>, _>>()?
        };
        Ok(rows)
    }

    pub fn speaker_tier_counts(&self) -> AppResult<SpeakerTierCounts> {
        let mut counts = SpeakerTierCounts::default();
        let mut stmt = self
            .conn()
            .prepare("SELECT tier, COUNT(*) FROM speaker_profiles GROUP BY tier")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (tier, count) = row?;
            let n = count.max(0) as usize;
            match tier.as_str() {
                TIER_SAVED | TIER_SAVED_NO_RELAY => counts.saved += n,
                TIER_IGNORED_WORLD => counts.ignored_world = n,
                _ => counts.passerby += n,
            }
        }
        Ok(counts)
    }

    pub fn is_speaker_blacklisted(
        &self,
        embedding: Option<&[f32]>,
        known_vrchat_user_id: Option<&str>,
    ) -> AppResult<bool> {
        if let Some(uid) = normalize_vrchat_user_id(known_vrchat_user_id)
            && let Some(existing) = self.raw_profile_by_vrchat_uid(&uid)?
            && existing.tier == TIER_IGNORED_WORLD
        {
            return Ok(true);
        }
        let Some(inc) = embedding.and_then(l2_normalize) else {
            return Ok(false);
        };
        let settings = self.speaker_settings()?;
        let blacklist_thr = settings.match_threshold.clamp(0.28, 0.72).max(0.46);
        let mut stmt = self
            .conn()
            .prepare("SELECT embedding FROM speaker_profiles WHERE tier = 'ignored_world' AND embedding IS NOT NULL")?;
        let rows = stmt.query_map([], |row| row.get::<_, Vec<u8>>(0))?;
        for blob in rows.flatten() {
            if let Some(vec) = decode_embedding(&blob)
                && cosine_similarity(&vec, &inc) >= blacklist_thr
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn sync_output_router_speaker_policies(&self) {
        let mut no_relay = HashSet::new();
        if let Ok(mut stmt) = self
            .conn()
            .prepare("SELECT id FROM speaker_profiles WHERE tier = 'saved_no_relay'")
            && let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0))
        {
            for id in rows.flatten() {
                no_relay.insert(id);
            }
        }
        let has_blacklist = self
            .conn()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM speaker_profiles WHERE tier = 'ignored_world')",
                [],
                |row| row.get::<_, bool>(0),
            )
            .unwrap_or(false);
        crate::mod_ext::output_router::sync_speaker_policy_cache(no_relay, has_blacklist);
    }

    pub fn speaker_profile(&self, id: &str) -> AppResult<Option<SpeakerProfileSummary>> {
        self.conn()
            .query_row(
                "SELECT p.id, p.display_name, p.vrchat_user_id, p.notes, p.color, p.tier,
                        p.sample_count, p.embedding IS NOT NULL,
                        COALESCE(stats.utterance_count, 0),
                        COALESCE(stats.world_count, 0),
                        COALESCE(p.last_world_name, stats.latest_world),
                        p.created_at, p.updated_at, p.last_seen_at
                 FROM speaker_profiles AS p
                 LEFT JOIN (
                     SELECT speaker_profile_id,
                            COUNT(*) AS utterance_count,
                            COUNT(DISTINCT world_name) AS world_count,
                            MAX(world_name) AS latest_world
                     FROM subtitles
                     WHERE speaker_profile_id = ?1
                     GROUP BY speaker_profile_id
                 ) AS stats ON stats.speaker_profile_id = p.id
                 WHERE p.id = ?1",
                params![id],
                |row| {
                    Ok(SpeakerProfileSummary {
                        id: row.get(0)?,
                        display_name: row.get(1)?,
                        vrchat_user_id: row.get(2)?,
                        notes: row.get(3)?,
                        color: row.get(4)?,
                        tier: row.get(5)?,
                        sample_count: row.get(6)?,
                        has_voiceprint: row.get::<_, i64>(7)? != 0,
                        utterance_count: row.get(8)?,
                        world_count: row.get(9)?,
                        last_world_name: row.get(10)?,
                        created_at: row.get(11)?,
                        updated_at: row.get(12)?,
                        last_seen_at: row.get(13)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn create_speaker_profile(
        &self,
        display_name: &str,
        vrchat_user_id: Option<&str>,
        notes: Option<&str>,
        color: Option<&str>,
    ) -> AppResult<SpeakerProfileSummary> {
        let name = clean_opt_text(Some(display_name), 80)
            .ok_or_else(|| AppError::validation("Speaker display_name cannot be empty"))?;
        let user_id = normalize_vrchat_user_id(vrchat_user_id);
        let notes = notes
            .unwrap_or_default()
            .trim()
            .chars()
            .take(1000)
            .collect::<String>();
        let tier = if is_auto_generated_name(&name) && user_id.is_none() && notes.is_empty() {
            TIER_PASSERBY
        } else {
            TIER_SAVED
        };
        let count: i64 =
            self.conn()
                .query_row("SELECT COUNT(*) FROM speaker_profiles", [], |row| {
                    row.get(0)
                })?;
        let chosen_color = clean_opt_text(color, 32)
            .unwrap_or_else(|| SPEAKER_COLORS[(count as usize) % SPEAKER_COLORS.len()].to_owned());
        let id = format!("spk_{}", uuid::Uuid::new_v4().simple());
        let now = now_iso8601();
        self.conn().execute(
            "INSERT INTO speaker_profiles(
                id, display_name, vrchat_user_id, notes, color, tier, embedding,
                sample_count, last_world_name, created_at, updated_at, last_seen_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 0, NULL, ?7, ?7, ?7)",
            params![id, name, user_id, notes, chosen_color, tier, now],
        )?;
        self.speaker_profile(&id)?
            .ok_or_else(|| AppError::internal("Created speaker profile missing"))
    }

    pub fn update_speaker_profile(
        &self,
        id: &str,
        patch: SpeakerProfilePatch,
    ) -> AppResult<Option<(SpeakerProfileSummary, SpeakerIdentity)>> {
        let Some(existing) = self.speaker_profile(id)? else {
            return Ok(None);
        };
        let display_name = match patch.display_name {
            Some(raw) => clean_opt_text(Some(&raw), 80)
                .ok_or_else(|| AppError::validation("Speaker display_name cannot be empty"))?,
            None => existing.display_name.clone(),
        };
        let vrchat_user_id = match patch.vrchat_user_id {
            Some(raw) => normalize_vrchat_user_id(Some(&raw)),
            None => existing.vrchat_user_id.clone(),
        };
        let notes = match patch.notes {
            Some(raw) => raw.trim().chars().take(1000).collect(),
            None => existing.notes.clone(),
        };
        let color = match patch.color {
            Some(raw) => clean_opt_text(Some(&raw), 32).unwrap_or(existing.color.clone()),
            None => existing.color.clone(),
        };
        let tier = match patch.tier {
            Some(raw) => sanitize_speaker_tier(&raw).to_owned(),
            None => {
                // 手动起名/加备注/绑账号时自动从路人池转正入熟人库
                if existing.tier == TIER_PASSERBY
                    && (!is_auto_generated_name(&display_name)
                        || vrchat_user_id.is_some()
                        || !notes.trim().is_empty())
                {
                    TIER_SAVED.to_owned()
                } else {
                    existing.tier.clone()
                }
            }
        };
        let now = now_iso8601();
        let ordinal = self.profile_ordinal(id)?;
        let identity = identity_for_profile(id, &display_name, vrchat_user_id.as_deref(), ordinal);
        let identity_json =
            serde_json::to_string(&identity).expect("serializable speaker identity");

        let tx = self.conn().unchecked_transaction()?;
        tx.execute(
            "UPDATE speaker_profiles
             SET display_name = ?1, vrchat_user_id = ?2, notes = ?3, color = ?4, tier = ?5, updated_at = ?6
             WHERE id = ?7",
            params![display_name, vrchat_user_id, notes, color, tier, now, id],
        )?;
        tx.execute(
            "UPDATE subtitles SET speaker = ?1 WHERE speaker_profile_id = ?2",
            params![identity_json, id],
        )?;
        tx.commit()?;
        self.sync_output_router_speaker_policies();

        let updated = self
            .speaker_profile(id)?
            .ok_or_else(|| AppError::internal("Updated speaker profile missing"))?;
        Ok(Some((updated, identity)))
    }

    pub fn delete_speaker_profile(&self, id: &str) -> AppResult<bool> {
        let tx = self.conn().unchecked_transaction()?;
        tx.execute(
            "UPDATE subtitles SET speaker_profile_id = NULL WHERE speaker_profile_id = ?1",
            params![id],
        )?;
        let deleted = tx.execute("DELETE FROM speaker_profiles WHERE id = ?1", params![id])?;
        tx.commit()?;
        self.sync_output_router_speaker_policies();
        Ok(deleted > 0)
    }

    pub fn merge_speaker_profiles(
        &self,
        source_id: &str,
        target_id: &str,
    ) -> AppResult<(SpeakerProfileSummary, SpeakerIdentity)> {
        if source_id == target_id {
            return Err(AppError::validation(
                "Cannot merge a speaker profile into itself",
            ));
        }
        let source = self
            .raw_profile(source_id)?
            .ok_or_else(|| AppError::validation("Source speaker profile not found"))?;
        let target = self
            .raw_profile(target_id)?
            .ok_or_else(|| AppError::validation("Target speaker profile not found"))?;

        let merged_embedding = merge_centroids(
            target.embedding.as_deref(),
            target.sample_count,
            source.embedding.as_deref(),
            source.sample_count,
        );
        let merged_count = target.sample_count + source.sample_count;
        let merged_uid = target.vrchat_user_id.or(source.vrchat_user_id);
        let merged_notes = match (target.notes.trim(), source.notes.trim()) {
            ("", s) => s.to_owned(),
            (t, "") => t.to_owned(),
            (t, s) if t == s => t.to_owned(),
            (t, s) => format!("{t}\n{s}"),
        };
        let merged_world = target.last_world_name.or(source.last_world_name);
        let merged_tier = if target.tier == TIER_SAVED_NO_RELAY || source.tier == TIER_SAVED_NO_RELAY
        {
            TIER_SAVED_NO_RELAY
        } else if target.tier == TIER_SAVED || source.tier == TIER_SAVED {
            TIER_SAVED
        } else if target.tier == TIER_IGNORED_WORLD && source.tier == TIER_IGNORED_WORLD {
            TIER_IGNORED_WORLD
        } else {
            TIER_PASSERBY
        };
        let now = now_iso8601();
        let ordinal = self.profile_ordinal(target_id)?;
        let identity = identity_for_profile(
            target_id,
            &target.display_name,
            merged_uid.as_deref(),
            ordinal,
        );
        let identity_json =
            serde_json::to_string(&identity).expect("serializable speaker identity");

        let tx = self.conn().unchecked_transaction()?;
        tx.execute(
            "UPDATE speaker_profiles
             SET vrchat_user_id = ?1,
                 notes = ?2,
                 tier = ?3,
                 embedding = ?4,
                 sample_count = ?5,
                 last_world_name = ?6,
                 updated_at = ?7
             WHERE id = ?8",
            params![
                merged_uid,
                merged_notes,
                merged_tier,
                merged_embedding.as_deref().map(encode_embedding),
                merged_count,
                merged_world,
                now,
                target_id
            ],
        )?;
        tx.execute(
            "UPDATE subtitles
             SET speaker_profile_id = ?1, speaker = ?2
             WHERE speaker_profile_id = ?3 OR speaker_profile_id = ?1",
            params![target_id, identity_json, source_id],
        )?;
        tx.execute(
            "DELETE FROM speaker_profiles WHERE id = ?1",
            params![source_id],
        )?;
        tx.commit()?;

        let updated = self
            .speaker_profile(target_id)?
            .ok_or_else(|| AppError::internal("Merged speaker profile missing"))?;
        Ok((updated, identity))
    }

    /// 将一条新提取的声纹向量增量融合进指定人物档案（实时识别选择人物后立即同步声纹库）。
    pub fn enroll_embedding_into_profile(
        &self,
        profile_id: &str,
        embedding: &[f32],
    ) -> AppResult<Option<SpeakerProfileSummary>> {
        let Some(inc) = l2_normalize(embedding) else {
            return Ok(None);
        };
        let Some(existing) = self.raw_profile(profile_id)? else {
            return Ok(None);
        };
        let (next_emb, next_count) = match existing.embedding.as_deref() {
            Some(prev) => (
                blend_centroid(prev, existing.sample_count, &inc),
                existing.sample_count + 1,
            ),
            None => (inc, 1),
        };
        let now = now_iso8601();
        self.conn().execute(
            "UPDATE speaker_profiles
             SET embedding = ?1,
                 sample_count = ?2,
                 updated_at = ?3,
                 last_seen_at = ?3
             WHERE id = ?4",
            params![encode_embedding(&next_emb), next_count, now, profile_id],
        )?;
        self.speaker_profile(profile_id)
    }

    /// 汇总某段对话中所有有录音/发言的人物（自动对共享音频路径去重，用于实时页勾选导出与声纹同步）。
    pub fn conversation_audio_summary(
        &self,
        conversation_id: &str,
    ) -> AppResult<ConversationAudioSummary> {
        let conv_title: String = self
            .conn()
            .query_row(
                "SELECT COALESCE(custom_title, summary_title, automatic_title, 'Conversation')
                 FROM conversations WHERE id = ?1",
                params![conversation_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_else(|| "Conversation".into());

        let mut stmt = self.conn().prepare(
            "SELECT s.id, s.source, s.speaker_profile_id, s.audio_path,
                    p.display_name, p.color, p.tier, (p.embedding IS NOT NULL), COALESCE(p.sample_count, 0)
             FROM subtitles AS s
             LEFT JOIN speaker_profiles AS p ON p.id = s.speaker_profile_id
             WHERE s.conversation_id = ?1
               AND s.source <> 'world'
             ORDER BY s.id ASC",
        )?;

        struct Acc {
            profile_id: Option<String>,
            display_name: String,
            color: String,
            tier: Option<String>,
            is_self: bool,
            clips: std::collections::HashSet<String>,
            utterance_count: usize,
            has_voiceprint: bool,
            sample_count: i64,
        }

        let mut all_clips = std::collections::HashSet::<String>::new();
        let mut by_key = std::collections::HashMap::<String, Acc>::new();
        let mut key_order = Vec::<String>::new();

        let rows = stmt.query_map(params![conversation_id], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<i64>>(7)?.unwrap_or(0) != 0,
                row.get::<_, i64>(8)?,
            ))
        })?;

        for row in rows {
            let (source, pid, audio_path, pname, pcolor, ptier, has_vp, sample_count) = row?;
            let audio_clean = audio_path.filter(|p| !p.trim().is_empty());
            if let Some(ref ap) = audio_clean {
                all_clips.insert(ap.clone());
            }
            let (key, profile_id, display_name, color, tier, is_self) = if source == "microphone" {
                (
                    "microphone".to_owned(),
                    None,
                    "我自己 (Microphone)".to_owned(),
                    "#0EA5E9".to_owned(),
                    None,
                    true,
                )
            } else if let Some(id) = pid {
                (
                    id.clone(),
                    Some(id),
                    pname.unwrap_or_else(|| "Speaker".into()),
                    pcolor.unwrap_or_else(|| "#38BDF8".into()),
                    ptier,
                    false,
                )
            } else {
                (
                    "unassigned".to_owned(),
                    None,
                    "未归属对方".to_owned(),
                    "#94A3B8".to_owned(),
                    None,
                    false,
                )
            };

            let entry = by_key.entry(key.clone()).or_insert_with(|| {
                key_order.push(key.clone());
                Acc {
                    profile_id,
                    display_name,
                    color,
                    tier,
                    is_self,
                    clips: std::collections::HashSet::new(),
                    utterance_count: 0,
                    has_voiceprint: has_vp,
                    sample_count,
                }
            });
            entry.utterance_count += 1;
            if let Some(ap) = audio_clean {
                entry.clips.insert(ap);
            }
        }

        let mut speakers: Vec<ConversationAudioSpeaker> = key_order
            .into_iter()
            .filter_map(|k| {
                let acc = by_key.remove(&k)?;
                Some(ConversationAudioSpeaker {
                    key: k,
                    profile_id: acc.profile_id,
                    display_name: acc.display_name,
                    color: acc.color,
                    tier: acc.tier,
                    is_self: acc.is_self,
                    clip_count: acc.clips.len(),
                    utterance_count: acc.utterance_count,
                    has_voiceprint: acc.has_voiceprint,
                    sample_count: acc.sample_count,
                })
            })
            .collect();
        // 按录音数降序、发言数降序展示，方便用户一眼勾选主要说话人
        speakers.sort_by(|a, b| {
            b.clip_count
                .cmp(&a.clip_count)
                .then_with(|| b.utterance_count.cmp(&a.utterance_count))
        });

        Ok(ConversationAudioSummary {
            conversation_id: conversation_id.to_owned(),
            conversation_title: conv_title,
            total_clips: all_clips.len(),
            speakers,
        })
    }

    /// 收集某段对话按时间排序且去重后的 WAV 相对路径；可按勾选的人物键过滤（空则导出整段对话）。
    pub fn conversation_audio_paths(
        &self,
        conversation_id: &str,
        speaker_keys: Option<&[String]>,
    ) -> AppResult<(String, Vec<String>)> {
        let conv_title: String = self
            .conn()
            .query_row(
                "SELECT COALESCE(custom_title, summary_title, automatic_title, 'conversation')
                 FROM conversations WHERE id = ?1",
                params![conversation_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_else(|| "conversation".into());

        let filter_set: Option<std::collections::HashSet<&str>> = speaker_keys
            .filter(|keys| !keys.is_empty())
            .map(|keys| keys.iter().map(String::as_str).collect());

        let mut stmt = self.conn().prepare(
            "SELECT source, speaker_profile_id, audio_path
             FROM subtitles
             WHERE conversation_id = ?1
               AND audio_path IS NOT NULL
               AND audio_path <> ''
             ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![conversation_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;

        let mut seen = std::collections::HashSet::<String>::new();
        let mut paths = Vec::<String>::new();
        for row in rows {
            let (source, pid, rel_path) = row?;
            if let Some(ref allowed) = filter_set {
                let key = if source == "microphone" {
                    "microphone"
                } else {
                    pid.as_deref().unwrap_or("unassigned")
                };
                if !allowed.contains(key) {
                    continue;
                }
            }
            if seen.insert(rel_path.clone()) {
                paths.push(rel_path);
            }
        }
        Ok((conv_title, paths))
    }

    /// 仅用于测试验证单人录音路径收集。
    #[cfg(test)]
    pub fn speaker_audio_paths(
        &self,
        profile_id: &str,
        world_name: Option<&str>,
    ) -> AppResult<(String, Vec<String>)> {
        let profile = self
            .speaker_profile(profile_id)?
            .ok_or_else(|| AppError::validation("Speaker profile not found"))?;
        let world_filter = clean_opt_text(world_name, 128);
        let mut stmt = self.conn().prepare(
            "SELECT audio_path
             FROM subtitles
             WHERE speaker_profile_id = ?1
               AND audio_path IS NOT NULL
               AND audio_path <> ''
               AND (?2 IS NULL OR world_name = ?2)
             ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![profile_id, world_filter], |row| {
            row.get::<_, String>(0)
        })?;
        let mut seen = std::collections::HashSet::<String>::new();
        let mut paths = Vec::new();
        for row in rows {
            let rel_path = row?;
            if seen.insert(rel_path.clone()) {
                paths.push(rel_path);
            }
        }
        Ok((profile.display_name, paths))
    }

    /// 将当前对话中某个说话人键（临时人物 ID 或 `unassigned`）的所有发言批量归属到目标声纹人物，
    /// 并返回受影响的字幕 ID 列表与去重后的录音路径，用于实时刷新界面与后台立即同步声纹库。
    pub fn reassign_conversation_speaker(
        &self,
        conversation_id: &str,
        from_key: &str,
        to_profile_id: &str,
    ) -> AppResult<(Vec<i64>, Vec<String>, SpeakerIdentity)> {
        let profile = self
            .speaker_profile(to_profile_id)?
            .ok_or_else(|| AppError::validation("Target speaker profile not found"))?;
        let ordinal = self.profile_ordinal(to_profile_id)?;
        let identity = identity_for_profile(
            to_profile_id,
            &profile.display_name,
            profile.vrchat_user_id.as_deref(),
            ordinal,
        );
        let speaker_json = serde_json::to_string(&identity)
            .map_err(|err| AppError::internal(format!("Could not serialize speaker: {err}")))?;

        let mut stmt = if from_key == "unassigned" {
            self.conn().prepare(
                "SELECT id, audio_path FROM subtitles
                 WHERE conversation_id = ?1 AND source <> 'microphone' AND source <> 'world'
                   AND speaker_profile_id IS NULL
                 ORDER BY id ASC",
            )?
        } else {
            self.conn().prepare(
                "SELECT id, audio_path FROM subtitles
                 WHERE conversation_id = ?1 AND speaker_profile_id = ?2
                 ORDER BY id ASC",
            )?
        };

        let items: Vec<(i64, Option<String>)> = if from_key == "unassigned" {
            stmt.query_map(params![conversation_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
        } else {
            stmt.query_map(params![conversation_id, from_key], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
        };

        let mut seen = std::collections::HashSet::<String>::new();
        let mut updated_ids = Vec::with_capacity(items.len());
        let mut audio_paths = Vec::new();
        for (sid, ap) in &items {
            self.conn().execute(
                "UPDATE subtitles SET speaker_profile_id = ?1, speaker = ?2 WHERE id = ?3",
                params![to_profile_id, &speaker_json, sid],
            )?;
            updated_ids.push(*sid);
            if let Some(path) = ap.as_deref().filter(|p| !p.trim().is_empty())
                && seen.insert(path.to_owned())
            {
                audio_paths.push(path.to_owned());
            }
        }
        Ok((updated_ids, audio_paths, identity))
    }

    pub fn subtitle_speaker_and_conversation(
        &self,
        subtitle_id: i64,
    ) -> AppResult<Option<(String, Option<String>, Option<String>)>> {
        self.conn()
            .query_row(
                "SELECT conversation_id, speaker_profile_id, audio_path
                 FROM subtitles WHERE id = ?1",
                params![subtitle_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn profile_subtitle_ids_in_conversation(
        &self,
        conversation_id: &str,
        profile_id: &str,
    ) -> AppResult<Vec<i64>> {
        let mut stmt = self.conn().prepare(
            "SELECT id FROM subtitles
             WHERE conversation_id = ?1 AND speaker_profile_id = ?2
             ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map(params![conversation_id, profile_id], |row| {
                row.get::<_, i64>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn recent_profile_subtitle_ids(
        &self,
        profile_id: &str,
        limit: usize,
    ) -> AppResult<Vec<i64>> {
        let mut stmt = self.conn().prepare(
            "SELECT id FROM subtitles
             WHERE speaker_profile_id = ?1
             ORDER BY id DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![profile_id, limit as i64], |row| {
                row.get::<_, i64>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn unassigned_speaker_subtitles_with_audio(
        &self,
        conversation_id: &str,
        exclude_subtitle_id: i64,
        limit: usize,
    ) -> AppResult<Vec<(i64, String)>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, audio_path FROM subtitles
             WHERE conversation_id = ?1
               AND id <> ?2
               AND source <> 'microphone'
               AND source <> 'world'
               AND speaker_profile_id IS NULL
               AND audio_path IS NOT NULL
               AND audio_path <> ''
             ORDER BY id DESC
             LIMIT ?3",
        )?;
        let rows = stmt
            .query_map(
                params![conversation_id, exclude_subtitle_id, limit as i64],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn profile_embedding_and_threshold(
        &self,
        profile_id: &str,
    ) -> AppResult<(Option<Vec<f32>>, f32)> {
        let settings = self.speaker_settings()?;
        let emb = self.raw_profile(profile_id)?.and_then(|p| p.embedding);
        Ok((emb, settings.match_threshold))
    }

    fn raw_profile_by_display_name(&self, name: &str) -> AppResult<Option<RawProfile>> {
        self.conn()
            .query_row(
                "SELECT id, display_name, vrchat_user_id, notes, tier, embedding, sample_count, last_world_name
                 FROM speaker_profiles
                 WHERE LOWER(display_name) = LOWER(?1) AND tier <> 'ignored_world'
                 ORDER BY (tier = 'saved') DESC, sample_count DESC, updated_at DESC
                 LIMIT 1",
                params![name],
                |row| {
                    let blob: Option<Vec<u8>> = row.get(5)?;
                    Ok(RawProfile {
                        id: row.get(0)?,
                        display_name: row.get(1)?,
                        vrchat_user_id: row.get(2)?,
                        notes: row.get(3)?,
                        tier: row.get(4)?,
                        embedding: blob.as_deref().and_then(decode_embedding),
                        sample_count: row.get(6)?,
                        last_world_name: row.get(7)?,
                        recent_seconds: None,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    /// 供实时字幕选人/绑定 VRC User ID 使用：
    /// 始终能稳定查找、原地重命名自动编号人物、绑定 VRC User ID 或新建声纹人物，绝不因缺省向量返回 None。
    pub fn resolve_or_create_profile_for_assignment(
        &self,
        profile_id: Option<&str>,
        vrchat_user_id: Option<&str>,
        display_name: Option<&str>,
        world_name: Option<&str>,
        existing_subtitle_profile_id: Option<&str>,
    ) -> AppResult<Option<(SpeakerProfileSummary, SpeakerIdentity, bool)>> {
        let clean_uid = normalize_vrchat_user_id(vrchat_user_id);
        let clean_name = clean_opt_text(display_name, 80);
        let clean_world = clean_opt_text(world_name, 128);

        // 1) 显式指定了已有 profile_id（选已有档案，或直接在气泡上编辑当前人物的名称/VRC User ID）
        if let Some(pid) = profile_id.map(str::trim).filter(|s| !s.is_empty()) {
            let Some(existing) = self.speaker_profile(pid)? else {
                return Err(AppError::validation("Speaker profile not found"));
            };
            // 若用户填写的 VRC User ID 已归属另一份档案，直接合并（当前是自动编号档案时）或复用目标档案
            if let Some(ref uid) = clean_uid
                && let Some(owner) = self.raw_profile_by_vrchat_uid(uid)?
                && owner.id != pid
            {
                if is_auto_generated_name(&existing.display_name)
                    && existing.vrchat_user_id.is_none()
                {
                    let (merged, identity) = self.merge_speaker_profiles(pid, &owner.id)?;
                    return Ok(Some((merged, identity, true)));
                }
                let ordinal = self.profile_ordinal(&owner.id)?;
                let summary = self
                    .speaker_profile(&owner.id)?
                    .ok_or_else(|| AppError::internal("Owner speaker profile missing"))?;
                let identity = identity_for_profile(
                    &summary.id,
                    &summary.display_name,
                    summary.vrchat_user_id.as_deref(),
                    ordinal,
                );
                return Ok(Some((summary, identity, false)));
            }

            let name_changed = clean_name
                .as_deref()
                .is_some_and(|n| n != existing.display_name);
            let uid_changed = clean_uid.is_some() && clean_uid != existing.vrchat_user_id;
            let needs_promote = !is_saved_tier(&existing.tier);
            if name_changed || uid_changed || needs_promote {
                let (updated, identity) = self
                    .update_speaker_profile(
                        pid,
                        SpeakerProfilePatch {
                            display_name: clean_name,
                            vrchat_user_id: clean_uid,
                            notes: None,
                            color: None,
                            tier: needs_promote.then(|| TIER_SAVED.to_owned()),
                        },
                    )?
                    .ok_or_else(|| AppError::validation("Speaker profile not found"))?;
                return Ok(Some((updated, identity, true)));
            }

            let ordinal = self.profile_ordinal(pid)?;
            let identity = identity_for_profile(
                &existing.id,
                &existing.display_name,
                existing.vrchat_user_id.as_deref(),
                ordinal,
            );
            return Ok(Some((existing, identity, false)));
        }

        if clean_uid.is_none() && clean_name.is_none() {
            return Ok(None);
        }

        // 2) 优先按 VRChat User ID 精确命中已有档案（同时可把自动编号改名为最新显示名并转正为熟人）
        if let Some(ref uid) = clean_uid
            && let Some(existing) = self.raw_profile_by_vrchat_uid(uid)?
        {
            let rename_target = clean_name
                .as_ref()
                .filter(|name| is_auto_generated_name(&existing.display_name) && *name != &existing.display_name)
                .cloned();
            if (rename_target.is_some() || !is_saved_tier(&existing.tier))
                && let Some((updated, identity)) = self.update_speaker_profile(
                    &existing.id,
                    SpeakerProfilePatch {
                        display_name: rename_target,
                        vrchat_user_id: None,
                        notes: None,
                        color: None,
                        tier: (!is_saved_tier(&existing.tier)).then(|| TIER_SAVED.to_owned()),
                    },
                )?
            {
                return Ok(Some((updated, identity, true)));
            }
            let summary = self
                .speaker_profile(&existing.id)?
                .ok_or_else(|| AppError::internal("Matched speaker profile missing"))?;
            let ordinal = self.profile_ordinal(&summary.id)?;
            let identity = identity_for_profile(
                &summary.id,
                &summary.display_name,
                summary.vrchat_user_id.as_deref(),
                ordinal,
            );
            return Ok(Some((summary, identity, false)));
        }

        // 3) 按显示名匹配已有声纹档案（若携带新 VRC User ID 则顺便同步绑定并转正为熟人）
        if let Some(ref name) = clean_name
            && let Some(existing) = self.raw_profile_by_display_name(name)?
            && (clean_uid.is_none()
                || existing.vrchat_user_id.is_none()
                || existing.vrchat_user_id == clean_uid)
        {
            let bind_uid = (clean_uid.is_some() && existing.vrchat_user_id.is_none())
                .then(|| clean_uid.clone())
                .flatten();
            if (bind_uid.is_some() || !is_saved_tier(&existing.tier))
                && let Some((updated, identity)) = self.update_speaker_profile(
                    &existing.id,
                    SpeakerProfilePatch {
                        display_name: None,
                        vrchat_user_id: bind_uid,
                        notes: None,
                        color: None,
                        tier: (!is_saved_tier(&existing.tier)).then(|| TIER_SAVED.to_owned()),
                    },
                )?
            {
                return Ok(Some((updated, identity, true)));
            }
            let summary = self
                .speaker_profile(&existing.id)?
                .ok_or_else(|| AppError::internal("Matched speaker profile missing"))?;
            let ordinal = self.profile_ordinal(&summary.id)?;
            let identity = identity_for_profile(
                &summary.id,
                &summary.display_name,
                summary.vrchat_user_id.as_deref(),
                ordinal,
            );
            return Ok(Some((summary, identity, false)));
        }

        // 4) 若当前字幕属于自动生成的「发言人 #N」且未绑定 VRC 账号，原地改名并绑定 VRC User ID，
        //    保留其已积累的全部声纹样本并立即刷新该人物在当前对话的全部实时字幕！
        if let Some(cur_pid) = existing_subtitle_profile_id
            && let Some(cur) = self.speaker_profile(cur_pid)?
            && is_auto_generated_name(&cur.display_name)
            && cur.vrchat_user_id.is_none()
        {
            let target_name = clean_name
                .clone()
                .or_else(|| clean_uid.clone())
                .unwrap_or_else(|| cur.display_name.clone());
            if let Some((updated, identity)) = self.update_speaker_profile(
                cur_pid,
                SpeakerProfilePatch {
                    display_name: Some(target_name),
                    vrchat_user_id: clean_uid.clone(),
                    notes: None,
                    color: None,
                    tier: Some(TIER_SAVED.to_owned()),
                },
            )? {
                return Ok(Some((updated, identity, true)));
            }
        }

        // 5) 新建声纹档案（支持只填姓名、只填 VRC User ID、或两者同填）
        let final_name = clean_name
            .or_else(|| clean_uid.clone())
            .ok_or_else(|| AppError::validation("Speaker display_name cannot be empty"))?;
        let created = self.create_speaker_profile(&final_name, clean_uid.as_deref(), None, None)?;
        if let Some(world) = clean_world {
            let _ = self.conn().execute(
                "UPDATE speaker_profiles SET last_world_name = ?1 WHERE id = ?2",
                params![world, &created.id],
            );
        }
        let summary = self.speaker_profile(&created.id)?.unwrap_or(created);
        let ordinal = self.profile_ordinal(&summary.id)?;
        let identity = identity_for_profile(
            &summary.id,
            &summary.display_name,
            summary.vrchat_user_id.as_deref(),
            ordinal,
        );
        Ok(Some((summary, identity, false)))
    }

    pub fn assign_subtitle_speaker(
        &self,
        subtitle_id: i64,
        profile_id: Option<&str>,
    ) -> AppResult<Option<SpeakerIdentity>> {
        let exists = self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM subtitles WHERE id = ?1)",
            params![subtitle_id],
            |row| row.get::<_, bool>(0),
        )?;
        if !exists {
            return Err(AppError::validation("Subtitle not found"));
        }
        match profile_id {
            Some(pid) => {
                let profile = self
                    .speaker_profile(pid)?
                    .ok_or_else(|| AppError::validation("Speaker profile not found"))?;
                let ordinal = self.profile_ordinal(pid)?;
                let identity = identity_for_profile(
                    pid,
                    &profile.display_name,
                    profile.vrchat_user_id.as_deref(),
                    ordinal,
                );
                let speaker_json =
                    serde_json::to_string(&identity).expect("serializable speaker identity");
                self.conn().execute(
                    "UPDATE subtitles
                     SET speaker_profile_id = ?1,
                         speaker = ?2,
                         source = CASE WHEN source = 'world' THEN 'speaker' ELSE source END
                     WHERE id = ?3",
                    params![pid, speaker_json, subtitle_id],
                )?;
                Ok(Some(identity))
            }
            None => {
                self.conn().execute(
                    "UPDATE subtitles SET speaker_profile_id = NULL WHERE id = ?1",
                    params![subtitle_id],
                )?;
                Ok(None)
            }
        }
    }

    /// 用声纹向量与可选 VRChat 用户身份自动匹配已有说话人，或创建新的声纹档案。
    pub fn match_or_enroll_speaker(
        &self,
        embedding: Option<&[f32]>,
        known_vrchat_user_id: Option<&str>,
        known_display_name: Option<&str>,
        world_name: Option<&str>,
    ) -> AppResult<Option<SpeakerMatchResult>> {
        self.match_or_enroll_speaker_with_duration(
            embedding,
            known_vrchat_user_id,
            known_display_name,
            world_name,
            None,
        )
    }

    /// 时长自适应 + VRCX-0 好友/在室成员先验 + 世界视频屏蔽声纹 + 双层库（熟人/路人池）增强声纹匹配器。
    pub fn match_or_enroll_speaker_with_duration(
        &self,
        embedding: Option<&[f32]>,
        known_vrchat_user_id: Option<&str>,
        known_display_name: Option<&str>,
        world_name: Option<&str>,
        audio_duration_sec: Option<f32>,
    ) -> AppResult<Option<SpeakerMatchResult>> {
        self.match_or_enroll_speaker_with_context(
            embedding,
            known_vrchat_user_id,
            known_display_name,
            false,
            world_name,
            &[],
            &[],
            audio_duration_sec,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn match_or_enroll_speaker_with_context(
        &self,
        embedding: Option<&[f32]>,
        known_vrchat_user_id: Option<&str>,
        known_display_name: Option<&str>,
        known_is_friend: bool,
        world_name: Option<&str>,
        room_member_user_ids: &[String],
        friend_user_ids: &[String],
        audio_duration_sec: Option<f32>,
    ) -> AppResult<Option<SpeakerMatchResult>> {
        let settings = self.speaker_settings()?;
        let base_threshold = settings.match_threshold;
        // 短句（0.45s~1.8s）的声纹方差更大，余弦相似度天然低 0.03~0.06，按时长平滑放宽阈值
        let effective_threshold = match audio_duration_sec {
            Some(dur) if dur < 1.8 => {
                let clamped = dur.clamp(0.45, 1.8);
                let relax = ((1.8 - clamped) / 1.35) * 0.06;
                (base_threshold - relax).max(MIN_MATCH_THRESHOLD)
            }
            _ => base_threshold,
        };
        let incoming = embedding.and_then(l2_normalize);
        let known_uid = normalize_vrchat_user_id(known_vrchat_user_id);
        let known_name = clean_opt_text(known_display_name, 80);
        let clean_world = clean_opt_text(world_name, 128);
        let now = now_iso8601();

        let is_friend_uid = |uid: &str| -> bool {
            friend_user_ids
                .iter()
                .any(|f| f.eq_ignore_ascii_case(uid))
        };
        let is_in_room_uid = |uid: &str| -> bool {
            room_member_user_ids
                .iter()
                .any(|r| r.eq_ignore_ascii_case(uid))
        };
        let known_is_friend_effective =
            known_is_friend || known_uid.as_deref().is_some_and(is_friend_uid);

        // 1) 优先按确定的 VRChat User ID 匹配（VRCX-0 / 网络分轨 Player Audio 直接知道是谁）
        if let Some(uid) = known_uid.as_deref()
            && let Some(existing) = self.raw_profile_by_vrchat_uid(uid)?
        {
            let next_name = match known_name.as_deref() {
                Some(name) if is_auto_generated_name(&existing.display_name) => name.to_owned(),
                _ => existing.display_name.clone(),
            };
            if existing.tier == TIER_IGNORED_WORLD {
                let _ = self.conn().execute(
                    "UPDATE speaker_profiles
                     SET last_world_name = COALESCE(?1, last_world_name),
                         last_seen_at = ?2
                     WHERE id = ?3",
                    params![clean_world, now, &existing.id],
                );
                if let Some(summary) = self.speaker_profile(&existing.id)? {
                    return Ok(Some(SpeakerMatchResult {
                        profile: summary,
                        confidence: 1.0,
                        created: false,
                        matched_by: "ignored_world",
                        identity: crate::mod_ext::pipeline::blacklisted_speaker_identity(),
                    }));
                }
            }
            let next_tier = if known_is_friend_effective && !is_saved_tier(&existing.tier) {
                TIER_SAVED
            } else {
                existing.tier.as_str()
            };
            let (next_emb, next_count) = match (existing.embedding.as_deref(), incoming.as_deref())
            {
                (Some(prev), Some(inc)) => (
                    Some(blend_centroid(prev, existing.sample_count, inc)),
                    existing.sample_count + 1,
                ),
                (None, Some(inc)) => (Some(inc.to_vec()), 1),
                (Some(prev), None) => (Some(prev.to_vec()), existing.sample_count),
                (None, None) => (None, existing.sample_count),
            };
            self.conn().execute(
                "UPDATE speaker_profiles
                 SET display_name = ?1,
                     tier = ?2,
                     embedding = ?3,
                     sample_count = ?4,
                     last_world_name = COALESCE(?5, last_world_name),
                     updated_at = ?6,
                     last_seen_at = ?6
                 WHERE id = ?7",
                params![
                    next_name,
                    next_tier,
                    next_emb.as_deref().map(encode_embedding),
                    next_count,
                    clean_world,
                    now,
                    existing.id
                ],
            )?;
            let summary = self
                .speaker_profile(&existing.id)?
                .ok_or_else(|| AppError::internal("Matched speaker profile missing"))?;
            let ordinal = self.profile_ordinal(&existing.id)?;
            let identity = identity_for_profile(
                &summary.id,
                &summary.display_name,
                summary.vrchat_user_id.as_deref(),
                ordinal,
            );
            return Ok(Some(SpeakerMatchResult {
                profile: summary,
                confidence: 1.0,
                created: false,
                matched_by: "vrchat_user_id",
                identity,
            }));
        }

        // 2) 使用声纹余弦相似度 + 在室成员/近期上下文加权匹配已有档案（先拦截世界/视频屏蔽声纹）
        let mut had_existing_candidates = false;
        let mut best_gray_zone: Option<(RawProfile, f32)> = None;
        if let Some(inc) = incoming.as_deref() {
            let candidates = self.all_raw_profiles_with_embedding()?;

            // 2a) 若未指定真实玩家 ID，先比对永久声纹黑名单（跨世界永久生效，拦截唱歌/噪音/视频人声）
            if known_uid.is_none() {
                let blacklist_thr = base_threshold.max(0.46);
                let mut best_ignored: Option<(RawProfile, f32)> = None;
                for candidate in candidates
                    .iter()
                    .filter(|c| c.tier == TIER_IGNORED_WORLD)
                {
                    if let Some(vec) = candidate.embedding.as_deref() {
                        let sim = cosine_similarity(vec, inc);
                        if sim >= blacklist_thr
                            && best_ignored
                                .as_ref()
                                .is_none_or(|(_, best_sim)| sim > *best_sim)
                        {
                            best_ignored = Some((
                                RawProfile {
                                    id: candidate.id.clone(),
                                    display_name: candidate.display_name.clone(),
                                    vrchat_user_id: candidate.vrchat_user_id.clone(),
                                    notes: candidate.notes.clone(),
                                    tier: candidate.tier.clone(),
                                    embedding: None,
                                    sample_count: candidate.sample_count,
                                    last_world_name: candidate.last_world_name.clone(),
                                    recent_seconds: candidate.recent_seconds,
                                },
                                sim,
                            ));
                        }
                    }
                }
                if let Some((ignored, sim)) = best_ignored {
                    let _ = self.conn().execute(
                        "UPDATE speaker_profiles
                         SET last_world_name = COALESCE(?1, last_world_name),
                             last_seen_at = ?2
                         WHERE id = ?3",
                        params![clean_world, now, &ignored.id],
                    );
                    if let Some(summary) = self.speaker_profile(&ignored.id)? {
                        return Ok(Some(SpeakerMatchResult {
                            profile: summary,
                            confidence: sim,
                            created: false,
                            matched_by: "ignored_world",
                            identity: crate::mod_ext::pipeline::blacklisted_speaker_identity(),
                        }));
                    }
                }
            }

            let active_candidates: Vec<RawProfile> = candidates
                .into_iter()
                .filter(|c| c.tier != TIER_IGNORED_WORLD)
                .collect();
            had_existing_candidates = !active_candidates.is_empty();
            // 存储 (profile, raw_score, boosted_score)
            let mut best: Option<(RawProfile, f32, f32)> = None;
            for candidate in active_candidates {
                if let Some(known) = known_uid.as_deref()
                    && let Some(cand_uid) = candidate.vrchat_user_id.as_deref()
                    && cand_uid != known
                {
                    // 已经明确绑定了其他 VRChat 账号的档案不跨账号误合并
                    continue;
                }
                if let Some(vec) = candidate.embedding.as_deref() {
                    let raw_score = cosine_similarity(vec, inc);
                    let eligible_for_prior =
                        raw_score >= (effective_threshold - 0.045).max(0.26);
                    // 同一活跃会话（最近 180 秒内发过言的稳定/已命名人物）+ VRCX 当前在室成员给予先验加权
                    let is_recent_active = candidate
                        .recent_seconds
                        .is_some_and(|secs| (0..=180).contains(&secs))
                        && (candidate.sample_count >= 2
                            || candidate.tier == TIER_SAVED
                            || !is_auto_generated_name(&candidate.display_name)
                            || candidate.vrchat_user_id.is_some());
                    let is_in_room = candidate
                        .vrchat_user_id
                        .as_deref()
                        .is_some_and(is_in_room_uid);
                    let mut bonus = 0.0f32;
                    if eligible_for_prior {
                        if is_recent_active {
                            bonus += 0.04;
                        }
                        if is_in_room {
                            bonus += 0.035;
                        }
                        bonus = bonus.min(0.055);
                    }
                    let boosted = (raw_score + bonus).min(1.0);
                    if best
                        .as_ref()
                        .is_none_or(|(_, _, best_boosted)| boosted > *best_boosted)
                    {
                        best = Some((candidate, raw_score, boosted));
                    }
                }
            }

            if let Some((matched, raw_score, boosted)) = best {
                if boosted >= effective_threshold {
                    // 短于 1.0s 的碎片不污染已稳定的主质心，仅在置信度高或样本不足时融合更新
                    let dur_ok_for_centroid = audio_duration_sec.unwrap_or(2.0) >= 1.0;
                    let should_update_centroid = dur_ok_for_centroid
                        && (raw_score >= (base_threshold + 0.04).min(0.75)
                            || matched.sample_count < 3);
                    let (next_emb, next_count) = if should_update_centroid {
                        match matched.embedding.as_deref() {
                            Some(prev) => (
                                Some(blend_centroid(prev, matched.sample_count, inc)),
                                matched.sample_count + 1,
                            ),
                            None => (Some(inc.to_vec()), 1),
                        }
                    } else {
                        (matched.embedding.clone(), matched.sample_count)
                    };
                    let next_uid = matched.vrchat_user_id.clone().or_else(|| known_uid.clone());
                    let next_name = match known_name.as_deref() {
                        Some(name) if is_auto_generated_name(&matched.display_name) => {
                            name.to_owned()
                        }
                        _ => matched.display_name.clone(),
                    };
                    let promote_friend = next_uid.as_deref().is_some_and(is_friend_uid);
                    let next_tier = if is_saved_tier(&matched.tier) {
                        matched.tier.as_str()
                    } else if promote_friend || known_is_friend_effective {
                        TIER_SAVED
                    } else {
                        matched.tier.as_str()
                    };
                    self.conn().execute(
                        "UPDATE speaker_profiles
                         SET display_name = ?1,
                             vrchat_user_id = ?2,
                             tier = ?3,
                             embedding = ?4,
                             sample_count = ?5,
                             last_world_name = COALESCE(?6, last_world_name),
                             updated_at = ?7,
                             last_seen_at = ?7
                         WHERE id = ?8",
                        params![
                            next_name,
                            next_uid,
                            next_tier,
                            next_emb.as_deref().map(encode_embedding),
                            next_count,
                            clean_world,
                            now,
                            matched.id
                        ],
                    )?;
                    // 质心稳定后（>=3 样本），自动吸收早期冷启动遗留的小碎片自动档案，避免越积越多
                    if should_update_centroid && next_count >= 3 {
                        let _ = self.absorb_auto_fragments_into(&matched.id, base_threshold);
                    }
                    let summary = self
                        .speaker_profile(&matched.id)?
                        .ok_or_else(|| AppError::internal("Voiceprint-matched profile missing"))?;
                    let ordinal = self.profile_ordinal(&matched.id)?;
                    let identity = identity_for_profile(
                        &summary.id,
                        &summary.display_name,
                        summary.vrchat_user_id.as_deref(),
                        ordinal,
                    );
                    return Ok(Some(SpeakerMatchResult {
                        profile: summary,
                        confidence: raw_score,
                        created: false,
                        matched_by: "voiceprint",
                        identity,
                    }));
                }
                // 灰区保护：短句（<1.8s）离阈值仅差一点点时，归给最接近的说话人但不改质心、不裂出新编号
                if audio_duration_sec.unwrap_or(2.0) < 1.8
                    && raw_score >= (effective_threshold - 0.06).max(MIN_MATCH_THRESHOLD)
                {
                    best_gray_zone = Some((matched, raw_score));
                }
            }
        }

        if let Some((matched, raw_score)) = best_gray_zone {
            let _ = self.conn().execute(
                "UPDATE speaker_profiles SET last_seen_at = ?1 WHERE id = ?2",
                params![now, &matched.id],
            );
            let summary = self
                .speaker_profile(&matched.id)?
                .ok_or_else(|| AppError::internal("Soft-matched speaker profile missing"))?;
            let ordinal = self.profile_ordinal(&matched.id)?;
            let identity = identity_for_profile(
                &summary.id,
                &summary.display_name,
                summary.vrchat_user_id.as_deref(),
                ordinal,
            );
            return Ok(Some(SpeakerMatchResult {
                profile: summary,
                confidence: raw_score,
                created: false,
                matched_by: "voiceprint_soft",
                identity,
            }));
        }

        // 3) 若既无声纹向量又无 VRChat 身份，则跳过建档
        if incoming.is_none() && known_uid.is_none() {
            return Ok(None);
        }

        // 4) 防碎片化建档门控：库里已有声纹档案时，不让 <1.35s 的短促拟声词/残句凭空裂出新的「路人 #N」
        if known_uid.is_none()
            && known_name.is_none()
            && had_existing_candidates
            && audio_duration_sec.is_some_and(|dur| dur < 1.35)
        {
            return Ok(None);
        }

        // 5) 自动建立新说话人档案：VRCX-0 识别为好友自动进「已保存(saved)」，其余陌生人进「未命名发言人(passerby)」
        let next_num = self.next_speaker_number()?;
        let display_name = known_name.unwrap_or_else(|| format!("发言人 #{next_num}"));
        let tier = if known_is_friend_effective {
            TIER_SAVED
        } else {
            TIER_PASSERBY
        };
        let color = SPEAKER_COLORS[((next_num - 1) as usize) % SPEAKER_COLORS.len()].to_owned();
        let id = format!("spk_{}", uuid::Uuid::new_v4().simple());
        let sample_count = i64::from(incoming.is_some());
        self.conn().execute(
            "INSERT INTO speaker_profiles(
                id, display_name, vrchat_user_id, notes, color, tier, embedding,
                sample_count, last_world_name, created_at, updated_at, last_seen_at
             ) VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?9)",
            params![
                id,
                display_name,
                known_uid,
                color,
                tier,
                incoming.as_deref().map(encode_embedding),
                sample_count,
                clean_world,
                now
            ],
        )?;
        let summary = self
            .speaker_profile(&id)?
            .ok_or_else(|| AppError::internal("New speaker profile missing"))?;
        let ordinal = self.profile_ordinal(&id)?;
        let identity = identity_for_profile(
            &summary.id,
            &summary.display_name,
            summary.vrchat_user_id.as_deref(),
            ordinal,
        );
        Ok(Some(SpeakerMatchResult {
            profile: summary,
            confidence: 1.0,
            created: true,
            matched_by: "new_profile",
            identity,
        }))
    }

    /// 质心稳定后自动把冷启动期间产生的同人小碎片自动档案（<=2 样本、路人池且未手工命名/未绑 VRC）吸收合并。
    fn absorb_auto_fragments_into(&self, target_id: &str, threshold: f32) -> AppResult<usize> {
        let Some(target) = self.raw_profile(target_id)? else {
            return Ok(0);
        };
        let Some(target_emb) = target.embedding.as_deref() else {
            return Ok(0);
        };
        let candidates = self.all_raw_profiles_with_embedding()?;
        let mut to_merge = Vec::new();
        for cand in candidates {
            if cand.id == target_id
                || cand.tier != TIER_PASSERBY
                || cand.sample_count > 2
                || cand.vrchat_user_id.is_some()
                || !cand.notes.trim().is_empty()
                || !is_auto_generated_name(&cand.display_name)
            {
                continue;
            }
            if let Some(vec) = cand.embedding.as_deref()
                && cosine_similarity(target_emb, vec) >= threshold
            {
                to_merge.push(cand.id);
            }
        }
        let mut merged = 0usize;
        for src_id in to_merge {
            if self.merge_speaker_profiles(&src_id, target_id).is_ok() {
                merged += 1;
            }
        }
        Ok(merged)
    }

    /// 一键智能整理声纹库：
    /// 1) 清理无任何发言记录的空自动编号幽灵档案（如 0 条发言的「发言人 #107」）；
    /// 2) 按「已命名/已绑 VRC > 样本数多 > 发言数多」优先级，自动将重复的自动编号档案合并到同一主人物。
    /// 绝不自动合并两个已人工命名或绑定了不同 VRC 账号的人物。
    pub fn consolidate_duplicate_speakers(
        &self,
        threshold_override: Option<f32>,
    ) -> AppResult<ConsolidateSpeakersReport> {
        let settings = self.speaker_settings()?;
        let threshold = threshold_override
            .unwrap_or(settings.match_threshold)
            .clamp(MIN_MATCH_THRESHOLD, MAX_MATCH_THRESHOLD);

        // 1) 删除 0 条发言且处于路人池的空自动编号幽灵档案（不动任何已收藏熟人或世界屏蔽声纹）
        let mut empty_stmt = self.conn().prepare(
            "SELECT p.id, p.display_name
             FROM speaker_profiles AS p
             WHERE p.tier = 'passerby'
               AND p.vrchat_user_id IS NULL
               AND TRIM(p.notes) = ''
               AND NOT EXISTS (SELECT 1 FROM subtitles AS s WHERE s.speaker_profile_id = p.id)",
        )?;
        let empty_ids: Vec<String> = empty_stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .filter_map(Result::ok)
            .filter(|(_, name)| is_auto_generated_name(name))
            .map(|(id, _)| id)
            .collect();
        drop(empty_stmt);
        let mut removed_empty_count = 0usize;
        for id in empty_ids {
            if self.delete_speaker_profile(&id)? {
                removed_empty_count += 1;
            }
        }

        // 2) 多轮锚点优先贪心聚类合并（最多 3 轮，合并后质心更准可继续吸收残留碎片）
        let mut merged_count = 0usize;
        for _ in 0..3 {
            let summaries = self.list_speaker_profiles(None)?;
            let raw_map: HashMap<String, Vec<f32>> = self
                .all_raw_profiles_with_embedding()?
                .into_iter()
                .filter_map(|p| p.embedding.map(|e| (p.id, e)))
                .collect();

            let mut ordered: Vec<(SpeakerProfileSummary, Vec<f32>)> = summaries
                .into_iter()
                .filter_map(|s| {
                    let emb = raw_map.get(&s.id)?.clone();
                    Some((s, emb))
                })
                .collect();

            // 锚点优先：已命名或已绑 VRC 排最前，其次按样本数、发言数降序
            ordered.sort_by(|(a, _), (b, _)| {
                let a_named =
                    a.vrchat_user_id.is_some() || !is_auto_generated_name(&a.display_name);
                let b_named =
                    b.vrchat_user_id.is_some() || !is_auto_generated_name(&b.display_name);
                b_named
                    .cmp(&a_named)
                    .then_with(|| b.sample_count.cmp(&a.sample_count))
                    .then_with(|| b.utterance_count.cmp(&a.utterance_count))
                    .then_with(|| a.created_at.cmp(&b.created_at))
            });

            let mut absorbed = HashSet::<String>::new();
            let mut pass_merges = 0usize;
            for i in 0..ordered.len() {
                let (ref src, ref src_emb) = ordered[i];
                if absorbed.contains(&src.id) {
                    continue;
                }
                // 只自动折叠路人池中未手工命名、未绑 VRC、无备注的自动编号档案
                if src.tier != TIER_PASSERBY
                    || src.vrchat_user_id.is_some()
                    || !src.notes.trim().is_empty()
                    || !is_auto_generated_name(&src.display_name)
                {
                    continue;
                }
                let mut best_target: Option<(String, f32)> = None;
                for j in 0..i {
                    let (ref dst, ref dst_emb) = ordered[j];
                    if absorbed.contains(&dst.id) {
                        continue;
                    }
                    let sim = cosine_similarity(src_emb, dst_emb);
                    if sim >= threshold
                        && best_target
                            .as_ref()
                            .is_none_or(|(_, best_sim)| sim > *best_sim)
                    {
                        best_target = Some((dst.id.clone(), sim));
                    }
                }
                if let Some((target_id, _)) = best_target
                    && self.merge_speaker_profiles(&src.id, &target_id).is_ok()
                {
                    absorbed.insert(src.id.clone());
                    merged_count += 1;
                    pass_merges += 1;
                }
            }
            if pass_merges == 0 {
                break;
            }
        }

        let remaining_count: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM speaker_profiles WHERE tier <> 'ignored_world'",
            [],
            |row| row.get(0),
        )?;

        Ok(ConsolidateSpeakersReport {
            merged_count,
            removed_empty_count,
            remaining_count: remaining_count.max(0) as usize,
            threshold_used: threshold,
        })
    }

    /// 将单条字幕（及可选的同场路人聚类）剥离为「世界 / 视频声音」，并同步将该路人临时声纹标为忽略。
    /// 绝不会将「熟人库(saved)」人物降级为屏蔽声纹，仅剥离单句误归属。
    pub fn mark_subtitle_as_world(
        &self,
        subtitle_id: i64,
        ignore_cluster: bool,
    ) -> AppResult<MarkWorldOutcome> {
        let row: Option<(String, Option<String>, Option<String>, Option<String>)> = self
            .conn()
            .query_row(
                "SELECT conversation_id, speaker_profile_id, world_name, audio_path
                 FROM subtitles WHERE id = ?1",
                params![subtitle_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((conversation_id, existing_pid, world_name, audio_path)) = row else {
            return Err(AppError::validation("Subtitle not found"));
        };

        let world_identity = if ignore_cluster {
            crate::mod_ext::pipeline::blacklisted_speaker_identity()
        } else {
            crate::mod_ext::pipeline::world_audio_speaker_identity()
        };
        let world_identity_json =
            serde_json::to_string(&world_identity).expect("serializable world speaker identity");
        let now = now_iso8601();

        let mut affected_ids = vec![subtitle_id];
        let mut ignored_profile_id = None;

        if ignore_cluster
            && let Some(ref pid) = existing_pid
            && let Some(existing) = self.raw_profile(pid)?
            && existing.tier != TIER_IGNORED_WORLD
        {
            if existing.tier == TIER_PASSERBY {
                for sid in self.profile_subtitle_ids_in_conversation(&conversation_id, pid)? {
                    if !affected_ids.contains(&sid) {
                        affected_ids.push(sid);
                    }
                }
            }
            self.conn().execute(
                "UPDATE speaker_profiles
                 SET tier = 'ignored_world',
                     last_world_name = COALESCE(?1, last_world_name),
                     updated_at = ?2,
                     last_seen_at = ?2
                 WHERE id = ?3",
                params![world_name, now, pid],
            )?;
            ignored_profile_id = Some(pid.clone());
        }

        let tx = self.conn().unchecked_transaction()?;
        for &sid in &affected_ids {
            tx.execute(
                "UPDATE subtitles
                 SET source = 'world', speaker_profile_id = NULL, speaker = ?1
                 WHERE id = ?2",
                params![world_identity_json, sid],
            )?;
        }
        tx.commit()?;
        self.sync_output_router_speaker_policies();

        Ok(MarkWorldOutcome {
            affected_subtitle_ids: affected_ids,
            ignored_profile_id,
            identity: world_identity,
            audio_path,
            world_name,
        })
    }

    /// 将当前对话中某个说话人键（路人档案 ID 或 `unassigned`）整体标记为「世界 / 视频声音」。
    pub fn mark_conversation_speaker_as_world(
        &self,
        conversation_id: &str,
        from_key: &str,
    ) -> AppResult<MarkWorldOutcome> {
        let world_identity = crate::mod_ext::pipeline::world_audio_speaker_identity();
        let world_identity_json =
            serde_json::to_string(&world_identity).expect("serializable world speaker identity");
        let now = now_iso8601();

        let items: Vec<(i64, Option<String>, Option<String>)> = if from_key == "unassigned" {
            let mut stmt = self.conn().prepare(
                "SELECT id, world_name, audio_path FROM subtitles
                 WHERE conversation_id = ?1
                   AND source <> 'microphone' AND source <> 'world'
                   AND speaker_profile_id IS NULL
                 ORDER BY id ASC",
            )?;
            let mapped = stmt
                .query_map(params![conversation_id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            mapped
        } else {
            let mut stmt = self.conn().prepare(
                "SELECT id, world_name, audio_path FROM subtitles
                 WHERE conversation_id = ?1 AND speaker_profile_id = ?2
                 ORDER BY id ASC",
            )?;
            let mapped = stmt
                .query_map(params![conversation_id, from_key], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            mapped
        };

        let affected_ids: Vec<i64> = items.iter().map(|(id, _, _)| *id).collect();
        let world_name = items.iter().rev().find_map(|(_, w, _)| w.clone());
        let audio_path = items
            .iter()
            .rev()
            .find_map(|(_, _, p)| p.clone().filter(|s| !s.trim().is_empty()));

        let mut ignored_profile_id = None;
        if from_key != "unassigned"
            && from_key != "microphone"
            && let Some(existing) = self.raw_profile(from_key)?
            && existing.tier == TIER_PASSERBY
        {
            self.conn().execute(
                "UPDATE speaker_profiles
                 SET tier = 'ignored_world',
                     last_world_name = COALESCE(?1, last_world_name),
                     updated_at = ?2,
                     last_seen_at = ?2
                 WHERE id = ?3",
                params![world_name, now, from_key],
            )?;
            ignored_profile_id = Some(from_key.to_owned());
        }

        let tx = self.conn().unchecked_transaction()?;
        for &sid in &affected_ids {
            tx.execute(
                "UPDATE subtitles
                 SET source = 'world', speaker_profile_id = NULL, speaker = ?1
                 WHERE id = ?2",
                params![world_identity_json, sid],
            )?;
        }
        tx.commit()?;
        self.sync_output_router_speaker_policies();

        Ok(MarkWorldOutcome {
            affected_subtitle_ids: affected_ids,
            ignored_profile_id,
            identity: world_identity,
            audio_path,
            world_name,
        })
    }

    /// 为被标为「世界/视频声音」但尚无路人档案的录音建立一条按世界作用域隔离的屏蔽声纹。
    pub fn record_ignored_world_embedding(
        &self,
        embedding: &[f32],
        world_name: Option<&str>,
    ) -> AppResult<Option<String>> {
        let Some(inc) = l2_normalize(embedding) else {
            return Ok(None);
        };
        let clean_world = clean_opt_text(world_name, 128);
        let now = now_iso8601();

        // 若同世界已存在极相似的屏蔽声纹，直接融合更新而非无限累积
        let existing = self.all_raw_profiles_with_embedding()?;
        for cand in existing
            .into_iter()
            .filter(|c| c.tier == TIER_IGNORED_WORLD)
        {
            if clean_world.is_some() && cand.last_world_name.as_deref() != clean_world.as_deref() {
                continue;
            }
            if let Some(vec) = cand.embedding.as_deref()
                && cosine_similarity(vec, &inc) >= 0.48
            {
                let next_emb = blend_centroid(vec, cand.sample_count, &inc);
                self.conn().execute(
                    "UPDATE speaker_profiles
                     SET embedding = ?1, sample_count = ?2, updated_at = ?3, last_seen_at = ?3
                     WHERE id = ?4",
                    params![encode_embedding(&next_emb), cand.sample_count + 1, now, cand.id],
                )?;
                return Ok(Some(cand.id));
            }
        }

        let id = format!("spk_{}", uuid::Uuid::new_v4().simple());
        let label = match clean_world.as_deref() {
            Some(world) => format!("黑名单声纹 · {world}"),
            None => "黑名单声纹".to_owned(),
        };
        self.conn().execute(
            "INSERT INTO speaker_profiles(
                id, display_name, vrchat_user_id, notes, color, tier, embedding,
                sample_count, last_world_name, created_at, updated_at, last_seen_at
             ) VALUES (?1, ?2, NULL, '', '#94a3b8', 'ignored_world', ?3, 1, ?4, ?5, ?5, ?5)",
            params![id, label, encode_embedding(&inc), clean_world, now],
        )?;
        self.sync_output_router_speaker_policies();
        Ok(Some(id))
    }

    /// 汇总某场对话中历史出现过的全部玩家（支持事后复盘选人），并按「熟人排除法」排序：
    /// 尚未在本场被声纹/人工匹配到的玩家置顶，好友优先，已匹配过的熟人排后。
    pub fn conversation_session_members(
        &self,
        conversation_id: &str,
        focus_subtitle_id: Option<i64>,
        live_members: &[SceneMember],
    ) -> AppResult<Vec<SessionMemberCandidate>> {
        let mut matched_by_uid: HashMap<String, String> = HashMap::new();
        let mut matched_by_name: HashMap<String, String> = HashMap::new();
        {
            let mut m_stmt = self.conn().prepare(
                "SELECT DISTINCT p.id, p.display_name, p.vrchat_user_id
                 FROM subtitles AS s
                 INNER JOIN speaker_profiles AS p ON p.id = s.speaker_profile_id
                 WHERE s.conversation_id = ?1
                   AND s.source <> 'world'
                   AND p.tier <> 'ignored_world'",
            )?;
            let rows = m_stmt.query_map(params![conversation_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?;
            for row in rows {
                let (pid, name, uid) = row?;
                if let Some(u) = uid.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    matched_by_uid
                        .entry(u.to_ascii_lowercase())
                        .or_insert_with(|| pid.clone());
                }
                let clean_name = name.trim();
                if !clean_name.is_empty() && !is_auto_generated_name(clean_name) {
                    matched_by_name
                        .entry(clean_name.to_lowercase())
                        .or_insert_with(|| pid.clone());
                }
            }
        }

        let mut raw_snapshots: Vec<Vec<SceneMember>> = Vec::new();
        if let Some(focus_id) = focus_subtitle_id
            && let Some(raw) = self
                .conn()
                .query_row(
                    "SELECT room_members FROM subtitles WHERE id = ?1",
                    params![focus_id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()
        {
            let parsed = parse_room_members(Some(raw));
            if !parsed.is_empty() {
                raw_snapshots.push(parsed);
            }
        }

        {
            let mut stmt = self.conn().prepare(
                "SELECT room_members FROM subtitles
                 WHERE conversation_id = ?1
                   AND room_members IS NOT NULL AND room_members <> ''
                 ORDER BY id DESC
                 LIMIT 300",
            )?;
            let rows = stmt.query_map(params![conversation_id], |row| row.get::<_, String>(0))?;
            for raw in rows {
                let parsed = parse_room_members(Some(raw?));
                if !parsed.is_empty() {
                    raw_snapshots.push(parsed);
                }
            }
        }
        if !live_members.is_empty() {
            raw_snapshots.push(live_members.to_vec());
        }

        let mut dedup: Vec<(usize, SessionMemberCandidate)> = Vec::new();
        let mut by_uid: HashMap<String, usize> = HashMap::new();
        let mut by_name: HashMap<String, usize> = HashMap::new();

        for snapshot in raw_snapshots {
            for member in snapshot {
                if member.is_self {
                    continue;
                }
                let name = member.display_name.trim().to_owned();
                if name.is_empty() {
                    continue;
                }
                let uid_norm = normalize_vrchat_user_id(member.user_id.as_deref());
                let uid_key = uid_norm.as_deref().map(str::to_ascii_lowercase);
                let name_key = name.to_lowercase();

                let existing_idx = uid_key
                    .as_deref()
                    .and_then(|k| by_uid.get(k).copied())
                    .or_else(|| by_name.get(&name_key).copied());

                if let Some(idx) = existing_idx {
                    let entry = &mut dedup[idx].1;
                    if entry.user_id.is_none() && uid_norm.is_some() {
                        entry.user_id = uid_norm.clone();
                        if let Some(k) = uid_key {
                            by_uid.insert(k, idx);
                        }
                    }
                    entry.is_friend |= member.is_friend;
                    continue;
                }

                let matched_profile_id = uid_key
                    .as_deref()
                    .and_then(|k| matched_by_uid.get(k).cloned())
                    .or_else(|| matched_by_name.get(&name_key).cloned());
                let already_matched = matched_profile_id.is_some();
                let idx = dedup.len();
                if let Some(k) = uid_key {
                    by_uid.insert(k, idx);
                }
                by_name.insert(name_key, idx);
                dedup.push((
                    idx,
                    SessionMemberCandidate {
                        display_name: name,
                        user_id: uid_norm,
                        is_friend: member.is_friend,
                        already_matched,
                        matched_profile_id,
                    },
                ));
            }
        }

        // 排除法排序：未匹配到的玩家排最前（其中好友更靠前），已匹配到的熟人排后面
        dedup.sort_by(|(idx_a, a), (idx_b, b)| {
            a.already_matched
                .cmp(&b.already_matched)
                .then_with(|| b.is_friend.cmp(&a.is_friend))
                .then_with(|| idx_a.cmp(idx_b))
        });

        Ok(dedup.into_iter().map(|(_, item)| item).collect())
    }

    pub fn subtitle_picker_context(
        &self,
        subtitle_id: i64,
        live_members: &[SceneMember],
        active_conversation_id: Option<&str>,
    ) -> AppResult<Option<SubtitlePickerContext>> {
        let row: Option<(String, String, Option<String>, Option<String>)> = self
            .conn()
            .query_row(
                "SELECT conversation_id, source, world_name, speaker_profile_id
                 FROM subtitles WHERE id = ?1",
                params![subtitle_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((conversation_id, current_source, world_name, speaker_profile_id)) = row else {
            return Ok(None);
        };
        let include_live = active_conversation_id == Some(conversation_id.as_str());
        let session_members = self.conversation_session_members(
            &conversation_id,
            Some(subtitle_id),
            if include_live { live_members } else { &[] },
        )?;
        let saved_profiles = self.list_speaker_profiles_by_tier(None, Some(TIER_SAVED))?;
        let current_profile = match speaker_profile_id.as_deref() {
            Some(pid) => self.speaker_profile(pid)?,
            None => None,
        };
        Ok(Some(SubtitlePickerContext {
            subtitle_id,
            conversation_id,
            current_source,
            world_name,
            current_profile,
            session_members,
            saved_profiles,
        }))
    }

    /// 清理路人池中未收藏的临时声纹（保留全部文字字幕、翻译与熟人库）。
    pub fn clear_passerby_profiles(&self) -> AppResult<usize> {
        let mut stmt = self.conn().prepare(
            "SELECT id FROM speaker_profiles WHERE tier = 'passerby'",
        )?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut removed = 0usize;
        for id in ids {
            if self.delete_speaker_profile(&id)? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn speaker_timeline(
        &self,
        profile_id: &str,
        world_filter: Option<&str>,
        query: Option<&str>,
        limit: u32,
        before_id: Option<i64>,
    ) -> AppResult<Option<SpeakerTimelineResponse>> {
        let Some(profile) = self.speaker_profile(profile_id)? else {
            return Ok(None);
        };

        // 统计此人出现过的全部世界
        let mut world_stmt = self.conn().prepare(
            "SELECT world_name, COUNT(*) AS cnt, MAX(created_at) AS last_seen
             FROM subtitles
             WHERE speaker_profile_id = ?1 AND world_name IS NOT NULL AND world_name <> ''
             GROUP BY world_name
             ORDER BY last_seen DESC, cnt DESC",
        )?;
        let worlds = world_stmt
            .query_map(params![profile_id], |row| {
                Ok(SpeakerWorldStat {
                    world_name: row.get(0)?,
                    utterance_count: row.get(1)?,
                    last_seen_at: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        // 统计同场出现的好友（从 room_members JSON 汇总）
        let mut co_stmt = self.conn().prepare(
            "SELECT room_members FROM subtitles
             WHERE speaker_profile_id = ?1 AND room_members IS NOT NULL AND room_members <> ''
             ORDER BY id DESC LIMIT 400",
        )?;
        let mut co_counts: HashMap<String, (String, Option<String>, i64)> = HashMap::new();
        let co_rows = co_stmt.query_map(params![profile_id], |row| row.get::<_, String>(0))?;
        for raw in co_rows {
            let members = parse_room_members(Some(raw?));
            let mut seen_in_row = HashSet::new();
            for member in members {
                if member.is_self {
                    continue;
                }
                if let Some(uid) = profile.vrchat_user_id.as_deref()
                    && member.user_id.as_deref() == Some(uid)
                {
                    continue;
                }
                if member
                    .display_name
                    .eq_ignore_ascii_case(&profile.display_name)
                {
                    continue;
                }
                let key = member
                    .user_id
                    .clone()
                    .unwrap_or_else(|| member.display_name.to_lowercase());
                if !seen_in_row.insert(key.clone()) {
                    continue;
                }
                let entry = co_counts
                    .entry(key)
                    .or_insert_with(|| (member.display_name.clone(), member.user_id.clone(), 0));
                entry.2 += 1;
            }
        }
        let mut co_present: Vec<SpeakerCoPresentStat> = co_counts
            .into_values()
            .map(|(display_name, user_id, count)| SpeakerCoPresentStat {
                display_name,
                user_id,
                count,
            })
            .collect();
        co_present.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.display_name.cmp(&b.display_name))
        });
        co_present.truncate(24);

        let fetch_limit = limit.clamp(1, 200).saturating_add(1) as i64;
        let world_clean = clean_opt_text(world_filter, 128);
        let q_pattern = query
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| format!("%{}%", q.to_lowercase()));

        let mut stmt = self.conn().prepare(
            "SELECT s.id, s.conversation_id,
                    COALESCE(c.custom_title, c.summary_title, c.automatic_title),
                    s.text, s.language, s.source, s.created_at,
                    s.speaker_profile_id, p.display_name, p.color, s.world_name, s.room_members,
                    (s.audio_path IS NOT NULL AND s.audio_path <> ''),
                    COALESCE(s.audio_kept, 0)
             FROM subtitles AS s
             LEFT JOIN speaker_profiles AS p ON p.id = s.speaker_profile_id
             LEFT JOIN conversations AS c ON c.id = s.conversation_id
             WHERE s.speaker_profile_id = ?1
               AND (?2 IS NULL OR s.world_name = ?2)
               AND (?3 IS NULL OR lower(s.text) LIKE ?3 OR EXISTS (
                    SELECT 1 FROM subtitle_translations AS t
                    WHERE t.subtitle_id = s.id AND lower(t.text) LIKE ?3
               ))
               AND (?4 IS NULL OR s.id < ?4)
             ORDER BY s.id DESC
             LIMIT ?5",
        )?;
        let mut items = stmt
            .query_map(
                params![profile_id, world_clean, q_pattern, before_id, fetch_limit],
                |row| {
                    let has_audio = row.get::<_, i64>(12)? != 0;
                    Ok(SpeakerTimelineItem {
                        subtitle_id: row.get(0)?,
                        conversation_id: row.get(1)?,
                        conversation_title: row.get(2)?,
                        text: row.get(3)?,
                        language: row.get(4)?,
                        source: row.get(5)?,
                        created_at: row.get(6)?,
                        speaker_profile_id: row.get(7)?,
                        speaker_name: row.get(8)?,
                        speaker_color: row.get(9)?,
                        world_name: row.get(10)?,
                        room_members: parse_room_members(row.get(11)?),
                        has_audio,
                        audio_kept: has_audio && row.get::<_, i64>(13)? != 0,
                        translations: Vec::new(),
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;

        let has_more = items.len() > limit.clamp(1, 200) as usize;
        if has_more {
            items.truncate(limit.clamp(1, 200) as usize);
        }
        let next_before_id = has_more
            .then(|| items.last().map(|item| item.subtitle_id))
            .flatten();
        self.attach_timeline_translations(&mut items)?;

        Ok(Some(SpeakerTimelineResponse {
            profile,
            worlds,
            co_present,
            items,
            has_more,
            next_before_id,
        }))
    }

    pub fn list_recorded_worlds(&self, query: Option<&str>) -> AppResult<Vec<WorldSummary>> {
        let pattern = query
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| format!("%{}%", q.to_lowercase()));
        let mut stmt = self.conn().prepare(
            "SELECT s.world_name,
                    COUNT(*) AS utterance_count,
                    COUNT(DISTINCT s.speaker_profile_id) AS speaker_count,
                    MAX(s.created_at) AS last_seen_at
             FROM subtitles AS s
             WHERE s.world_name IS NOT NULL AND s.world_name <> ''
               AND (?1 IS NULL OR lower(s.world_name) LIKE ?1)
             GROUP BY s.world_name
             ORDER BY last_seen_at DESC, utterance_count DESC
             LIMIT 200",
        )?;
        let mut worlds = stmt
            .query_map(params![pattern], |row| {
                Ok(WorldSummary {
                    world_name: row.get(0)?,
                    utterance_count: row.get(1)?,
                    speaker_count: row.get(2)?,
                    speakers: Vec::new(),
                    last_seen_at: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut sp_stmt = self.conn().prepare(
            "SELECT DISTINCT p.display_name
             FROM subtitles AS s
             INNER JOIN speaker_profiles AS p ON p.id = s.speaker_profile_id
             WHERE s.world_name = ?1
             ORDER BY p.last_seen_at DESC
             LIMIT 8",
        )?;
        for world in &mut worlds {
            world.speakers = sp_stmt
                .query_map(params![&world.world_name], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
        }
        Ok(worlds)
    }

    pub fn world_timeline(
        &self,
        world_name: &str,
        query: Option<&str>,
        limit: u32,
        before_id: Option<i64>,
    ) -> AppResult<WorldTimelineResponse> {
        let clean_world = clean_opt_text(Some(world_name), 128)
            .ok_or_else(|| AppError::validation("world_name cannot be empty"))?;
        let fetch_limit = limit.clamp(1, 200).saturating_add(1) as i64;
        let q_pattern = query
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| format!("%{}%", q.to_lowercase()));

        let mut stmt = self.conn().prepare(
            "SELECT s.id, s.conversation_id,
                    COALESCE(c.custom_title, c.summary_title, c.automatic_title),
                    s.text, s.language, s.source, s.created_at,
                    s.speaker_profile_id, p.display_name, p.color, s.world_name, s.room_members,
                    (s.audio_path IS NOT NULL AND s.audio_path <> ''),
                    COALESCE(s.audio_kept, 0)
             FROM subtitles AS s
             LEFT JOIN speaker_profiles AS p ON p.id = s.speaker_profile_id
             LEFT JOIN conversations AS c ON c.id = s.conversation_id
             WHERE s.world_name = ?1
               AND (?2 IS NULL OR lower(s.text) LIKE ?2 OR EXISTS (
                    SELECT 1 FROM subtitle_translations AS t
                    WHERE t.subtitle_id = s.id AND lower(t.text) LIKE ?2
               ))
               AND (?3 IS NULL OR s.id < ?3)
             ORDER BY s.id DESC
             LIMIT ?4",
        )?;
        let mut items = stmt
            .query_map(
                params![&clean_world, q_pattern, before_id, fetch_limit],
                |row| {
                    let has_audio = row.get::<_, i64>(12)? != 0;
                    Ok(SpeakerTimelineItem {
                        subtitle_id: row.get(0)?,
                        conversation_id: row.get(1)?,
                        conversation_title: row.get(2)?,
                        text: row.get(3)?,
                        language: row.get(4)?,
                        source: row.get(5)?,
                        created_at: row.get(6)?,
                        speaker_profile_id: row.get(7)?,
                        speaker_name: row.get(8)?,
                        speaker_color: row.get(9)?,
                        world_name: row.get(10)?,
                        room_members: parse_room_members(row.get(11)?),
                        has_audio,
                        audio_kept: has_audio && row.get::<_, i64>(13)? != 0,
                        translations: Vec::new(),
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;

        let has_more = items.len() > limit.clamp(1, 200) as usize;
        if has_more {
            items.truncate(limit.clamp(1, 200) as usize);
        }
        let next_before_id = has_more
            .then(|| items.last().map(|item| item.subtitle_id))
            .flatten();
        self.attach_timeline_translations(&mut items)?;

        Ok(WorldTimelineResponse {
            world_name: clean_world,
            items,
            has_more,
            next_before_id,
        })
    }

    fn attach_timeline_translations(&self, items: &mut [SpeakerTimelineItem]) -> AppResult<()> {
        if items.is_empty() {
            return Ok(());
        }
        for item in items.iter_mut() {
            item.translations = self.translations_for_subtitle(item.subtitle_id)?;
        }
        Ok(())
    }

    fn raw_profile(&self, id: &str) -> AppResult<Option<RawProfile>> {
        self.conn()
            .query_row(
                "SELECT id, display_name, vrchat_user_id, notes, tier, embedding, sample_count, last_world_name
                 FROM speaker_profiles WHERE id = ?1",
                params![id],
                |row| {
                    let blob: Option<Vec<u8>> = row.get(5)?;
                    Ok(RawProfile {
                        id: row.get(0)?,
                        display_name: row.get(1)?,
                        vrchat_user_id: row.get(2)?,
                        notes: row.get(3)?,
                        tier: row.get(4)?,
                        embedding: blob.as_deref().and_then(decode_embedding),
                        sample_count: row.get(6)?,
                        last_world_name: row.get(7)?,
                        recent_seconds: None,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    fn raw_profile_by_vrchat_uid(&self, uid: &str) -> AppResult<Option<RawProfile>> {
        self.conn()
            .query_row(
                "SELECT id, display_name, vrchat_user_id, notes, tier, embedding, sample_count, last_world_name
                 FROM speaker_profiles WHERE vrchat_user_id = ?1 LIMIT 1",
                params![uid],
                |row| {
                    let blob: Option<Vec<u8>> = row.get(5)?;
                    Ok(RawProfile {
                        id: row.get(0)?,
                        display_name: row.get(1)?,
                        vrchat_user_id: row.get(2)?,
                        notes: row.get(3)?,
                        tier: row.get(4)?,
                        embedding: blob.as_deref().and_then(decode_embedding),
                        sample_count: row.get(6)?,
                        last_world_name: row.get(7)?,
                        recent_seconds: None,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    fn all_raw_profiles_with_embedding(&self) -> AppResult<Vec<RawProfile>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, display_name, vrchat_user_id, notes, tier, embedding, sample_count, last_world_name,
                    (CAST(strftime('%s', 'now') AS INTEGER) - CAST(strftime('%s', substr(last_seen_at, 1, 19)) AS INTEGER))
             FROM speaker_profiles WHERE embedding IS NOT NULL",
        )?;
        let rows = stmt
            .query_map([], |row| {
                let blob: Option<Vec<u8>> = row.get(5)?;
                Ok(RawProfile {
                    id: row.get(0)?,
                    display_name: row.get(1)?,
                    vrchat_user_id: row.get(2)?,
                    notes: row.get(3)?,
                    tier: row.get(4)?,
                    embedding: blob.as_deref().and_then(decode_embedding),
                    sample_count: row.get(6)?,
                    last_world_name: row.get(7)?,
                    recent_seconds: row.get(8).ok(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn profile_ordinal(&self, id: &str) -> AppResult<u64> {
        let idx: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM speaker_profiles
             WHERE created_at <= (SELECT created_at FROM speaker_profiles WHERE id = ?1)",
            params![id],
            |row| row.get(0),
        )?;
        Ok(idx.saturating_sub(1).max(0) as u64)
    }

    fn next_speaker_number(&self) -> AppResult<i64> {
        let mut n = self
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM speaker_profiles WHERE tier <> 'ignored_world'",
                [],
                |row| row.get::<_, i64>(0),
            )?
            + 1;
        loop {
            let passerby_candidate = format!("路人 #{n}");
            let legacy_candidate = format!("发言人 #{n}");
            let taken = self.conn().query_row(
                "SELECT EXISTS(SELECT 1 FROM speaker_profiles WHERE display_name = ?1 OR display_name = ?2)",
                params![passerby_candidate, legacy_candidate],
                |row| row.get::<_, bool>(0),
            )?;
            if !taken {
                return Ok(n);
            }
            n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Subtitle;

    fn temp_db() -> (tempfile::TempDir, Database) {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("speakers.db")).unwrap();
        (dir, db)
    }

    fn basis(dim: usize, hot: usize) -> Vec<f32> {
        let mut v = vec![0.0_f32; dim];
        v[hot] = 1.0;
        v
    }

    fn make_subtitle(text: &str) -> Subtitle {
        Subtitle {
            id: None,
            conversation_id: None,
            text: text.into(),
            speaker: None,
            language: Some("ja".into()),
            started_at: None,
            ended_at: None,
            source: "speaker".into(),
            created_at: now_iso8601(),
            translations: Vec::new(),
        }
    }

    #[test]
    fn voiceprint_clusters_same_vs_different_speakers_and_records_vrcx_scene() {
        let (_dir, db) = temp_db();
        let mut a1 = basis(192, 0);
        a1[1] = 0.2;
        let mut a2 = basis(192, 0);
        a2[1] = 0.25;
        let mut b1 = basis(192, 5);
        b1[6] = 0.1;

        // Speaker A first utterance in Japan Shrine
        let m1 = db
            .match_or_enroll_speaker(Some(&a1), None, None, Some("Japan Shrine"))
            .unwrap()
            .unwrap();
        assert!(m1.created);
        assert_eq!(m1.matched_by, "new_profile");
        let s1 = db.add_subtitle(&make_subtitle("こんにちは！")).unwrap();
        let members_json = serde_json::to_string(&vec![
            SceneMember {
                display_name: "Kazumi".into(),
                user_id: Some("usr_kazumi".into()),
                is_self: false,
                is_friend: true,
            },
            SceneMember {
                display_name: "Me".into(),
                user_id: Some("usr_self".into()),
                is_self: true,
                is_friend: false,
            },
        ])
        .unwrap();
        db.set_subtitle_scene_context(s1.id.unwrap(), Some("Japan Shrine"), Some(&members_json))
            .unwrap();
        db.attach_subtitle_speaker_profile(s1.id.unwrap(), &m1.profile.id, &m1.identity)
            .unwrap();

        // Speaker A second utterance in Fuji Cafe -> should match SAME profile!
        let m2 = db
            .match_or_enroll_speaker(Some(&a2), None, None, Some("Fuji Cafe"))
            .unwrap()
            .unwrap();
        assert!(!m2.created);
        assert_eq!(m2.matched_by, "voiceprint");
        assert_eq!(m2.profile.id, m1.profile.id);
        assert!(m2.confidence > 0.99);
        let s2 = db.add_subtitle(&make_subtitle("また会ったね")).unwrap();
        db.set_subtitle_scene_context(s2.id.unwrap(), Some("Fuji Cafe"), Some(&members_json))
            .unwrap();
        db.attach_subtitle_speaker_profile(s2.id.unwrap(), &m2.profile.id, &m2.identity)
            .unwrap();

        // Speaker B -> new distinct profile!
        let m3 = db
            .match_or_enroll_speaker(Some(&b1), None, None, Some("Japan Shrine"))
            .unwrap()
            .unwrap();
        assert!(m3.created);
        assert_ne!(m3.profile.id, m1.profile.id);

        // Rename Speaker A and bind VRCX user_id -> retroactively updates subtitles.speaker!
        let (renamed, _) = db
            .update_speaker_profile(
                &m1.profile.id,
                SpeakerProfilePatch {
                    display_name: Some("Kazumi".into()),
                    vrchat_user_id: Some("usr_kazumi".into()),
                    notes: Some("爱逛日式世界".into()),
                    color: None,
                    tier: None,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(renamed.display_name, "Kazumi");
        assert_eq!(renamed.vrchat_user_id.as_deref(), Some("usr_kazumi"));
        let sub1 = db.subtitle(s1.id.unwrap()).unwrap().unwrap();
        assert_eq!(
            sub1.speaker
                .as_ref()
                .and_then(|s| s.display_name.as_deref()),
            Some("Kazumi")
        );

        // Timeline + World filter + Recorded Worlds
        let tl = db
            .speaker_timeline(&m1.profile.id, None, None, 50, None)
            .unwrap()
            .unwrap();
        assert_eq!(tl.items.len(), 2);
        assert_eq!(tl.worlds.len(), 2);

        let tl_filtered = db
            .speaker_timeline(&m1.profile.id, Some("Japan Shrine"), None, 50, None)
            .unwrap()
            .unwrap();
        assert_eq!(tl_filtered.items.len(), 1);
        assert_eq!(tl_filtered.items[0].text, "こんにちは！");

        let worlds = db.list_recorded_worlds(None).unwrap();
        assert_eq!(worlds.len(), 2);
    }

    #[test]
    fn merge_speaker_profiles_combines_history_and_centroids() {
        let (_dir, db) = temp_db();
        let m1 = db
            .match_or_enroll_speaker(Some(&basis(192, 0)), None, None, Some("Lobby"))
            .unwrap()
            .unwrap();
        let m2 = db
            .match_or_enroll_speaker(Some(&basis(192, 1)), None, None, Some("Lobby"))
            .unwrap()
            .unwrap();
        let s1 = db.add_subtitle(&make_subtitle("line A")).unwrap();
        db.attach_subtitle_speaker_profile(s1.id.unwrap(), &m1.profile.id, &m1.identity)
            .unwrap();
        let s2 = db.add_subtitle(&make_subtitle("line B")).unwrap();
        db.attach_subtitle_speaker_profile(s2.id.unwrap(), &m2.profile.id, &m2.identity)
            .unwrap();

        let (merged, _) = db
            .merge_speaker_profiles(&m2.profile.id, &m1.profile.id)
            .unwrap();
        assert_eq!(merged.sample_count, 2);
        assert_eq!(merged.utterance_count, 2);
        assert!(db.speaker_profile(&m2.profile.id).unwrap().is_none());
    }

    #[test]
    fn speaker_settings_persists_and_sanitizes_microphone_asr_engine() {
        let (_dir, db) = temp_db();
        let initial = db.speaker_settings().unwrap();
        assert_eq!(initial.microphone_asr_engine, "auto_chinese");

        let updated = db
            .update_speaker_settings(SpeakerSettings {
                microphone_asr_engine: "funasr_nano".into(),
                ..initial.clone()
            })
            .unwrap();
        assert_eq!(updated.microphone_asr_engine, "funasr_nano");
        assert_eq!(
            db.speaker_settings().unwrap().microphone_asr_engine,
            "funasr_nano"
        );

        let sanitized = db
            .update_speaker_settings(SpeakerSettings {
                microphone_asr_engine: "invalid_engine".into(),
                ..updated
            })
            .unwrap();
        assert_eq!(sanitized.microphone_asr_engine, "auto_chinese");
    }

    #[test]
    fn wav_stitch_and_conversation_audio_summary_deduplicate_and_filter_speakers() {
        let (dir, db) = temp_db();
        let rec_dir = dir.path().join("recordings");

        let alice = db
            .create_speaker_profile("Alice", None, None, None)
            .unwrap();
        let bob = db.create_speaker_profile("Bob", None, None, None).unwrap();

        // Voiceprint enrollment into an existing profile updates centroid & sample_count
        let enrolled1 = db
            .enroll_embedding_into_profile(&alice.id, &basis(192, 0))
            .unwrap()
            .unwrap();
        assert!(enrolled1.has_voiceprint);
        assert_eq!(enrolled1.sample_count, 1);
        let enrolled2 = db
            .enroll_embedding_into_profile(&alice.id, &basis(192, 0))
            .unwrap()
            .unwrap();
        assert_eq!(enrolled2.sample_count, 2);

        // Two split sentences for Alice sharing ONE wav file + 1 Bob + 1 Self mic + 1 Unassigned
        let s1 = db.add_subtitle(&make_subtitle("Hello Alice 1")).unwrap();
        let conv_id = s1.conversation_id.clone().unwrap();
        let s2 = db.add_subtitle(&make_subtitle("Hello Alice 2")).unwrap();
        let s3 = db.add_subtitle(&make_subtitle("Hi from Bob")).unwrap();
        let mut mic_sub = make_subtitle("My own mic line");
        mic_sub.source = "microphone".into();
        let s4 = db.add_subtitle(&mic_sub).unwrap();
        let s5 = db.add_subtitle(&make_subtitle("Unknown person")).unwrap();

        db.assign_subtitle_speaker(s1.id.unwrap(), Some(&alice.id))
            .unwrap();
        db.assign_subtitle_speaker(s2.id.unwrap(), Some(&alice.id))
            .unwrap();
        db.assign_subtitle_speaker(s3.id.unwrap(), Some(&bob.id))
            .unwrap();

        let p_alice =
            save_utterance_wav(&rec_dir, &conv_id, s1.id.unwrap(), &vec![0.1; 1600], 16_000)
                .unwrap();
        let p_bob = save_utterance_wav(&rec_dir, &conv_id, s3.id.unwrap(), &vec![0.2; 800], 16_000)
            .unwrap();
        let p_mic = save_utterance_wav(
            &rec_dir,
            &conv_id,
            s4.id.unwrap(),
            &vec![-0.1; 1200],
            16_000,
        )
        .unwrap();
        let p_unassigned =
            save_utterance_wav(&rec_dir, &conv_id, s5.id.unwrap(), &vec![0.05; 400], 16_000)
                .unwrap();

        db.set_subtitle_audio_path(s1.id.unwrap(), &p_alice)
            .unwrap();
        db.set_subtitle_audio_path(s2.id.unwrap(), &p_alice)
            .unwrap(); // shared audio_path!
        db.set_subtitle_audio_path(s3.id.unwrap(), &p_bob).unwrap();
        db.set_subtitle_audio_path(s4.id.unwrap(), &p_mic).unwrap();
        db.set_subtitle_audio_path(s5.id.unwrap(), &p_unassigned)
            .unwrap();

        // Summary deduplicates shared audio_path while counting all utterances
        let summary = db.conversation_audio_summary(&conv_id).unwrap();
        assert_eq!(summary.total_clips, 4);
        let alice_row = summary.speakers.iter().find(|s| s.key == alice.id).unwrap();
        assert_eq!(alice_row.clip_count, 1);
        assert_eq!(alice_row.utterance_count, 2);
        assert!(alice_row.has_voiceprint);
        assert_eq!(alice_row.sample_count, 2);
        assert!(
            summary
                .speakers
                .iter()
                .any(|s| s.key == "microphone" && s.is_self && s.clip_count == 1)
        );
        assert!(
            summary
                .speakers
                .iter()
                .any(|s| s.key == "unassigned" && s.clip_count == 1)
        );

        // Whole conversation export: 4 deduplicated WAVs + 3 gaps of 100ms (1600 samples each)
        let (_, all_rel) = db.conversation_audio_paths(&conv_id, None).unwrap();
        assert_eq!(all_rel.len(), 4);
        let all_full: Vec<std::path::PathBuf> = all_rel.iter().map(|r| rec_dir.join(r)).collect();
        let stitched_all = stitch_wav_files(&all_full, 16_000, 100).unwrap();
        let stitched_path = dir.path().join("whole.wav");
        std::fs::write(&stitched_path, &stitched_all).unwrap();
        let (decoded_all, sr) = read_wav_pcm_f32(&stitched_path).unwrap();
        assert_eq!(sr, 16_000);
        assert_eq!(decoded_all.len(), 1600 + 800 + 1200 + 400 + 3 * 1600);

        // Checked-speaker export: Bob only
        let (_, bob_rel) = db
            .conversation_audio_paths(&conv_id, Some(&[bob.id.clone()]))
            .unwrap();
        assert_eq!(bob_rel, vec![p_bob.clone()]);
        let bob_full: Vec<std::path::PathBuf> = bob_rel.iter().map(|r| rec_dir.join(r)).collect();
        let stitched_bob = stitch_wav_files(&bob_full, 16_000, 320).unwrap();
        let bob_wav_path = dir.path().join("bob.wav");
        std::fs::write(&bob_wav_path, &stitched_bob).unwrap();
        let (decoded_bob, _) = read_wav_pcm_f32(&bob_wav_path).unwrap();
        assert_eq!(decoded_bob.len(), 800);

        // Reassign unassigned utterances in this conversation to Bob & check Bob's full audio paths
        let (moved_ids, moved_paths, _) = db
            .reassign_conversation_speaker(&conv_id, "unassigned", &bob.id)
            .unwrap();
        assert_eq!(moved_ids.len(), 1);
        assert_eq!(moved_paths, vec![p_unassigned.clone()]);
        let (_, bob_all_paths) = db.speaker_audio_paths(&bob.id, None).unwrap();
        assert_eq!(bob_all_paths.len(), 2);

        // Resolve/create assignment works with name-only, binds VRC User ID, and renames auto-profiles in place
        let (created_charlie, charlie_id, _) = db
            .resolve_or_create_profile_for_assignment(
                None,
                None,
                Some("Charlie"),
                Some("Lobby"),
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(created_charlie.display_name, "Charlie");
        assert_eq!(charlie_id.display_name.as_deref(), Some("Charlie"));

        let uid_upper = "USR_00000000-0000-4000-8000-0000000000AB";
        let (bound_charlie, bound_id, _) = db
            .resolve_or_create_profile_for_assignment(
                Some(&created_charlie.id),
                Some(uid_upper),
                Some("Charlie"),
                None,
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            bound_charlie.vrchat_user_id.as_deref(),
            Some("usr_00000000-0000-4000-8000-0000000000ab")
        );
        assert_eq!(
            bound_id.user_id.as_deref(),
            Some("usr_00000000-0000-4000-8000-0000000000ab")
        );
    }

    #[test]
    fn short_clip_adaptation_anti_pollution_and_consolidate_duplicates() {
        let (_dir, db) = temp_db();
        // Build primary speaker A with embedding along dim 0
        let a_main = basis(192, 0);
        let m1 = db
            .match_or_enroll_speaker_with_duration(Some(&a_main), None, None, None, Some(2.5))
            .unwrap()
            .unwrap();
        assert!(m1.created);
        let s1 = db.add_subtitle(&make_subtitle("Main line 1")).unwrap();
        db.attach_subtitle_speaker_profile(s1.id.unwrap(), &m1.profile.id, &m1.identity)
            .unwrap();

        // A 0.9s noisy short clip orthogonal to A must NOT pollute DB by minting a brand-new auto-profile
        let b_short = basis(192, 50);
        let short_res = db
            .match_or_enroll_speaker_with_duration(Some(&b_short), None, None, None, Some(0.9))
            .unwrap();
        assert!(short_res.is_none());

        // A 1.0s short clip from speaker A with moderate cosine ~0.40 still matches A instead of splitting!
        let mut a_noisy = vec![0.0_f32; 192];
        a_noisy[0] = 0.40;
        a_noisy[1] = (1.0_f32 - 0.16).sqrt();
        let m_short = db
            .match_or_enroll_speaker_with_duration(Some(&a_noisy), None, None, None, Some(1.0))
            .unwrap()
            .unwrap();
        assert_eq!(m_short.profile.id, m1.profile.id);
        assert!(!m_short.created);

        // Simulate legacy fragmented DB: 1 empty ghost auto-profile + 1 duplicate auto-profile with sim ~0.55
        let ghost = db
            .create_speaker_profile("发言人 #99", None, None, None)
            .unwrap();
        db.enroll_embedding_into_profile(&ghost.id, &basis(192, 80))
            .unwrap();

        let dup = db
            .create_speaker_profile("发言人 #100", None, None, None)
            .unwrap();
        let mut dup_emb = vec![0.0_f32; 192];
        dup_emb[0] = 0.55;
        dup_emb[2] = (1.0_f32 - 0.55 * 0.55).sqrt();
        db.enroll_embedding_into_profile(&dup.id, &dup_emb).unwrap();
        let s_dup = db.add_subtitle(&make_subtitle("Split line")).unwrap();
        db.assign_subtitle_speaker(s_dup.id.unwrap(), Some(&dup.id))
            .unwrap();

        let report = db.consolidate_duplicate_speakers(None).unwrap();
        assert_eq!(report.removed_empty_count, 1);
        assert_eq!(report.merged_count, 1);
        assert_eq!(report.remaining_count, 1);
        let remaining = db.speaker_profile(&m1.profile.id).unwrap().unwrap();
        assert_eq!(remaining.utterance_count, 2);
    }

    #[test]
    fn two_tier_vrcx_friend_passerby_world_ignore_and_historical_session_picker() {
        let (dir, db) = temp_db();
        let rec_dir = dir.path().join("recordings");

        // 1) VRCX-0 friend via Player Audio auto-enters main 'saved' library; non-friend goes to 'passerby'
        let friend_emb = basis(192, 10);
        let stranger_emb = basis(192, 20);
        let video_emb = basis(192, 30);

        let m_friend = db
            .match_or_enroll_speaker_with_context(
                Some(&friend_emb),
                Some("usr_00000000-0000-4000-8000-000000000001"),
                Some("Mika"),
                true,
                Some("Cinema World"),
                &["usr_00000000-0000-4000-8000-000000000001".into()],
                &["usr_00000000-0000-4000-8000-000000000001".into()],
                Some(2.2),
            )
            .unwrap()
            .unwrap();
        assert_eq!(m_friend.profile.tier, TIER_SAVED);

        let m_stranger = db
            .match_or_enroll_speaker_with_context(
                Some(&stranger_emb),
                Some("usr_00000000-0000-4000-8000-000000000002"),
                Some("Ken"),
                false,
                Some("Cinema World"),
                &[],
                &[],
                Some(2.0),
            )
            .unwrap()
            .unwrap();
        assert_eq!(m_stranger.profile.tier, TIER_PASSERBY);

        let m_video = db
            .match_or_enroll_speaker_with_context(
                Some(&video_emb),
                None,
                None,
                false,
                Some("Cinema World"),
                &[],
                &[],
                Some(2.5),
            )
            .unwrap()
            .unwrap();
        assert_eq!(m_video.profile.tier, TIER_PASSERBY);
        assert!(m_video.profile.display_name.starts_with("发言人 #"));

        // Main library only shows 'saved' (Mika), hiding Ken & video passerby
        let saved_only = db.list_speaker_profiles_by_tier(None, Some(TIER_SAVED)).unwrap();
        assert_eq!(saved_only.len(), 1);
        assert_eq!(saved_only[0].display_name, "Mika");

        // 2) Record subtitles with historical room_members snapshot & encrypted audio (.vrcsa)
        let members_json = serde_json::to_string(&vec![
            SceneMember {
                display_name: "Mika".into(),
                user_id: Some("usr_00000000-0000-4000-8000-000000000001".into()),
                is_self: false,
                is_friend: true,
            },
            SceneMember {
                display_name: "Hana".into(),
                user_id: Some("usr_00000000-0000-4000-8000-000000000003".into()),
                is_self: false,
                is_friend: true,
            },
            SceneMember {
                display_name: "Ken".into(),
                user_id: Some("usr_00000000-0000-4000-8000-000000000002".into()),
                is_self: false,
                is_friend: false,
            },
            SceneMember {
                display_name: "Me".into(),
                user_id: Some("usr_self".into()),
                is_self: true,
                is_friend: false,
            },
        ])
        .unwrap();

        let s_friend = db.add_subtitle(&make_subtitle("Hey everyone")).unwrap();
        let conv_id = s_friend.conversation_id.clone().unwrap();
        db.set_subtitle_scene_context(s_friend.id.unwrap(), Some("Cinema World"), Some(&members_json))
            .unwrap();
        db.attach_subtitle_speaker_profile(s_friend.id.unwrap(), &m_friend.profile.id, &m_friend.identity)
            .unwrap();

        let s_video = db.add_subtitle(&make_subtitle("Movie dialogue line")).unwrap();
        db.set_subtitle_scene_context(s_video.id.unwrap(), Some("Cinema World"), Some(&members_json))
            .unwrap();
        db.attach_subtitle_speaker_profile(s_video.id.unwrap(), &m_video.profile.id, &m_video.identity)
            .unwrap();

        // Save encrypted audio and verify disk bytes are NOT plaintext WAV while read_wav_pcm_f32 decrypts cleanly
        let enc_rel = save_utterance_wav(&rec_dir, &conv_id, s_video.id.unwrap(), &vec![0.15; 800], 16_000)
            .unwrap();
        assert!(enc_rel.ends_with(".vrcsa"));
        let disk_bytes = std::fs::read(rec_dir.join(&enc_rel)).unwrap();
        assert_ne!(&disk_bytes[0..4], b"RIFF");
        let (pcm, sr) = read_wav_pcm_f32(&rec_dir.join(&enc_rel)).unwrap();
        assert_eq!(sr, 16_000);
        assert_eq!(pcm.len(), 800);

        // 3) Historical picker context (even AFTER leaving world -> empty live_members!):
        //    Elimination puts unmatched players (Hana [friend], Ken) BEFORE already-matched Mika!
        let ctx = db
            .subtitle_picker_context(s_video.id.unwrap(), &[], None)
            .unwrap()
            .unwrap();
        assert_eq!(ctx.saved_profiles.len(), 1);
        assert_eq!(ctx.session_members.len(), 3);
        assert_eq!(ctx.session_members[0].display_name, "Hana");
        assert!(ctx.session_members[0].is_friend);
        assert!(!ctx.session_members[0].already_matched);
        assert_eq!(ctx.session_members[1].display_name, "Ken");
        assert!(!ctx.session_members[1].already_matched);
        assert_eq!(ctx.session_members[2].display_name, "Mika");
        assert!(ctx.session_members[2].already_matched);

        // 4) Mark video subtitle as blacklisted -> strips speaker, marks passerby as ignored_world,
        //    and next utterance with same voice PERMANENTLY resolves as blacklisted even in another world!
        let mark = db.mark_subtitle_as_world(s_video.id.unwrap(), true).unwrap();
        assert_eq!(mark.affected_subtitle_ids, vec![s_video.id.unwrap()]);
        assert_eq!(mark.ignored_profile_id.as_deref(), Some(m_video.profile.id.as_str()));
        let sub_after = db.subtitle(s_video.id.unwrap()).unwrap().unwrap();
        assert_eq!(sub_after.source, "world");

        let next_video = db
            .match_or_enroll_speaker_with_context(
                Some(&video_emb),
                None,
                None,
                false,
                Some("Another World"),
                &[],
                &[],
                Some(2.0),
            )
            .unwrap()
            .unwrap();
        assert_eq!(next_video.matched_by, "ignored_world");
        assert_eq!(next_video.identity.id, crate::mod_ext::pipeline::BLACKLISTED_SPEAKER_ID);
        assert!(db.is_speaker_blacklisted(Some(&video_emb), None).unwrap());
        assert!(!db.is_speaker_blacklisted(Some(&friend_emb), None).unwrap());
        assert!(!db.is_speaker_blacklisted(None, Some("usr_00000000-0000-4000-8000-000000000001")).unwrap());
        db.update_speaker_profile(&m_friend.profile.id, SpeakerProfilePatch {
            tier: Some("ignored_world".into()),
            ..Default::default()
        }).unwrap();
        assert!(db.is_speaker_blacklisted(None, Some("usr_00000000-0000-4000-8000-000000000001")).unwrap());
    }
}
