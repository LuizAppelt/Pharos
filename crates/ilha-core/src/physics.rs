use serde::{Deserialize, Serialize};

/// Maximum integration substep (240 Hz) to guarantee unconditional numerical stability
/// even across frame hitches or high stiffness settings.
const MAX_SUBSTEP_DT: f32 = 1.0 / 240.0;
/// Maximum total delta-time processed in a single `step()` call (1 second).
const MAX_TOTAL_DT: f32 = 1.0;

/// 1D damped harmonic oscillator (`F = -k * (x - target) - c * v`) with smooth
/// velocity-preserving retargeting and RK4 sub-stepping.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spring1D {
    pub position: f32,
    pub velocity: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub position_epsilon: f32,
    pub velocity_epsilon: f32,
}

impl Spring1D {
    /// Creates a spring starting at `initial` with custom `stiffness` (`k`) and `damping` (`c`).
    pub fn new(initial: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            position: initial,
            velocity: 0.0,
            target: initial,
            stiffness: stiffness.max(0.1),
            damping: damping.max(0.0),
            position_epsilon: 0.01,
            velocity_epsilon: 0.05,
        }
    }

    /// Creates a critically damped spring (`c = 2 * sqrt(k)`) for zero-overshoot Dynamic Island motion.
    pub fn critically_damped(initial: f32, stiffness: f32) -> Self {
        let k = stiffness.max(0.1);
        let c = 2.0 * k.sqrt();
        Self::new(initial, k, c)
    }

    /// Snappy restrained preset tuned for Ilha's pill expand/collapse transitions.
    pub fn snappy(initial: f32) -> Self {
        Self::new(initial, 280.0, 32.0)
    }

    /// Gentle preset tuned for subtle ambient glow / mascot animations.
    pub fn gentle(initial: f32) -> Self {
        Self::new(initial, 140.0, 22.0)
    }

    /// Configures custom settling thresholds.
    pub fn with_epsilon(mut self, position_epsilon: f32, velocity_epsilon: f32) -> Self {
        self.position_epsilon = position_epsilon.abs().max(1e-6);
        self.velocity_epsilon = velocity_epsilon.abs().max(1e-6);
        self
    }

    /// Updates spring stiffness and damping on the fly without disturbing position or velocity.
    pub fn set_params(&mut self, stiffness: f32, damping: f32) {
        self.stiffness = stiffness.max(0.1);
        self.damping = damping.max(0.0);
    }

    /// Retargets the spring while preserving current velocity for seamless mid-flight interrupts.
    pub fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
        }
    }

    /// Immediately snaps position and target to `value` and zeroes velocity.
    pub fn snap_to(&mut self, value: f32) {
        if value.is_finite() {
            self.position = value;
            self.target = value;
            self.velocity = 0.0;
        }
    }

    /// Injects an instantaneous velocity impulse (`dv`).
    pub fn impulse(&mut self, dv: f32) {
        if dv.is_finite() {
            self.velocity += dv;
        }
    }

    /// Returns `true` once the spring is within position and velocity settling tolerances.
    pub fn is_settled(&self) -> bool {
        (self.position - self.target).abs() <= self.position_epsilon
            && self.velocity.abs() <= self.velocity_epsilon
    }

    /// Advances the spring simulation by `dt` seconds and returns the updated position.
    pub fn step(&mut self, dt: f32) -> f32 {
        if !dt.is_finite() || dt <= 0.0 {
            return self.position;
        }
        if self.is_settled() {
            self.position = self.target;
            self.velocity = 0.0;
            return self.position;
        }

        let mut remaining = dt.min(MAX_TOTAL_DT);
        while remaining > 0.0 {
            let h = remaining.min(MAX_SUBSTEP_DT);
            self.rk4_substep(h);
            remaining -= h;
        }

        if self.is_settled() {
            self.position = self.target;
            self.velocity = 0.0;
        }
        self.position
    }

    #[inline]
    fn accel(&self, pos: f32, vel: f32) -> f32 {
        -self.stiffness * (pos - self.target) - self.damping * vel
    }

    #[inline]
    fn rk4_substep(&mut self, h: f32) {
        let x0 = self.position;
        let v0 = self.velocity;

        let k1_x = v0;
        let k1_v = self.accel(x0, v0);

        let x1 = x0 + 0.5 * h * k1_x;
        let v1 = v0 + 0.5 * h * k1_v;
        let k2_x = v1;
        let k2_v = self.accel(x1, v1);

        let x2 = x0 + 0.5 * h * k2_x;
        let v2 = v0 + 0.5 * h * k2_v;
        let k3_x = v2;
        let k3_v = self.accel(x2, v2);

        let x3 = x0 + h * k3_x;
        let v3 = v0 + h * k3_v;
        let k4_x = v3;
        let k4_v = self.accel(x3, v3);

        self.position = x0 + (h / 6.0) * (k1_x + 2.0 * k2_x + 2.0 * k3_x + k4_x);
        self.velocity = v0 + (h / 6.0) * (k1_v + 2.0 * k2_v + 2.0 * k3_v + k4_v);
    }
}

/// 2D damped harmonic spring solver built from two synchronized `Spring1D` axes
/// (e.g. island width & height or window `(x, y)` coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spring2D {
    pub x: Spring1D,
    pub y: Spring1D,
}

impl Spring2D {
    pub fn new(x: f32, y: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            x: Spring1D::new(x, stiffness, damping),
            y: Spring1D::new(y, stiffness, damping),
        }
    }

    pub fn critically_damped(x: f32, y: f32, stiffness: f32) -> Self {
        Self {
            x: Spring1D::critically_damped(x, stiffness),
            y: Spring1D::critically_damped(y, stiffness),
        }
    }

    pub fn snappy(x: f32, y: f32) -> Self {
        Self {
            x: Spring1D::snappy(x),
            y: Spring1D::snappy(y),
        }
    }

    pub fn with_epsilon(mut self, position_epsilon: f32, velocity_epsilon: f32) -> Self {
        self.x = self.x.with_epsilon(position_epsilon, velocity_epsilon);
        self.y = self.y.with_epsilon(position_epsilon, velocity_epsilon);
        self
    }

    pub fn set_params(&mut self, stiffness: f32, damping: f32) {
        self.x.set_params(stiffness, damping);
        self.y.set_params(stiffness, damping);
    }

    /// Smoothly retargets both axes while preserving existing 2D velocity vector.
    pub fn set_target(&mut self, target_x: f32, target_y: f32) {
        self.x.set_target(target_x);
        self.y.set_target(target_y);
    }

    pub fn snap_to(&mut self, x: f32, y: f32) {
        self.x.snap_to(x);
        self.y.snap_to(y);
    }

    pub fn step(&mut self, dt: f32) -> (f32, f32) {
        (self.x.step(dt), self.y.step(dt))
    }

    pub const fn position(&self) -> (f32, f32) {
        (self.x.position, self.y.position)
    }

    pub const fn velocity(&self) -> (f32, f32) {
        (self.x.velocity, self.y.velocity)
    }

    pub const fn target(&self) -> (f32, f32) {
        (self.x.target, self.y.target)
    }

    pub fn is_settled(&self) -> bool {
        self.x.is_settled() && self.y.is_settled()
    }
}

/// 8-bit sRGB + alpha color with WCAG luminance, contrast ratio, and adaptive tint blending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ColorRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for ColorRgba {
    fn default() -> Self {
        Self::OBSIDIAN
    }
}

impl ColorRgba {
    pub const OBSIDIAN: Self = Self::rgb(0x08, 0x09, 0x0B);
    pub const BORDER: Self = Self::rgb(0x26, 0x27, 0x2C);
    pub const CHALK_WHITE: Self = Self::rgb(0xF0, 0xEE, 0xEA);
    pub const EMERALD: Self = Self::rgb(0x10, 0xB9, 0x81);
    pub const AMBER: Self = Self::rgb(0xF5, 0x9E, 0x0B);
    pub const CORAL: Self = Self::rgb(0xEF, 0x44, 0x44);
    pub const BLACK: Self = Self::rgb(0x00, 0x00, 0x00);
    pub const WHITE: Self = Self::rgb(0xFF, 0xFF, 0xFF);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn with_alpha(mut self, a: u8) -> Self {
        self.a = a;
        self
    }

    /// Parses `#RGB`, `#RRGGBB`, or `#RRGGBBAA` (with or without leading `#`).
    pub fn from_hex(hex: &str) -> Option<Self> {
        let s = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
        match s.len() {
            3 => {
                let r = u8::from_str_radix(&s[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&s[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&s[2..3], 16).ok()? * 17;
                Some(Self::rgb(r, g, b))
            }
            6 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                Some(Self::rgb(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                let a = u8::from_str_radix(&s[6..8], 16).ok()?;
                Some(Self::new(r, g, b, a))
            }
            _ => None,
        }
    }

    /// Formats RGB channels as uppercase `#RRGGBB`.
    pub fn to_hex(&self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Formats RGBA channels as uppercase `#RRGGBBAA`.
    pub fn to_hex_rgba(&self) -> String {
        format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            self.r, self.g, self.b, self.a
        )
    }

    /// Converts to normalized `[0.0, 1.0]` RGBA floats for GPU shaders / Rune styling.
    pub fn to_f32_array(&self) -> [f32; 4] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        ]
    }

    pub fn from_f32_array(rgba: [f32; 4]) -> Self {
        Self::new(
            (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            (rgba[3].clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    }

    /// Computes WCAG 2.1 linearized relative luminance in `[0.0, 1.0]`.
    pub fn relative_luminance(&self) -> f32 {
        let r = srgb_to_linear(self.r);
        let g = srgb_to_linear(self.g);
        let b = srgb_to_linear(self.b);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// Computes WCAG 2.1 contrast ratio in `[1.0, 21.0]`.
    pub fn contrast_ratio(&self, other: Self) -> f32 {
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
        let (lighter, darker) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (lighter + 0.05) / (darker + 0.05)
    }

    /// Checks whether foreground/background pair satisfies WCAG AA normal text (`>= 4.5`).
    pub fn meets_wcag_aa(&self, background: Self) -> bool {
        self.contrast_ratio(background) >= 4.5
    }

    /// Selects either chalk-white (`#F0EEEA`) or obsidian (`#08090B`) for optimal legibility over `self`.
    pub fn readable_text_color(&self) -> Self {
        if Self::CHALK_WHITE.contrast_ratio(*self) >= Self::OBSIDIAN.contrast_ratio(*self) {
            Self::CHALK_WHITE
        } else {
            Self::OBSIDIAN
        }
    }

    /// Linearly blends `self` toward `tint` in linear light by `factor` (`0.0..=1.0`),
    /// keeping `self.a` intact (ideal for subtle adaptive album-art tinting on `#08090B`).
    pub fn blend_tint(&self, tint: Self, factor: f32) -> Self {
        let t = factor.clamp(0.0, 1.0);
        if t <= 0.0 {
            return *self;
        }
        if t >= 1.0 {
            return Self::new(tint.r, tint.g, tint.b, self.a);
        }

        let r = linear_to_srgb(srgb_to_linear(self.r) * (1.0 - t) + srgb_to_linear(tint.r) * t);
        let g = linear_to_srgb(srgb_to_linear(self.g) * (1.0 - t) + srgb_to_linear(tint.g) * t);
        let b = linear_to_srgb(srgb_to_linear(self.b) * (1.0 - t) + srgb_to_linear(tint.b) * t);
        Self::new(r, g, b, self.a)
    }

    /// Standard Porter-Duff `source-over` alpha compositing (`foreground` over `background`).
    pub fn alpha_over(foreground: Self, background: Self) -> Self {
        let fa = foreground.a as f32 / 255.0;
        let ba = background.a as f32 / 255.0;
        let out_a = fa + ba * (1.0 - fa);
        if out_a <= 1e-6 {
            return Self::new(0, 0, 0, 0);
        }
        let blend_chan = |fc: u8, bc: u8| -> u8 {
            let num = (fc as f32) * fa + (bc as f32) * ba * (1.0 - fa);
            (num / out_a).round().clamp(0.0, 255.0) as u8
        };
        Self::new(
            blend_chan(foreground.r, background.r),
            blend_chan(foreground.g, background.g),
            blend_chan(foreground.b, background.b),
            (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
        )
    }

    /// Nudges `self` toward white or black just enough to reach `min_ratio` contrast against `background`.
    pub fn ensure_min_contrast(&self, background: Self, min_ratio: f32) -> Self {
        let target_ratio = min_ratio.clamp(1.0, 21.0);
        if self.contrast_ratio(background) >= target_ratio {
            return *self;
        }
        let pole = if Self::WHITE.contrast_ratio(background) >= Self::BLACK.contrast_ratio(background)
        {
            Self::WHITE
        } else {
            Self::BLACK
        };
        if pole.contrast_ratio(background) <= target_ratio {
            return pole.with_alpha(self.a);
        }

        let mut lo = 0.0_f32;
        let mut hi = 1.0_f32;
        let mut best = pole.with_alpha(self.a);
        for _ in 0..16 {
            let mid = 0.5 * (lo + hi);
            let candidate = self.blend_tint(pole, mid);
            if candidate.contrast_ratio(background) >= target_ratio {
                best = candidate;
                hi = mid;
            } else {
                lo = mid;
            }
        }
        best
    }
}

#[inline]
fn srgb_to_linear(channel: u8) -> f32 {
    let v = channel as f32 / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb(linear: f32) -> u8 {
    let l = linear.clamp(0.0, 1.0);
    let v = if l <= 0.0031308 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}
