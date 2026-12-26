//! Standalone demo & headless screenshot runner for **Pharos** (`ilha-ui`).
//!
//! Run live top-fused floating window:
//!   `cargo run --manifest-path crates/ilha-ui/Cargo.toml --bin ilha-ui-demo`
//!
//! Render headless PNG previews:
//!   `cargo run --manifest-path crates/ilha-ui/Cargo.toml --bin ilha-ui-demo -- --snap agents.png --scene agents --scale 2`

use ilha_core::{IslandTab, ThemeConfig};
use ilha_ui::{IslandUiState, build_app_spec, run_island};

fn is_headless_cli() -> bool {
    std::env::args().any(|a| {
        matches!(
            a.as_str(),
            "--snap" | "--trace" | "--tree" | "--frames" | "--strip" | "--list-scenes"
        )
    })
}

fn main() {
    if is_headless_cli() {
        rune::run(build_app_spec(|| {
            IslandUiState::new(
                IslandUiState::demo_snapshot(IslandTab::Agents),
                ThemeConfig::default(),
                None,
            )
        }));
    } else {
        run_island(
            IslandUiState::demo_snapshot(IslandTab::Collapsed),
            ThemeConfig::default(),
            None,
            None,
        );
    }
}
