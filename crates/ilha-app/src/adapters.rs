use ilha_core::{
    AgentKind, AgentSessionView, AgentStatus, CiState, ClipboardContentKind, ClipboardItemView,
    ColorRgba, GithubNotificationView, GithubSnapshot, LyricLineView, MediaSnapshot,
    MediaTrackView, PermissionPromptView, PlaybackState, PullRequestView, RepoLocalStatus,
    RiskLevel, ShelfCategory, ShelfItemView,
};

pub fn map_agent_session(s: &ilha_agents::AgentSession) -> AgentSessionView {
    let kind = match &s.agent {
        ilha_agents::AgentKind::ClaudeCode => AgentKind::ClaudeCode,
        ilha_agents::AgentKind::Antigravity => AgentKind::Antigravity,
        ilha_agents::AgentKind::Codex => AgentKind::Codex,
        ilha_agents::AgentKind::GeminiCli => AgentKind::GeminiCli,
        ilha_agents::AgentKind::Cursor => AgentKind::Cursor,
        ilha_agents::AgentKind::OpenCode => AgentKind::OpenCode,
        _ => AgentKind::Custom,
    };
    let status = match s.status {
        ilha_agents::AgentStatus::WaitingApproval => AgentStatus::WaitingApproval,
        ilha_agents::AgentStatus::Error => AgentStatus::Error,
        ilha_agents::AgentStatus::Completed => AgentStatus::Completed,
        ilha_agents::AgentStatus::Working => AgentStatus::Working,
        ilha_agents::AgentStatus::Idle => AgentStatus::Idle,
    };
    let pending_permission = s.pending_permission.as_ref().map(|p| PermissionPromptView {
        request_id: p.request_id.clone(),
        session_id: p.session_id.clone(),
        tool_name: p.tool_name.clone(),
        command_preview: p.command_preview.clone(),
        risk: map_risk(p.risk),
        reason: Some(p.risk_reason.clone()),
        requested_at_ms: p.created_at_ms,
        timeout_secs: None,
    });
    let summary = s
        .summary
        .clone()
        .or_else(|| s.error_message.clone())
        .or_else(|| s.last_command.clone())
        .or_else(|| s.active_tool.clone())
        .unwrap_or_else(|| status.display_name().to_string());

    AgentSessionView {
        session_id: s.session_id.clone(),
        kind,
        agent_label: s.agent.display_name().to_string(),
        status,
        workspace: s.workspace_name().unwrap_or("workspace").to_string(),
        model: s.model_name.clone(),
        tokens: s.metrics.total_tokens,
        input_tokens: s.metrics.input_tokens,
        output_tokens: s.metrics.output_tokens,
        context_pct: s.metrics.context_pct,
        cost_usd: s.metrics.cost_usd,
        summary,
        pending_permission,
        updated_at_ms: s.updated_at_ms,
        pid: s.pid,
    }
}

fn map_risk(r: ilha_agents::RiskLevel) -> RiskLevel {
    match r {
        ilha_agents::RiskLevel::Low => RiskLevel::Low,
        ilha_agents::RiskLevel::Medium => RiskLevel::Medium,
        ilha_agents::RiskLevel::High => RiskLevel::High,
        ilha_agents::RiskLevel::Critical => RiskLevel::Critical,
    }
}

pub fn map_github_snapshot(src: &ilha_github::GithubModuleSnapshot) -> GithubSnapshot {
    let authenticated_user = match &src.auth_status {
        ilha_github::AuthStatus::Authenticated { login } => Some(login.clone()),
        _ => None,
    };
    let is_online = !matches!(src.auth_status, ilha_github::AuthStatus::Offline { .. });

    let local_repo = src.local_repos.first().map(|r| RepoLocalStatus {
        repo_path: r.git_root.to_string_lossy().into_owned(),
        repo_slug: r.repo_slug.clone(),
        branch: r.branch.clone(),
        ahead: r.ahead,
        behind: r.behind,
        staged_count: r.staged_count,
        modified_count: r.modified_count,
        untracked_count: r.untracked_count,
        last_commit_hash: r
            .latest_commit_short_hash
            .clone()
            .or_else(|| r.latest_commit_hash.clone()),
        last_commit_subject: r.latest_commit_subject.clone(),
    });

    let open_prs: Vec<PullRequestView> = src
        .repo_dashboards
        .iter()
        .flat_map(|d| {
            d.pull_requests.iter().map(|pr| PullRequestView {
                number: pr.number,
                repo: d.repo.clone(),
                title: pr.title.clone(),
                author: pr.author.clone(),
                head_branch: pr.head_branch.clone(),
                is_draft: pr.is_draft,
                ci_state: match pr.ci.state {
                    ilha_github::CiCheckState::Passing => CiState::Passing,
                    ilha_github::CiCheckState::Failing => CiState::Failing,
                    ilha_github::CiCheckState::Pending => CiState::Pending,
                    ilha_github::CiCheckState::None => CiState::None,
                },
                checks_passed: pr.ci.pass_count as u32,
                checks_failed: pr.ci.fail_count as u32,
                review_decision: Some(format!("{:?}", pr.review_decision)),
                additions: pr.additions as u32,
                deletions: pr.deletions as u32,
                url: pr.url.clone(),
            })
        })
        .collect();

    let review_requests_count = src.inbox.review_requested_count as u32;
    let unread_notifications = src
        .inbox
        .notifications
        .iter()
        .map(|n| GithubNotificationView {
            id: n.id.clone(),
            repo: n.repo.clone(),
            title: n.title.clone(),
            reason: n.reason_raw.clone(),
            updated_at: n.updated_at.clone(),
            url: n.web_url.clone(),
        })
        .collect();

    GithubSnapshot {
        authenticated_user,
        is_online,
        local_repo,
        open_prs,
        review_requests_count,
        unread_notifications,
        status_message: src.last_error.clone(),
        last_refreshed_ms: src.updated_at_ms,
    }
}

pub fn map_clipboard_entry(e: &ilha_clipboard::ClipboardEntry) -> ClipboardItemView {
    let kind = match e.kind {
        ilha_clipboard::ClipboardKind::Text => ClipboardContentKind::Text,
        ilha_clipboard::ClipboardKind::ImagePng => ClipboardContentKind::ImagePng,
        ilha_clipboard::ClipboardKind::FileList => ClipboardContentKind::FileList,
    };
    let image_dimensions = match (e.width, e.height) {
        (Some(w), Some(h)) => Some((w, h)),
        _ => None,
    };
    let byte_size = e
        .blob_data
        .as_ref()
        .map(Vec::len)
        .or_else(|| e.text_content.as_ref().map(String::len))
        .unwrap_or(0);
    ClipboardItemView {
        id: e.id,
        kind,
        preview_text: e.preview_label(96),
        source_app: e.source_app.clone(),
        pinned: e.pinned,
        byte_size,
        image_dimensions,
        created_at_ms: e.created_at as u64,
        last_used_at_ms: e.last_used_at as u64,
    }
}

pub fn map_shelf_item(i: &ilha_shelf::ShelfItem) -> ShelfItemView {
    let category = match i.category {
        ilha_shelf::ShelfCategory::Image => ShelfCategory::Image,
        ilha_shelf::ShelfCategory::Document => ShelfCategory::Document,
        ilha_shelf::ShelfCategory::Code => ShelfCategory::Code,
        ilha_shelf::ShelfCategory::Archive => ShelfCategory::Archive,
        ilha_shelf::ShelfCategory::Media => ShelfCategory::Media,
        ilha_shelf::ShelfCategory::Snippet => ShelfCategory::Snippet,
        ilha_shelf::ShelfCategory::Other => ShelfCategory::Other,
    };
    ShelfItemView {
        id: i.id.clone(),
        file_name: i.file_name.clone(),
        file_path: i.file_path.to_string_lossy().into_owned(),
        category,
        byte_size: i.byte_size,
        image_dimensions: i.image_dimensions,
        staged_at_ms: i.staged_at_ms,
    }
}

pub fn map_media_snapshot(np: &ilha_media::MediaNowPlaying) -> MediaSnapshot {
    let playback = match np.playback_status {
        ilha_media::PlaybackStatus::Playing => PlaybackState::Playing,
        ilha_media::PlaybackStatus::Paused => PlaybackState::Paused,
        _ => PlaybackState::Stopped,
    };
    let track = MediaTrackView {
        title: np.title.clone(),
        artist: np.artist.clone(),
        album: np.album.clone(),
        source_app: if np.is_spotify {
            "Spotify".to_string()
        } else {
            np.source_app_id.clone()
        },
        playback,
        position_ms: np.position_ms,
        duration_ms: np.duration_ms,
        accent_color: np.accent_color.map(|c| ColorRgba::rgb(c.r, c.g, c.b)),
    };

    let map_line = |l: &ilha_media::LyricLine| LyricLineView {
        timestamp_ms: l.start_ms,
        original: l.text.clone(),
        translated: l.translated.clone(),
    };

    MediaSnapshot {
        track: Some(track),
        previous_lyric: np.lyric_window.previous.as_ref().map(map_line),
        current_lyric: np.lyric_window.current.as_ref().map(map_line),
        next_lyric: np.lyric_window.next.as_ref().map(map_line),
        lyric_line_progress: np.lyric_window.current_progress_0_to_1,
        all_lyrics: Vec::new(),
        translation_lang: "pt-BR".to_string(),
    }
}
