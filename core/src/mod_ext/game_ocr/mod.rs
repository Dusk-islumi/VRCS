//! Game subtitle OCR controller and ASR/OCR race arbiter kept outside `core/src/ocr/`.

pub(crate) mod game_subtitle;

pub(crate) use game_subtitle::{
    GameOcrConfig, GameSubtitleOcrController, OcrRegion, SubtitleRaceArbiter,
    detect_text_language, encode_preview_bmp,
};
