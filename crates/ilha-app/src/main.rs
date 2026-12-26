//! **Pharos** — Pure-Rust + `anomalyco/rune` modular Windows Dynamic Island.
//!
//! Launches all enabled background modules (Agents IPC server, GitHub/Git poller,
//! SQLite Clipboard watcher, File Shelf, Windows Media/Spotify + translated lyrics,
//! and Screen Capture/OCR) and drives the top-fused GPU Dynamic Island UI.
//!
//! Pass `--demo` to open Pharos pre-populated with realistic sample data across every tab.

mod adapters;

use ilha_agents::{AgentHub, HubConfig, PermissionDecision, focus_agent_window, start_ipc_server};
use ilha_capture::{capture_primary_monitor, copy_image_to_clipboard, recognize_text};
use ilha_clipboard::{ClipboardMonitor, ClipboardStore, restore_entry_to_clipboard};
use ilha_core::{
    CaptureMode, IlhaConfig, IslandSnapshot, IslandTab, MediaControlCmd, OcrResultView, UiAction,
};
use ilha_github::{GithubService, open_in_browser};
use ilha_media::{MediaLyricsController, MediaProvider, WindowsSmtcProvider};
use ilha_shelf::{PathFormat, ShelfManager};
use ilha_ui::{ActionSink, IslandUiState, run_island};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn home_ilha_dir() -> PathBuf {
    ["USERPROFILE", "HOME"]
        .iter()
        .filter_map(|k| std::env::var_os(k))
        .map(PathBuf::from)
        .find(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".ilha")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn main() {
    let demo_mode = std::env::args().any(|a| a == "--demo");

    let config = Arc::new(Mutex::new(IlhaConfig::load().unwrap_or_default()));
    let initial_cfg = config.lock().expect("config mutex").clone();

    let initial_snapshot = if demo_mode {
        IslandUiState::demo_snapshot(IslandTab::Collapsed)
    } else {
        IslandSnapshot {
            enabled_modules: initial_cfg.modules,
            ..IslandSnapshot::default()
        }
    };

    let shared_snapshot = Arc::new(Mutex::new(initial_snapshot.clone()));
    let hub = AgentHub::new(HubConfig::default());
    let shelf = Arc::new(Mutex::new(
        ShelfManager::open_default()
            .unwrap_or_else(|_| ShelfManager::open(home_ilha_dir().join("shelf")).expect("shelf")),
    ));
    let clipboard_db_path = home_ilha_dir().join("clipboard.db");
    let github_service = Arc::new(Mutex::new(GithubService::default()));

    // Seed current working directory as a pinned repository for GitHub/Git status.
    if let Ok(cwd) = std::env::current_dir()
        && let Ok(mut gh) = github_service.lock()
    {
        gh.registry_mut().pin_workspace(cwd);
    }

    // Seed shelf snapshot immediately on startup.
    if !demo_mode
        && let Ok(mut sh) = shelf.lock()
    {
        let _ = sh.refresh_integrity();
        let items: Vec<_> = sh.items().iter().map(adapters::map_shelf_item).collect();
        if let Ok(mut snap) = shared_snapshot.lock() {
            snap.shelf_items = items;
        }
    }

    // Background runtime for Agents IPC, GitHub polling, Clipboard watcher, and Media/Lyrics.
    let rt_hub = hub.clone();
    let rt_snap = shared_snapshot.clone();
    let rt_cfg = config.clone();
    let rt_gh = github_service.clone();
    let rt_clip_path = clipboard_db_path.clone();

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .expect("tokio runtime");

        rt.block_on(async move {
            // 1. Agents local IPC server (`127.0.0.1:47821`)
            let bind_addr = rt_cfg
                .lock()
                .map(|c| c.ipc_bind_addr.clone())
                .unwrap_or_else(|_| "127.0.0.1:47821".to_string());
            let _ipc_server = match start_ipc_server(rt_hub.clone(), &bind_addr).await {
                Ok(h) => Some(h),
                Err(e) => {
                    eprintln!("pharos: IPC server failed on {bind_addr}: {e}");
                    None
                }
            };

            // Watch AgentHub updates -> push into shared IslandSnapshot
            let agents_hub = rt_hub.clone();
            let agents_snap = rt_snap.clone();
            let agents_gh = rt_gh.clone();
            tokio::spawn(async move {
                let mut rx = agents_hub.subscribe();
                loop {
                    if rx.changed().await.is_err() {
                        break;
                    }
                    let sessions = agents_hub.sessions();
                    if let Ok(mut gh) = agents_gh.lock() {
                        for s in &sessions {
                            if let Some(ws) = s.workspace.as_deref().or(s.cwd.as_deref()) {
                                gh.registry_mut().add_agent_workspace(PathBuf::from(ws));
                            }
                        }
                    }
                    let mapped: Vec<_> = sessions.iter().map(adapters::map_agent_session).collect();
                    if let Ok(mut snap) = agents_snap.lock() {
                        snap.agents = mapped;
                        snap.normalize();
                    }
                }
            });

            // 2. GitHub / local Git periodic poller (non-blocking)
            if !demo_mode {
                let gh_svc = rt_gh.clone();
                let gh_snap = rt_snap.clone();
                let gh_cfg = rt_cfg.clone();
                std::thread::spawn(move || loop {
                    let enabled = gh_cfg.lock().map(|c| c.modules.github).unwrap_or(true);
                    let interval = gh_cfg
                        .lock()
                        .map(|c| c.github_poll_interval_secs.max(15))
                        .unwrap_or(60);
                    if enabled && let Ok(mut svc) = gh_svc.lock() {
                        let raw = svc.refresh();
                        let mapped = adapters::map_github_snapshot(&raw);
                        if let Ok(mut snap) = gh_snap.lock() {
                            snap.github = mapped;
                        }
                    }
                    std::thread::sleep(Duration::from_secs(interval));
                });
            }

            // 3. Clipboard SQLite watcher (respects privacy shield for password managers)
            if !demo_mode {
                let clip_snap = rt_snap.clone();
                let clip_cfg = rt_cfg.clone();
                std::thread::spawn(move || {
                    if let Some(parent) = rt_clip_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let Ok(store) = ClipboardStore::open(&rt_clip_path) else {
                        return;
                    };
                    let mut monitor = ClipboardMonitor::new(store);
                    loop {
                        let enabled = clip_cfg.lock().map(|c| c.modules.clipboard).unwrap_or(true);
                        if enabled {
                            let _ = monitor.poll_once();
                            if let Ok(entries) = monitor.store().list_recent(24) {
                                let mapped: Vec<_> =
                                    entries.iter().map(adapters::map_clipboard_entry).collect();
                                if let Ok(mut snap) = clip_snap.lock() {
                                    snap.clipboard_items = mapped;
                                }
                            }
                        }
                        std::thread::sleep(Duration::from_millis(650));
                    }
                });
            }

            // 4. Windows SMTC / Spotify + LRCLIB synced PT-BR lyrics poller
            if !demo_mode {
                let media_snap = rt_snap.clone();
                let media_cfg = rt_cfg.clone();
                std::thread::spawn(move || {
                    let mut controller = MediaLyricsController::new_windows();
                    loop {
                        let enabled = media_cfg.lock().map(|c| c.modules.media).unwrap_or(true);
                        if enabled && let Ok(Some(np)) = controller.poll() {
                            let mapped = adapters::map_media_snapshot(&np);
                            if let Ok(mut snap) = media_snap.lock() {
                                snap.media = mapped;
                            }
                        }
                        std::thread::sleep(Duration::from_millis(500));
                    }
                });
            }

            // Keep runtime alive for the lifetime of the app.
            std::future::pending::<()>().await;
        });
    });

    // Wire UI actions -> live backend crates.
    let act_hub = hub.clone();
    let act_cfg = config.clone();
    let act_shelf = shelf.clone();
    let act_snap = shared_snapshot.clone();
    let act_gh = github_service.clone();
    let act_clip_path = clipboard_db_path;

    let action_sink: ActionSink = Arc::new(move |action: UiAction| match action {
        UiAction::ApprovePermission { request_id, .. } => {
            act_hub.resolve_permission(&request_id, PermissionDecision::Allow);
        }
        UiAction::DenyPermission {
            request_id, reason, ..
        } => {
            act_hub.resolve_permission(
                &request_id,
                PermissionDecision::deny(reason.unwrap_or_else(|| "Denied in Pharos".into())),
            );
        }
        UiAction::FocusAgentWindow { session_id } => {
            if let Some(session) = act_hub
                .sessions()
                .into_iter()
                .find(|s| s.session_id == session_id)
            {
                let _ = focus_agent_window(&session);
            }
        }
        UiAction::ToggleModule { module, enabled } => {
            if let Ok(mut cfg) = act_cfg.lock() {
                let next = enabled.unwrap_or(!cfg.modules.is_enabled(module));
                cfg.modules.set_enabled(module, next);
                let _ = cfg.save();
            }
        }
        UiAction::SetThemeMode { mode } => {
            if let Ok(mut cfg) = act_cfg.lock() {
                cfg.theme.mode = mode;
                let _ = cfg.save();
            }
        }
        UiAction::MediaControl(cmd) => {
            let smtc = WindowsSmtcProvider::new();
            let _ = match cmd {
                MediaControlCmd::Play => smtc.play(),
                MediaControlCmd::Pause => smtc.pause(),
                MediaControlCmd::TogglePlayPause => smtc.toggle_play_pause(),
                MediaControlCmd::Next => smtc.next(),
                MediaControlCmd::Previous => smtc.previous(),
                MediaControlCmd::SeekMs(ms) => smtc.seek_ms(ms),
            };
        }
        UiAction::CopyClipboardItem { id } => {
            if let Ok(store) = ClipboardStore::open(&act_clip_path)
                && let Ok(entries) = store.list_recent(200)
                && let Some(entry) = entries.into_iter().find(|e| e.id == id)
            {
                let _ = restore_entry_to_clipboard(&entry);
            }
        }
        UiAction::PinClipboardItem { id, pinned } => {
            if let Ok(store) = ClipboardStore::open(&act_clip_path) {
                let _ = store.pin(id, pinned);
            }
        }
        UiAction::StageShelfFile { path } => {
            if let Ok(mut sh) = act_shelf.lock()
                && sh.stage_files(&[PathBuf::from(path)]).is_ok()
            {
                let items: Vec<_> = sh.items().iter().map(adapters::map_shelf_item).collect();
                if let Ok(mut snap) = act_snap.lock() {
                    snap.shelf_items = items;
                }
            }
        }
        UiAction::RemoveShelfItem { id } => {
            if let Ok(mut sh) = act_shelf.lock() {
                let _ = sh.remove_item(&id);
                let items: Vec<_> = sh.items().iter().map(adapters::map_shelf_item).collect();
                if let Ok(mut snap) = act_snap.lock() {
                    snap.shelf_items = items;
                }
            }
        }
        UiAction::PinShelfItem { id, pinned } => {
            if let Ok(mut sh) = act_shelf.lock() {
                let _ = sh.set_pinned(&id, pinned);
            }
        }
        UiAction::CopyShelfFiles { ids } => {
            if let Ok(sh) = act_shelf.lock() {
                let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
                let sel = if refs.is_empty() { None } else { Some(refs.as_slice()) };
                let _ = sh.copy_to_clipboard_hdrop(sel);
            }
        }
        UiAction::CopyShelfPaths { ids } => {
            if let Ok(sh) = act_shelf.lock() {
                let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
                let sel = if refs.is_empty() { None } else { Some(refs.as_slice()) };
                let _ = sh.copy_paths_to_clipboard(sel, PathFormat::AtMentions);
            }
        }
        UiAction::BundleShelfZip { ids } => {
            if let Ok(mut sh) = act_shelf.lock() {
                let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
                let sel = if refs.is_empty() { None } else { Some(refs.as_slice()) };
                if let Ok(bundle) = sh.bundle_to_zip(sel, None) {
                    let _ = sh.copy_to_clipboard_hdrop(Some(&[bundle.id.as_str()]));
                    let items: Vec<_> = sh.items().iter().map(adapters::map_shelf_item).collect();
                    if let Ok(mut snap) = act_snap.lock() {
                        snap.shelf_items = items;
                    }
                }
            }
        }
        UiAction::ClearShelf => {
            if let Ok(mut sh) = act_shelf.lock() {
                let _ = sh.clear_unpinned();
                let items: Vec<_> = sh.items().iter().map(adapters::map_shelf_item).collect();
                if let Ok(mut snap) = act_snap.lock() {
                    snap.shelf_items = items;
                }
            }
        }
        UiAction::TriggerCapture { mode } => {
            let cap_snap = act_snap.clone();
            std::thread::spawn(move || match mode {
                CaptureMode::RegionFreeze | CaptureMode::CleanWindow => {
                    if let Ok(frame) = capture_primary_monitor() {
                        let _ = copy_image_to_clipboard(&frame.image);
                    }
                }
                CaptureMode::OcrRegion => {
                    if let Ok(frame) = capture_primary_monitor()
                        && let Ok(ocr) = recognize_text(&frame.image)
                    {
                        let _ = ilha_shelf::write_text_to_clipboard(&ocr.full_text);
                        if let Ok(mut snap) = cap_snap.lock() {
                            snap.capture.last_ocr = Some(OcrResultView {
                                full_text: ocr.full_text,
                                line_count: ocr.lines.len(),
                                language: Some("system".into()),
                                captured_at_ms: now_ms(),
                            });
                        }
                    }
                }
                CaptureMode::GifRecord => {}
            });
        }
        UiAction::RefreshGithub => {
            let gh_svc = act_gh.clone();
            let gh_snap = act_snap.clone();
            std::thread::spawn(move || {
                if let Ok(mut svc) = gh_svc.lock() {
                    let raw = svc.refresh();
                    let mapped = adapters::map_github_snapshot(&raw);
                    if let Ok(mut snap) = gh_snap.lock() {
                        snap.github = mapped;
                    }
                }
            });
        }
        UiAction::OpenUrl { url } => {
            let _ = open_in_browser(&url);
        }
        UiAction::SelectTab { .. } | UiAction::SetExpanded { .. } => {}
    });

    run_island(
        initial_snapshot,
        initial_cfg.theme,
        (!demo_mode).then_some(shared_snapshot),
        Some(action_sink),
    );
}
