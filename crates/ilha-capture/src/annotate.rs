use image::RgbaImage;

use crate::font::{draw_bitmap_text, measure_bitmap_text};
use crate::types::{Annotation, Color, Point, Rect};

/// Applies a sequence of vector markup and redaction annotations onto `image` in order.
pub fn annotate(image: &mut RgbaImage, annotations: &[Annotation]) {
    if image.width() == 0 || image.height() == 0 {
        return;
    }
    for op in annotations {
        match *op {
            Annotation::RectOutline {
                rect,
                color,
                thickness,
            } => draw_rect_outline(image, rect, color, thickness),
            Annotation::Arrow {
                from,
                to,
                color,
                thickness,
            } => draw_arrow(image, from, to, color, thickness),
            Annotation::Highlight { rect, color_alpha } => draw_highlight(image, rect, color_alpha),
            Annotation::NumberMarker {
                center,
                number,
                color,
                radius,
            } => draw_number_marker(image, center, number, color, radius),
            Annotation::Pixelate { rect, block_size } => apply_pixelate(image, rect, block_size),
        }
    }
}

/// Porter-Duff `SrcOver` alpha compositing with anti-aliasing `coverage` in `[0.0, 1.0]`.
#[inline]
pub(crate) fn blend_pixel(image: &mut RgbaImage, x: i32, y: i32, src: Color, coverage: f32) {
    if x < 0 || y < 0 {
        return;
    }
    let (ux, uy) = (x as u32, y as u32);
    if ux >= image.width() || uy >= image.height() {
        return;
    }
    let cov = coverage.clamp(0.0, 1.0);
    if cov <= 0.0 || src[3] == 0 {
        return;
    }

    let sa = (f32::from(src[3]) / 255.0) * cov;
    if sa >= 0.999 {
        image.put_pixel(ux, uy, image::Rgba([src[0], src[1], src[2], 255]));
        return;
    }

    let dst = image.get_pixel(ux, uy).0;
    let da = f32::from(dst[3]) / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-6 {
        return;
    }

    let blend_ch = |s: u8, d: u8| -> u8 {
        let val = (f32::from(s) * sa + f32::from(d) * da * (1.0 - sa)) / out_a;
        val.round().clamp(0.0, 255.0) as u8
    };

    let r = blend_ch(src[0], dst[0]);
    let g = blend_ch(src[1], dst[1]);
    let b = blend_ch(src[2], dst[2]);
    let a = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    image.put_pixel(ux, uy, image::Rgba([r, g, b, a]));
}

fn draw_rect_outline(image: &mut RgbaImage, rect: Rect, color: Color, thickness: u32) {
    if rect.is_empty() || thickness == 0 || color[3] == 0 {
        return;
    }

    let img_bounds = Rect::new(0, 0, image.width(), image.height());
    let Some(vis_outer) = rect.intersect(&img_bounds) else {
        return;
    };

    let t = i64::from(thickness);
    let inner_x0 = i64::from(rect.x) + t;
    let inner_y0 = i64::from(rect.y) + t;
    let inner_x1 = i64::from(rect.right()) - t;
    let inner_y1 = i64::from(rect.bottom()) - t;
    let has_hollow_interior = inner_x1 > inner_x0 && inner_y1 > inner_y0;

    for py in vis_outer.y..vis_outer.bottom() {
        let py64 = i64::from(py);
        let in_y_hole = has_hollow_interior && py64 >= inner_y0 && py64 < inner_y1;
        if in_y_hole {
            // Left border span
            let left_end = (inner_x0 as i32).min(vis_outer.right());
            for px in vis_outer.x..left_end {
                blend_pixel(image, px, py, color, 1.0);
            }
            // Right border span
            let right_start = (inner_x1 as i32).max(vis_outer.x);
            for px in right_start..vis_outer.right() {
                blend_pixel(image, px, py, color, 1.0);
            }
        } else {
            for px in vis_outer.x..vis_outer.right() {
                blend_pixel(image, px, py, color, 1.0);
            }
        }
    }
}

fn draw_highlight(image: &mut RgbaImage, rect: Rect, color_alpha: Color) {
    if rect.is_empty() || color_alpha[3] == 0 {
        return;
    }
    let img_bounds = Rect::new(0, 0, image.width(), image.height());
    let Some(clamped) = rect.intersect(&img_bounds) else {
        return;
    };
    for py in clamped.y..clamped.bottom() {
        for px in clamped.x..clamped.right() {
            blend_pixel(image, px, py, color_alpha, 1.0);
        }
    }
}

/// Signed distance from point `p` to capsule segment `a -> b`.
#[inline]
fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len_sq = vx * vx + vy * vy;
    let h = if len_sq <= 1e-6 {
        0.0
    } else {
        ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
    };
    let dx = wx - vx * h;
    let dy = wy - vy * h;
    (dx * dx + dy * dy).sqrt()
}

/// Signed distance from point `p` to a 2D triangle `(p0, p1, p2)` (negative inside, positive outside).
fn sdf_triangle(
    px: f32,
    py: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
) -> f32 {
    let e0x = x1 - x0;
    let e0y = y1 - y0;
    let e1x = x2 - x1;
    let e1y = y2 - y1;
    let e2x = x0 - x2;
    let e2y = y0 - y2;

    let v0x = px - x0;
    let v0y = py - y0;
    let v1x = px - x1;
    let v1y = py - y1;
    let v2x = px - x2;
    let v2y = py - y2;

    let clamp_proj = |vx: f32, vy: f32, ex: f32, ey: f32| -> (f32, f32) {
        let denom = (ex * ex + ey * ey).max(1e-6);
        let t = ((vx * ex + vy * ey) / denom).clamp(0.0, 1.0);
        (vx - ex * t, vy - ey * t)
    };

    let (pq0x, pq0y) = clamp_proj(v0x, v0y, e0x, e0y);
    let (pq1x, pq1y) = clamp_proj(v1x, v1y, e1x, e1y);
    let (pq2x, pq2y) = clamp_proj(v2x, v2y, e2x, e2y);

    let s = (e0x * e2y - e0y * e2x).signum();
    let d0 = pq0x * pq0x + pq0y * pq0y;
    let d1 = pq1x * pq1x + pq1y * pq1y;
    let d2 = pq2x * pq2x + pq2y * pq2y;
    let min_d_sq = d0.min(d1).min(d2);

    let c0 = s * (v0x * e0y - v0y * e0x);
    let c1 = s * (v1x * e1y - v1y * e1x);
    let c2 = s * (v2x * e2y - v2y * e2x);
    let min_c = c0.min(c1).min(c2);

    -min_d_sq.sqrt() * min_c.signum()
}

fn draw_arrow(image: &mut RgbaImage, from: Point, to: Point, color: Color, thickness: u32) {
    if color[3] == 0 {
        return;
    }
    let t = (thickness.max(1)) as f32;
    let fx = from.x as f32 + 0.5;
    let fy = from.y as f32 + 0.5;
    let tx = to.x as f32 + 0.5;
    let ty = to.y as f32 + 0.5;

    let dx = tx - fx;
    let dy = ty - fy;
    let len = (dx * dx + dy * dy).sqrt();

    if len < 1.0 {
        // Degenerate zero-length arrow: render clean anti-aliased dot at `to`.
        let pad = (t + 2.0).ceil() as i32;
        for py in (to.y - pad)..=(to.y + pad) {
            for px in (to.x - pad)..=(to.x + pad) {
                let dist = ((px as f32 + 0.5 - tx).powi(2) + (py as f32 + 0.5 - ty).powi(2)).sqrt();
                let cov = (t * 0.5 + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    blend_pixel(image, px, py, color, cov);
                }
            }
        }
        return;
    }

    let ux = dx / len;
    let uy = dy / len;
    let nx = -uy;
    let ny = ux;

    let head_len = (t * 4.2).max(11.0).min(len * 0.7);
    let head_half_w = (head_len * 0.58).max(t * 1.7);

    let base_x = tx - ux * head_len;
    let base_y = ty - uy * head_len;
    // Extend shaft slightly past `base` into the arrowhead interior so there is never a gap.
    let shaft_end_x = tx - ux * (head_len * 0.72);
    let shaft_end_y = ty - uy * (head_len * 0.72);

    let wing_lx = base_x + nx * head_half_w;
    let wing_ly = base_y + ny * head_half_w;
    let wing_rx = base_x - nx * head_half_w;
    let wing_ry = base_y - ny * head_half_w;

    let pad = (head_half_w + t + 2.0).ceil();
    let min_x = ((fx.min(tx).min(wing_lx).min(wing_rx) - pad).floor() as i32).max(0);
    let min_y = ((fy.min(ty).min(wing_ly).min(wing_ry) - pad).floor() as i32).max(0);
    let max_x = ((fx.max(tx).max(wing_lx).max(wing_rx) + pad).ceil() as i32)
        .min(image.width() as i32 - 1);
    let max_y = ((fy.max(ty).max(wing_ly).max(wing_ry) + pad).ceil() as i32)
        .min(image.height() as i32 - 1);

    let half_t = t * 0.5;
    for py in min_y..=max_y {
        let cy = py as f32 + 0.5;
        for px in min_x..=max_x {
            let cx = px as f32 + 0.5;
            let sdf_shaft = dist_to_segment(cx, cy, fx, fy, shaft_end_x, shaft_end_y) - half_t;
            let sdf_head = sdf_triangle(cx, cy, tx, ty, wing_lx, wing_ly, wing_rx, wing_ry);
            let sdf = sdf_shaft.min(sdf_head);
            let cov = (0.5 - sdf).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(image, px, py, color, cov);
            }
        }
    }
}

fn draw_number_marker(
    image: &mut RgbaImage,
    center: Point,
    number: u8,
    color: Color,
    radius: u32,
) {
    if radius == 0 || color[3] == 0 {
        return;
    }

    let clamped_num = number.min(99);
    let r = (radius.max(5)) as f32;
    let cx = center.x as f32 + 0.5;
    let cy = center.y as f32 + 0.5;

    let pad = (r + 2.0).ceil() as i32;
    let min_x = (center.x - pad).max(0);
    let min_y = (center.y - pad).max(0);
    let max_x = (center.x + pad).min(image.width() as i32 - 1);
    let max_y = (center.y + pad).min(image.height() as i32 - 1);

    // Draw anti-aliased filled callout disc.
    for py in min_y..=max_y {
        let dy = py as f32 + 0.5 - cy;
        for px in min_x..=max_x {
            let dx = px as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = (r + 0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(image, px, py, color, cov);
            }
        }
    }

    // Pick crisp high-contrast digit color (white on dark/saturated badges, near-black on bright badges).
    let lum = 0.2126 * f32::from(color[0]) + 0.7152 * f32::from(color[1]) + 0.0722 * f32::from(color[2]);
    let digit_color: Color = if lum > 165.0 {
        [16, 18, 22, color[3]]
    } else {
        [255, 255, 255, color[3]]
    };

    let label = clamped_num.to_string();
    let max_diag = if label.len() >= 2 { 6.55_f32 } else { 4.35_f32 };
    let scale = ((r * 0.76) / max_diag).floor().max(1.0) as u32;
    let (tw, th) = measure_bitmap_text(&label, scale, 1);
    let text_x = center.x - (tw as i32) / 2;
    let text_y = center.y - (th as i32) / 2;
    draw_bitmap_text(image, text_x, text_y, &label, scale, 1, digit_color);
}

fn apply_pixelate(image: &mut RgbaImage, rect: Rect, block_size: u32) {
    if rect.is_empty() {
        return;
    }
    let img_bounds = Rect::new(0, 0, image.width(), image.height());
    let Some(clamped) = rect.intersect(&img_bounds) else {
        return;
    };

    let bs = block_size.max(2);
    let start_x = clamped.x as u32;
    let start_y = clamped.y as u32;
    let end_x = start_x + clamped.width;
    let end_y = start_y + clamped.height;

    let mut by = start_y;
    while by < end_y {
        let bh = bs.min(end_y - by);
        let mut bx = start_x;
        while bx < end_x {
            let bw = bs.min(end_x - bx);
            let mut sum_r: u64 = 0;
            let mut sum_g: u64 = 0;
            let mut sum_b: u64 = 0;
            let mut sum_a: u64 = 0;
            let count = u64::from(bw) * u64::from(bh);

            for py in by..(by + bh) {
                for px in bx..(bx + bw) {
                    let p = image.get_pixel(px, py).0;
                    sum_r += u64::from(p[0]);
                    sum_g += u64::from(p[1]);
                    sum_b += u64::from(p[2]);
                    sum_a += u64::from(p[3]);
                }
            }

            let avg = image::Rgba([
                ((sum_r + count / 2) / count) as u8,
                ((sum_g + count / 2) / count) as u8,
                ((sum_b + count / 2) / count) as u8,
                ((sum_a + count / 2) / count) as u8,
            ]);

            for py in by..(by + bh) {
                for px in bx..(bx + bw) {
                    image.put_pixel(px, py, avg);
                }
            }

            bx += bw;
        }
        by += bh;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{rgb, rgba};
    use image::Rgba;

    fn solid_canvas(w: u32, h: u32, c: Color) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba(c))
    }

    #[test]
    fn rect_outline_mutates_border_only_and_leaves_interior_intact() {
        let bg = rgb(20, 22, 28);
        let stroke = rgb(255, 64, 64);
        let mut img = solid_canvas(80, 60, bg);
        annotate(
            &mut img,
            &[Annotation::RectOutline {
                rect: Rect::new(10, 10, 40, 30),
                color: stroke,
                thickness: 3,
            }],
        );

        // Top, left, right, bottom borders are stroked
        assert_eq!(img.get_pixel(25, 11).0, stroke);
        assert_eq!(img.get_pixel(11, 25).0, stroke);
        assert_eq!(img.get_pixel(48, 25).0, stroke);
        assert_eq!(img.get_pixel(25, 38).0, stroke);
        // Interior remains untouched
        assert_eq!(img.get_pixel(25, 25).0, bg);
        // Exterior remains untouched
        assert_eq!(img.get_pixel(5, 5).0, bg);
    }

    #[test]
    fn arrow_renders_shaft_and_wider_arrowhead_near_tip() {
        let bg = rgb(255, 255, 255);
        let ink = rgb(220, 38, 38);
        let mut img = solid_canvas(120, 80, bg);
        annotate(
            &mut img,
            &[Annotation::Arrow {
                from: Point::new(15, 40),
                to: Point::new(100, 40),
                color: ink,
                thickness: 4,
            }],
        );

        // Mid-shaft centerline is painted ink
        assert_eq!(img.get_pixel(45, 40).0, ink);
        // Mid-shaft far above centerline (y = 33, 7px away) is untouched background
        assert_eq!(img.get_pixel(45, 33).0, bg);
        // Near arrowhead base (x = 88), wings spread wider than shaft (y = 34 and y = 46 are painted!)
        assert_ne!(img.get_pixel(88, 35).0, bg);
        assert_ne!(img.get_pixel(88, 45).0, bg);
        // Past tip (x = 105) remains untouched
        assert_eq!(img.get_pixel(105, 40).0, bg);
    }

    #[test]
    fn highlight_blends_translucently_preserving_underlying_contrast() {
        let mut img = solid_canvas(60, 40, rgb(255, 255, 255));
        // Put dark text pixel inside highlight target area
        img.put_pixel(20, 20, Rgba(rgb(20, 20, 20)));

        annotate(
            &mut img,
            &[Annotation::Highlight {
                rect: Rect::new(10, 10, 30, 20),
                color_alpha: rgba(255, 235, 59, 128),
            }],
        );

        let lit_bg = img.get_pixel(15, 15).0;
        let lit_dark = img.get_pixel(20, 20).0;
        // White background shifts yellow (blue channel drops substantially, red stays high)
        assert!(lit_bg[0] > 240 && lit_bg[2] < 180);
        // Underlying dark pixel remains visibly darker than highlighted white background
        assert!(lit_dark[0] < lit_bg[0] - 80);
        assert!(lit_dark[1] < lit_bg[1] - 80);
    }

    #[test]
    fn number_marker_renders_badge_disc_and_contrasting_digits_1_to_99() {
        let bg = rgb(15, 17, 21);
        let badge_red = rgb(239, 68, 68);
        let mut img = solid_canvas(160, 80, bg);
        annotate(
            &mut img,
            &[
                Annotation::NumberMarker {
                    center: Point::new(40, 40),
                    number: 1,
                    color: badge_red,
                    radius: 18,
                },
                Annotation::NumberMarker {
                    center: Point::new(115, 40),
                    number: 42,
                    color: badge_red,
                    radius: 22,
                },
            ],
        );

        // Verify both badges contain white digit pixels AND red disc pixels inside their radius
        for (cx, r) in [(40i32, 16i32), (115i32, 20i32)] {
            let mut white_digit_pixels = 0usize;
            let mut red_disc_pixels = 0usize;
            for py in (40 - r)..=(40 + r) {
                for px in (cx - r)..=(cx + r) {
                    let p = img.get_pixel(px as u32, py as u32).0;
                    if p == [255, 255, 255, 255] {
                        white_digit_pixels += 1;
                    } else if p[0] > 200 && p[1] < 100 && p[2] < 100 {
                        red_disc_pixels += 1;
                    }
                }
            }
            assert!(
                white_digit_pixels >= 20,
                "expected crisp white digit pixels inside badge at x={cx}, got {white_digit_pixels}"
            );
            assert!(
                red_disc_pixels >= 150,
                "expected filled badge disc pixels at x={cx}, got {red_disc_pixels}"
            );
        }
    }

    #[test]
    fn pixelate_redacts_high_frequency_secret_pattern_into_uniform_blocks() {
        let mut img = solid_canvas(64, 32, rgb(255, 255, 255));
        // Simulate high-contrast secret checkerboard inside (8..40, 8..24)
        for y in 8..24u32 {
            for x in 8..40u32 {
                let c = if (x + y) % 2 == 0 {
                    rgb(0, 0, 0)
                } else {
                    rgb(255, 255, 255)
                };
                img.put_pixel(x, y, Rgba(c));
            }
        }

        annotate(
            &mut img,
            &[Annotation::Pixelate {
                rect: Rect::new(8, 8, 32, 16),
                block_size: 8,
            }],
        );

        // Every pixel inside the first 8x8 mosaic block must now share the exact same averaged gray color
        let first = img.get_pixel(8, 8).0;
        assert!(
            (126..=129).contains(&first[0]),
            "expected ~128 gray average, got {:?}",
            first
        );
        for y in 8..16u32 {
            for x in 8..16u32 {
                assert_eq!(img.get_pixel(x, y).0, first);
            }
        }
        // Outside pixelate rect remains pure white
        assert_eq!(img.get_pixel(4, 4).0, rgb(255, 255, 255));
    }
}
