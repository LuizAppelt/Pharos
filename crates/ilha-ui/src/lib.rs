//! # ilha-ui (Pharos)
//!
//! Pure-Rust GPU-rendered Dynamic Island UI powered by `anomalyco/rune`:
//! - Top-fused OLED `#000000` & Light Mode Dynamic Island notch (no hard colored borders).
//! - 2-pass **Pharos Lighthouse Sweep** GPU blur animation that sweeps once and fills the island
//!   halo on the second pass.
//! - Glossy **3D Living Orb** whose specular highlight follows the mouse cursor and changes color
//!   per active AI agent.
//! - **5-Bar Pulse Equalizer** for Spotify / Windows Media playback.
//! - PixelPerch-inspired 7 minimalist outline icons with active dot and dedicated category tabs.

pub mod icons;
pub mod lighthouse;
pub mod orb;
pub mod state;
pub mod theme;
pub mod views;
pub mod win32_overlay;

pub use lighthouse::LighthouseSweep;
pub use state::{ActionSink, ClipboardFilter, IslandUiState};
pub use views::{WINDOW_HEIGHT, WINDOW_WIDTH, view};
pub use win32_overlay::{is_foreground_fullscreen, normalized_cursor_near_top_center};

use ilha_core::{IslandSnapshot, IslandTab, PlaybackState, ThemeConfig, ThemeMode};
use rune::{AppSpec, Tx, WindowOptions, WindowSpec};
use std::sync::{Arc, Mutex};

/// Frame tick advancing the 2-pass Pharos lighthouse sweep, media equalizer waves, global
/// Windows cursor tracking for the 3D orb, live backend snapshot sync, and fullscreen auto-hide.
pub fn poll(s: &mut IslandUiState, t: f64, _tx: &mut Tx) -> bool {
    let dt = if s.last_poll_t > 0.0 && t >= s.last_poll_t {
        (t - s.last_poll_t).min(0.1) as f32
    } else {
        1.0 / 60.0
    };
    s.last_poll_t = t;

    let mut dirty = false;

    if s.lighthouse.advance(dt) {
        dirty = true;
    }

    // Animate 5-bar pulse equalizer when media is actively playing.
    let playing_media = s
        .snapshot
        .media
        .track
        .as_ref()
        .is_some_and(|tr| tr.playback == PlaybackState::Playing);
    if playing_media {
        s.anim_time = t;
        dirty = true;
    }

    // Subtle global Windows cursor tracking so the 3D orb highlight reacts as the pointer nears.
    if s.live_snapshot.is_some()
        && let Some(norm) = normalized_cursor_near_top_center()
        && ((s.cursor_norm[0] - norm[0]).abs() > 0.015
            || (s.cursor_norm[1] - norm[1]).abs() > 0.015)
    {
        s.cursor_norm = norm;
        dirty = true;
    }

    // Sync live backend snapshot if attached by `ilha-app`.
    if let Some(shared) = &s.live_snapshot
        && let Ok(guard) = shared.try_lock()
    {
        let keep_expanded = s.snapshot.expanded;
        let keep_tab = s.snapshot.active_tab;
        let prev_urgent = s.snapshot.pending_approval_count();
        if s.snapshot.agents != guard.agents
            || s.snapshot.github != guard.github
            || s.snapshot.media != guard.media
            || s.snapshot.clipboard_items != guard.clipboard_items
            || s.snapshot.shelf_items != guard.shelf_items
            || s.snapshot.capture != guard.capture
        {
            s.snapshot = guard.clone();
            s.snapshot.expanded = keep_expanded;
            s.snapshot.active_tab = keep_tab;
            s.snapshot.normalize();
            if s.snapshot.pending_approval_count() > prev_urgent {
                s.lighthouse.retrigger();
            }
            dirty = true;
        }
    }

    // Auto-hide over fullscreen video/games when running live.
    if s.live_snapshot.is_some() {
        let fs = is_foreground_fullscreen();
        if s.snapshot.hidden_for_fullscreen != fs {
            s.snapshot.hidden_for_fullscreen = fs;
            dirty = true;
        }
    }

    dirty
}

/// Named headless scenes for `--snap out.png --scene <name>`.
pub const DEMO_SCENES: &[(&str, fn(&mut IslandUiState))] = &[
    ("compact_perm", |s| {
        s.snapshot = IslandUiState::demo_snapshot(IslandTab::Collapsed);
        s.lighthouse = LighthouseSweep::at_phase(2.0);
        s.cursor_norm = [0.35, -0.35];
    }),
    ("compact_media", |s| {
        let mut snap = IslandUiState::demo_snapshot(IslandTab::Collapsed);
        snap.agents.clear();
        s.snapshot = snap;
        s.lighthouse = LighthouseSweep::at_phase(2.0);
    }),
    ("sweep_pass1", |s| {
        s.snapshot = IslandUiState::demo_snapshot(IslandTab::Collapsed);
        s.lighthouse = LighthouseSweep::at_phase(0.38);
    }),
    ("sweep_pass2", |s| {
        s.snapshot = IslandUiState::demo_snapshot(IslandTab::Agents);
        s.lighthouse = LighthouseSweep::at_phase(1.55);
    }),
    ("agents", |s| {
        s.snapshot = IslandUiState::demo_snapshot(IslandTab::Agents);
        s.theme.mode = ThemeMode::OledDark;
        s.lighthouse = LighthouseSweep::at_phase(2.0);
    }),
    ("agents_light", |s| {
        s.snapshot = IslandUiState::demo_snapshot(IslandTab::Agents);
        s.theme.mode = ThemeMode::Light;
        s.lighthouse = LighthouseSweep::at_phase(2.0);
    }),
    ("github", |s| {
        s.snapshot = IslandUiState::demo_snapshot(IslandTab::Github);
        s.lighthouse = LighthouseSweep::at_phase(2.0);
    }),
    ("clipboard", |s| {
        s.snapshot = IslandUiState::demo_snapshot(IslandTab::Clipboard);
        s.lighthouse = LighthouseSweep::at_phase(2.0);
    }),
    ("shelf", |s| {
        s.snapshot = IslandUiState::demo_snapshot(IslandTab::Shelf);
        s.lighthouse = LighthouseSweep::at_phase(2.0);
    }),
    ("media", |s| {
        s.snapshot = IslandUiState::demo_snapshot(IslandTab::Media);
        s.lighthouse = LighthouseSweep::at_phase(2.0);
    }),
    ("settings", |s| {
        s.snapshot = IslandUiState::demo_snapshot(IslandTab::Settings);
        s.lighthouse = LighthouseSweep::at_phase(2.0);
    }),
];

/// Builds a Rune `AppSpec` for Pharos.
pub fn build_app_spec(init: fn() -> IslandUiState) -> AppSpec<IslandUiState> {
    AppSpec {
        poll: Some(poll),
        scenes: DEMO_SCENES,
        ..AppSpec::new("Pharos", (WINDOW_WIDTH, WINDOW_HEIGHT), init, view)
    }
}

/// Launches the borderless, transparent, always-on-top Pharos notch fused to the top-center
/// of the primary display (`y = 0`).
pub fn run_island(
    initial: IslandSnapshot,
    theme: ThemeConfig,
    live_snapshot: Option<Arc<Mutex<IslandSnapshot>>>,
    action_sink: Option<ActionSink>,
) {
    let mut state = IslandUiState::new(initial, theme, action_sink);
    if let Some(shared) = live_snapshot {
        state = state.with_live_snapshot(shared);
    }
    let state_cell = Mutex::new(Some(state));

    rune::run_windows(move |displays| {
        let primary = displays
            .iter()
            .find(|d| d.primary)
            .or_else(|| displays.first());
        let (x, y) = if let Some(d) = primary {
            let win_w = (f64::from(WINDOW_WIDTH) * d.scale).round() as i32;
            let cx = d.position.0 + ((d.size.0 as i32) - win_w) / 2;
            (cx, d.position.1)
        } else {
            (400, 0)
        };

        let opts = WindowOptions::default()
            .transparent(true)
            .borderless(true)
            .always_on_top(true)
            .resizable(false)
            .position((x, y));

        let initial_state = state_cell
            .lock()
            .expect("state mutex")
            .take()
            .unwrap_or_default();

        vec![
            WindowSpec::new("pharos", build_app_spec(IslandUiState::default))
                .state(initial_state)
                .options(opts),
        ]
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ilha_core::{ModuleId, UiAction};
    use rune::{Env, Runtime};

    fn tap(rt: &mut Runtime<IslandUiState>, key: &str) {
        let (x, y) = rt
            .find(key)
            .unwrap_or_else(|| panic!("element '{key}' not found in view tree"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..8 {
            rt.frame(1.0 / 60.0);
        }
    }

    #[test]
    fn lighthouse_two_pass_sweep_beams_first_and_fills_on_second_pass() {
        let mut sweep = LighthouseSweep::start();
        assert_eq!(sweep.fill_progress(), 0.0);
        assert!(sweep.beam_x() < 0.15);

        // Halfway through Pass 1: beam moving left->right, island halo still dark.
        sweep.advance(sweep.pass_duration_secs * 0.5);
        assert!(sweep.beam_x() > 0.4 && sweep.beam_x() < 0.6);
        assert_eq!(sweep.fill_progress(), 0.0);

        // Halfway through Pass 2: halo progressively fills the island.
        sweep.advance(sweep.pass_duration_secs);
        assert!(sweep.fill_progress() > 0.4 && sweep.fill_progress() < 0.6);

        // Settled: halo is 100% filled, beam fades out.
        sweep.advance(sweep.pass_duration_secs);
        assert!(!sweep.is_animating());
        assert_eq!(sweep.fill_progress(), 1.0);
        assert_eq!(sweep.beam_intensity(), 0.0);
    }

    #[test]
    fn compact_notch_expands_and_approves_agent_permission() {
        let actions: Arc<Mutex<Vec<UiAction>>> = Arc::new(Mutex::new(Vec::new()));
        let sink_actions = actions.clone();
        let state = IslandUiState::new(
            IslandUiState::demo_snapshot(IslandTab::Collapsed),
            ThemeConfig::default(),
            Some(Arc::new(move |a| sink_actions.lock().unwrap().push(a))),
        );

        let mut rt = Runtime::new(
            state,
            view,
            (WINDOW_WIDTH, WINDOW_HEIGHT),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(!rt.state.snapshot.expanded);

        tap(&mut rt, "island-shell");
        assert!(rt.state.snapshot.expanded);
        assert_eq!(rt.state.snapshot.active_tab, IslandTab::Agents);

        tap(&mut rt, "btn-allow-req-901");
        assert_eq!(rt.state.snapshot.pending_approval_count(), 0);
        let recorded = actions.lock().unwrap();
        assert!(recorded.iter().any(|a| matches!(
            a,
            UiAction::ApprovePermission { request_id, .. } if request_id == "req-901"
        )));
    }

    #[test]
    fn dedicated_icon_tabs_and_light_mode_switch_work() {
        let actions: Arc<Mutex<Vec<UiAction>>> = Arc::new(Mutex::new(Vec::new()));
        let sink_actions = actions.clone();
        let state = IslandUiState::new(
            IslandUiState::demo_snapshot(IslandTab::Agents),
            ThemeConfig::default(),
            Some(Arc::new(move |a| sink_actions.lock().unwrap().push(a))),
        );

        let mut rt = Runtime::new(
            state,
            view,
            (WINDOW_WIDTH, WINDOW_HEIGHT),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);

        tap(&mut rt, "tab-github");
        assert_eq!(rt.state.snapshot.active_tab, IslandTab::Github);

        tap(&mut rt, "tab-clipboard");
        assert_eq!(rt.state.snapshot.active_tab, IslandTab::Clipboard);

        tap(&mut rt, "tab-shelf");
        assert_eq!(rt.state.snapshot.active_tab, IslandTab::Shelf);

        tap(&mut rt, "tab-media");
        assert_eq!(rt.state.snapshot.active_tab, IslandTab::Media);

        tap(&mut rt, "tab-settings");
        assert_eq!(rt.state.snapshot.active_tab, IslandTab::Settings);

        tap(&mut rt, "theme-light");
        assert_eq!(rt.state.theme.mode, ThemeMode::Light);

        tap(&mut rt, "toggle-github");
        assert!(!rt.state.snapshot.enabled_modules.github);
        let recorded = actions.lock().unwrap();
        assert!(recorded.iter().any(|a| matches!(
            a,
            UiAction::SetThemeMode { mode: ThemeMode::Light }
        )));
        assert!(recorded.iter().any(|a| matches!(
            a,
            UiAction::ToggleModule {
                module: ModuleId::Github,
                enabled: Some(false)
            }
        )));
    }
}
