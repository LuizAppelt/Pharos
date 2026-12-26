use image::GenericImageView;
use serde::{Deserialize, Serialize};

/// An 8-bit sRGB accent color extracted from album cover artwork.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn to_array(self) -> [u8; 3] {
        [self.r, self.g, self.b]
    }

    pub const fn to_rgba_array(self, alpha: u8) -> [u8; 4] {
        [self.r, self.g, self.b, alpha]
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Relative perceptual luminance in `[0.0, 1.0]`.
    pub fn luminance(self) -> f32 {
        (0.2126 * f32::from(self.r) + 0.7152 * f32::from(self.g) + 0.0722 * f32::from(self.b))
            / 255.0
    }
}

impl From<[u8; 3]> for RgbColor {
    fn from(rgb: [u8; 3]) -> Self {
        Self::new(rgb[0], rgb[1], rgb[2])
    }
}

impl From<RgbColor> for [u8; 3] {
    fn from(color: RgbColor) -> Self {
        color.to_array()
    }
}

const HUE_BINS: usize = 36;

#[derive(Default, Clone, Copy)]
struct HueBucket {
    weight: f64,
    r_sum: f64,
    g_sum: f64,
    b_sum: f64,
}

/// Decodes encoded album cover thumbnail bytes (PNG, JPEG, WebP, BMP, GIF)
/// and extracts the dominant vibrant RGB accent color, filtering out
/// near-black, near-white, and transparent pixels.
pub fn extract_vibrant_accent(image_bytes: &[u8]) -> Option<RgbColor> {
    if image_bytes.is_empty() {
        return None;
    }
    let decoded = image::load_from_memory(image_bytes).ok()?;
    let (w, h) = decoded.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let sample = if w > 64 || h > 64 {
        decoded.thumbnail(64, 64)
    } else {
        decoded
    };
    let rgba = sample.to_rgba8();
    extract_vibrant_accent_from_rgba(rgba.width(), rgba.height(), rgba.as_raw())
}

/// Extracts the dominant vibrant RGB accent color from raw 8-bit RGBA pixels.
///
/// Near-black, near-white, and transparent pixels are excluded so dark or white
/// album backgrounds do not wash out the Dynamic Island's adaptive glow.
pub fn extract_vibrant_accent_from_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<RgbColor> {
    let expected_min = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    if width == 0 || height == 0 || rgba.len() < 4 || expected_min == 0 {
        return None;
    }

    let mut buckets = [HueBucket::default(); HUE_BINS];
    let mut fallback_r = 0.0_f64;
    let mut fallback_g = 0.0_f64;
    let mut fallback_b = 0.0_f64;
    let mut fallback_weight = 0.0_f64;

    for px in rgba.chunks_exact(4) {
        let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
        // Skip transparent pixels.
        if a < 128 {
            continue;
        }

        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);

        // Filter out near-black and near-white pixels.
        if is_near_black(r, g, b, max_c) || is_near_white(r, g, b, min_c) {
            continue;
        }

        let (hue_deg, sat, light) = rgb_to_hsl(r, g, b);
        if !(0.10..=0.90).contains(&light) {
            continue;
        }

        // Keep a mild mid-tone fallback in case an album cover is tinted monochrome
        // (e.g. low-saturation sepia) while still devoid of pure black/white.
        let alpha_factor = f64::from(a) / 255.0;
        if sat >= 0.05 {
            let w = alpha_factor * f64::from(sat);
            fallback_r += f64::from(r) * w;
            fallback_g += f64::from(g) * w;
            fallback_b += f64::from(b) * w;
            fallback_weight += w;
        }

        // Chromatic pass: require meaningful saturation so greys don't beat real colors.
        if sat < 0.15 {
            continue;
        }

        // Favor rich saturation and balanced mid-high lightness suitable for glowing accents.
        let lightness_bell = (1.0 - ((light - 0.52).abs() * 1.45)).clamp(0.20, 1.0);
        let vibrance_weight =
            alpha_factor * f64::from(sat.powf(1.6)) * f64::from(lightness_bell);

        let bin = (((hue_deg / 360.0) * HUE_BINS as f32).floor() as usize).min(HUE_BINS - 1);
        buckets[bin].weight += vibrance_weight;
        buckets[bin].r_sum += f64::from(r) * vibrance_weight;
        buckets[bin].g_sum += f64::from(g) * vibrance_weight;
        buckets[bin].b_sum += f64::from(b) * vibrance_weight;
    }

    // Find the dominant vibrant hue bin, pooling small immediate neighbors (+/- 1 bin = +/- 10 deg)
    // so colors sitting on a 10-degree hue boundary are not artificially split.
    let mut best_bin: Option<usize> = None;
    let mut best_pooled_weight = 0.0_f64;

    for i in 0..HUE_BINS {
        if buckets[i].weight <= 0.0 {
            continue;
        }
        let prev = (i + HUE_BINS - 1) % HUE_BINS;
        let next = (i + 1) % HUE_BINS;
        let pooled = buckets[i].weight + 0.35 * (buckets[prev].weight + buckets[next].weight);
        if pooled > best_pooled_weight {
            best_pooled_weight = pooled;
            best_bin = Some(i);
        }
    }

    if let Some(center) = best_bin {
        let prev = (center + HUE_BINS - 1) % HUE_BINS;
        let next = (center + 1) % HUE_BINS;
        let total_w = buckets[center].weight + buckets[prev].weight + buckets[next].weight;
        if total_w > 0.0 {
            let r = ((buckets[center].r_sum + buckets[prev].r_sum + buckets[next].r_sum) / total_w)
                .round()
                .clamp(0.0, 255.0) as u8;
            let g = ((buckets[center].g_sum + buckets[prev].g_sum + buckets[next].g_sum) / total_w)
                .round()
                .clamp(0.0, 255.0) as u8;
            let b = ((buckets[center].b_sum + buckets[prev].b_sum + buckets[next].b_sum) / total_w)
                .round()
                .clamp(0.0, 255.0) as u8;
            return Some(polish_glow_accent(RgbColor::new(r, g, b)));
        }
    }

    if fallback_weight > 0.0 {
        let r = (fallback_r / fallback_weight).round().clamp(0.0, 255.0) as u8;
        let g = (fallback_g / fallback_weight).round().clamp(0.0, 255.0) as u8;
        let b = (fallback_b / fallback_weight).round().clamp(0.0, 255.0) as u8;
        return Some(polish_glow_accent(RgbColor::new(r, g, b)));
    }

    None
}

fn is_near_black(r: u8, g: u8, b: u8, max_c: u8) -> bool {
    if max_c < 30 {
        return true;
    }
    let luma = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    luma < 24.0
}

fn is_near_white(r: u8, g: u8, b: u8, min_c: u8) -> bool {
    if min_c > 228 {
        return true;
    }
    let luma = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    luma > 236.0
}

/// Ensures the extracted accent has healthy visibility against a dark Dynamic Island shell
/// while keeping the album's authentic hue.
fn polish_glow_accent(color: RgbColor) -> RgbColor {
    let (h, s, l) = rgb_to_hsl(color.r, color.g, color.b);
    let target_l = l.clamp(0.36, 0.72);
    let target_s = if s > 0.15 { s.max(0.35) } else { s };
    if (target_l - l).abs() < 0.01 && (target_s - s).abs() < 0.01 {
        color
    } else {
        hsl_to_rgb(h, target_s, target_l)
    }
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = f32::from(r) / 255.0;
    let gf = f32::from(g) / 255.0;
    let bf = f32::from(b) / 255.0;

    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) * 0.5;
    let delta = max - min;

    if delta <= f32::EPSILON {
        return (0.0, 0.0, l);
    }

    let s = if l > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };

    let mut h = if (max - rf).abs() <= f32::EPSILON {
        ((gf - bf) / delta) % 6.0
    } else if (max - gf).abs() <= f32::EPSILON {
        ((bf - rf) / delta) + 2.0
    } else {
        ((rf - gf) / delta) + 4.0
    } * 60.0;

    if h < 0.0 {
        h += 360.0;
    }

    (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb(h_deg: f32, s: f32, l: f32) -> RgbColor {
    if s <= f32::EPSILON {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return RgbColor::new(v, v, v);
    }

    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h_prime = (h_deg.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - ((h_prime % 2.0) - 1.0).abs());
    let (r1, g1, b1) = if h_prime < 1.0 {
        (c, x, 0.0)
    } else if h_prime < 2.0 {
        (x, c, 0.0)
    } else if h_prime < 3.0 {
        (0.0, c, x)
    } else if h_prime < 4.0 {
        (0.0, x, c)
    } else if h_prime < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = l - c * 0.5;
    let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    RgbColor::new(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    fn encode_png(img: &RgbaImage) -> Vec<u8> {
        let mut buf = Vec::new();
        img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .expect("synthetic PNG encode should succeed");
        buf
    }

    #[test]
    fn filters_near_black_and_near_white_to_pick_vibrant_accent() {
        // 80% near-black, 12% near-white, 8% vibrant Spotify-like emerald green.
        let mut img = RgbaImage::from_pixel(20, 20, Rgba([8, 10, 12, 255]));
        for y in 0..5 {
            for x in 0..10 {
                img.put_pixel(x, y, Rgba([248, 250, 252, 255]));
            }
        }
        for y in 14..18 {
            for x in 12..20 {
                img.put_pixel(x, y, Rgba([29, 185, 84, 255]));
            }
        }

        let png = encode_png(&img);
        let accent = extract_vibrant_accent(&png).expect("should find emerald accent");
        assert!(
            accent.g > accent.r + 70 && accent.g > accent.b + 50,
            "expected green-dominant accent, got {accent:?}"
        );
    }

    #[test]
    fn prefers_vibrant_swatch_over_dull_grey_majority() {
        // Majority muted neutral grey (120, 122, 124), minority vibrant crimson-coral (235, 52, 92).
        let mut img = RgbaImage::from_pixel(16, 16, Rgba([120, 122, 124, 255]));
        for y in 4..10 {
            for x in 4..10 {
                img.put_pixel(x, y, Rgba([235, 52, 92, 255]));
            }
        }

        let png = encode_png(&img);
        let accent = extract_vibrant_accent(&png).expect("should extract coral accent");
        assert!(
            accent.r > 180 && accent.r > accent.g + 90,
            "expected vibrant crimson/coral accent, got {accent:?}"
        );
    }

    #[test]
    fn pure_black_and_white_cover_returns_none() {
        let mut img = RgbaImage::from_pixel(12, 12, Rgba([0, 0, 0, 255]));
        for y in 0..6 {
            for x in 0..12 {
                img.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }

        let png = encode_png(&img);
        assert_eq!(extract_vibrant_accent(&png), None);
    }

    #[test]
    fn ignores_transparent_pixels_and_handles_invalid_bytes() {
        let mut img = RgbaImage::from_pixel(10, 10, Rgba([255, 0, 0, 0])); // fully transparent red
        for y in 2..6 {
            for x in 2..6 {
                img.put_pixel(x, y, Rgba([40, 130, 245, 255])); // opaque vibrant azure blue
            }
        }
        let png = encode_png(&img);
        let accent = extract_vibrant_accent(&png).expect("should find opaque blue");
        assert!(
            accent.b > accent.r + 100,
            "expected blue accent ignoring transparent red, got {accent:?}"
        );

        assert_eq!(extract_vibrant_accent(&[]), None);
        assert_eq!(extract_vibrant_accent(b"not-an-image"), None);
    }
}
