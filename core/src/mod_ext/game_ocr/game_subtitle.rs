//! Idea B：固定区域游戏字幕本地 OCR 监听 + 与语音识别（ASR）并发竞速与去重融合。

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::mod_ext::pipeline::capture_scene_context;
use crate::models::{Subtitle, now_iso8601};
use crate::ocr::{OcrImage, OcrImageData, TextBlock};
use crate::server::{AppState, db_call};

const DEFAULT_POLL_MS: u64 = 220;
const MIN_POLL_MS: u64 = 120;
const MAX_POLL_MS: u64 = 2000;
const DEFAULT_DEDUP_WINDOW_SECS: u64 = 12;
const DEFAULT_DEDUP_SIMILARITY: f32 = 0.55;
const DEFAULT_PIXEL_DIFF_THRESHOLD: f32 = 2.8;
const TYPEWRITER_MAX_WAIT_MS: u64 = 2200;
const STABILITY_TIME_MS: u64 = 240;
const RAPID_SWAP_FLUSH_MIN_MS: u64 = 160;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OcrRegion {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Default for OcrRegion {
    fn default() -> Self {
        // 典型游戏底部字幕区域（适配 16:9 / 21:9 屏幕）
        Self {
            x: 0.12,
            y: 0.76,
            width: 0.76,
            height: 0.20,
        }
    }
}

impl OcrRegion {
    pub fn clamped(self) -> Self {
        let x = self.x.clamp(0.0, 0.95);
        let y = self.y.clamp(0.0, 0.95);
        let width = self.width.clamp(0.05, 1.0 - x);
        let height = self.height.clamp(0.04, 1.0 - y);
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn full_screen() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }
    }
}

fn default_poll_ms() -> u64 {
    DEFAULT_POLL_MS
}
fn default_min_confidence() -> f32 {
    0.50
}
fn default_pixel_diff() -> f32 {
    DEFAULT_PIXEL_DIFF_THRESHOLD
}
fn default_dedup_window() -> u64 {
    DEFAULT_DEDUP_WINDOW_SECS
}
fn default_dedup_sim() -> f32 {
    DEFAULT_DEDUP_SIMILARITY
}
fn default_true() -> bool {
    true
}
fn default_tracking_mode() -> String {
    "fixed_hud".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameOcrConfig {
    /// 指定监控的显示器索引（None 表示默认主屏）。
    #[serde(default)]
    pub monitor_index: Option<usize>,
    /// 追踪模式：
    /// - `fixed_hud`：固定字幕条 / VR 随头 HUD 字幕（框定区域，抗 3D 转头背景变化）
    /// - `auto_track`：动态追踪模式（宽视野锁定世界空间/转头位移字幕，自动跟随字幕移动）
    #[serde(default = "default_tracking_mode")]
    pub tracking_mode: String,
    #[serde(default)]
    pub region: OcrRegion,
    #[serde(default = "default_poll_ms")]
    pub poll_interval_ms: u64,
    #[serde(default = "default_min_confidence")]
    pub min_confidence: f32,
    #[serde(default = "default_pixel_diff")]
    pub pixel_diff_threshold: f32,
    #[serde(default = "default_dedup_window")]
    pub dedup_window_secs: u64,
    #[serde(default = "default_dedup_sim")]
    pub dedup_similarity: f32,
    #[serde(default = "default_true")]
    pub auto_translate: bool,
}

impl Default for GameOcrConfig {
    fn default() -> Self {
        Self {
            monitor_index: None,
            tracking_mode: default_tracking_mode(),
            region: OcrRegion::default(),
            poll_interval_ms: DEFAULT_POLL_MS,
            min_confidence: default_min_confidence(),
            pixel_diff_threshold: DEFAULT_PIXEL_DIFF_THRESHOLD,
            dedup_window_secs: DEFAULT_DEDUP_WINDOW_SECS,
            dedup_similarity: DEFAULT_DEDUP_SIMILARITY,
            auto_translate: true,
        }
    }
}

impl GameOcrConfig {
    pub fn sanitized(mut self) -> Self {
        self.tracking_mode = match self.tracking_mode.trim() {
            "auto_track" => "auto_track".into(),
            _ => "fixed_hud".into(),
        };
        self.region = self.region.clamped();
        self.poll_interval_ms = self.poll_interval_ms.clamp(MIN_POLL_MS, MAX_POLL_MS);
        self.min_confidence = self.min_confidence.clamp(0.1, 0.99);
        self.pixel_diff_threshold = self.pixel_diff_threshold.clamp(0.5, 40.0);
        self.dedup_window_secs = self.dedup_window_secs.clamp(2, 30);
        self.dedup_similarity = self.dedup_similarity.clamp(0.35, 0.95);
        self
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GameOcrStatus {
    pub running: bool,
    pub config: GameOcrConfig,
    pub ocr_model_ready: bool,
    pub ocr_wins: u64,
    pub asr_wins: u64,
    pub dedup_suppressed: u64,
    pub frames_scanned: u64,
    pub frames_skipped_unchanged: u64,
    pub last_ocr_ms: Option<f64>,
    pub last_text: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GameOcrScanOutcome {
    pub text: String,
    pub ocr_ms: f64,
    pub published: bool,
    pub deduped: bool,
    pub subtitle_id: Option<i64>,
}

#[derive(Clone)]
struct RaceEntry {
    source: &'static str,
    normalized: String,
    subtitle_id: Option<i64>,
    conversation_id: Option<String>,
    at: Instant,
}

#[derive(Default)]
struct ArbiterInner {
    recent: VecDeque<RaceEntry>,
}

/// 线程安全的 OCR ↔ ASR 并发竞速仲裁器（8 秒滑动窗口 + 跨语种文本相似度去重）。
pub struct SubtitleRaceArbiter {
    inner: Mutex<ArbiterInner>,
    window_secs: AtomicU64,
    similarity_x100: AtomicU64,
    pub ocr_wins: AtomicU64,
    pub asr_wins: AtomicU64,
    pub dedup_suppressed: AtomicU64,
}

impl Default for SubtitleRaceArbiter {
    fn default() -> Self {
        Self::new()
    }
}

impl SubtitleRaceArbiter {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(ArbiterInner::default()),
            window_secs: AtomicU64::new(DEFAULT_DEDUP_WINDOW_SECS),
            similarity_x100: AtomicU64::new((DEFAULT_DEDUP_SIMILARITY * 100.0) as u64),
            ocr_wins: AtomicU64::new(0),
            asr_wins: AtomicU64::new(0),
            dedup_suppressed: AtomicU64::new(0),
        }
    }

    pub fn configure(&self, window_secs: u64, similarity: f32) {
        self.window_secs
            .store(window_secs.clamp(2, 30), Ordering::Relaxed);
        self.similarity_x100.store(
            (similarity.clamp(0.35, 0.95) * 100.0).round() as u64,
            Ordering::Relaxed,
        );
    }

    fn prune(inner: &mut ArbiterInner, window: Duration) {
        let now = Instant::now();
        while let Some(front) = inner.recent.front() {
            if now.duration_since(front.at) > window || inner.recent.len() > 32 {
                inner.recent.pop_front();
            } else {
                break;
            }
        }
    }

    /// 当语音识别（ASR）得到一条 speaker 终稿时调用：
    /// 若窗口内已有 OCR 抢先发布了高度相似的句子，则返回 `Some((subtitle_id, conversation_id))`
    /// 指示管线跳过重复字幕弹窗（但仍可把这段语音的声纹/WAV 录音挂接到该字幕上！）。
    pub fn check_asr_against_ocr(&self, text: &str) -> Option<(i64, Option<String>)> {
        let norm = normalize_subtitle(text);
        if norm.is_empty() {
            return None;
        }
        let window = Duration::from_secs(self.window_secs.load(Ordering::Relaxed));
        let threshold = self.similarity_x100.load(Ordering::Relaxed) as f32 / 100.0;
        let mut inner = self.inner.lock().expect("race arbiter lock");
        Self::prune(&mut inner, window);

        for entry in inner.recent.iter().rev() {
            if entry.source == "game_ocr"
                && subtitle_similarity(&entry.normalized, &norm) >= threshold
                && let Some(sid) = entry.subtitle_id
            {
                self.dedup_suppressed.fetch_add(1, Ordering::Relaxed);
                return Some((sid, entry.conversation_id.clone()));
            }
        }

        // 记录 ASR 已发出的句子，避免随后慢半拍的 OCR 重复发出
        inner.recent.push_back(RaceEntry {
            source: "asr",
            normalized: norm,
            subtitle_id: None,
            conversation_id: None,
            at: Instant::now(),
        });
        self.asr_wins.fetch_add(1, Ordering::Relaxed);
        None
    }

    /// 检查 OCR 新识别到的句子是否已在窗口内由 OCR 自身或 ASR 发布过；
    /// 若未重复，返回 true（允许 OCR 立刻抢先发布），发布后需调用 `record_ocr_published`。
    pub fn should_publish_ocr(&self, text: &str) -> bool {
        let norm = normalize_subtitle(text);
        if norm.chars().count() < 2 {
            return false;
        }
        let window = Duration::from_secs(self.window_secs.load(Ordering::Relaxed));
        let threshold = self.similarity_x100.load(Ordering::Relaxed) as f32 / 100.0;
        let mut inner = self.inner.lock().expect("race arbiter lock");
        Self::prune(&mut inner, window);

        for entry in inner.recent.iter().rev() {
            let sim = subtitle_similarity(&entry.normalized, &norm);
            if sim >= threshold {
                if entry.source == "asr" {
                    self.dedup_suppressed.fetch_add(1, Ordering::Relaxed);
                }
                return false;
            }
        }
        true
    }

    pub fn record_ocr_published(
        &self,
        text: &str,
        subtitle_id: i64,
        conversation_id: Option<String>,
    ) {
        let norm = normalize_subtitle(text);
        if norm.is_empty() {
            return;
        }
        let window = Duration::from_secs(self.window_secs.load(Ordering::Relaxed));
        let mut inner = self.inner.lock().expect("race arbiter lock");
        Self::prune(&mut inner, window);
        inner.recent.push_back(RaceEntry {
            source: "game_ocr",
            normalized: norm,
            subtitle_id: Some(subtitle_id),
            conversation_id,
            at: Instant::now(),
        });
        self.ocr_wins.fetch_add(1, Ordering::Relaxed);
    }

    /// 当游戏字幕 OCR 刚刚抢先发布了完整句子时，判断当前正在逐字跳动的 ASR 草稿
    /// 是否已经包含在该 OCR 字幕中——若是，则静默吸收这条重复草稿，避免界面上
    /// “上面已有干净 OCR 字幕、下面又跳出一行 ASR 打字机草稿”的双重跳动。
    /// 若玩家听到的是画面外/无字幕的语音，相似度不达标则会原样正常显示。
    pub fn is_covered_by_recent_ocr(&self, partial_text: &str) -> bool {
        let norm = normalize_subtitle(partial_text);
        let compact_len = norm.chars().filter(|c| !c.is_whitespace()).count();
        if compact_len < 6 {
            return false;
        }
        let window = Duration::from_secs(self.window_secs.load(Ordering::Relaxed));
        let threshold = self.similarity_x100.load(Ordering::Relaxed) as f32 / 100.0;
        let mut inner = self.inner.lock().expect("race arbiter lock");
        Self::prune(&mut inner, window);

        let partial_compact: String = norm.chars().filter(|c| !c.is_whitespace()).collect();
        for entry in inner.recent.iter().rev() {
            if entry.source != "game_ocr" {
                continue;
            }
            if subtitle_similarity(&entry.normalized, &norm) >= threshold {
                return true;
            }
            let ocr_compact: String = entry
                .normalized
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if partial_compact.len() >= 8 && ocr_compact.contains(&partial_compact) {
                return true;
            }
        }
        false
    }
}

/// 基于 Unicode 字符分布自动推断字幕文本语种（避免 OCR 字幕 `language=None` 导致无法触发本地多语种路由）。
pub(crate) fn detect_text_language(text: &str, hint: Option<&str>) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return hint.map(str::to_owned);
    }
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut hanzi = 0usize;
    let mut cyrillic = 0usize;
    let mut latin = 0usize;
    let mut german_markers = 0usize;
    let mut french_markers = 0usize;
    let mut spanish_markers = 0usize;

    for ch in trimmed.chars() {
        match ch {
            '\u{3040}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff66}'..='\u{ff9f}' => {
                kana += 1;
            }
            '\u{ac00}'..='\u{d7af}' | '\u{1100}'..='\u{11ff}' => hangul += 1,
            '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}' => hanzi += 1,
            '\u{0400}'..='\u{04ff}' => cyrillic += 1,
            c if c.is_ascii_alphabetic() => latin += 1,
            'ä' | 'ö' | 'ü' | 'ß' | 'Ä' | 'Ö' | 'Ü' => {
                latin += 1;
                german_markers += 1;
            }
            'é' | 'è' | 'ê' | 'ë' | 'ç' | 'à' | 'ù' | 'ô' | 'î' | 'œ' => {
                latin += 1;
                french_markers += 1;
            }
            'ñ' | 'á' | 'í' | 'ó' | 'ú' | '¿' | '¡' => {
                latin += 1;
                spanish_markers += 1;
            }
            _ => {}
        }
    }

    if kana >= 1 {
        return Some("ja".into());
    }
    if hangul >= 2 || (hangul >= 1 && hangul >= latin) {
        return Some("ko".into());
    }
    if cyrillic >= 2 {
        return Some("ru".into());
    }
    if hanzi >= 2 && hanzi >= latin {
        return Some("zh-Hans".into());
    }
    if latin >= 2 {
        if let Some(h) = hint.map(|s| s.trim().to_ascii_lowercase())
            && !h.is_empty()
            && h != "auto"
            && h != "en"
            && !h.starts_with("en-")
            && matches!(
                h.split('-').next().unwrap_or(""),
                "de" | "fr" | "es" | "it" | "pt" | "nl" | "pl" | "tr" | "vi" | "id"
            )
        {
            return Some(h);
        }
        if german_markers >= 1 && french_markers == 0 {
            return Some("de".into());
        }
        if spanish_markers >= 1 {
            return Some("es".into());
        }
        if french_markers >= 2 {
            return Some("fr".into());
        }
        return Some("en".into());
    }
    hint.filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("auto"))
        .map(str::to_owned)
}

pub(crate) fn normalize_subtitle(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_space = false;
        } else if !prev_space && (ch.is_whitespace() || ch == '-' || ch == '\'') {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_owned()
}

pub(crate) fn subtitle_similarity(a: &str, b: &str) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    // 包含关系检查（例如 OCR 一次扫出两句，ASR 只提交其中完整的一句）
    let a_compact: String = a.chars().filter(|c| !c.is_whitespace()).collect();
    let b_compact: String = b.chars().filter(|c| !c.is_whitespace()).collect();
    if a_compact.is_empty() || b_compact.is_empty() {
        return 0.0;
    }
    let a_len = a_compact.chars().count();
    let b_len = b_compact.chars().count();
    let min_len = a_len.min(b_len);
    let max_len = a_len.max(b_len);
    let containment =
        if min_len >= 4 && (a_compact.contains(&b_compact) || b_compact.contains(&a_compact)) {
            if min_len >= 10 {
                // 完整分句被完整包含（如 2 行游戏字幕包含 ASR 的完整单句）
                0.90_f32.max(min_len as f32 / max_len as f32)
            } else {
                min_len as f32 / max_len as f32
            }
        } else {
            0.0
        };

    // 词级 Jaccard + 短句词覆盖率（适合英文/德文等空格分词语言）
    let words_a: HashSet<&str> = a.split_whitespace().collect();
    let words_b: HashSet<&str> = b.split_whitespace().collect();
    let (word_jaccard, word_subset) = if words_a.len() >= 2 && words_b.len() >= 2 {
        let inter = words_a.intersection(&words_b).count() as f32;
        let union = words_a.union(&words_b).count() as f32;
        let min_words = words_a.len().min(words_b.len());
        let jaccard = if union > 0.0 { inter / union } else { 0.0 };
        let subset = if min_words >= 4 && (inter / min_words as f32) >= 0.82 {
            0.88
        } else {
            0.0
        };
        (jaccard, subset)
    } else {
        (0.0, 0.0)
    };

    // 字符 Bigram Dice（适合中日韩 + 拼写轻微差异容错）
    let bigrams = |s: &str| -> HashSet<(char, char)> {
        let chars: Vec<char> = s.chars().collect();
        chars.windows(2).map(|w| (w[0], w[1])).collect()
    };
    let bg_a = bigrams(&a_compact);
    let bg_b = bigrams(&b_compact);
    let dice = if !bg_a.is_empty() && !bg_b.is_empty() {
        let inter = bg_a.intersection(&bg_b).count() as f32;
        (2.0 * inter) / (bg_a.len() + bg_b.len()) as f32
    } else {
        0.0
    };

    containment.max(word_jaccard).max(word_subset).max(dice)
}

pub(crate) fn crop_rgba(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    region: OcrRegion,
) -> Result<(Vec<u8>, u32, u32), String> {
    if src_w == 0 || src_h == 0 || src.len() != src_w as usize * src_h as usize * 4 {
        return Err("Invalid RGBA frame buffer".into());
    }
    let r = region.clamped();
    let x0 = ((r.x * src_w as f32).floor() as u32).min(src_w.saturating_sub(1));
    let y0 = ((r.y * src_h as f32).floor() as u32).min(src_h.saturating_sub(1));
    let cw = ((r.width * src_w as f32).round() as u32)
        .max(1)
        .min(src_w - x0);
    let ch = ((r.height * src_h as f32).round() as u32)
        .max(1)
        .min(src_h - y0);
    let mut out = vec![0u8; cw as usize * ch as usize * 4];
    let src_stride = src_w as usize * 4;
    let dst_stride = cw as usize * 4;
    for row in 0..ch as usize {
        let s_off = (y0 as usize + row) * src_stride + x0 as usize * 4;
        let d_off = row * dst_stride;
        out[d_off..d_off + dst_stride].copy_from_slice(&src[s_off..s_off + dst_stride]);
    }
    Ok((out, cw, ch))
}

pub(crate) fn downsample_luma_64x16(rgba: &[u8], w: u32, h: u32) -> [u8; 1024] {
    let mut thumb = [0u8; 1024];
    if w == 0 || h == 0 || rgba.len() < w as usize * h as usize * 4 {
        return thumb;
    }
    for ty in 0..16usize {
        let sy = (ty * h as usize) / 16;
        for tx in 0..64usize {
            let sx = (tx * w as usize) / 64;
            let idx = (sy * w as usize + sx) * 4;
            let r = rgba[idx] as u32;
            let g = rgba[idx + 1] as u32;
            let b = rgba[idx + 2] as u32;
            thumb[ty * 64 + tx] = ((r * 77 + g * 150 + b * 29) >> 8) as u8;
        }
    }
    thumb
}

pub(crate) fn luma_mad(a: &[u8; 1024], b: &[u8; 1024]) -> f32 {
    let sum: u32 = a
        .iter()
        .zip(b.iter())
        .map(|(&x, &y)| x.abs_diff(y) as u32)
        .sum();
    sum as f32 / 1024.0
}

/// 将 RGBA 桌面截图等比缩放到 max_width 内并编码为 24-bit BMP（浏览器原生 `<img>` 秒开，无额外依赖）。
pub(crate) fn encode_preview_bmp(rgba: &[u8], src_w: u32, src_h: u32, max_width: u32) -> Vec<u8> {
    let scale = if src_w > max_width && max_width > 0 {
        max_width as f32 / src_w as f32
    } else {
        1.0
    };
    let dst_w = ((src_w as f32 * scale).round() as u32).max(1);
    let dst_h = ((src_h as f32 * scale).round() as u32).max(1);
    let row_bytes = (dst_w as usize * 3).div_ceil(4) * 4;
    let pixel_bytes = row_bytes * dst_h as usize;
    let file_size = 54 + pixel_bytes;

    let mut out = Vec::with_capacity(file_size);
    // BMP File Header (14 bytes)
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    // DIB Header BITMAPINFOHEADER (40 bytes), positive height = standard bottom-up BMP
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(dst_w as i32).to_le_bytes());
    out.extend_from_slice(&(dst_h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let pad = row_bytes - dst_w as usize * 3;
    for dy in 0..dst_h as usize {
        // bottom-up: row 0 in file corresponds to the bottom row of the image
        let src_row = dst_h as usize - 1 - dy;
        let sy = ((src_row * src_h as usize) / dst_h as usize).min(src_h as usize - 1);
        for dx in 0..dst_w as usize {
            let sx = ((dx * src_w as usize) / dst_w as usize).min(src_w as usize - 1);
            let off = (sy * src_w as usize + sx) * 4;
            out.push(rgba[off + 2]); // B
            out.push(rgba[off + 1]); // G
            out.push(rgba[off]); // R
        }
        for _ in 0..pad {
            out.push(0);
        }
    }
    out
}

fn clean_ocr_piece(raw: &str) -> String {
    // 清理 YouTube 消音占位符（`[_]` / `[ __ ]`）及首尾孤立竖线/噪点
    let mut cleaned = raw.trim().to_owned();
    for noise in ["[ __ ]", "[__]", "[_]", "[ _ ]"] {
        if cleaned.contains(noise) {
            cleaned = cleaned.replace(noise, " ");
        }
    }
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    // 至少包含一个字母、数字或中日韩字符，避免纯符号误检（如 `|`、`...`、`-`）
    if collapsed.chars().any(|c| c.is_alphanumeric()) {
        collapsed
    } else {
        String::new()
    }
}

fn join_ocr_pieces(pieces: &[String]) -> String {
    let mut joined = String::new();
    for piece in pieces {
        if piece.is_empty() {
            continue;
        }
        if !joined.is_empty() {
            let last_ascii = joined.chars().last().is_some_and(|c| c.is_ascii());
            let first_ascii = piece.chars().next().is_some_and(|c| c.is_ascii());
            if last_ascii && first_ascii {
                joined.push(' ');
            }
        }
        joined.push_str(piece);
    }
    joined.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 按自适应行高将 OCR 文本框聚类为结构化多行文本（从上到下、行内从左到右）。
pub(crate) fn extract_ocr_lines(blocks: &[TextBlock], min_confidence: f32) -> Vec<String> {
    struct BlockGeom {
        cy: f32,
        left_x: f32,
        height: f32,
        text: String,
    }

    let mut items: Vec<BlockGeom> = blocks
        .iter()
        .filter(|b| b.confidence >= min_confidence)
        .filter_map(|b| {
            let text = clean_ocr_piece(&b.text);
            if text.is_empty() {
                return None;
            }
            let min_y = b.polygon.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
            let max_y = b
                .polygon
                .iter()
                .map(|p| p[1])
                .fold(f32::NEG_INFINITY, f32::max);
            let left_x = b.polygon.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
            let cy = (min_y + max_y) * 0.5;
            let height = (max_y - min_y).max(12.0);
            Some(BlockGeom {
                cy,
                left_x,
                height,
                text,
            })
        })
        .collect();

    if items.is_empty() {
        return Vec::new();
    }

    let mut heights: Vec<f32> = items.iter().map(|i| i.height).collect();
    heights.sort_by(f32::total_cmp);
    let median_h = heights[heights.len() / 2].clamp(14.0, 96.0);
    let line_tol = (median_h * 0.55).max(12.0);

    items.sort_by(|a, b| a.cy.total_cmp(&b.cy));

    let mut line_groups: Vec<(f32, Vec<BlockGeom>)> = Vec::new();
    for item in items {
        if let Some(last) = line_groups.last_mut()
            && (item.cy - last.0).abs() <= line_tol
        {
            let count = last.1.len() as f32;
            last.0 = (last.0 * count + item.cy) / (count + 1.0);
            last.1.push(item);
        } else {
            let cy = item.cy;
            line_groups.push((cy, vec![item]));
        }
    }

    let mut lines = Vec::with_capacity(line_groups.len());
    for (_, mut group) in line_groups {
        group.sort_by(|a, b| a.left_x.total_cmp(&b.left_x));
        let pieces: Vec<String> = group.into_iter().map(|g| g.text).collect();
        let line = join_ocr_pieces(&pieces);
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}

pub(crate) fn merge_ocr_blocks_to_subtitle(blocks: &[TextBlock], min_confidence: f32) -> String {
    let lines = extract_ocr_lines(blocks, min_confidence);
    join_ocr_pieces(&lines)
}

/// 针对 2 行滚动游戏/视频字幕剥离已输出过的重叠前缀：
/// 1) 若新帧首行（或前几行）与上一帧已发出的行高度一致，直接跳过旧行只留新增行；
/// 2) 若剩余文本头部与上一帧尾部有 >= 3 个词（或 >= 6 个 CJK 字符）重叠，剥离重叠词。
pub(crate) fn strip_rolling_ocr_overlap(
    prev_lines: &[String],
    prev_text: &str,
    new_lines: &[String],
) -> String {
    if new_lines.is_empty() {
        return String::new();
    }
    let prev_full_norm = normalize_subtitle(prev_text);
    let prev_compact: String = prev_full_norm
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let prev_line_norms: Vec<String> = prev_lines
        .iter()
        .map(|l| normalize_subtitle(l))
        .filter(|l| !l.is_empty())
        .collect();

    let mut start_idx = 0usize;
    while start_idx < new_lines.len() {
        let line_norm = normalize_subtitle(&new_lines[start_idx]);
        if line_norm.is_empty() {
            start_idx += 1;
            continue;
        }
        let line_compact: String = line_norm.chars().filter(|c| !c.is_whitespace()).collect();
        let matches_prev_line = prev_line_norms
            .iter()
            .any(|pl| *pl == line_norm || subtitle_similarity(pl, &line_norm) >= 0.78);
        let contained_in_prev = line_compact.chars().count() >= 6
            && !prev_compact.is_empty()
            && prev_compact.contains(&line_compact);
        if matches_prev_line || contained_in_prev {
            start_idx += 1;
        } else {
            break;
        }
    }

    let remaining = &new_lines[start_idx..];
    if remaining.is_empty() {
        return String::new();
    }
    let candidate = join_ocr_pieces(remaining);
    if prev_full_norm.is_empty() {
        return candidate;
    }

    // 词级尾首重叠剥离（适合空格分词的滚动字幕）
    let prev_words: Vec<&str> = prev_full_norm.split_whitespace().collect();
    let cand_tokens: Vec<&str> = candidate.split_whitespace().collect();
    if prev_words.len() >= 3 && cand_tokens.len() >= 3 {
        let cand_norms: Vec<String> = cand_tokens.iter().map(|w| normalize_subtitle(w)).collect();
        let max_k = prev_words.len().min(cand_norms.len()).min(12);
        for k in (3..=max_k).rev() {
            let tail = &prev_words[prev_words.len() - k..];
            let head = &cand_norms[..k];
            if tail.iter().zip(head.iter()).all(|(a, b)| a == b) {
                let stripped = cand_tokens[k..].join(" ");
                return stripped.trim().to_owned();
            }
        }
    }

    // 中日韩字符级尾首重叠剥离（>= 6 字重叠）
    let prev_chars: Vec<char> = prev_text.trim().chars().collect();
    let cand_chars: Vec<char> = candidate.chars().collect();
    if prev_chars.len() >= 6
        && cand_chars.len() >= 6
        && cand_chars
            .iter()
            .any(|c| ('\u{3040}'..='\u{9fff}').contains(c) || ('\u{ac00}'..='\u{d7af}').contains(c))
    {
        let max_k = prev_chars.len().min(cand_chars.len()).min(24);
        for k in (6..=max_k).rev() {
            if prev_chars[prev_chars.len() - k..] == cand_chars[..k] {
                return cand_chars[k..].iter().collect::<String>().trim().to_owned();
            }
        }
    }

    candidate
}

/// 游戏字幕稳定帧 & 打字机防抖状态机：
/// - 淡入/切换半帧不立即发，需连续 2 帧一致或像素静止确认后才发布；
/// - RPG/Galgame 逐字打字机增长时保持静默累积，停顿稳定或超 2.2s 再整句发出；
/// - 字幕瞬间切下一句或消失时，立即冲刷尚未发出的上一句，保证绝不吃字幕；
/// - 滚动两行字幕自动剥离已播过的旧行，只推送增量新句。
#[derive(Default)]
pub(crate) struct OcrStabilityGate {
    pending_lines: Vec<String>,
    pending_text: String,
    pending_norm: String,
    stable_hits: u32,
    first_seen_at: Option<Instant>,
    last_changed_at: Option<Instant>,
    last_emitted_frame_norm: String,
    last_emitted_lines: Vec<String>,
    last_emitted_text: String,
}

/// 帧间严格对称相似度（仅用于稳定性状态机判断两帧画面文字是否几乎完全一致，
/// 不启用子串包含加分，避免“第 1 行已发出、第 2 行刚追加进来”或打字机生长被误判为同一帧）。
fn frame_exact_similarity(a_norm: &str, b_norm: &str) -> f32 {
    if a_norm.is_empty() || b_norm.is_empty() {
        return 0.0;
    }
    if a_norm == b_norm {
        return 1.0;
    }
    let a: Vec<char> = a_norm.chars().filter(|c| !c.is_whitespace()).collect();
    let b: Vec<char> = b_norm.chars().filter(|c| !c.is_whitespace()).collect();
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let len_ratio = a.len().min(b.len()) as f32 / a.len().max(b.len()) as f32;
    if len_ratio < 0.82 {
        return len_ratio * 0.5;
    }
    let bg_a: HashSet<(char, char)> = a.windows(2).map(|w| (w[0], w[1])).collect();
    let bg_b: HashSet<(char, char)> = b.windows(2).map(|w| (w[0], w[1])).collect();
    if bg_a.is_empty() || bg_b.is_empty() {
        return if a == b { 1.0 } else { 0.0 };
    }
    let inter = bg_a.intersection(&bg_b).count() as f32;
    (2.0 * inter) / (bg_a.len() + bg_b.len()) as f32
}

impl OcrStabilityGate {
    pub(crate) fn has_pending(&self) -> bool {
        !self.pending_text.is_empty()
    }

    fn flush_pending(&mut self) -> Option<String> {
        if self.pending_text.is_empty() {
            return None;
        }
        let lines = std::mem::take(&mut self.pending_lines);
        let full_text = std::mem::take(&mut self.pending_text);
        let full_norm = std::mem::take(&mut self.pending_norm);
        self.stable_hits = 0;
        self.first_seen_at = None;
        self.last_changed_at = None;

        if full_norm == self.last_emitted_frame_norm
            || (!self.last_emitted_frame_norm.is_empty()
                && frame_exact_similarity(&self.last_emitted_frame_norm, &full_norm) >= 0.92)
        {
            return None;
        }

        let delta =
            strip_rolling_ocr_overlap(&self.last_emitted_lines, &self.last_emitted_text, &lines);
        self.last_emitted_frame_norm = full_norm;
        self.last_emitted_lines = lines;
        self.last_emitted_text = full_text;

        let delta_norm = normalize_subtitle(&delta);
        if delta_norm.chars().filter(|c| !c.is_whitespace()).count() >= 2 {
            Some(delta)
        } else {
            None
        }
    }

    /// 当画面像素连续未变（被 `luma_mad` 跳过推理）时调用：
    /// 像素静止本身就是最强的“字幕已定格稳定”信号，零额外推理即可立刻定稿！
    pub(crate) fn confirm_unchanged(&mut self, now: Instant) -> Option<String> {
        if self.pending_text.is_empty() {
            return None;
        }
        self.stable_hits = self.stable_hits.saturating_add(1);
        let settled = self.stable_hits >= 2
            || self
                .last_changed_at
                .is_some_and(|t| now.duration_since(t) >= Duration::from_millis(STABILITY_TIME_MS));
        if settled { self.flush_pending() } else { None }
    }

    /// 喂入最新一帧 OCR 识别出的多行文本，返回 0~2 条已稳定可发布的字幕（快速切换时可能先冲刷旧句）。
    pub(crate) fn feed(&mut self, lines: Vec<String>, now: Instant) -> Vec<String> {
        let mut ready = Vec::new();
        if lines.is_empty() {
            // 字幕消失：若上一句还没来得及等第 2 帧确认（且长度足够），先冲刷再清空，防止漏句
            if self
                .pending_norm
                .chars()
                .filter(|c| !c.is_whitespace())
                .count()
                >= 3
                && let Some(flushed) = self.flush_pending()
            {
                ready.push(flushed);
            } else {
                self.pending_lines.clear();
                self.pending_text.clear();
                self.pending_norm.clear();
                self.stable_hits = 0;
                self.first_seen_at = None;
                self.last_changed_at = None;
            }
            // 清屏后允许后续再次出现相同台词（如反复触发的战斗提示）
            self.last_emitted_frame_norm.clear();
            return ready;
        }

        let full_text = join_ocr_pieces(&lines);
        let full_norm = normalize_subtitle(&full_text);
        if full_norm.chars().filter(|c| !c.is_whitespace()).count() < 2 {
            return ready;
        }

        // 与刚刚发布的这一屏几乎完全相同（轻微标点/1字抖动）→ 忽略
        if !self.last_emitted_frame_norm.is_empty()
            && (full_norm == self.last_emitted_frame_norm
                || frame_exact_similarity(&self.last_emitted_frame_norm, &full_norm) >= 0.92)
        {
            self.pending_lines.clear();
            self.pending_text.clear();
            self.pending_norm.clear();
            self.stable_hits = 0;
            self.first_seen_at = None;
            self.last_changed_at = None;
            return ready;
        }

        if self.pending_text.is_empty() {
            self.pending_lines = lines;
            self.pending_text = full_text;
            self.pending_norm = full_norm;
            self.stable_hits = 1;
            self.first_seen_at = Some(now);
            self.last_changed_at = Some(now);
            return ready;
        }

        // 1) 打字机逐字生长（先于稳定性判定检查！新帧以待确认文本为前缀且明显更长）
        let pending_compact: String = self
            .pending_norm
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let full_compact: String = full_norm.chars().filter(|c| !c.is_whitespace()).collect();
        if !pending_compact.is_empty()
            && full_compact.chars().count() >= pending_compact.chars().count() + 2
            && full_compact.starts_with(&pending_compact)
        {
            self.pending_lines = lines;
            self.pending_text = full_text;
            self.pending_norm = full_norm;
            self.stable_hits = 1;
            self.last_changed_at = Some(now);
            if self.first_seen_at.is_some_and(|t| {
                now.duration_since(t) >= Duration::from_millis(TYPEWRITER_MAX_WAIT_MS)
            }) && let Some(emitted) = self.flush_pending()
            {
                ready.push(emitted);
            }
            return ready;
        }

        // 2) 与待确认草稿对称严格一致（字幕定格了）
        if full_norm == self.pending_norm
            || frame_exact_similarity(&self.pending_norm, &full_norm) >= 0.90
        {
            if full_text.chars().count() >= self.pending_text.chars().count() {
                self.pending_lines = lines;
                self.pending_text = full_text;
                self.pending_norm = full_norm;
            }
            self.stable_hits = self.stable_hits.saturating_add(1);
            let settled = self.stable_hits >= 2
                || self.last_changed_at.is_some_and(|t| {
                    now.duration_since(t) >= Duration::from_millis(STABILITY_TIME_MS)
                });
            if settled && let Some(emitted) = self.flush_pending() {
                ready.push(emitted);
            }
            return ready;
        }

        // 3) 字幕快速切换为全新一句：若上一待确认句已稳定存在 >= 160ms，先冲刷，避免快节奏台词漏句
        if pending_compact.chars().count() >= 4
            && self.first_seen_at.is_some_and(|t| {
                now.duration_since(t) >= Duration::from_millis(RAPID_SWAP_FLUSH_MIN_MS)
            })
            && let Some(flushed) = self.flush_pending()
        {
            ready.push(flushed);
        }
        self.pending_lines = lines;
        self.pending_text = full_text;
        self.pending_norm = full_norm;
        self.stable_hits = 1;
        self.first_seen_at = Some(now);
        self.last_changed_at = Some(now);
        ready
    }
}

/// VR / 非固定视角动态字幕追踪器：
/// - 宽视野搜索主字幕簇（自动过滤边角 FPS / 纯数字 HUD 小噪点）；
/// - 锁定后生成外扩安全边距的动态 ROI 紧随字幕位移（转头时自动跟着字幕漂移）；
/// - 连续 2 帧目标移出视野后自动回退宽视野重新捕获。
#[derive(Default)]
pub(crate) struct DynamicSubtitleTracker {
    tracked: Option<OcrRegion>,
    empty_streak: u32,
}

impl DynamicSubtitleTracker {
    pub(crate) fn wide_search_region() -> OcrRegion {
        OcrRegion {
            x: 0.04,
            y: 0.14,
            width: 0.92,
            height: 0.82,
        }
    }

    pub(crate) fn active_region(&self, cfg: &GameOcrConfig) -> OcrRegion {
        if cfg.tracking_mode != "auto_track" {
            return cfg.region;
        }
        self.tracked.unwrap_or_else(Self::wide_search_region)
    }

    pub(crate) fn reset(&mut self) {
        self.tracked = None;
        self.empty_streak = 0;
    }

    /// 从当前裁剪区域内识别出的文本框更新动态追踪框（返回过滤后的主字幕行）。
    pub(crate) fn update_from_blocks(
        &mut self,
        crop_region: OcrRegion,
        crop_w: u32,
        crop_h: u32,
        blocks: &[TextBlock],
        min_confidence: f32,
    ) -> Vec<String> {
        if crop_w == 0 || crop_h == 0 {
            return Vec::new();
        }
        struct Cand<'a> {
            block: &'a TextBlock,
            min_x: f32,
            max_x: f32,
            min_y: f32,
            max_y: f32,
            cy: f32,
            chars: usize,
        }
        let cands: Vec<Cand<'_>> = blocks
            .iter()
            .filter(|b| b.confidence >= min_confidence)
            .filter_map(|b| {
                let cleaned = clean_ocr_piece(&b.text);
                // 过滤掉边角纯数字/FPS 计分板之类的极短噪点
                let alpha_cnt = cleaned.chars().filter(|c| c.is_alphabetic()).count();
                if alpha_cnt < 2 {
                    return None;
                }
                let min_x = b.polygon.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
                let max_x = b
                    .polygon
                    .iter()
                    .map(|p| p[0])
                    .fold(f32::NEG_INFINITY, f32::max);
                let min_y = b.polygon.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
                let max_y = b
                    .polygon
                    .iter()
                    .map(|p| p[1])
                    .fold(f32::NEG_INFINITY, f32::max);
                Some(Cand {
                    block: b,
                    min_x,
                    max_x,
                    min_y,
                    max_y,
                    cy: (min_y + max_y) * 0.5,
                    chars: cleaned.chars().count(),
                })
            })
            .collect();

        if cands.is_empty() {
            self.empty_streak = self.empty_streak.saturating_add(1);
            if self.empty_streak >= 2 {
                self.tracked = None;
                self.empty_streak = 0;
            }
            return Vec::new();
        }
        self.empty_streak = 0;

        // 按垂直接近度把文本块聚成若干候选区域，挑选“字数最多 + 偏中下部”的主字幕簇
        let band_gap = (crop_h as f32 * 0.16).max(48.0);
        let mut sorted_idx: Vec<usize> = (0..cands.len()).collect();
        sorted_idx.sort_by(|&a, &b| cands[a].cy.total_cmp(&cands[b].cy));

        let mut clusters: Vec<Vec<usize>> = Vec::new();
        for idx in sorted_idx {
            if let Some(last) = clusters.last_mut()
                && let Some(&prev_idx) = last.last()
                && (cands[idx].min_y - cands[prev_idx].max_y) <= band_gap
            {
                last.push(idx);
            } else {
                clusters.push(vec![idx]);
            }
        }

        let best_cluster = clusters
            .into_iter()
            .max_by(|a, b| {
                let score = |cluster: &[usize]| -> f32 {
                    let chars: usize = cluster.iter().map(|&i| cands[i].chars).sum();
                    let avg_y: f32 = cluster.iter().map(|&i| cands[i].cy).sum::<f32>()
                        / (cluster.len().max(1) as f32 * crop_h as f32);
                    // 优先字数多且位于中下部（0.45~0.95）的典型字幕/对话板
                    let pos_bonus = if (0.35..=0.95).contains(&avg_y) {
                        1.25
                    } else {
                        1.0
                    };
                    chars as f32 * pos_bonus
                };
                score(a).total_cmp(&score(b))
            })
            .unwrap_or_default();

        let mut bx0 = f32::INFINITY;
        let mut by0 = f32::INFINITY;
        let mut bx1 = f32::NEG_INFINITY;
        let mut by1 = f32::NEG_INFINITY;
        let mut selected_blocks: Vec<TextBlock> = Vec::with_capacity(best_cluster.len());
        for idx in best_cluster {
            let c = &cands[idx];
            bx0 = bx0.min(c.min_x);
            by0 = by0.min(c.min_y);
            bx1 = bx1.max(c.max_x);
            by1 = by1.max(c.max_y);
            selected_blocks.push(c.block.clone());
        }

        // 将局部裁剪坐标映射回整屏归一化坐标，并外扩防转头丢目标的安全边距
        let full_x0 = crop_region.x + (bx0 / crop_w as f32) * crop_region.width;
        let full_y0 = crop_region.y + (by0 / crop_h as f32) * crop_region.height;
        let full_x1 = crop_region.x + (bx1 / crop_w as f32) * crop_region.width;
        let full_y1 = crop_region.y + (by1 / crop_h as f32) * crop_region.height;
        let pad_x = ((full_x1 - full_x0) * 0.22).max(0.10);
        let pad_y = ((full_y1 - full_y0) * 0.65).max(0.12);
        let nx0 = (full_x0 - pad_x).clamp(0.0, 0.90);
        let ny0 = (full_y0 - pad_y).clamp(0.0, 0.90);
        let nx1 = (full_x1 + pad_x).clamp(nx0 + 0.12, 1.0);
        let ny1 = (full_y1 + pad_y).clamp(ny0 + 0.10, 1.0);
        self.tracked = Some(
            OcrRegion {
                x: nx0,
                y: ny0,
                width: nx1 - nx0,
                height: ny1 - ny0,
            }
            .clamped(),
        );

        extract_ocr_lines(&selected_blocks, min_confidence)
    }
}

#[derive(Default)]
struct RuntimeStats {
    frames_scanned: AtomicU64,
    frames_skipped_unchanged: AtomicU64,
    last_ocr_ms: Mutex<Option<f64>>,
    last_text: Mutex<Option<String>>,
    last_error: Mutex<Option<String>>,
}

struct WatcherTask {
    stop: watch::Sender<bool>,
    handle: JoinHandle<()>,
}

pub struct GameSubtitleOcrController {
    config: RwLock<GameOcrConfig>,
    arbiter: Arc<SubtitleRaceArbiter>,
    running: AtomicBool,
    stats: Arc<RuntimeStats>,
    watcher: tokio::sync::Mutex<Option<WatcherTask>>,
}

impl GameSubtitleOcrController {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            config: RwLock::new(GameOcrConfig::default()),
            arbiter: Arc::new(SubtitleRaceArbiter::new()),
            running: AtomicBool::new(false),
            stats: Arc::new(RuntimeStats::default()),
            watcher: tokio::sync::Mutex::new(None),
        })
    }

    pub fn arbiter(&self) -> Arc<SubtitleRaceArbiter> {
        Arc::clone(&self.arbiter)
    }

    pub fn config(&self) -> GameOcrConfig {
        self.config.read().expect("game ocr config lock").clone()
    }

    pub fn update_config(&self, next: GameOcrConfig) -> GameOcrConfig {
        let clean = next.sanitized();
        self.arbiter
            .configure(clean.dedup_window_secs, clean.dedup_similarity);
        *self.config.write().expect("game ocr config lock") = clean.clone();
        clean
    }

    pub async fn status(&self, ocr_model_ready: bool) -> GameOcrStatus {
        GameOcrStatus {
            running: self.running.load(Ordering::SeqCst),
            config: self.config(),
            ocr_model_ready,
            ocr_wins: self.arbiter.ocr_wins.load(Ordering::Relaxed),
            asr_wins: self.arbiter.asr_wins.load(Ordering::Relaxed),
            dedup_suppressed: self.arbiter.dedup_suppressed.load(Ordering::Relaxed),
            frames_scanned: self.stats.frames_scanned.load(Ordering::Relaxed),
            frames_skipped_unchanged: self.stats.frames_skipped_unchanged.load(Ordering::Relaxed),
            last_ocr_ms: *self.stats.last_ocr_ms.lock().expect("ocr ms lock"),
            last_text: self.stats.last_text.lock().expect("ocr text lock").clone(),
            last_error: self.stats.last_error.lock().expect("ocr err lock").clone(),
        }
    }

    pub async fn start(self: &Arc<Self>, state: Arc<AppState>) -> Result<(), String> {
        let mut guard = self.watcher.lock().await;
        if let Some(existing) = guard.as_ref()
            && !existing.handle.is_finished()
        {
            return Ok(());
        }
        let model_status = state.config.local_ocr.model_status().await?;
        if model_status.state != crate::ocr::ModelState::Ready {
            return Err("Local OCR model (PP-OCRv6-Small) is not downloaded yet".into());
        }
        *self.stats.last_error.lock().expect("ocr err lock") = None;
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let mut shutdown_rx = state.integrations.shutdown.clone();
        let controller = Arc::clone(self);
        self.running.store(true, Ordering::SeqCst);

        let handle = tokio::spawn(async move {
            let mut last_thumb: Option<[u8; 1024]> = None;
            let mut last_mode = String::new();
            let mut gate = OcrStabilityGate::default();
            let mut tracker = DynamicSubtitleTracker::default();
            loop {
                let cfg = controller.config();
                if cfg.tracking_mode != last_mode {
                    last_mode = cfg.tracking_mode.clone();
                    last_thumb = None;
                    tracker.reset();
                }
                let effective_poll_ms =
                    if cfg.tracking_mode == "auto_track" && tracker.tracked.is_none() {
                        cfg.poll_interval_ms.max(420)
                    } else {
                        cfg.poll_interval_ms
                    };
                let interval = Duration::from_millis(effective_poll_ms);
                tokio::select! {
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() { break; }
                    }
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() { break; }
                    }
                    _ = tokio::time::sleep(interval) => {}
                }
                if *stop_rx.borrow() || *shutdown_rx.borrow() {
                    break;
                }
                #[cfg(windows)]
                {
                    let monitor_index = cfg.monitor_index;
                    let capture = tokio::task::spawn_blocking(move || {
                        crate::ocr::desktop_capture::capture_monitor(monitor_index, &[])
                    })
                    .await;
                    let frame = match capture {
                        Ok(Ok((frame, _, _))) => frame,
                        Ok(Err(err)) => {
                            *controller.stats.last_error.lock().expect("ocr err lock") = Some(err);
                            continue;
                        }
                        Err(err) => {
                            *controller.stats.last_error.lock().expect("ocr err lock") =
                                Some(err.to_string());
                            continue;
                        }
                    };
                    let active_region = tracker.active_region(&cfg);
                    let Ok((cropped, cw, ch)) =
                        crop_rgba(&frame.pixels, frame.width, frame.height, active_region)
                    else {
                        continue;
                    };
                    let thumb = downsample_luma_64x16(&cropped, cw, ch);
                    let now = Instant::now();
                    if cfg.tracking_mode != "auto_track"
                        && let Some(prev) = last_thumb.as_ref()
                        && luma_mad(prev, &thumb) < cfg.pixel_diff_threshold
                    {
                        controller
                            .stats
                            .frames_skipped_unchanged
                            .fetch_add(1, Ordering::Relaxed);
                        // 画面静止说明字幕已停止淡入/打字机动画：零额外推理即可立刻定稿！
                        if gate.has_pending()
                            && let Some(settled) = gate.confirm_unchanged(now)
                            && let Err(err) = controller
                                .publish_stabilized_text(&state, settled, &cfg)
                                .await
                        {
                            *controller.stats.last_error.lock().expect("ocr err lock") = Some(err);
                        }
                        continue;
                    }
                    last_thumb = Some(thumb);
                    if let Err(err) = controller
                        .process_rgba_crop_with_gate(
                            &state,
                            cropped,
                            cw,
                            ch,
                            active_region,
                            &cfg,
                            &mut gate,
                            &mut tracker,
                            now,
                        )
                        .await
                    {
                        *controller.stats.last_error.lock().expect("ocr err lock") = Some(err);
                    }
                }
                #[cfg(not(windows))]
                {
                    *controller.stats.last_error.lock().expect("ocr err lock") =
                        Some("Desktop game subtitle OCR requires Windows".into());
                    break;
                }
            }
            controller.running.store(false, Ordering::SeqCst);
        });
        *guard = Some(WatcherTask {
            stop: stop_tx,
            handle,
        });
        Ok(())
    }

    pub async fn stop(&self) {
        let mut guard = self.watcher.lock().await;
        if let Some(task) = guard.take() {
            let _ = task.stop.send(true);
            let _ = task.handle.await;
        }
        self.running.store(false, Ordering::SeqCst);
    }

    /// 仅试跑识别指定区域文本（不写入字幕历史、不触发翻译），供截屏框选弹窗实时验证框选精度。
    pub async fn dry_run_rgba_region(
        &self,
        state: &AppState,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        region: OcrRegion,
    ) -> Result<GameOcrScanOutcome, String> {
        let cfg = self.config();
        let (crop, cw, ch) = crop_rgba(&rgba, width, height, region)?;
        let started = Instant::now();
        let (device, gpu_device) = {
            let guard = state.config.config.read().expect("config lock");
            (guard.ocr.device, guard.ocr.gpu_device.clone())
        };
        let [blocks] = state
            .config
            .local_ocr
            .recognize_with_gpu(
                [OcrImage {
                    data: OcrImageData::Rgba(crop),
                    width: cw,
                    height: ch,
                }],
                device,
                gpu_device.as_deref(),
                |_| {},
            )
            .await?;
        let ocr_ms = (started.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0;
        let text = merge_ocr_blocks_to_subtitle(&blocks, cfg.min_confidence);
        Ok(GameOcrScanOutcome {
            text,
            ocr_ms,
            published: false,
            deduped: false,
            subtitle_id: None,
        })
    }

    /// 对指定 RGBA 画面（裁剪后区域）执行真实本地 PP-OCRv6-Small 识别，并参与并发竞速入库与翻译。
    pub async fn scan_rgba_region(
        &self,
        state: &AppState,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        region: Option<OcrRegion>,
    ) -> Result<GameOcrScanOutcome, String> {
        let cfg = self.config();
        let (crop, cw, ch) = match region {
            Some(r) => crop_rgba(&rgba, width, height, r)?,
            None => (rgba, width, height),
        };
        self.process_rgba_crop(state, crop, cw, ch, &cfg).await
    }

    async fn publish_stabilized_text(
        &self,
        state: &AppState,
        text: String,
        cfg: &GameOcrConfig,
    ) -> Result<Option<i64>, String> {
        if text.is_empty() {
            return Ok(None);
        }
        *self.stats.last_text.lock().expect("ocr text lock") = Some(text.clone());
        if !self.arbiter.should_publish_ocr(&text) {
            return Ok(None);
        }
        let (subtitle_id, saved) =
            publish_game_ocr_subtitle(state, text.clone(), cfg.auto_translate)
                .await
                .map_err(|e| e.to_string())?;
        self.arbiter
            .record_ocr_published(&text, subtitle_id, saved.conversation_id.clone());
        Ok(Some(subtitle_id))
    }

    #[allow(clippy::too_many_arguments)]
    async fn process_rgba_crop_with_gate(
        &self,
        state: &AppState,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        crop_region: OcrRegion,
        cfg: &GameOcrConfig,
        gate: &mut OcrStabilityGate,
        tracker: &mut DynamicSubtitleTracker,
        now: Instant,
    ) -> Result<(), String> {
        let started = Instant::now();
        let (device, gpu_device) = {
            let guard = state.config.config.read().expect("config lock");
            (guard.ocr.device, guard.ocr.gpu_device.clone())
        };
        let [blocks] = state
            .config
            .local_ocr
            .recognize_with_gpu(
                [OcrImage {
                    data: OcrImageData::Rgba(rgba),
                    width,
                    height,
                }],
                device,
                gpu_device.as_deref(),
                |_| {},
            )
            .await?;
        let ocr_ms = (started.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0;
        self.stats.frames_scanned.fetch_add(1, Ordering::Relaxed);
        *self.stats.last_ocr_ms.lock().expect("ocr ms lock") = Some(ocr_ms);
        *self.stats.last_error.lock().expect("ocr err lock") = None;

        let lines = if cfg.tracking_mode == "auto_track" {
            tracker.update_from_blocks(crop_region, width, height, &blocks, cfg.min_confidence)
        } else {
            extract_ocr_lines(&blocks, cfg.min_confidence)
        };
        let ready = gate.feed(lines, now);
        for sentence in ready {
            let _ = self.publish_stabilized_text(state, sentence, cfg).await?;
        }
        Ok(())
    }

    async fn process_rgba_crop(
        &self,
        state: &AppState,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        cfg: &GameOcrConfig,
    ) -> Result<GameOcrScanOutcome, String> {
        let started = Instant::now();
        let (device, gpu_device) = {
            let guard = state.config.config.read().expect("config lock");
            (guard.ocr.device, guard.ocr.gpu_device.clone())
        };
        let [blocks] = state
            .config
            .local_ocr
            .recognize_with_gpu(
                [OcrImage {
                    data: OcrImageData::Rgba(rgba),
                    width,
                    height,
                }],
                device,
                gpu_device.as_deref(),
                |_| {},
            )
            .await?;
        let ocr_ms = (started.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0;
        self.stats.frames_scanned.fetch_add(1, Ordering::Relaxed);
        *self.stats.last_ocr_ms.lock().expect("ocr ms lock") = Some(ocr_ms);
        *self.stats.last_error.lock().expect("ocr err lock") = None;

        let text = merge_ocr_blocks_to_subtitle(&blocks, cfg.min_confidence);
        if text.is_empty() {
            return Ok(GameOcrScanOutcome {
                text,
                ocr_ms,
                published: false,
                deduped: false,
                subtitle_id: None,
            });
        }
        *self.stats.last_text.lock().expect("ocr text lock") = Some(text.clone());

        if !self.arbiter.should_publish_ocr(&text) {
            return Ok(GameOcrScanOutcome {
                text,
                ocr_ms,
                published: false,
                deduped: true,
                subtitle_id: None,
            });
        }

        let (subtitle_id, saved) =
            publish_game_ocr_subtitle(state, text.clone(), cfg.auto_translate)
                .await
                .map_err(|e| e.to_string())?;
        self.arbiter
            .record_ocr_published(&text, subtitle_id, saved.conversation_id.clone());

        Ok(GameOcrScanOutcome {
            text,
            ocr_ms,
            published: true,
            deduped: false,
            subtitle_id: Some(subtitle_id),
        })
    }
}

async fn publish_game_ocr_subtitle(
    state: &AppState,
    text: String,
    auto_translate: bool,
) -> crate::error::AppResult<(i64, Subtitle)> {
    let room_snapshot = state.capture.room_context.reader().snapshot();
    let scope_id = room_snapshot.scope_id.clone();
    let (world_name, members) =
        capture_scene_context(Some(&state.integrations.vrcx), &room_snapshot);
    let members_json = (!members.is_empty())
        .then(|| serde_json::to_string(&members).ok())
        .flatten();
    let detected_lang = detect_text_language(&text, None);
    let subtitle = Subtitle {
        id: None,
        conversation_id: None,
        text,
        speaker: None,
        language: detected_lang,
        started_at: None,
        ended_at: None,
        source: "game_ocr".into(),
        created_at: now_iso8601(),
        translations: Vec::new(),
    };
    let catalog = state.content.conversation_catalog_tx.clone();
    let saved = db_call(Arc::clone(&state.content.db), move |db| {
        let saved = db.add_subtitle_in_scope(&subtitle, scope_id.as_deref(), None)?;
        let sid = saved.id.expect("saved game_ocr subtitle id");
        if world_name.is_some() || members_json.is_some() {
            let _ =
                db.set_subtitle_scene_context(sid, world_name.as_deref(), members_json.as_deref());
        }
        crate::db::conversations::publish_latest_catalog(db, &catalog);
        Ok(saved)
    })
    .await?;

    let subtitle_id = saved.id.expect("saved subtitle id");
    let message_id = format!("game-ocr-{subtitle_id}");
    let (targets, prompt, profiles, include_vrcx) = {
        let cfg = state.config.config.read().expect("config lock");
        let resolved = state
            .config
            .language_session
            .read()
            .expect("language session lock")
            .resolve(&cfg);
        let targets = if auto_translate && resolved.translation.mode == "automatic" {
            resolved
                .translation
                .speaker_targets
                .iter()
                .filter(|t| {
                    !saved.language.as_deref().is_some_and(|src| {
                        crate::translation::same_translation_language(src, &t.target_language)
                    })
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        (
            targets,
            resolved.translation.prompt,
            cfg.asr.api_profiles.clone(),
            cfg.vrcx.enabled && cfg.vrcx.include_in_llm_context,
        )
    };
    let output_targets: Vec<String> = targets.iter().map(|t| t.target_language.clone()).collect();
    state.content.subtitle_output.subtitle_stored_with_message(
        saved.clone(),
        !output_targets.is_empty(),
        output_targets,
        &message_id,
    );
    if !targets.is_empty() {
        let _ = state.content.translation_dispatcher.enqueue(
            saved.clone(),
            targets,
            prompt,
            profiles,
            message_id,
            include_vrcx,
            true,
        );
    }
    Ok((subtitle_id, saved))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn race_arbiter_dedupes_matching_asr_after_ocr_win() {
        let arbiter = SubtitleRaceArbiter::new();
        assert!(arbiter.should_publish_ocr("I owe my family and all of you an apology."));
        arbiter.record_ocr_published(
            "I owe my family and all of you an apology.",
            42,
            Some("conv-1".into()),
        );
        // Same OCR frame again -> suppressed
        assert!(!arbiter.should_publish_ocr("I owe my family and all of you an apology"));
        // ASR finishes 800ms later with slight punctuation/word difference -> matched & linked to subtitle 42!
        let matched = arbiter.check_asr_against_ocr("I owe my family and all of you apology");
        assert_eq!(matched, Some((42, Some("conv-1".into()))));
        assert_eq!(arbiter.ocr_wins.load(Ordering::Relaxed), 1);
        assert_eq!(arbiter.dedup_suppressed.load(Ordering::Relaxed), 1);

        // Distinct next sentence -> passes cleanly
        assert!(
            arbiter
                .check_asr_against_ocr("Move out to the courtyard!")
                .is_none()
        );
        assert_eq!(arbiter.asr_wins.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn pixel_diff_detects_subtitle_change_and_skips_static_frames() {
        let mut frame_a = vec![10u8; 256 * 64 * 4];
        let mut frame_b = frame_a.clone();
        let t_a = downsample_luma_64x16(&frame_a, 256, 64);
        let t_b = downsample_luma_64x16(&frame_b, 256, 64);
        assert!(luma_mad(&t_a, &t_b) < 0.01);

        // Draw bright white subtitle band across center of frame_b
        for y in 24..44 {
            for x in 32..224 {
                let off = (y * 256 + x) * 4;
                frame_b[off] = 250;
                frame_b[off + 1] = 250;
                frame_b[off + 2] = 250;
            }
        }
        let t_b2 = downsample_luma_64x16(&frame_b, 256, 64);
        assert!(luma_mad(&t_a, &t_b2) > 20.0);
        // BMP preview header sanity
        let bmp = encode_preview_bmp(&frame_a, 256, 64, 128);
        assert_eq!(&bmp[0..2], b"BM");
        frame_a.clear();
    }

    #[test]
    fn stability_gate_eliminates_typewriter_jitter_and_strips_rolling_overlap() {
        let mut gate = OcrStabilityGate::default();
        let t0 = Instant::now();

        // Typewriter progressive growth: should hold silently until growth stops
        assert!(gate.feed(vec!["If we save".into()], t0).is_empty());
        assert!(
            gate.feed(
                vec!["If we save this world,".into()],
                t0 + Duration::from_millis(200)
            )
            .is_empty()
        );
        assert!(
            gate.feed(
                vec![
                    "If we save this world,".into(),
                    "we save all the citizens.".into()
                ],
                t0 + Duration::from_millis(400),
            )
            .is_empty()
        );
        // Unchanged pixels confirm the subtitle settled -> emits once cleanly!
        let emitted = gate.confirm_unchanged(t0 + Duration::from_millis(620));
        assert_eq!(
            emitted.as_deref(),
            Some("If we save this world, we save all the citizens.")
        );

        // Rolling 2-line caption: old line 2 moves to line 1, new line 2 appears at bottom
        assert!(
            gate.feed(
                vec![
                    "we save all the citizens.".into(),
                    "But we also need resources.".into(),
                ],
                t0 + Duration::from_millis(2000),
            )
            .is_empty()
        );
        let emitted2 = gate.confirm_unchanged(t0 + Duration::from_millis(2220));
        assert_eq!(emitted2.as_deref(), Some("But we also need resources."));

        // Appended second sentence below an already emitted line must NOT be ignored as duplicate frame!
        assert!(
            gate.feed(
                vec![
                    "we save all the citizens.".into(),
                    "But we also need resources.".into(),
                    "Move out to the courtyard!".into(),
                ],
                t0 + Duration::from_millis(3000),
            )
            .is_empty()
        );
        let emitted3 = gate.confirm_unchanged(t0 + Duration::from_millis(3220));
        assert_eq!(emitted3.as_deref(), Some("Move out to the courtyard!"));
    }

    #[test]
    fn arbiter_dedupes_clause_inside_two_sentence_ocr_and_suppresses_matching_partial() {
        let arbiter = SubtitleRaceArbiter::new();
        let ocr_block =
            "galactic war or something. If we save this world, we save all the citizens.";
        assert!(arbiter.should_publish_ocr(ocr_block));
        arbiter.record_ocr_published(ocr_block, 1626, Some("conv-9".into()));

        // Partial ASR overlapping OCR is silently absorbed
        assert!(arbiter.is_covered_by_recent_ocr("If we save this world"));
        // Unrelated off-screen voice is NEVER swallowed
        assert!(!arbiter.is_covered_by_recent_ocr("Watch your flank on the left!"));

        // ASR final sentence contained in the 2-sentence OCR block -> deduped cleanly!
        assert_eq!(
            arbiter.check_asr_against_ocr("If we save this world, we save all the citizens."),
            Some((1626, Some("conv-9".into())))
        );
    }

    #[test]
    fn detects_ocr_script_language_accurately() {
        assert_eq!(
            detect_text_language("うわ、なんかドキドキするな。", Some("en")).as_deref(),
            Some("ja")
        );
        assert_eq!(
            detect_text_language("If we save this world.", None).as_deref(),
            Some("en")
        );
        assert_eq!(
            detect_text_language("안녕하세요 반갑습니다", None).as_deref(),
            Some("ko")
        );
        assert_eq!(
            detect_text_language("Привет, как дела?", None).as_deref(),
            Some("ru")
        );
        assert_eq!(
            detect_text_language("我们今天去玩赛车游戏吧", None).as_deref(),
            Some("zh-Hans")
        );
    }

    #[test]
    fn dynamic_tracker_follows_moving_vr_subtitle_and_recovers_on_loss() {
        let mut tracker = DynamicSubtitleTracker::default();
        let cfg = GameOcrConfig {
            tracking_mode: "auto_track".into(),
            ..GameOcrConfig::default()
        };
        let wide = tracker.active_region(&cfg);
        assert_eq!(wide, DynamicSubtitleTracker::wide_search_region());

        // Frame 1: corner FPS noise + floating world subtitle near center-right
        let blocks = vec![
            TextBlock {
                id: 0,
                text: "90".into(),
                confidence: 0.99,
                polygon: [[10.0, 10.0], [40.0, 10.0], [40.0, 28.0], [10.0, 28.0]],
            },
            TextBlock {
                id: 1,
                text: "Welcome to the VR lounge!".into(),
                confidence: 0.95,
                polygon: [
                    [420.0, 520.0],
                    [820.0, 520.0],
                    [820.0, 560.0],
                    [420.0, 560.0],
                ],
            },
        ];
        let lines = tracker.update_from_blocks(wide, 1000, 1000, &blocks, 0.5);
        assert_eq!(lines, vec!["Welcome to the VR lounge!".to_string()]);
        let locked = tracker.active_region(&cfg);
        assert!(locked.width < wide.width && locked.height < wide.height);

        // Two empty frames after sharp head turn -> resets back to wide search
        assert!(
            tracker
                .update_from_blocks(locked, 500, 300, &[], 0.5)
                .is_empty()
        );
        assert!(tracker.tracked.is_some());
        assert!(
            tracker
                .update_from_blocks(locked, 500, 300, &[], 0.5)
                .is_empty()
        );
        assert!(tracker.tracked.is_none());
    }
}
