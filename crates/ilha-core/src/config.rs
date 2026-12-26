use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// Identifiers for every toggleable Ilha module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleId {
    Agents,
    Github,
    Clipboard,
    Shelf,
    Media,
    Capture,
}

impl ModuleId {
    pub const ALL: [ModuleId; 6] = [
        ModuleId::Agents,
        ModuleId::Github,
        ModuleId::Clipboard,
        ModuleId::Shelf,
        ModuleId::Media,
        ModuleId::Capture,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            ModuleId::Agents => "agents",
            ModuleId::Github => "github",
            ModuleId::Clipboard => "clipboard",
            ModuleId::Shelf => "shelf",
            ModuleId::Media => "media",
            ModuleId::Capture => "capture",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            ModuleId::Agents => "AI Agents",
            ModuleId::Github => "GitHub",
            ModuleId::Clipboard => "Clipboard",
            ModuleId::Shelf => "File Shelf",
            ModuleId::Media => "Media & Lyrics",
            ModuleId::Capture => "Capture & OCR",
        }
    }
}

impl fmt::Display for ModuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Enable/disable flags for each island module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModulesConfig {
    pub agents: bool,
    pub github: bool,
    pub clipboard: bool,
    pub shelf: bool,
    pub media: bool,
    pub capture: bool,
}

impl Default for ModulesConfig {
    fn default() -> Self {
        Self {
            agents: true,
            github: true,
            clipboard: true,
            shelf: true,
            media: true,
            capture: true,
        }
    }
}

impl ModulesConfig {
    pub const fn is_enabled(&self, module: ModuleId) -> bool {
        match module {
            ModuleId::Agents => self.agents,
            ModuleId::Github => self.github,
            ModuleId::Clipboard => self.clipboard,
            ModuleId::Shelf => self.shelf,
            ModuleId::Media => self.media,
            ModuleId::Capture => self.capture,
        }
    }

    pub fn set_enabled(&mut self, module: ModuleId, enabled: bool) {
        match module {
            ModuleId::Agents => self.agents = enabled,
            ModuleId::Github => self.github = enabled,
            ModuleId::Clipboard => self.clipboard = enabled,
            ModuleId::Shelf => self.shelf = enabled,
            ModuleId::Media => self.media = enabled,
            ModuleId::Capture => self.capture = enabled,
        }
    }

    pub fn toggle(&mut self, module: ModuleId) -> bool {
        let next = !self.is_enabled(module);
        self.set_enabled(module, next);
        next
    }

    pub fn enabled_count(&self) -> usize {
        ModuleId::ALL
            .into_iter()
            .filter(|&m| self.is_enabled(m))
            .count()
    }
}

/// Top-center Dynamic Island geometry and placement settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandDimensions {
    pub collapsed_width: f32,
    pub collapsed_height: f32,
    pub expanded_width: f32,
    pub expanded_height: f32,
    pub top_margin_px: i32,
    pub corner_radius: f32,
}

impl Default for IslandDimensions {
    fn default() -> Self {
        Self {
            collapsed_width: 236.0,
            collapsed_height: 38.0,
            expanded_width: 472.0,
            expanded_height: 316.0,
            top_margin_px: 8,
            corner_radius: 19.0,
        }
    }
}

/// Global keyboard shortcuts configured for Ilha.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeysConfig {
    pub toggle_island: String,
    pub capture_region: String,
    pub capture_ocr: String,
    pub clipboard_history: String,
    pub approve_agent: String,
    pub deny_agent: String,
}

impl Default for HotkeysConfig {
    fn default() -> Self {
        Self {
            toggle_island: "Alt+Space".to_string(),
            capture_region: "Ctrl+Shift+S".to_string(),
            capture_ocr: "Ctrl+Shift+O".to_string(),
            clipboard_history: "Ctrl+Shift+V".to_string(),
            approve_agent: "Alt+Y".to_string(),
            deny_agent: "Alt+N".to_string(),
        }
    }
}

/// Color theme mode for Pharos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    /// True pure-black `#000000` optimized for OLED displays.
    #[default]
    OledDark,
    /// Clean daylight surface with diffused colored ambient glow.
    Light,
    /// Follow the operating system's light/dark setting.
    System,
}

/// Visual aesthetic, colors, opacity, and spring animation feel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    /// OLED dark, Light, or System theme mode.
    pub mode: ThemeMode,
    /// Pure OLED black fill (`#000000`).
    pub background_hex: String,
    /// Subtle hairline border (`#141418`).
    pub border_hex: String,
    /// Default emerald accent (`#10B981`).
    pub accent_hex: String,
    /// Primary foreground (`#F5F5F7`).
    pub text_primary_hex: String,
    /// Muted secondary metadata text (`#8E929F`).
    pub text_muted_hex: String,
    /// Blend active album art dominant color into the island accent glow.
    pub adaptive_media_tint: bool,
    /// Overall surface opacity in `0.2..=1.0`.
    pub opacity: f32,
    /// Spring stiffness `k` for expand/collapse motion.
    pub spring_stiffness: f32,
    /// Spring damping `c` for restrained, bounce-controlled settle.
    pub spring_damping: f32,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            mode: ThemeMode::OledDark,
            background_hex: "#000000".to_string(),
            border_hex: "#141418".to_string(),
            accent_hex: "#10B981".to_string(),
            text_primary_hex: "#F5F5F7".to_string(),
            text_muted_hex: "#8E929F".to_string(),
            adaptive_media_tint: true,
            opacity: 0.98,
            spring_stiffness: 280.0,
            spring_damping: 32.0,
        }
    }
}

/// Root persistent configuration stored at `~/.ilha/config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IlhaConfig {
    pub auto_hide_fullscreen: bool,
    pub ipc_bind_addr: String,
    pub lyrics_target_lang: String,
    pub clipboard_max_items: usize,
    pub github_poll_interval_secs: u64,
    pub modules: ModulesConfig,
    pub dimensions: IslandDimensions,
    pub hotkeys: HotkeysConfig,
    pub theme: ThemeConfig,
}

impl Default for IlhaConfig {
    fn default() -> Self {
        Self {
            auto_hide_fullscreen: true,
            ipc_bind_addr: "127.0.0.1:47821".to_string(),
            lyrics_target_lang: "pt-BR".to_string(),
            clipboard_max_items: 200,
            github_poll_interval_secs: 60,
            modules: ModulesConfig::default(),
            dimensions: IslandDimensions::default(),
            hotkeys: HotkeysConfig::default(),
            theme: ThemeConfig::default(),
        }
    }
}

/// Errors encountered while reading or writing `IlhaConfig`.
#[derive(Debug)]
pub enum ConfigError {
    HomeDirUnavailable,
    Io(std::io::Error),
    Parse(toml::de::Error),
    Serialize(toml::ser::Error),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::HomeDirUnavailable => {
                write!(f, "could not resolve user home directory for ~/.ilha")
            }
            ConfigError::Io(err) => write!(f, "config I/O error: {err}"),
            ConfigError::Parse(err) => write!(f, "failed to parse config TOML: {err}"),
            ConfigError::Serialize(err) => write!(f, "failed to serialize config TOML: {err}"),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::HomeDirUnavailable => None,
            ConfigError::Io(e) => Some(e),
            ConfigError::Parse(e) => Some(e),
            ConfigError::Serialize(e) => Some(e),
        }
    }
}

impl From<std::io::Error> for ConfigError {
    fn from(value: std::io::Error) -> Self {
        ConfigError::Io(value)
    }
}

impl From<toml::de::Error> for ConfigError {
    fn from(value: toml::de::Error) -> Self {
        ConfigError::Parse(value)
    }
}

impl From<toml::ser::Error> for ConfigError {
    fn from(value: toml::ser::Error) -> Self {
        ConfigError::Serialize(value)
    }
}

impl IlhaConfig {
    /// Resolves the user's `~/.ilha` directory without external dependencies.
    pub fn default_data_dir() -> Result<PathBuf, ConfigError> {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .or_else(|| {
                let drive = std::env::var_os("HOMEDRIVE")?;
                let path = std::env::var_os("HOMEPATH")?;
                let mut combined = PathBuf::from(drive);
                combined.push(path);
                Some(combined.into_os_string())
            })
            .ok_or(ConfigError::HomeDirUnavailable)?;
        Ok(PathBuf::from(home).join(".ilha"))
    }

    /// Resolves `~/.ilha/config.toml`.
    pub fn default_config_path() -> Result<PathBuf, ConfigError> {
        Ok(Self::default_data_dir()?.join("config.toml"))
    }

    /// Loads configuration from `~/.ilha/config.toml`, returning `Self::default()` if the file
    /// does not yet exist.
    pub fn load() -> Result<Self, ConfigError> {
        let path = Self::default_config_path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        Self::load_from(path)
    }

    /// Loads configuration from an explicit file path.
    pub fn load_from(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let raw = fs::read_to_string(path.as_ref())?;
        Self::from_toml_str(&raw)
    }

    /// Loads configuration from `path`, falling back to `Self::default()` on missing/invalid file.
    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        Self::load_from(path).unwrap_or_default()
    }

    /// Saves configuration to `~/.ilha/config.toml`, creating `~/.ilha` if needed.
    pub fn save(&self) -> Result<(), ConfigError> {
        let path = Self::default_config_path()?;
        self.save_to(path)
    }

    /// Saves configuration to an explicit path, creating parent directories if needed.
    pub fn save_to(&self, path: impl AsRef<Path>) -> Result<(), ConfigError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let encoded = self.to_toml_string()?;
        fs::write(path, encoded)?;
        Ok(())
    }

    /// Serializes configuration as pretty TOML.
    pub fn to_toml_string(&self) -> Result<String, ConfigError> {
        Ok(toml::to_string_pretty(self)?)
    }

    /// Parses configuration from a TOML string, filling missing fields with defaults.
    pub fn from_toml_str(raw: &str) -> Result<Self, ConfigError> {
        let mut cfg: Self = toml::from_str(raw)?;
        cfg.sanitize();
        Ok(cfg)
    }

    /// Clamps numeric fields to safe physical bounds.
    pub fn sanitize(&mut self) {
        self.theme.opacity = self.theme.opacity.clamp(0.2, 1.0);
        if !self.theme.spring_stiffness.is_finite() || self.theme.spring_stiffness < 1.0 {
            self.theme.spring_stiffness = 280.0;
        }
        if !self.theme.spring_damping.is_finite() || self.theme.spring_damping < 0.5 {
            self.theme.spring_damping = 32.0;
        }
        self.dimensions.collapsed_width = self.dimensions.collapsed_width.max(80.0);
        self.dimensions.collapsed_height = self.dimensions.collapsed_height.max(20.0);
        self.dimensions.expanded_width = self
            .dimensions
            .expanded_width
            .max(self.dimensions.collapsed_width);
        self.dimensions.expanded_height = self
            .dimensions
            .expanded_height
            .max(self.dimensions.collapsed_height);
        if self.clipboard_max_items == 0 {
            self.clipboard_max_items = 200;
        }
    }

    pub const fn is_module_enabled(&self, module: ModuleId) -> bool {
        self.modules.is_enabled(module)
    }

    pub fn set_module_enabled(&mut self, module: ModuleId, enabled: bool) {
        self.modules.set_enabled(module, enabled);
    }

    pub fn toggle_module(&mut self, module: ModuleId) -> bool {
        self.modules.toggle(module)
    }
}
