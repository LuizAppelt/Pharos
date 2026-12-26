use image::{Rgba, RgbaImage};

use crate::types::Color;

/// Built-in 5x7 pixel-font glyph rows (each byte's low 5 bits `0b10000..0b00001` encode left-to-right pixels).
pub fn glyph_5x7(ch: char) -> Option<[u8; 7]> {
    let c = ch.to_ascii_uppercase();
    let rows = match c {
        '0' => [
            0b01110,
            0b10001,
            0b10011,
            0b10101,
            0b11001,
            0b10001,
            0b01110,
        ],
        '1' => [
            0b00100,
            0b01100,
            0b00100,
            0b00100,
            0b00100,
            0b00100,
            0b01110,
        ],
        '2' => [
            0b01110,
            0b10001,
            0b00001,
            0b00110,
            0b01000,
            0b10000,
            0b11111,
        ],
        '3' => [
            0b11110,
            0b00001,
            0b00001,
            0b01110,
            0b00001,
            0b00001,
            0b11110,
        ],
        '4' => [
            0b00010,
            0b00110,
            0b01010,
            0b10010,
            0b11111,
            0b00010,
            0b00010,
        ],
        '5' => [
            0b11111,
            0b10000,
            0b11110,
            0b00001,
            0b00001,
            0b10001,
            0b01110,
        ],
        '6' => [
            0b00110,
            0b01000,
            0b10000,
            0b11110,
            0b10001,
            0b10001,
            0b01110,
        ],
        '7' => [
            0b11111,
            0b00001,
            0b00010,
            0b00100,
            0b01000,
            0b01000,
            0b01000,
        ],
        '8' => [
            0b01110,
            0b10001,
            0b10001,
            0b01110,
            0b10001,
            0b10001,
            0b01110,
        ],
        '9' => [
            0b01110,
            0b10001,
            0b10001,
            0b01111,
            0b00001,
            0b00010,
            0b01100,
        ],
        'A' => [
            0b01110,
            0b10001,
            0b10001,
            0b11111,
            0b10001,
            0b10001,
            0b10001,
        ],
        'B' => [
            0b11110,
            0b10001,
            0b10001,
            0b11110,
            0b10001,
            0b10001,
            0b11110,
        ],
        'C' => [
            0b01110,
            0b10001,
            0b10000,
            0b10000,
            0b10000,
            0b10001,
            0b01110,
        ],
        'D' => [
            0b11110,
            0b10001,
            0b10001,
            0b10001,
            0b10001,
            0b10001,
            0b11110,
        ],
        'E' => [
            0b11111,
            0b10000,
            0b10000,
            0b11110,
            0b10000,
            0b10000,
            0b11111,
        ],
        'F' => [
            0b11111,
            0b10000,
            0b10000,
            0b11110,
            0b10000,
            0b10000,
            0b10000,
        ],
        'G' => [
            0b01110,
            0b10001,
            0b10000,
            0b10111,
            0b10001,
            0b10001,
            0b01110,
        ],
        'H' => [
            0b10001,
            0b10001,
            0b10001,
            0b11111,
            0b10001,
            0b10001,
            0b10001,
        ],
        'I' => [
            0b01110,
            0b00100,
            0b00100,
            0b00100,
            0b00100,
            0b00100,
            0b01110,
        ],
        'J' => [
            0b00111,
            0b00010,
            0b00010,
            0b00010,
            0b10010,
            0b10010,
            0b01100,
        ],
        'K' => [
            0b10001,
            0b10010,
            0b10100,
            0b11000,
            0b10100,
            0b10010,
            0b10001,
        ],
        'L' => [
            0b10000,
            0b10000,
            0b10000,
            0b10000,
            0b10000,
            0b10000,
            0b11111,
        ],
        'M' => [
            0b10001,
            0b11011,
            0b10101,
            0b10101,
            0b10001,
            0b10001,
            0b10001,
        ],
        'N' => [
            0b10001,
            0b11001,
            0b10101,
            0b10011,
            0b10001,
            0b10001,
            0b10001,
        ],
        'O' => [
            0b01110,
            0b10001,
            0b10001,
            0b10001,
            0b10001,
            0b10001,
            0b01110,
        ],
        'P' => [
            0b11110,
            0b10001,
            0b10001,
            0b11110,
            0b10000,
            0b10000,
            0b10000,
        ],
        'Q' => [
            0b01110,
            0b10001,
            0b10001,
            0b10001,
            0b10101,
            0b10010,
            0b01101,
        ],
        'R' => [
            0b11110,
            0b10001,
            0b10001,
            0b11110,
            0b10100,
            0b10010,
            0b10001,
        ],
        'S' => [
            0b01111,
            0b10000,
            0b10000,
            0b01110,
            0b00001,
            0b00001,
            0b11110,
        ],
        'T' => [
            0b11111,
            0b00100,
            0b00100,
            0b00100,
            0b00100,
            0b00100,
            0b00100,
        ],
        'U' => [
            0b10001,
            0b10001,
            0b10001,
            0b10001,
            0b10001,
            0b10001,
            0b01110,
        ],
        'V' => [
            0b10001,
            0b10001,
            0b10001,
            0b10001,
            0b10001,
            0b01010,
            0b00100,
        ],
        'W' => [
            0b10001,
            0b10001,
            0b10001,
            0b10101,
            0b10101,
            0b11011,
            0b10001,
        ],
        'X' => [
            0b10001,
            0b10001,
            0b01010,
            0b00100,
            0b01010,
            0b10001,
            0b10001,
        ],
        'Y' => [
            0b10001,
            0b10001,
            0b01010,
            0b00100,
            0b00100,
            0b00100,
            0b00100,
        ],
        'Z' => [
            0b11111,
            0b00001,
            0b00010,
            0b00100,
            0b01000,
            0b10000,
            0b11111,
        ],
        '-' => [
            0b00000,
            0b00000,
            0b00000,
            0b11111,
            0b00000,
            0b00000,
            0b00000,
        ],
        ':' => [
            0b00000,
            0b00100,
            0b00100,
            0b00000,
            0b00100,
            0b00100,
            0b00000,
        ],
        '.' => [
            0b00000,
            0b00000,
            0b00000,
            0b00000,
            0b00000,
            0b00100,
            0b00100,
        ],
        ' ' => [0; 7],
        _ => return None,
    };
    Some(rows)
}

/// Measures `(width, height)` in pixels of `text` rendered with the built-in 5x7 bitmap font at `scale`.
pub fn measure_bitmap_text(text: &str, scale: u32, char_gap_cols: u32) -> (u32, u32) {
    let s = scale.max(1);
    let count = text.chars().count() as u32;
    if count == 0 {
        return (0, 0);
    }
    let cols = count * 5 + count.saturating_sub(1) * char_gap_cols;
    (cols * s, 7 * s)
}

/// Draws `text` at `(origin_x, origin_y)` using the built-in 5x7 pixel font scaled by `scale`.
pub fn draw_bitmap_text(
    image: &mut RgbaImage,
    origin_x: i32,
    origin_y: i32,
    text: &str,
    scale: u32,
    char_gap_cols: u32,
    color: Color,
) {
    let s = scale.max(1) as i32;
    let gap = char_gap_cols as i32;
    let img_w = image.width() as i32;
    let img_h = image.height() as i32;
    let px_rgba = Rgba(color);

    let mut cursor_col = 0i32;
    for ch in text.chars() {
        if let Some(rows) = glyph_5x7(ch) {
            for (row_idx, &row_bits) in rows.iter().enumerate() {
                for col_idx in 0..5i32 {
                    let mask = 1u8 << (4 - col_idx);
                    if (row_bits & mask) != 0 {
                        let base_x = origin_x + (cursor_col + col_idx) * s;
                        let base_y = origin_y + (row_idx as i32) * s;
                        for dy in 0..s {
                            let py = base_y + dy;
                            if py < 0 || py >= img_h {
                                continue;
                            }
                            for dx in 0..s {
                                let px = base_x + dx;
                                if px >= 0 && px < img_w {
                                    image.put_pixel(px as u32, py as u32, px_rgba);
                                }
                            }
                        }
                    }
                }
            }
        }
        cursor_col += 5 + gap;
    }
}
