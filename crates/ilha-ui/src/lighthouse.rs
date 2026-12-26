use rune::{Color, El, el};

/// State machine for the signature **Pharos 2-Pass Lighthouse Blur Animation**:
///
/// - **Pass 1 (`phase` in `0.0..1.0`):** A soft diffused lighthouse beam sweeps from left to right
///   behind the OLED notch, illuminating the dark edge like a rotating lighthouse beam.
/// - **Pass 2 (`phase` in `1.0..2.0`):** On the second pass, the beam sweeps back across the notch
///   while progressively spreading and filling the full atmospheric ambient color blur behind the
///   entire Dynamic Island.
/// - **Settled (`phase >= 2.0`):** Full calm diffused ambient halo in the active state/agent/media
///   color — strictly zero hard colored outline borders.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LighthouseSweep {
    /// Progress in `[0.0, 2.0]`.
    pub phase: f32,
    /// Total duration of each sweep pass in seconds.
    pub pass_duration_secs: f32,
}

impl Default for LighthouseSweep {
    fn default() -> Self {
        Self {
            phase: 2.0,
            pass_duration_secs: 0.62,
        }
    }
}

impl LighthouseSweep {
    /// Starts a fresh 2-pass lighthouse sweep from `phase = 0.0`.
    pub fn start() -> Self {
        Self {
            phase: 0.0,
            pass_duration_secs: 0.62,
        }
    }

    /// Creates a sweep frozen at a specific phase (handy for `--scene` previews & tests).
    pub fn at_phase(phase: f32) -> Self {
        Self {
            phase: phase.clamp(0.0, 2.0),
            pass_duration_secs: 0.62,
        }
    }

    pub fn retrigger(&mut self) {
        self.phase = 0.0;
    }

    pub fn is_animating(&self) -> bool {
        self.phase < 2.0
    }

    /// Advances the sweep by `dt` seconds. Returns `true` if visuals changed.
    pub fn advance(&mut self, dt: f32) -> bool {
        if self.phase >= 2.0 || !dt.is_finite() || dt <= 0.0 {
            return false;
        }
        let step = dt / self.pass_duration_secs.max(0.1);
        self.phase = (self.phase + step).min(2.0);
        true
    }

    /// Normalized horizontal beam center (`0.0..=1.0`) along the island width.
    pub fn beam_x(&self) -> f32 {
        if self.phase < 1.0 {
            // Pass 1: sweeps left -> right
            0.08 + smoothstep(self.phase) * 0.84
        } else {
            // Pass 2: sweeps right -> left while filling the island
            let p2 = (self.phase - 1.0).clamp(0.0, 1.0);
            0.92 - smoothstep(p2) * 0.84
        }
    }

    /// Intensity (`0.0..=1.0`) of the focused rotating lighthouse beam.
    pub fn beam_intensity(&self) -> f32 {
        if self.phase < 1.0 {
            // Rises smoothly in and tapers softly at the right turn
            (self.phase * std::f32::consts::PI).sin().clamp(0.15, 1.0)
        } else if self.phase < 2.0 {
            let p2 = (self.phase - 1.0).clamp(0.0, 1.0);
            (1.0 - smoothstep(p2) * 0.72).max(0.0)
        } else {
            0.0
        }
    }

    /// Full ambient blur halo fill (`0.0..=1.0`): stays dark during Pass 1, fills on Pass 2!
    pub fn fill_progress(&self) -> f32 {
        if self.phase <= 1.0 {
            0.0
        } else {
            smoothstep((self.phase - 1.0).clamp(0.0, 1.0))
        }
    }
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Renders the GPU-blurred atmospheric lighthouse halo behind the Dynamic Island body.
///
/// Positioned inside a wrapper slightly wider/taller than the island so the soft Gaussian blur
/// bleeds naturally into the transparent desktop without ever clipping or drawing a hard border.
pub fn lighthouse_backdrop(
    island_w: f32,
    island_h: f32,
    pad_x: f32,
    pad_bottom: f32,
    accent: Color,
    sweep: LighthouseSweep,
    is_dark: bool,
) -> El {
    let wrap_w = island_w + pad_x * 2.0;
    let wrap_h = island_h + pad_bottom;

    let fill = sweep.fill_progress();
    let beam = sweep.beam_intensity();
    let bx = sweep.beam_x();

    let halo_peak = if is_dark { 0.46 } else { 0.28 };
    let beam_peak = if is_dark { 0.78 } else { 0.48 };

    let mut layer = el()
        .key("pharos-lighthouse-backdrop")
        .size(wrap_w, wrap_h)
        .absolute(0.0, 0.0);

    // 1. Progressive full-island ambient fill (emerges during Pass 2 and stays at rest).
    if fill > 0.01 {
        let halo_w = island_w * (0.45 + 0.55 * fill);
        let halo_x = pad_x + (island_w - halo_w) * (1.0 - fill); // expands behind the Pass-2 sweep!
        let halo = el()
            .key("pharos-ambient-halo")
            .size(halo_w, island_h * 0.78)
            .absolute(halo_x, island_h * 0.28)
            .corners([8.0, 8.0, 32.0, 32.0])
            .fill(accent.alpha(halo_peak * fill))
            .blur(26.0);
        layer = layer.child(halo);
    }

    // 2. Focused sweeping lighthouse beam (Pass 1 & Pass 2).
    if beam > 0.01 {
        let beam_w = (island_w * 0.42).max(110.0);
        let beam_h = (island_h * 0.72).clamp(32.0, 120.0);
        let beam_left = pad_x + bx * island_w - beam_w * 0.5;
        let beam_top = (island_h - beam_h * 0.55).max(6.0);

        let beam_el = el()
            .key("pharos-lighthouse-beam")
            .size(beam_w, beam_h)
            .absolute(beam_left, beam_top)
            .radius(beam_h * 0.5)
            .radial_gradient(
                [0.5, 0.5],
                [beam_w * 0.5, beam_h * 0.5],
                [
                    (0.0, Color::WHITE.alpha(beam_peak * beam * 0.70)),
                    (0.35, accent.alpha(beam_peak * beam)),
                    (1.0, accent.alpha(0.0)),
                ],
            )
            .blur(20.0);
        layer = layer.child(beam_el);
    }

    layer
}
