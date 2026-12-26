use ilha_core::{AgentKind, ColorRgba, ThemeMode};
use rune::Color;

/// Converts an `ilha_core::ColorRgba` into a `rune::Color`.
pub fn to_rune(c: ColorRgba) -> Color {
    let [r, g, b, a] = c.to_f32_array();
    Color { r, g, b, a }
}

/// Distinct luminous 3D orb color per AI coding agent.
pub fn agent_orb_color(kind: AgentKind) -> Color {
    match kind {
        AgentKind::ClaudeCode => Color { r: 0.96, g: 0.47, b: 0.30, a: 1.0 },   // warm coral-orange
        AgentKind::Antigravity => Color { r: 0.22, g: 0.74, b: 0.98, a: 1.0 },  // electric cyan
        AgentKind::Codex => Color { r: 0.20, g: 0.82, b: 0.56, a: 1.0 },        // vibrant emerald
        AgentKind::Cursor => Color { r: 0.54, g: 0.52, b: 0.99, a: 1.0 },       // vivid indigo
        AgentKind::GeminiCli => Color { r: 0.38, g: 0.65, b: 1.00, a: 1.0 },    // sapphire blue
        AgentKind::OpenCode => Color { r: 0.98, g: 0.75, b: 0.24, a: 1.0 },     // warm gold
        AgentKind::Custom => Color { r: 0.84, g: 0.86, b: 0.92, a: 1.0 },       // pearl silver
    }
}

/// Complete visual token set supporting **OLED Pure Black (`#000000`)** and **Light Mode**.
pub struct Palette {
    pub is_dark: bool,
    pub shell_bg: Color,
    pub card_bg: Color,
    pub chip_bg: Color,
    pub hairline: Color,
    pub text: Color,
    pub text_muted: Color,
    pub text_dim: Color,
    pub icon_active: Color,
    pub icon_inactive: Color,
    pub emerald: Color,
    pub amber: Color,
    pub coral: Color,
    pub sky: Color,
    pub violet: Color,
    pub accent: Color,
}

impl Palette {
    pub fn resolve(mode: ThemeMode, system_dark: bool, accent: ColorRgba) -> Self {
        let is_dark = match mode {
            ThemeMode::OledDark => true,
            ThemeMode::Light => false,
            ThemeMode::System => system_dark,
        };
        let accent = to_rune(accent);

        if is_dark {
            // TRUE OLED PURE BLACK (#000000) in linear sRGB (Rune renders in linear space).
            Self {
                is_dark: true,
                shell_bg: Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
                card_bg: Color { r: 0.0055, g: 0.0060, b: 0.0080, a: 1.0 },
                chip_bg: Color { r: 0.016, g: 0.018, b: 0.024, a: 1.0 },
                hairline: Color { r: 1.0, g: 1.0, b: 1.0, a: 0.09 },
                text: Color { r: 0.960, g: 0.965, b: 0.980, a: 1.0 },
                text_muted: Color { r: 0.320, g: 0.335, b: 0.390, a: 1.0 },
                text_dim: Color { r: 0.145, g: 0.155, b: 0.190, a: 1.0 },
                icon_active: Color::WHITE,
                icon_inactive: Color { r: 0.220, g: 0.230, b: 0.275, a: 1.0 },
                emerald: Color { r: 0.060, g: 0.650, b: 0.280, a: 1.0 },
                amber: Color { r: 0.950, g: 0.450, b: 0.045, a: 1.0 },
                coral: Color { r: 0.920, g: 0.130, b: 0.120, a: 1.0 },
                sky: Color { r: 0.055, g: 0.560, b: 0.960, a: 1.0 },
                violet: Color { r: 0.480, g: 0.160, b: 0.960, a: 1.0 },
                accent,
            }
        } else {
            // CLEAN DAYLIGHT LIGHT MODE — crisp alabaster shell with soft ambient glow.
            Self {
                is_dark: false,
                shell_bg: Color { r: 0.968, g: 0.970, b: 0.982, a: 0.98 },
                card_bg: Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
                chip_bg: Color { r: 0.915, g: 0.920, b: 0.945, a: 1.0 },
                hairline: Color { r: 0.0, g: 0.0, b: 0.0, a: 0.08 },
                text: Color { r: 0.070, g: 0.075, b: 0.095, a: 1.0 },
                text_muted: Color { r: 0.360, g: 0.375, b: 0.425, a: 1.0 },
                text_dim: Color { r: 0.560, g: 0.575, b: 0.625, a: 1.0 },
                icon_active: Color { r: 0.055, g: 0.060, b: 0.080, a: 1.0 },
                icon_inactive: Color { r: 0.540, g: 0.555, b: 0.610, a: 1.0 },
                emerald: Color { r: 0.070, g: 0.620, b: 0.360, a: 1.0 },
                amber: Color { r: 0.850, g: 0.520, b: 0.080, a: 1.0 },
                coral: Color { r: 0.860, g: 0.240, b: 0.230, a: 1.0 },
                sky: Color { r: 0.060, g: 0.540, b: 0.860, a: 1.0 },
                violet: Color { r: 0.540, g: 0.280, b: 0.880, a: 1.0 },
                accent,
            }
        }
    }
}
