use ilha_core::{
    sort_sessions_by_urgency, AgentKind, AgentSessionView, AgentStatus, AnnotationOp, CaptureMode,
    CaptureRect, CiState, ClipboardContentKind, ClipboardItemView, ColorRgba, IlhaConfig,
    IlhaModule, IslandSnapshot, IslandTab, LyricLineView, MascotMood, MediaControlCmd,
    MediaTrackView, ModuleId, OcrResultView, PermissionPromptView, PlaybackState, PullRequestView,
    RepoLocalStatus, RiskLevel, ShelfCategory, ShelfItemView, Spring1D, Spring2D, UiAction,
};
use std::time::{SystemTime, UNIX_EPOCH};

fn sample_session(
    id: &str,
    kind: AgentKind,
    status: AgentStatus,
    risk: Option<RiskLevel>,
    updated_at_ms: u64,
) -> AgentSessionView {
    let pending_permission = risk.map(|r| PermissionPromptView {
        request_id: format!("req-{id}"),
        session_id: id.to_string(),
        tool_name: "Bash".to_string(),
        command_preview: "git push origin main".to_string(),
        risk: r,
        reason: Some("Network write".to_string()),
        requested_at_ms: updated_at_ms,
        timeout_secs: Some(120),
    });
    AgentSessionView {
        session_id: id.to_string(),
        kind,
        agent_label: String::new(),
        status,
        workspace: r"C:\Users\user\IdeaProjects\ilha".to_string(),
        model: Some("claude-opus-4-6".to_string()),
        tokens: 42_500,
        input_tokens: 34_000,
        output_tokens: 8_500,
        context_pct: 21.25,
        cost_usd: 0.48,
        summary: "4 files changed · 18s · 42.5k tok".to_string(),
        pending_permission,
        updated_at_ms,
        pid: Some(12345),
    }
}

#[test]
fn spring_1d_critically_damped_converges_without_overshoot() {
    let mut spring = Spring1D::critically_damped(236.0, 300.0);
    spring.set_target(472.0);
    assert!(!spring.is_settled());

    for _ in 0..180 {
        let pos = spring.step(1.0 / 60.0);
        // Critically damped spring moving upward must never overshoot target beyond float tolerance.
        assert!(
            pos <= 472.05,
            "critically damped spring overshot target: {pos}"
        );
    }

    assert!(spring.is_settled());
    assert_eq!(spring.position, 472.0);
    assert_eq!(spring.velocity, 0.0);
}

#[test]
fn spring_1d_underdamped_oscillates_and_settles() {
    let mut spring = Spring1D::new(0.0, 260.0, 12.0);
    spring.set_target(100.0);

    let mut max_pos = 0.0_f32;
    for _ in 0..360 {
        let p = spring.step(1.0 / 60.0);
        max_pos = max_pos.max(p);
    }

    // Underdamped (c = 12 < 2*sqrt(260) ~= 32.25) should overshoot slightly then settle cleanly.
    assert!(max_pos > 101.0, "expected underdamped overshoot, got {max_pos}");
    assert!(spring.is_settled());
    assert_eq!(spring.position, 100.0);
}

#[test]
fn spring_velocity_preserving_retargeting_and_hitch_stability() {
    let mut spring = Spring1D::snappy(200.0);
    spring.set_target(500.0);

    for _ in 0..6 {
        spring.step(1.0 / 60.0);
    }
    let vel_before = spring.velocity;
    let pos_before = spring.position;
    assert!(vel_before > 50.0, "spring should have positive velocity mid-flight");

    // Retarget backwards mid-flight: velocity must be preserved at the instant of retargeting.
    spring.set_target(220.0);
    assert_eq!(spring.velocity, vel_before);
    assert_eq!(spring.position, pos_before);

    // Next tiny 1ms step should still carry forward momentum slightly before decelerating.
    let next_pos = spring.step(0.001);
    assert!(next_pos > pos_before);

    // Large frame hitch + edge-case non-positive / NaN dt must never explode or produce NaN.
    assert_eq!(spring.step(0.0), next_pos);
    assert_eq!(spring.step(-0.5), next_pos);
    assert_eq!(spring.step(f32::NAN), next_pos);

    let after_hitch = spring.step(0.8);
    assert!(after_hitch.is_finite());
    for _ in 0..60 {
        spring.step(1.0 / 60.0);
    }
    assert!(spring.is_settled());
    assert_eq!(spring.position, 220.0);
}

#[test]
fn spring_2d_tracks_island_expand_and_collapse() {
    let mut size = Spring2D::snappy(236.0, 38.0);
    size.set_target(472.0, 316.0);

    for _ in 0..120 {
        size.step(1.0 / 60.0);
    }
    assert!(size.is_settled());
    assert_eq!(size.position(), (472.0, 316.0));
    assert_eq!(size.velocity(), (0.0, 0.0));
}

#[test]
fn config_toml_and_disk_roundtrip_plus_sanitization() {
    let mut cfg = IlhaConfig::default();
    assert_eq!(cfg.modules.enabled_count(), 6);
    assert!(!cfg.toggle_module(ModuleId::Github));
    assert!(!cfg.is_module_enabled(ModuleId::Github));
    assert_eq!(cfg.modules.enabled_count(), 5);

    cfg.dimensions.expanded_width = 510.0;
    cfg.hotkeys.toggle_island = "Ctrl+Alt+I".to_string();
    cfg.theme.accent_hex = "#38BDF8".to_string();

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    let temp_dir = std::env::temp_dir().join(format!("ilha_core_cfg_test_{unique}"));
    let cfg_path = temp_dir.join("nested").join("config.toml");

    cfg.save_to(&cfg_path).expect("save config to temp dir");
    let loaded = IlhaConfig::load_from(&cfg_path).expect("load config from temp dir");
    assert_eq!(loaded, cfg);

    // Partial TOML with out-of-range values should populate defaults and clamp safely.
    let partial = r#"
        auto_hide_fullscreen = false
        clipboard_max_items = 0
        [modules]
        capture = false
        [theme]
        opacity = 4.2
        spring_stiffness = -10.0
        [dimensions]
        collapsed_width = 300.0
        expanded_width = 120.0
    "#;
    let sanitized = IlhaConfig::from_toml_str(partial).expect("parse partial config");
    assert!(!sanitized.auto_hide_fullscreen);
    assert!(!sanitized.modules.capture);
    assert!(sanitized.modules.agents);
    assert_eq!(sanitized.theme.opacity, 1.0);
    assert_eq!(sanitized.theme.spring_stiffness, 280.0);
    assert_eq!(sanitized.dimensions.expanded_width, 300.0);
    assert_eq!(sanitized.clipboard_max_items, 200);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn urgency_ordering_prioritizes_waiting_approval_and_risk_ties() {
    assert!(AgentStatus::WaitingApproval > AgentStatus::Error);
    assert!(AgentStatus::Error > AgentStatus::Completed);
    assert!(AgentStatus::Completed > AgentStatus::Working);
    assert!(AgentStatus::Working > AgentStatus::Idle);

    assert!(RiskLevel::Critical > RiskLevel::High);
    assert!(RiskLevel::High > RiskLevel::Medium);
    assert!(RiskLevel::Medium > RiskLevel::Low);

    let mut sessions = vec![
        sample_session("s-idle", AgentKind::Cursor, AgentStatus::Idle, None, 100),
        sample_session("s-work", AgentKind::Codex, AgentStatus::Working, None, 500),
        sample_session(
            "s-ask-low",
            AgentKind::ClaudeCode,
            AgentStatus::WaitingApproval,
            Some(RiskLevel::Medium),
            900,
        ),
        sample_session("s-done", AgentKind::GeminiCli, AgentStatus::Completed, None, 300),
        sample_session("s-err", AgentKind::OpenCode, AgentStatus::Error, None, 400),
        sample_session(
            "s-ask-crit",
            AgentKind::Antigravity,
            AgentStatus::WaitingApproval,
            Some(RiskLevel::Critical),
            800,
        ),
    ];

    sort_sessions_by_urgency(&mut sessions);

    let ids: Vec<&str> = sessions.iter().map(|s| s.session_id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "s-ask-crit",
            "s-ask-low",
            "s-err",
            "s-done",
            "s-work",
            "s-idle",
        ]
    );
}

#[test]
fn color_utilities_luminance_contrast_and_tint_blending() {
    assert_eq!(ColorRgba::from_hex("#08090B"), Some(ColorRgba::OBSIDIAN));
    assert_eq!(ColorRgba::from_hex("F0EEEA"), Some(ColorRgba::CHALK_WHITE));
    assert_eq!(
        ColorRgba::from_hex("#10B98180"),
        Some(ColorRgba::new(0x10, 0xB9, 0x81, 0x80))
    );
    assert_eq!(ColorRgba::from_hex("#FFF"), Some(ColorRgba::WHITE));
    assert_eq!(ColorRgba::from_hex("not-a-hex"), None);
    assert_eq!(ColorRgba::EMERALD.to_hex(), "#10B981");

    assert!((ColorRgba::BLACK.relative_luminance() - 0.0).abs() < 1e-6);
    assert!((ColorRgba::WHITE.relative_luminance() - 1.0).abs() < 1e-5);
    assert!((ColorRgba::WHITE.contrast_ratio(ColorRgba::BLACK) - 21.0).abs() < 0.02);

    // Chalk-white on obsidian pill easily exceeds WCAG AA (4.5:1) and AAA (7:1).
    assert!(ColorRgba::CHALK_WHITE.meets_wcag_aa(ColorRgba::OBSIDIAN));
    assert!(ColorRgba::CHALK_WHITE.contrast_ratio(ColorRgba::OBSIDIAN) > 15.0);
    assert_eq!(
        ColorRgba::OBSIDIAN.readable_text_color(),
        ColorRgba::CHALK_WHITE
    );
    assert_eq!(ColorRgba::WHITE.readable_text_color(), ColorRgba::OBSIDIAN);

    // Tint blending keeps endpoints exact and raises intermediate luminance smoothly.
    let tinted = ColorRgba::OBSIDIAN.blend_tint(ColorRgba::EMERALD, 0.25);
    assert_eq!(ColorRgba::OBSIDIAN.blend_tint(ColorRgba::EMERALD, 0.0), ColorRgba::OBSIDIAN);
    assert_eq!(ColorRgba::OBSIDIAN.blend_tint(ColorRgba::EMERALD, 1.0), ColorRgba::EMERALD);
    assert!(tinted.relative_luminance() > ColorRgba::OBSIDIAN.relative_luminance());
    assert!(tinted.relative_luminance() < ColorRgba::EMERALD.relative_luminance());

    // Dark navy album art gets boosted automatically to maintain contrast on obsidian.
    let dark_album_navy = ColorRgba::rgb(12, 18, 42);
    assert!(dark_album_navy.contrast_ratio(ColorRgba::OBSIDIAN) < 2.0);
    let boosted = dark_album_navy.ensure_min_contrast(ColorRgba::OBSIDIAN, 4.5);
    assert!(boosted.contrast_ratio(ColorRgba::OBSIDIAN) >= 4.49);
}

struct DummyMediaModule {
    album_accent: ColorRgba,
}

impl IlhaModule for DummyMediaModule {
    fn id(&self) -> ModuleId {
        ModuleId::Media
    }

    fn apply_snapshot(&self, snapshot: &mut IslandSnapshot) {
        snapshot.media.track = Some(MediaTrackView {
            title: "Águas de Março".to_string(),
            artist: "Elis Regina & Tom Jobim".to_string(),
            album: "Elis & Tom".to_string(),
            source_app: "Spotify.exe".to_string(),
            playback: PlaybackState::Playing,
            position_ms: 45_000,
            duration_ms: 212_000,
            accent_color: Some(self.album_accent),
        });
        snapshot.media.current_lyric = Some(LyricLineView {
            timestamp_ms: 43_200,
            original: "Waters of March closing the summer".to_string(),
            translated: Some("São as águas de março fechando o verão".to_string()),
        });
    }

    fn handle_action(&self, action: &UiAction) -> Result<bool, String> {
        Ok(matches!(action, UiAction::MediaControl(_)))
    }
}

#[test]
fn domain_snapshot_module_trait_and_ui_actions_roundtrip() {
    let cfg = IlhaConfig::default();
    let mut snap = IslandSnapshot {
        active_tab: IslandTab::Agents,
        expanded: true,
        ..IslandSnapshot::default()
    };

    let media_mod = DummyMediaModule {
        album_accent: ColorRgba::rgb(0x3B, 0x82, 0xF6),
    };
    media_mod.apply_snapshot(&mut snap);
    assert_eq!(
        media_mod.handle_action(&UiAction::MediaControl(MediaControlCmd::TogglePlayPause)),
        Ok(true)
    );

    // Playing media with no agent alerts tints the island accent with the album art color.
    assert_eq!(snap.recommended_mascot_mood(), MascotMood::Idle);
    let media_accent = snap.effective_accent_color(&cfg.theme);
    assert_ne!(media_accent, ColorRgba::EMERALD);

    // Adding a WaitingApproval agent escalates mascot mood to Attention and accent to Amber.
    snap.agents.push(sample_session(
        "agy-1",
        AgentKind::from_identifier("antigravity"),
        AgentStatus::WaitingApproval,
        Some(RiskLevel::High),
        1_000,
    ));
    snap.github.local_repo = Some(RepoLocalStatus {
        repo_path: r"C:\Users\user\IdeaProjects\ilha".to_string(),
        repo_slug: Some("user/ilha".to_string()),
        branch: "main".to_string(),
        ahead: 1,
        behind: 0,
        staged_count: 2,
        modified_count: 1,
        untracked_count: 0,
        last_commit_hash: Some("a1b2c3d".to_string()),
        last_commit_subject: Some("feat: dynamic island core".to_string()),
    });
    snap.github.open_prs.push(PullRequestView {
        number: 42,
        repo: "user/ilha".to_string(),
        title: "Add GPU spring pill".to_string(),
        author: "user".to_string(),
        head_branch: "feat/pill".to_string(),
        is_draft: false,
        ci_state: CiState::Passing,
        checks_passed: 6,
        checks_failed: 0,
        review_decision: Some("APPROVED".to_string()),
        additions: 320,
        deletions: 14,
        url: "https://github.com/user/ilha/pull/42".to_string(),
    });
    snap.clipboard_items.push(ClipboardItemView {
        id: 7,
        kind: ClipboardContentKind::Text,
        preview_text: "cargo test --workspace".to_string(),
        source_app: Some("WindowsTerminal.exe".to_string()),
        pinned: true,
        byte_size: 22,
        image_dimensions: None,
        created_at_ms: 900,
        last_used_at_ms: 950,
    });
    snap.shelf_items.push(ShelfItemView {
        id: "shelf-1".to_string(),
        file_name: "architecture.png".to_string(),
        file_path: r"C:\Users\user\.ilha\shelf\architecture.png".to_string(),
        category: ShelfCategory::Image,
        byte_size: 84_120,
        image_dimensions: Some((1280, 720)),
        staged_at_ms: 960,
    });
    snap.capture.last_ocr = Some(OcrResultView {
        full_text: "Ilha Dynamic Island".to_string(),
        line_count: 1,
        language: Some("en-US".to_string()),
        captured_at_ms: 980,
    });

    assert_eq!(snap.recommended_mascot_mood(), MascotMood::Attention);
    assert_eq!(snap.effective_accent_color(&cfg.theme), ColorRgba::AMBER);
    assert_eq!(snap.pending_approval_count(), 1);
    assert_eq!(
        snap.github.local_repo.as_ref().map(|r| r.dirty_count()),
        Some(3)
    );

    let json = serde_json::to_string(&snap).expect("serialize IslandSnapshot");
    let decoded: IslandSnapshot = serde_json::from_str(&json).expect("deserialize IslandSnapshot");
    assert_eq!(decoded, snap);

    let actions = vec![
        UiAction::ApprovePermission {
            request_id: "req-1".to_string(),
            session_id: "agy-1".to_string(),
        },
        UiAction::DenyPermission {
            request_id: "req-2".to_string(),
            session_id: "agy-1".to_string(),
            reason: Some("Blocked risky command".to_string()),
        },
        UiAction::FocusAgentWindow {
            session_id: "agy-1".to_string(),
        },
        UiAction::ToggleModule {
            module: ModuleId::Media,
            enabled: Some(false),
        },
        UiAction::MediaControl(MediaControlCmd::Next),
        UiAction::CopyClipboardItem { id: 7 },
        UiAction::StageShelfFile {
            path: r"C:\temp\notes.md".to_string(),
        },
        UiAction::TriggerCapture {
            mode: CaptureMode::OcrRegion,
        },
        UiAction::RefreshGithub,
        UiAction::OpenUrl {
            url: "https://github.com/user/ilha".to_string(),
        },
    ];
    let actions_json = serde_json::to_string(&actions).expect("serialize UiActions");
    let decoded_actions: Vec<UiAction> =
        serde_json::from_str(&actions_json).expect("deserialize UiActions");
    assert_eq!(decoded_actions, actions);

    let op = AnnotationOp::NumberMarker {
        center: (120, 80),
        number: 1,
        color: ColorRgba::CORAL,
        radius: 14,
    };
    let rect_op = AnnotationOp::Pixelate {
        rect: CaptureRect {
            x: 10,
            y: 20,
            width: 200,
            height: 40,
        },
        block_size: 8,
    };
    let ops_json = serde_json::to_string(&vec![op.clone(), rect_op.clone()]).expect("serialize ops");
    let decoded_ops: Vec<AnnotationOp> = serde_json::from_str(&ops_json).expect("deserialize ops");
    assert_eq!(decoded_ops, vec![op, rect_op]);
}
