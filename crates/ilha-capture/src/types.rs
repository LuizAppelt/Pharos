use image::RgbaImage;
use serde::{Deserialize, Serialize};

use crate::capture::crop_region;
use crate::error::{CaptureError, Result};

/// 8-bit RGBA color `[r, g, b, a]`.
pub type Color = [u8; 4];

/// Constructs an opaque RGBA color `[r, g, b, 255]`.
#[inline]
pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    [r, g, b, 255]
}

/// Constructs a translucent RGBA color `[r, g, b, a]`.
#[inline]
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    [r, g, b, a]
}

/// 2D integer pixel coordinate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    #[inline]
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// 2D integer pixel rectangle (origin `(x, y)` + `width` x `height`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    #[inline]
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    #[inline]
    pub fn right(&self) -> i32 {
        self.x.saturating_add_unsigned(self.width)
    }

    #[inline]
    pub fn bottom(&self) -> i32 {
        self.y.saturating_add_unsigned(self.height)
    }

    #[inline]
    pub fn contains(&self, pt: Point) -> bool {
        !self.is_empty()
            && pt.x >= self.x
            && pt.x < self.right()
            && pt.y >= self.y
            && pt.y < self.bottom()
    }

    /// Computes the non-empty intersection of two rectangles, or `None` if disjoint.
    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        if self.is_empty() || other.is_empty() {
            return None;
        }
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let width = u32::try_from(i64::from(x1) - i64::from(x0)).ok()?;
        let height = u32::try_from(i64::from(y1) - i64::from(y0)).ok()?;
        if width == 0 || height == 0 {
            None
        } else {
            Some(Rect::new(x0, y0, width, height))
        }
    }
}

/// Physical monitor bounds in virtual-screen coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorBounds {
    pub name: String,
    pub bounds: Rect,
    pub work_area: Rect,
    pub is_primary: bool,
}

/// Static frozen desktop or monitor frame paired with its virtual-screen geometry.
#[derive(Debug, Clone)]
pub struct FrozenFrame {
    /// Full-resolution RGBA desktop pixel buffer.
    pub image: RgbaImage,
    /// Virtual-screen rectangle covered by `image` (may have negative `x`/`y` on multi-monitor setups).
    pub bounds: Rect,
    /// Monitors included in this frozen desktop frame.
    pub monitors: Vec<MonitorBounds>,
}

impl FrozenFrame {
    /// Crops a region specified in global virtual-screen coordinates from this frozen frame.
    pub fn crop_screen_rect(&self, screen_rect: Rect) -> Result<RgbaImage> {
        let Some(clamped) = screen_rect.intersect(&self.bounds) else {
            return Err(CaptureError::InvalidRegion {
                message: format!(
                    "screen rect {:?} does not overlap frozen frame bounds {:?}",
                    screen_rect, self.bounds
                ),
            });
        };
        let local = Rect::new(
            clamped.x.saturating_sub(self.bounds.x),
            clamped.y.saturating_sub(self.bounds.y),
            clamped.width,
            clamped.height,
        );
        crop_region(&self.image, local)
    }
}

/// Metadata for a visible, top-level application window available for clean capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturableWindow {
    pub hwnd: isize,
    pub title: String,
    pub class_name: String,
    pub rect: Rect,
    pub process_id: u32,
}

/// Vector markup and redaction primitives rendered onto an `RgbaImage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Annotation {
    /// Crisp rectangular border outline.
    RectOutline {
        rect: Rect,
        color: Color,
        thickness: u32,
    },
    /// Anti-aliased directional arrow with proportional triangular arrowhead.
    Arrow {
        from: Point,
        to: Point,
        color: Color,
        thickness: u32,
    },
    /// Translucent highlighter fill blended over `rect`.
    Highlight {
        rect: Rect,
        color_alpha: Color,
    },
    /// Numbered callout badge (`1`..=`99`) centered at `center` with built-in crisp pixel-font digits.
    NumberMarker {
        center: Point,
        number: u8,
        color: Color,
        radius: u32,
    },
    /// Block-averaged mosaic redaction for hiding API keys, secrets, or PII.
    Pixelate {
        rect: Rect,
        block_size: u32,
    },
}

/// Recognized word and its pixel bounding box from offline Windows OCR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OcrWord {
    pub text: String,
    pub bounds: Rect,
}

/// Recognized line of text and its constituent word tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OcrLine {
    pub text: String,
    pub words: Vec<OcrWord>,
}

/// Complete offline OCR output for an image.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OcrOutput {
    pub full_text: String,
    pub lines: Vec<OcrLine>,
}
