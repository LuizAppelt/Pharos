use crate::error::ClipboardError;
use std::io::Cursor;

const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
const BI_ALPHABITFIELDS: u32 = 6;
const MAX_BITMAP_DIMENSION: u32 = 32_768;

/// PNG-encoded bitmap produced from a Windows `CF_DIB` clipboard payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedPng {
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Reads `(width, height)` directly from a PNG file's 24-byte `IHDR` prefix.
pub fn read_png_dimensions(png_bytes: &[u8]) -> Result<(u32, u32), ClipboardError> {
    const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if png_bytes.len() < 24 || png_bytes[0..8] != PNG_SIG || &png_bytes[12..16] != b"IHDR" {
        return Err(ClipboardError::Png(
            "Invalid PNG header or missing IHDR chunk".to_string(),
        ));
    }
    let width = u32::from_be_bytes([png_bytes[16], png_bytes[17], png_bytes[18], png_bytes[19]]);
    let height = u32::from_be_bytes([png_bytes[20], png_bytes[21], png_bytes[22], png_bytes[23]]);
    if width == 0 || height == 0 || width > MAX_BITMAP_DIMENSION || height > MAX_BITMAP_DIMENSION {
        return Err(ClipboardError::Png(format!(
            "Invalid PNG dimensions: {width}x{height}"
        )));
    }
    Ok((width, height))
}

/// Encodes raw RGBA8 pixels (`width * height * 4` bytes, top-down) into PNG bytes.
pub fn encode_rgba_to_png(
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<EncodedPng, ClipboardError> {
    if width == 0 || height == 0 || width > MAX_BITMAP_DIMENSION || height > MAX_BITMAP_DIMENSION {
        return Err(ClipboardError::InvalidDib(format!(
            "Bitmap dimensions out of supported range: {width}x{height}"
        )));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| ClipboardError::InvalidDib("Pixel buffer size overflow".to_string()))?;

    if rgba.len() != expected {
        return Err(ClipboardError::InvalidDib(format!(
            "RGBA buffer length mismatch: expected {expected}, got {}",
            rgba.len()
        )));
    }

    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| ClipboardError::Png(e.to_string()))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| ClipboardError::Png(e.to_string()))?;
    }

    Ok(EncodedPng {
        png_bytes,
        width,
        height,
    })
}

/// Converts a Win32 `CF_DIB` memory block (`BITMAPINFOHEADER` / V4 / V5 + color masks/palette + pixels)
/// into a standard RGBA8 PNG image.
pub fn dib_to_png(dib: &[u8]) -> Result<EncodedPng, ClipboardError> {
    if dib.len() < 40 {
        return Err(ClipboardError::InvalidDib(format!(
            "DIB buffer too short ({} bytes < 40)",
            dib.len()
        )));
    }

    let bi_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize;
    if bi_size < 40 || bi_size > dib.len() {
        return Err(ClipboardError::InvalidDib(format!(
            "Invalid BITMAPINFOHEADER biSize: {bi_size}"
        )));
    }

    let bi_width = i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]);
    let bi_height = i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]);
    let bi_bit_count = u16::from_le_bytes([dib[14], dib[15]]);
    let bi_compression = u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]);
    let bi_clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]);

    if bi_width <= 0 || bi_height == 0 {
        return Err(ClipboardError::InvalidDib(format!(
            "Non-positive DIB dimensions: {bi_width}x{bi_height}"
        )));
    }

    let width = bi_width as u32;
    let height_u64 = i64::from(bi_height).unsigned_abs();
    if width > MAX_BITMAP_DIMENSION || height_u64 > u64::from(MAX_BITMAP_DIMENSION) {
        return Err(ClipboardError::InvalidDib(format!(
            "DIB dimensions exceed safety cap: {width}x{height_u64}"
        )));
    }
    let height = height_u64 as u32;
    let bottom_up = bi_height > 0;

    if !matches!(
        bi_compression,
        BI_RGB | BI_BITFIELDS | BI_ALPHABITFIELDS
    ) {
        return Err(ClipboardError::InvalidDib(format!(
            "Unsupported DIB compression type: {bi_compression}"
        )));
    }

    let w_usize = width as usize;
    let h_usize = height as usize;
    let row_bits = w_usize
        .checked_mul(usize::from(bi_bit_count))
        .ok_or_else(|| ClipboardError::InvalidDib("Row bit width overflow".to_string()))?;
    let stride = ((row_bits + 31) / 32) * 4;
    let required_pixel_bytes = stride
        .checked_mul(h_usize)
        .ok_or_else(|| ClipboardError::InvalidDib("Image pixel byte size overflow".to_string()))?;

    let palette_entries = if bi_bit_count <= 8 {
        if bi_clr_used == 0 {
            1usize << bi_bit_count
        } else {
            bi_clr_used as usize
        }
    } else {
        bi_clr_used as usize
    };
    let palette_bytes = palette_entries
        .checked_mul(4)
        .ok_or_else(|| ClipboardError::InvalidDib("Palette byte size overflow".to_string()))?;

    // Determine color masks and where pixel data begins.
    let mut r_mask: u32 = 0x00FF_0000;
    let mut g_mask: u32 = 0x0000_FF00;
    let mut b_mask: u32 = 0x0000_00FF;
    let mut a_mask: u32 = if bi_bit_count == 32 { 0xFF00_0000 } else { 0 };
    let mut extra_mask_bytes = 0usize;

    if bi_compression == BI_BITFIELDS || bi_compression == BI_ALPHABITFIELDS {
        if bi_size == 40 {
            let mask_count = if bi_compression == BI_ALPHABITFIELDS {
                4
            } else {
                3
            };
            extra_mask_bytes = mask_count * 4;
            if dib.len() < 40 + extra_mask_bytes {
                return Err(ClipboardError::InvalidDib(
                    "DIB too small for BI_BITFIELDS masks".to_string(),
                ));
            }
            r_mask = u32::from_le_bytes([dib[40], dib[41], dib[42], dib[43]]);
            g_mask = u32::from_le_bytes([dib[44], dib[45], dib[46], dib[47]]);
            b_mask = u32::from_le_bytes([dib[48], dib[49], dib[50], dib[51]]);
            a_mask = if mask_count == 4 {
                u32::from_le_bytes([dib[52], dib[53], dib[54], dib[55]])
            } else {
                0
            };
        } else if bi_size >= 52 {
            r_mask = u32::from_le_bytes([dib[40], dib[41], dib[42], dib[43]]);
            g_mask = u32::from_le_bytes([dib[44], dib[45], dib[46], dib[47]]);
            b_mask = u32::from_le_bytes([dib[48], dib[49], dib[50], dib[51]]);
            a_mask = if bi_size >= 56 {
                u32::from_le_bytes([dib[52], dib[53], dib[54], dib[55]])
            } else {
                0
            };
            // Some producers append 12 bytes of trailing masks even after V4/V5 headers.
            if dib.len() == bi_size + 12 + palette_bytes + required_pixel_bytes {
                extra_mask_bytes = 12;
            }
        }
    }

    let palette_offset = bi_size
        .checked_add(extra_mask_bytes)
        .ok_or_else(|| ClipboardError::InvalidDib("Header offset overflow".to_string()))?;
    let pixel_offset = palette_offset
        .checked_add(palette_bytes)
        .ok_or_else(|| ClipboardError::InvalidDib("Pixel offset overflow".to_string()))?;
    let end_offset = pixel_offset
        .checked_add(required_pixel_bytes)
        .ok_or_else(|| ClipboardError::InvalidDib("End offset overflow".to_string()))?;

    if dib.len() < end_offset {
        return Err(ClipboardError::InvalidDib(format!(
            "DIB truncated: need {end_offset} bytes, got {}",
            dib.len()
        )));
    }

    let palette = &dib[palette_offset..pixel_offset];
    let pixels = &dib[pixel_offset..end_offset];
    let mut rgba = vec![0u8; w_usize * h_usize * 4];

    match bi_bit_count {
        32 => {
            let mut any_nonzero_alpha = false;
            for dst_y in 0..h_usize {
                let src_y = if bottom_up { h_usize - 1 - dst_y } else { dst_y };
                let src_row = &pixels[src_y * stride..src_y * stride + w_usize * 4];
                let dst_row = &mut rgba[dst_y * w_usize * 4..(dst_y + 1) * w_usize * 4];

                for x in 0..w_usize {
                    let px = u32::from_le_bytes([
                        src_row[x * 4],
                        src_row[x * 4 + 1],
                        src_row[x * 4 + 2],
                        src_row[x * 4 + 3],
                    ]);
                    let r = extract_masked_channel(px, r_mask);
                    let g = extract_masked_channel(px, g_mask);
                    let b = extract_masked_channel(px, b_mask);
                    let a = if a_mask != 0 {
                        let val = extract_masked_channel(px, a_mask);
                        if val != 0 {
                            any_nonzero_alpha = true;
                        }
                        val
                    } else {
                        255
                    };
                    dst_row[x * 4] = r;
                    dst_row[x * 4 + 1] = g;
                    dst_row[x * 4 + 2] = b;
                    dst_row[x * 4 + 3] = a;
                }
            }
            // GDI BitBlt 32-bpp BGRX DIBs frequently leave every alpha byte as 0x00.
            // Normalize pure-zero alpha plane to opaque 0xFF so screenshots stay visible.
            if a_mask != 0 && !any_nonzero_alpha {
                for chunk in rgba.chunks_exact_mut(4) {
                    chunk[3] = 255;
                }
            }
        }
        24 => {
            for dst_y in 0..h_usize {
                let src_y = if bottom_up { h_usize - 1 - dst_y } else { dst_y };
                let src_row = &pixels[src_y * stride..src_y * stride + stride];
                let dst_row = &mut rgba[dst_y * w_usize * 4..(dst_y + 1) * w_usize * 4];
                for x in 0..w_usize {
                    dst_row[x * 4] = src_row[x * 3 + 2];
                    dst_row[x * 4 + 1] = src_row[x * 3 + 1];
                    dst_row[x * 4 + 2] = src_row[x * 3];
                    dst_row[x * 4 + 3] = 255;
                }
            }
        }
        16 => {
            let (rm, gm, bm) = if bi_compression == BI_BITFIELDS {
                (r_mask, g_mask, b_mask)
            } else {
                (0x7C00, 0x03E0, 0x001F)
            };
            for dst_y in 0..h_usize {
                let src_y = if bottom_up { h_usize - 1 - dst_y } else { dst_y };
                let src_row = &pixels[src_y * stride..src_y * stride + stride];
                let dst_row = &mut rgba[dst_y * w_usize * 4..(dst_y + 1) * w_usize * 4];
                for x in 0..w_usize {
                    let px = u32::from(u16::from_le_bytes([src_row[x * 2], src_row[x * 2 + 1]]));
                    dst_row[x * 4] = extract_masked_channel(px, rm);
                    dst_row[x * 4 + 1] = extract_masked_channel(px, gm);
                    dst_row[x * 4 + 2] = extract_masked_channel(px, bm);
                    dst_row[x * 4 + 3] = 255;
                }
            }
        }
        8 => {
            for dst_y in 0..h_usize {
                let src_y = if bottom_up { h_usize - 1 - dst_y } else { dst_y };
                let src_row = &pixels[src_y * stride..src_y * stride + stride];
                let dst_row = &mut rgba[dst_y * w_usize * 4..(dst_y + 1) * w_usize * 4];
                for x in 0..w_usize {
                    let idx = usize::from(src_row[x]);
                    let (r, g, b) = lookup_palette(palette, idx)?;
                    dst_row[x * 4] = r;
                    dst_row[x * 4 + 1] = g;
                    dst_row[x * 4 + 2] = b;
                    dst_row[x * 4 + 3] = 255;
                }
            }
        }
        4 => {
            for dst_y in 0..h_usize {
                let src_y = if bottom_up { h_usize - 1 - dst_y } else { dst_y };
                let src_row = &pixels[src_y * stride..src_y * stride + stride];
                let dst_row = &mut rgba[dst_y * w_usize * 4..(dst_y + 1) * w_usize * 4];
                for x in 0..w_usize {
                    let byte = src_row[x / 2];
                    let idx = usize::from(if x % 2 == 0 { byte >> 4 } else { byte & 0x0F });
                    let (r, g, b) = lookup_palette(palette, idx)?;
                    dst_row[x * 4] = r;
                    dst_row[x * 4 + 1] = g;
                    dst_row[x * 4 + 2] = b;
                    dst_row[x * 4 + 3] = 255;
                }
            }
        }
        1 => {
            for dst_y in 0..h_usize {
                let src_y = if bottom_up { h_usize - 1 - dst_y } else { dst_y };
                let src_row = &pixels[src_y * stride..src_y * stride + stride];
                let dst_row = &mut rgba[dst_y * w_usize * 4..(dst_y + 1) * w_usize * 4];
                for x in 0..w_usize {
                    let bit = (src_row[x / 8] >> (7 - (x % 8))) & 1;
                    let (r, g, b) = lookup_palette(palette, usize::from(bit))?;
                    dst_row[x * 4] = r;
                    dst_row[x * 4 + 1] = g;
                    dst_row[x * 4 + 2] = b;
                    dst_row[x * 4 + 3] = 255;
                }
            }
        }
        other => {
            return Err(ClipboardError::InvalidDib(format!(
                "Unsupported DIB bit depth: {other}"
            )));
        }
    }

    encode_rgba_to_png(&rgba, width, height)
}

/// Decodes PNG image bytes into a 32-bit bottom-up BGRA Win32 `CF_DIB` buffer
/// ready to be placed onto the Windows clipboard via `SetClipboardData(CF_DIB, ...)`.
pub fn png_to_dib(png_bytes: &[u8]) -> Result<Vec<u8>, ClipboardError> {
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| ClipboardError::Png(e.to_string()))?;

    let buf_size = reader.output_buffer_size();
    let mut decoded = vec![0u8; buf_size];
    let info = reader
        .next_frame(&mut decoded)
        .map_err(|e| ClipboardError::Png(e.to_string()))?;

    let width = info.width;
    let height = info.height;
    if width == 0 || height == 0 || width > MAX_BITMAP_DIMENSION || height > MAX_BITMAP_DIMENSION {
        return Err(ClipboardError::Png(format!(
            "Unsupported PNG dimensions for DIB: {width}x{height}"
        )));
    }

    let w_usize = width as usize;
    let h_usize = height as usize;
    let pixel_bytes = w_usize
        .checked_mul(h_usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| ClipboardError::Png("DIB pixel size overflow".to_string()))?;

    let frame = &decoded[..info.buffer_size()];
    let mut dib = Vec::with_capacity(40 + pixel_bytes);

    // 40-byte BITMAPINFOHEADER
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(width as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&(height as i32).to_le_bytes()); // biHeight (positive = bottom-up)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&BI_RGB.to_le_bytes()); // biCompression
    dib.extend_from_slice(&(pixel_bytes as u32).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    for dst_row_idx in 0..h_usize {
        let src_y = h_usize - 1 - dst_row_idx; // bottom-up row order
        match info.color_type {
            png::ColorType::Rgba => {
                let row = &frame[src_y * w_usize * 4..(src_y + 1) * w_usize * 4];
                for px in row.chunks_exact(4) {
                    dib.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            }
            png::ColorType::Rgb => {
                let row = &frame[src_y * w_usize * 3..(src_y + 1) * w_usize * 3];
                for px in row.chunks_exact(3) {
                    dib.extend_from_slice(&[px[2], px[1], px[0], 255]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                let row = &frame[src_y * w_usize * 2..(src_y + 1) * w_usize * 2];
                for px in row.chunks_exact(2) {
                    dib.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
            }
            png::ColorType::Grayscale => {
                let row = &frame[src_y * w_usize..(src_y + 1) * w_usize];
                for &g in row {
                    dib.extend_from_slice(&[g, g, g, 255]);
                }
            }
            png::ColorType::Indexed => {
                return Err(ClipboardError::Png(
                    "Unexpected unexpanded indexed PNG frame".to_string(),
                ));
            }
        }
    }

    Ok(dib)
}

fn lookup_palette(palette: &[u8], index: usize) -> Result<(u8, u8, u8), ClipboardError> {
    let offset = index
        .checked_mul(4)
        .ok_or_else(|| ClipboardError::InvalidDib("Palette index overflow".to_string()))?;
    if offset + 4 > palette.len() {
        return Err(ClipboardError::InvalidDib(format!(
            "Palette index {index} out of bounds (palette len {})",
            palette.len() / 4
        )));
    }
    Ok((palette[offset + 2], palette[offset + 1], palette[offset]))
}

fn extract_masked_channel(pixel: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max_val = mask >> shift;
    let raw = (pixel & mask) >> shift;
    if max_val == 255 {
        raw as u8
    } else if max_val == 0 {
        0
    } else {
        ((u64::from(raw) * 255 + u64::from(max_val) / 2) / u64::from(max_val)) as u8
    }
}
