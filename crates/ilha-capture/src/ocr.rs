use image::{RgbaImage, imageops};

use crate::error::{CaptureError, Result};
use crate::types::{OcrLine, OcrOutput, OcrWord, Rect};

/// Converts an `RgbaImage` into packed 32-bpp BGRA bytes suitable for WinRT `SoftwareBitmap` (`BitmapPixelFormat::Bgra8`).
pub fn rgba_to_bgra_bytes(image: &RgbaImage) -> Result<Vec<u8>> {
    if image.width() == 0 || image.height() == 0 {
        return Err(CaptureError::InvalidRegion {
            message: "cannot run OCR on a zero-sized image".into(),
        });
    }
    let raw = image.as_raw();
    let mut bgra = Vec::with_capacity(raw.len());
    for px in raw.chunks_exact(4) {
        bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    Ok(bgra)
}

#[cfg(windows)]
mod winrt_ocr {
    use super::*;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Security::Cryptography::CryptographicBuffer;

    /// Converts an `RgbaImage` into a WinRT `SoftwareBitmap` (`BitmapPixelFormat::Bgra8`, `BitmapAlphaMode::Premultiplied`/`Straight`).
    pub fn rgba_to_software_bitmap(image: &RgbaImage) -> Result<SoftwareBitmap> {
        let w = i32::try_from(image.width()).map_err(|_| CaptureError::InvalidRegion {
            message: "OCR image width overflows i32".into(),
        })?;
        let h = i32::try_from(image.height()).map_err(|_| CaptureError::InvalidRegion {
            message: "OCR image height overflows i32".into(),
        })?;

        let bgra = rgba_to_bgra_bytes(image)?;
        let ibuffer = CryptographicBuffer::CreateFromByteArray(&bgra).map_err(|e| {
            CaptureError::OcrFailed(format!("CryptographicBuffer::CreateFromByteArray failed: {e}"))
        })?;

        SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &ibuffer,
            BitmapPixelFormat::Bgra8,
            w,
            h,
            BitmapAlphaMode::Straight,
        )
        .map_err(|e| {
            CaptureError::OcrFailed(format!(
                "SoftwareBitmap::CreateCopyWithAlphaFromBuffer failed: {e}"
            ))
        })
    }

    pub fn available_ocr_languages() -> Vec<String> {
        let Ok(langs) = OcrEngine::AvailableRecognizerLanguages() else {
            return Vec::new();
        };
        let Ok(count) = langs.Size() else {
            return Vec::new();
        };
        let mut tags = Vec::with_capacity(count as usize);
        for idx in 0..count {
            if let Ok(lang) = langs.GetAt(idx)
                && let Ok(tag) = lang.LanguageTag()
            {
                tags.push(tag.to_string_lossy());
            }
        }
        tags
    }

    fn create_ocr_engine(language_tag: Option<&str>) -> Result<OcrEngine> {
        if let Some(tag) = language_tag {
            let htag = windows::core::HSTRING::from(tag);
            let lang = Language::CreateLanguage(&htag).map_err(|e| {
                CaptureError::OcrUnavailable(format!("invalid OCR language tag '{tag}': {e}"))
            })?;
            let supported = OcrEngine::IsLanguageSupported(&lang).unwrap_or(false);
            if !supported {
                return Err(CaptureError::OcrUnavailable(format!(
                    "Windows OCR language pack for '{tag}' is not installed"
                )));
            }
            return OcrEngine::TryCreateFromLanguage(&lang).map_err(|e| {
                CaptureError::OcrUnavailable(format!(
                    "OcrEngine::TryCreateFromLanguage('{tag}') returned unavailable: {e}"
                ))
            });
        }

        // Primary offline path required by specification: user profile languages
        if let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() {
            return Ok(engine);
        }

        // Graceful fallback if primary UI profile language lacks OCR pack while another pack (e.g. en-US) is installed
        if let Ok(langs) = OcrEngine::AvailableRecognizerLanguages()
            && let Ok(size) = langs.Size()
            && size > 0
            && let Ok(first_lang) = langs.GetAt(0)
            && let Ok(engine) = OcrEngine::TryCreateFromLanguage(&first_lang)
        {
            return Ok(engine);
        }

        Err(CaptureError::OcrUnavailable(
            "OcrEngine::TryCreateFromUserProfileLanguages returned null and no Windows OCR language packs are installed on this system".into(),
        ))
    }

    pub fn is_ocr_available() -> bool {
        create_ocr_engine(None).is_ok()
    }

    pub fn recognize_with_language(
        image: &RgbaImage,
        language_tag: Option<&str>,
    ) -> Result<OcrOutput> {
        if image.width() == 0 || image.height() == 0 {
            return Err(CaptureError::InvalidRegion {
                message: "cannot run OCR on empty image".into(),
            });
        }

        let engine = create_ocr_engine(language_tag)?;
        let max_dim = OcrEngine::MaxImageDimension().unwrap_or(4096).max(256);

        let (working_cow, scale_x, scale_y): (std::borrow::Cow<'_, RgbaImage>, f32, f32) =
            if image.width() > max_dim || image.height() > max_dim {
                let ratio = (max_dim as f32 / image.width() as f32)
                    .min(max_dim as f32 / image.height() as f32);
                let nw = ((image.width() as f32 * ratio).floor() as u32).max(1);
                let nh = ((image.height() as f32 * ratio).floor() as u32).max(1);
                let resized =
                    imageops::resize(image, nw, nh, imageops::FilterType::Triangle);
                (
                    std::borrow::Cow::Owned(resized),
                    image.width() as f32 / nw as f32,
                    image.height() as f32 / nh as f32,
                )
            } else {
                (std::borrow::Cow::Borrowed(image), 1.0, 1.0)
            };

        let software_bitmap = rgba_to_software_bitmap(&working_cow)?;
        let async_op = engine
            .RecognizeAsync(&software_bitmap)
            .map_err(|e| CaptureError::OcrFailed(format!("RecognizeAsync start failed: {e}")))?;
        let ocr_result = async_op
            .join()
            .map_err(|e| CaptureError::OcrFailed(format!("RecognizeAsync join failed: {e}")))?;

        let raw_lines = ocr_result
            .Lines()
            .map_err(|e| CaptureError::OcrFailed(format!("OcrResult::Lines failed: {e}")))?;
        let line_count = raw_lines
            .Size()
            .map_err(|e| CaptureError::OcrFailed(format!("OcrLines::Size failed: {e}")))?;

        let mut lines = Vec::with_capacity(line_count as usize);
        for line_idx in 0..line_count {
            let line = raw_lines
                .GetAt(line_idx)
                .map_err(|e| CaptureError::OcrFailed(format!("OcrLines::GetAt failed: {e}")))?;
            let line_text = line
                .Text()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();

            let raw_words = line
                .Words()
                .map_err(|e| CaptureError::OcrFailed(format!("OcrLine::Words failed: {e}")))?;
            let word_count = raw_words
                .Size()
                .map_err(|e| CaptureError::OcrFailed(format!("OcrWords::Size failed: {e}")))?;

            let mut words = Vec::with_capacity(word_count as usize);
            for word_idx in 0..word_count {
                let word = raw_words
                    .GetAt(word_idx)
                    .map_err(|e| CaptureError::OcrFailed(format!("OcrWords::GetAt failed: {e}")))?;
                let word_text = word
                    .Text()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default();
                let wr = word.BoundingRect().map_err(|e| {
                    CaptureError::OcrFailed(format!("OcrWord::BoundingRect failed: {e}"))
                })?;

                let x = (wr.X * scale_x).round() as i32;
                let y = (wr.Y * scale_y).round() as i32;
                let width = (wr.Width.max(0.0) * scale_x).round() as u32;
                let height = (wr.Height.max(0.0) * scale_y).round() as u32;
                words.push(OcrWord {
                    text: word_text,
                    bounds: Rect::new(x, y, width, height),
                });
            }

            lines.push(OcrLine {
                text: line_text,
                words,
            });
        }

        let full_text = if lines.is_empty() {
            ocr_result
                .Text()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default()
        } else if lines.len() == 1 {
            lines[0].text.clone()
        } else {
            lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };

        Ok(OcrOutput { full_text, lines })
    }
}

#[cfg(windows)]
pub use winrt_ocr::rgba_to_software_bitmap;

/// Returns `true` if a local offline Windows OCR recognizer language pack is installed and ready.
pub fn is_ocr_available() -> bool {
    #[cfg(windows)]
    {
        winrt_ocr::is_ocr_available()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Lists installed BCP-47 language tags available to the local offline Windows OCR engine.
pub fn available_ocr_languages() -> Vec<String> {
    #[cfg(windows)]
    {
        winrt_ocr::available_ocr_languages()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Runs native offline Windows OCR (`Windows::Media::Ocr`) on `image` using user profile languages.
///
/// Returns `CaptureError::OcrUnavailable` gracefully if no Windows OCR language packs are installed.
pub fn recognize_text(image: &RgbaImage) -> Result<OcrOutput> {
    #[cfg(windows)]
    {
        winrt_ocr::recognize_with_language(image, None)
    }
    #[cfg(not(windows))]
    {
        let _ = image;
        Err(CaptureError::OcrUnavailable(
            "Windows::Media::Ocr is only available on Windows".into(),
        ))
    }
}

/// Runs native offline Windows OCR (`Windows::Media::Ocr`) targeting a specific BCP-47 `language_tag` (e.g. `"en-US"` or `"pt-BR"`).
pub fn recognize_text_with_language(image: &RgbaImage, language_tag: &str) -> Result<OcrOutput> {
    #[cfg(windows)]
    {
        winrt_ocr::recognize_with_language(image, Some(language_tag))
    }
    #[cfg(not(windows))]
    {
        let _ = (image, language_tag);
        Err(CaptureError::OcrUnavailable(
            "Windows::Media::Ocr is only available on Windows".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::draw_bitmap_text;
    use crate::types::rgb;
    use image::Rgba;

    #[test]
    fn rgba_to_bgra_swizzles_red_and_blue_channels_and_rejects_empty() {
        let empty = RgbaImage::new(0, 0);
        assert!(matches!(
            rgba_to_bgra_bytes(&empty),
            Err(CaptureError::InvalidRegion { .. })
        ));

        let mut img = RgbaImage::new(2, 1);
        img.put_pixel(0, 0, Rgba([240, 120, 30, 255]));
        img.put_pixel(1, 0, Rgba([10, 20, 200, 128]));

        let bgra = rgba_to_bgra_bytes(&img).expect("bgra conversion");
        assert_eq!(bgra, vec![30, 120, 240, 255, 200, 20, 10, 128]);
    }

    #[cfg(windows)]
    #[test]
    fn software_bitmap_conversion_and_live_offline_winrt_ocr() {
        use windows::Graphics::Imaging::BitmapPixelFormat;

        // Build a crisp high-contrast black-on-white synthetic text image with generous quiet margins
        let mut canvas = RgbaImage::from_pixel(560, 160, Rgba(rgb(255, 255, 255)));
        draw_bitmap_text(&mut canvas, 40, 52, "HELLO 2026", 6, 2, rgb(0, 0, 0));

        // 1) Verify SoftwareBitmap conversion pipeline directly
        let sbmp = rgba_to_software_bitmap(&canvas).expect("SoftwareBitmap creation");
        assert_eq!(sbmp.PixelWidth().unwrap(), 560);
        assert_eq!(sbmp.PixelHeight().unwrap(), 160);
        assert_eq!(
            sbmp.BitmapPixelFormat().unwrap(),
            BitmapPixelFormat::Bgra8
        );

        // 2) Verify missing/bogus language tag returns CaptureError::OcrUnavailable cleanly without panicking
        let missing_res = recognize_text_with_language(&canvas, "zz-INVALID");
        assert!(
            matches!(missing_res, Err(CaptureError::OcrUnavailable(_))),
            "expected OcrUnavailable for uninstalled language pack, got {:?}",
            missing_res
        );

        // 3) Run live local WinRT OCR if host has any OCR language pack installed
        if is_ocr_available() {
            let output = recognize_text(&canvas).expect("live WinRT OCR execution");
            let normalized = output.full_text.to_ascii_uppercase();
            assert!(
                normalized.contains("HELLO") || normalized.contains("2026"),
                "expected WinRT OCR to recognize synthetic text 'HELLO 2026', got: {:?}",
                output
            );
            assert!(!output.lines.is_empty());
            assert!(!output.lines[0].words.is_empty());
            for word in &output.lines[0].words {
                assert!(word.bounds.width > 0 && word.bounds.height > 0);
            }
        } else {
            assert!(matches!(
                recognize_text(&canvas),
                Err(CaptureError::OcrUnavailable(_))
            ));
        }
    }
}
