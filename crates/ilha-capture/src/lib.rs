//! `ilha-capture` — Pure-Rust screen freeze, region & clean window capture,
//! anti-aliased vector markup & redaction engine, native offline Windows OCR,
//! and compact animated GIF region recorder for Ilha.

pub mod annotate;
pub mod capture;
pub mod error;
pub mod font;
pub mod gif_recorder;
pub mod ocr;
pub mod types;

pub use image::RgbaImage;

pub use crate::annotate::annotate;
pub use crate::capture::{
    capture_clean_window, capture_primary_monitor, capture_screen_rect, capture_virtual_screen,
    copy_image_to_clipboard, crop_region, encode_dib_bytes, encode_dibv5_bytes,
    enumerate_monitors, list_capturable_windows, save_png,
};
pub use crate::error::{CaptureError, Result};
pub use crate::gif_recorder::{
    GifRecorder, GifRecorderConfig, GifRecordingStats, encode_gif_to_file, encode_gif_to_vec,
};
pub use crate::ocr::{
    available_ocr_languages, is_ocr_available, recognize_text, recognize_text_with_language,
    rgba_to_bgra_bytes,
};
#[cfg(windows)]
pub use crate::ocr::rgba_to_software_bitmap;
pub use crate::types::{
    Annotation, CapturableWindow, Color, FrozenFrame, MonitorBounds, OcrLine, OcrOutput, OcrWord,
    Point, Rect, rgb, rgba,
};
