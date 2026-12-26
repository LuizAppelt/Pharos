use rune::tok::motion;
use rune::{Color, El, el, row};

fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// Renders the **Pharos 3D Living Orb**: a glossy shaded sphere whose specular highlight
/// dynamically follows the user's mouse pointer (`cursor_norm` in `[-1.0..1.0, -1.0..1.0]`)
/// and shifts color to match the active AI agent.
pub fn pharos_orb(
    key: impl Into<String>,
    diameter: f32,
    base: Color,
    cursor_norm: [f32; 2],
    is_dark: bool,
) -> El {
    // Specular hotspot follows the mouse pointer across the sphere surface.
    let cx = (0.5 + cursor_norm[0].clamp(-1.0, 1.0) * 0.26).clamp(0.18, 0.82);
    let cy = (0.5 + cursor_norm[1].clamp(-1.0, 1.0) * 0.26).clamp(0.18, 0.82);

    let specular = Color::WHITE;
    let bright = mix(base, Color::WHITE, 0.42);
    let deep = mix(
        base,
        Color {
            r: 0.03,
            g: 0.03,
            b: 0.05,
            a: 1.0,
        },
        if is_dark { 0.62 } else { 0.36 },
    );
    let rim = mix(base, Color::WHITE, 0.16);

    let glow_alpha = if is_dark { 0.55 } else { 0.34 };

    el().key(key.into())
        .size(diameter, diameter)
        .radius(diameter * 0.5)
        .fill(deep)
        .radial_gradient(
            [cx, cy],
            diameter * 0.80,
            [
                (0.00, specular),
                (0.18, bright),
                (0.55, base),
                (0.88, deep),
                (1.00, rim),
            ],
        )
        .shadow(0.0, diameter * 0.70, base.alpha(glow_alpha))
        .motion(motion::SNAPPY)
}

/// Renders the **5-Bar Pulse Equalizer** used when Spotify / Windows Media is playing.
pub fn pulse_equalizer(
    key: &'static str,
    color: Color,
    time_secs: f64,
    playing: bool,
    compact: bool,
) -> El {
    let (bar_w, max_h, min_h, gap) = if compact {
        (2.4, 15.0, 4.0, 2.2)
    } else {
        (3.2, 26.0, 6.0, 3.0)
    };

    let phases: [f64; 5] = [0.0, 1.15, 2.35, 3.6, 4.75];
    let speeds: [f64; 5] = [5.2, 6.4, 4.8, 6.9, 5.5];
    let rest_weights: [f32; 5] = [0.42, 0.78, 1.0, 0.72, 0.48];

    row()
        .key(key)
        .h(max_h)
        .gap(gap)
        .center_y()
        .children((0..5).map(|i| {
            let h = if playing {
                let wave = ((time_secs * speeds[i] + phases[i]).sin() * 0.5 + 0.5) as f32;
                let shaped = 0.25 + 0.75 * wave * rest_weights[i];
                min_h + (max_h - min_h) * shaped
            } else {
                min_h + (max_h - min_h) * (0.28 * rest_weights[i])
            };
            let bar_col = if i == 2 {
                mix(color, Color::WHITE, 0.35)
            } else {
                color.alpha(0.85)
            };
            el().size(bar_w, h).radius(bar_w * 0.5).fill(bar_col)
        }))
}
