use crate::icons::{
    ICON_AGENTS, ICON_CAPTURE, ICON_CHECK, ICON_CLIPBOARD, ICON_CLOSE, ICON_GITHUB, ICON_MEDIA,
    ICON_MOON, ICON_NEXT, ICON_PAUSE, ICON_PIN, ICON_PLAY, ICON_PREV, ICON_REFRESH, ICON_SETTINGS,
    ICON_SHELF, ICON_SUN,
};
use crate::lighthouse::lighthouse_backdrop;
use crate::orb::{pharos_orb, pulse_equalizer};
use crate::state::{ALL_MODULES, ClipboardFilter, IslandUiState};
use crate::theme::{Palette, agent_orb_color, to_rune};
use ilha_core::{
    AgentKind, AgentSessionView, AgentStatus, CaptureMode, CiState, ClipboardContentKind,
    IslandTab, MediaControlCmd, PlaybackState, RiskLevel, ThemeMode, UiAction,
};
use rune::tok::motion;
use rune::{Color, Cx, El, Icon, TextStyle, col, el, icon, row, text};

pub const WINDOW_WIDTH: f32 = 660.0;
pub const WINDOW_HEIGHT: f32 = 380.0;

const EXPANDED_W: f32 = 576.0;
const EXPANDED_H: f32 = 306.0;
const GLOW_PAD_X: f32 = 42.0;
const GLOW_PAD_BOTTOM: f32 = 46.0;

/// Root Rune view for **Pharos** (top-fused OLED / Light Dynamic Island).
pub fn view(s: &IslandUiState, cx: &mut Cx<IslandUiState>) -> El {
    let accent_core = s.snapshot.effective_accent_color(&s.theme);
    let p = Palette::resolve(s.theme.mode, cx.system_dark(), accent_core);

    if s.snapshot.hidden_for_fullscreen {
        return el().key("pharos-hidden").w_full().h_full();
    }

    let blur_color = active_blur_color(s, &p);
    let island = if s.snapshot.expanded {
        expanded_island(s, &p, blur_color)
    } else {
        collapsed_notch(s, &p, blur_color)
    };

    // Transparent canvas fused cleanly to the very top edge (`y = 0`), capturing mouse motion
    // so the 3D Pharos orb highlight follows the user's cursor in real time.
    col()
        .key("pharos-root")
        .w_full()
        .h_full()
        .on_pointer_move(|s: &mut IslandUiState, ev| {
            let nx = ((ev.x / WINDOW_WIDTH) * 2.0 - 1.0).clamp(-1.0, 1.0);
            let ny = ((ev.y / WINDOW_HEIGHT) * 2.0 - 1.0).clamp(-1.0, 1.0);
            s.cursor_norm = [nx, ny];
        })
        .child(row().w_full().center().child(island))
}

/// Computes the diffused background blur color based on the active state/tab/agent/media.
fn active_blur_color(s: &IslandUiState, p: &Palette) -> Color {
    if s.drop_hover {
        return p.sky;
    }
    if s.snapshot.expanded {
        match s.snapshot.active_tab {
            IslandTab::Media => {
                return s
                    .snapshot
                    .media
                    .track
                    .as_ref()
                    .and_then(|t| t.accent_color)
                    .map(to_rune)
                    .unwrap_or(p.violet);
            }
            IslandTab::Shelf | IslandTab::ClipboardShelf => return p.sky,
            IslandTab::Github => {
                if s.snapshot
                    .github
                    .open_prs
                    .iter()
                    .any(|pr| pr.ci_state == CiState::Failing)
                {
                    return p.coral;
                }
                return p.emerald;
            }
            IslandTab::Clipboard | IslandTab::Capture | IslandTab::Settings => return p.sky,
            IslandTab::Agents | IslandTab::Collapsed => {}
        }
    }

    if let Some(top) = s.snapshot.top_urgent_agent() {
        match top.status {
            AgentStatus::WaitingApproval => return p.amber,
            AgentStatus::Error => return p.coral,
            AgentStatus::Working => return agent_orb_color(top.kind),
            AgentStatus::Completed => return p.emerald,
            AgentStatus::Idle => {}
        }
    }

    if let Some(track) = &s.snapshot.media.track
        && track.playback == PlaybackState::Playing
    {
        return track.accent_color.map(to_rune).unwrap_or(p.violet);
    }

    p.accent
}

/// Renders the **Top-Fused Collapsed Notch (Style B + E)**:
/// Pure `#000000` (or Light `#F8F8FB`) body fused to `y = 0`, zero colored outline border,
/// floating over the 2-pass Pharos lighthouse Gaussian blur.
fn collapsed_notch(s: &IslandUiState, p: &Palette, blur_color: Color) -> El {
    let top_agent = s.snapshot.top_urgent_agent();
    let media_playing = s
        .snapshot
        .media
        .track
        .as_ref()
        .filter(|t| t.playback == PlaybackState::Playing);

    let is_perm = top_agent.is_some_and(|a| a.status == AgentStatus::WaitingApproval);
    let is_working = top_agent.is_some_and(|a| a.status == AgentStatus::Working);
    let is_completed = top_agent.is_some_and(|a| a.status == AgentStatus::Completed);

    let (notch_w, notch_h) = if s.drop_hover {
        (264.0, 42.0)
    } else if is_perm {
        (430.0, 44.0)
    } else if is_working || is_completed {
        (300.0, 42.0)
    } else if media_playing.is_some() {
        (288.0, 42.0)
    } else {
        (164.0, 38.0)
    };

    let wrap_w = notch_w + GLOW_PAD_X * 2.0;
    let wrap_h = notch_h + GLOW_PAD_BOTTOM;

    let backdrop = lighthouse_backdrop(
        notch_w,
        notch_h,
        GLOW_PAD_X,
        GLOW_PAD_BOTTOM,
        blur_color,
        s.lighthouse,
        p.is_dark,
    );

    let mut body = row()
        .key("island-shell")
        .role("button")
        .label("Expandir Pharos")
        .hit()
        .size(notch_w, notch_h)
        .absolute(GLOW_PAD_X, 0.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .corners([0.0, 0.0, 20.0, 20.0])
        .continuous_corners()
        .fill(p.shell_bg)
        .motion(motion::SNAPPY)
        .on_press(|s: &mut IslandUiState| {
            s.dispatch(UiAction::SetExpanded { expanded: true });
        })
        .on_drop_hover(|s: &mut IslandUiState, over, _| {
            s.drop_hover = over;
            if over {
                s.lighthouse.retrigger();
            }
        })
        .on_drop_files(|s: &mut IslandUiState, files, _| {
            s.drop_hover = false;
            for f in files {
                s.dispatch(UiAction::StageShelfFile {
                    path: f.to_string_lossy().into_owned(),
                });
            }
            s.dispatch(UiAction::SelectTab {
                tab: IslandTab::Shelf,
            });
        });

    if s.drop_hover {
        body = body
            .child(icon(&ICON_SHELF, 16.0).color(p.sky))
            .child(
                text("Solte arquivos na bandeja")
                    .font(TextStyle::new(12.0, 600.0))
                    .color(p.text),
            );
    } else if let Some(agent) = top_agent
        && let Some(prompt) = &agent.pending_permission
    {
        let req_allow = prompt.request_id.clone();
        let ses_allow = prompt.session_id.clone();
        let req_deny = prompt.request_id.clone();
        let ses_deny = prompt.session_id.clone();

        body = body
            .child(pharos_orb(
                "collapsed-orb",
                20.0,
                agent_orb_color(agent.kind),
                s.cursor_norm,
                p.is_dark,
            ))
            .child(
                row()
                    .grow(1.0)
                    .gap(5.0)
                    .center_y()
                    .child(
                        text(agent.display_agent_name().to_string())
                            .font(TextStyle::new(12.0, 650.0))
                            .color(p.text),
                    )
                    .child(text("·").font(TextStyle::new(12.0, 500.0)).color(p.text_dim))
                    .child(
                        text(prompt.command_preview.clone())
                            .grow(1.0)
                            .truncate()
                            .font(TextStyle::new(11.5, 500.0))
                            .color(p.text_muted),
                    ),
            )
            .child(
                el().key(format!("quick-allow-{}", prompt.request_id))
                    .role("button")
                    .label("Permitir rápido")
                    .hit()
                    .size(24.0, 24.0)
                    .radius(12.0)
                    .center()
                    .fill(p.emerald.alpha(0.20))
                    .on_press(move |s: &mut IslandUiState| {
                        s.dispatch(UiAction::ApprovePermission {
                            request_id: req_allow.clone(),
                            session_id: ses_allow.clone(),
                        });
                    })
                    .child(icon(&ICON_CHECK, 13.0).color(p.emerald)),
            )
            .child(
                el().key(format!("quick-deny-{}", prompt.request_id))
                    .role("button")
                    .label("Negar rápido")
                    .hit()
                    .size(24.0, 24.0)
                    .radius(12.0)
                    .center()
                    .fill(p.coral.alpha(0.20))
                    .on_press(move |s: &mut IslandUiState| {
                        s.dispatch(UiAction::DenyPermission {
                            request_id: req_deny.clone(),
                            session_id: ses_deny.clone(),
                            reason: Some("Negado no Pharos".into()),
                        });
                    })
                    .child(icon(&ICON_CLOSE, 12.0).color(p.coral)),
            );
    } else if let Some(agent) = top_agent
        && matches!(agent.status, AgentStatus::Working | AgentStatus::Completed)
    {
        let orb_col = if agent.status == AgentStatus::Completed {
            p.emerald
        } else {
            agent_orb_color(agent.kind)
        };
        body = body
            .child(pharos_orb(
                "collapsed-orb",
                18.0,
                orb_col,
                s.cursor_norm,
                p.is_dark,
            ))
            .child(
                text(format!(
                    "{} · {}",
                    agent.display_agent_name(),
                    agent.summary
                ))
                .grow(1.0)
                .truncate()
                .font(TextStyle::new(12.0, 550.0))
                .color(p.text),
            );
    } else if let Some(track) = media_playing {
        let eq_color = track.accent_color.map(to_rune).unwrap_or(p.violet);
        body = body
            .child(
                el().size(22.0, 22.0)
                    .radius(6.0)
                    .center()
                    .fill(eq_color.alpha(0.26))
                    .child(icon(&ICON_MEDIA, 12.0).color(eq_color)),
            )
            .child(
                text(format!("{} · {}", track.title, track.artist))
                    .grow(1.0)
                    .truncate()
                    .font(TextStyle::new(12.0, 600.0))
                    .color(p.text),
            )
            .child(pulse_equalizer(
                "collapsed-eq",
                eq_color,
                s.anim_time,
                true,
                true,
            ));
    } else {
        // Ultra-minimal Idle Notch (Style E + B)
        body = body
            .child(pharos_orb(
                "collapsed-orb",
                18.0,
                agent_orb_color(AgentKind::Custom),
                s.cursor_norm,
                p.is_dark,
            ))
            .child(el().grow(1.0))
            .child(
                text("Pharos")
                    .font(TextStyle::new(11.5, 550.0))
                    .color(p.text_muted),
            );
    }

    el().key("pharos-notch-wrap")
        .size(wrap_w, wrap_h)
        .child(backdrop)
        .child(body)
}

/// Renders the **Expanded Top-Fused Pharos Island**:
/// PixelPerch-inspired 7 minimalist outline icons + glowing active dot, pure `#000000` OLED
/// (or clean Light Mode), dedicated single-category tabs, and 2-pass lighthouse ambient blur.
fn expanded_island(s: &IslandUiState, p: &Palette, blur_color: Color) -> El {
    let tab = normalize_tab(s);
    let wrap_w = EXPANDED_W + GLOW_PAD_X * 2.0;
    let wrap_h = EXPANDED_H + GLOW_PAD_BOTTOM;

    let backdrop = lighthouse_backdrop(
        EXPANDED_W,
        EXPANDED_H,
        GLOW_PAD_X,
        GLOW_PAD_BOTTOM,
        blur_color,
        s.lighthouse,
        p.is_dark,
    );

    let top_bar = row()
        .key("pharos-icon-bar")
        .w_full()
        .h(44.0)
        .px(16.0)
        .center_y()
        .child(el().w(24.0)) // visual balance spacer matching right close icon
        .child(icon_tab_strip(s, tab, p))
        .child(
            el().key("btn-collapse")
                .role("button")
                .label("Recolher Pharos")
                .hit()
                .size(24.0, 24.0)
                .radius(12.0)
                .center()
                .on_press(|s: &mut IslandUiState| {
                    s.dispatch(UiAction::SetExpanded { expanded: false });
                })
                .child(icon(&ICON_CLOSE, 13.0).color(p.icon_inactive)),
        );

    let body = match tab {
        IslandTab::Agents | IslandTab::Collapsed => agents_view(s, p),
        IslandTab::Github => github_view(s, p),
        IslandTab::Clipboard => clipboard_view(s, p),
        IslandTab::Shelf | IslandTab::ClipboardShelf => shelf_view(s, p),
        IslandTab::Media => media_view(s, p),
        IslandTab::Capture => capture_view(s, p),
        IslandTab::Settings => settings_view(s, p),
    };

    let mut shell = col()
        .key("island-shell")
        .size(EXPANDED_W, EXPANDED_H)
        .absolute(GLOW_PAD_X, 0.0)
        .pb(10.0)
        .corners([0.0, 0.0, 26.0, 26.0])
        .continuous_corners()
        .fill(p.shell_bg)
        .motion(motion::SNAPPY)
        .on_drop_hover(|s: &mut IslandUiState, over, _| {
            s.drop_hover = over;
        })
        .on_drop_files(|s: &mut IslandUiState, files, _| {
            s.drop_hover = false;
            for f in files {
                s.dispatch(UiAction::StageShelfFile {
                    path: f.to_string_lossy().into_owned(),
                });
            }
            s.dispatch(UiAction::SelectTab {
                tab: IslandTab::Shelf,
            });
        })
        .child(top_bar)
        .child(el().w_full().h(1.0).fill(p.hairline))
        .child(col().w_full().grow(1.0).px(16.0).pt(12.0).child(body));

    if let Some(toast) = &s.last_toast {
        shell = shell.child(
            row()
                .key("pharos-toast")
                .w_full()
                .px(16.0)
                .pt(4.0)
                .child(
                    text(toast.clone())
                        .truncate()
                        .font(TextStyle::new(10.5, 500.0))
                        .color(p.text_muted),
                ),
        );
    }

    el().key("pharos-expanded-wrap")
        .size(wrap_w, wrap_h)
        .child(backdrop)
        .child(shell)
}

fn normalize_tab(s: &IslandUiState) -> IslandTab {
    match s.snapshot.active_tab {
        IslandTab::Collapsed => s.first_enabled_tab(),
        IslandTab::ClipboardShelf => IslandTab::Shelf,
        other => other,
    }
}

/// Minimalist 7-icon outline navigation bar with active dot directly underneath (PixelPerch style).
fn icon_tab_strip(s: &IslandUiState, active: IslandTab, p: &Palette) -> El {
    let m = &s.snapshot.enabled_modules;
    let mut tabs: Vec<(IslandTab, &'static str, &'static str, &'static Icon)> = Vec::new();
    if m.agents {
        tabs.push((IslandTab::Agents, "tab-agents", "Agentes", &ICON_AGENTS));
    }
    if m.github {
        tabs.push((IslandTab::Github, "tab-github", "GitHub", &ICON_GITHUB));
    }
    if m.clipboard {
        tabs.push((
            IslandTab::Clipboard,
            "tab-clipboard",
            "Clipboard",
            &ICON_CLIPBOARD,
        ));
    }
    if m.shelf {
        tabs.push((IslandTab::Shelf, "tab-shelf", "Bandeja", &ICON_SHELF));
    }
    if m.media {
        tabs.push((IslandTab::Media, "tab-media", "Mídia", &ICON_MEDIA));
    }
    if m.capture {
        tabs.push((IslandTab::Capture, "tab-capture", "Captura", &ICON_CAPTURE));
    }
    tabs.push((
        IslandTab::Settings,
        "tab-settings",
        "Configurações",
        &ICON_SETTINGS,
    ));

    row()
        .grow(1.0)
        .center()
        .gap(18.0)
        .children(tabs.into_iter().map(|(target, key, label, glyph)| {
            let is_on = active == target;
            col()
                .key(key)
                .role("tab")
                .label(label)
                .hit()
                .size(30.0, 34.0)
                .center()
                .gap(4.0)
                .on_press(move |s: &mut IslandUiState| {
                    s.dispatch(UiAction::SelectTab { tab: target });
                })
                .child(icon(glyph, 17.5).color(if is_on {
                    p.icon_active
                } else {
                    p.icon_inactive
                }))
                .child(
                    el().size(4.0, 4.0)
                        .radius(2.0)
                        .fill(if is_on {
                            p.icon_active
                        } else {
                            Color::TRANSPARENT
                        })
                        .motion(motion::SNAPPY),
                )
        }))
}

// ============================================================================
// Dedicated Tab 1: AI Agents
// ============================================================================

fn agents_view(s: &IslandUiState, p: &Palette) -> El {
    let agents = s.snapshot.sorted_agents();
    if agents.is_empty() {
        return col()
            .w_full()
            .h_full()
            .center()
            .gap(8.0)
            .child(pharos_orb(
                "empty-orb",
                28.0,
                agent_orb_color(AgentKind::Custom),
                s.cursor_norm,
                p.is_dark,
            ))
            .child(
                text("Nenhum agente ativo")
                    .font(TextStyle::new(13.0, 600.0))
                    .color(p.text),
            )
            .child(
                text("Rode `ilha-hook install` para conectar Claude Code e Antigravity.")
                    .font(TextStyle::new(11.0, 450.0))
                    .color(p.text_muted),
            );
    }

    col()
        .w_full()
        .gap(8.0)
        .children(agents.into_iter().take(3).map(|a| agent_card(a, s, p)))
}

fn agent_card(a: AgentSessionView, s: &IslandUiState, p: &Palette) -> El {
    let orb_color = agent_orb_color(a.kind);
    let pct = a.context_pct.clamp(0.0, 100.0);
    let tok_label = format!(
        "{:.1}k tok · {:.0}% ctx · ${:.2}",
        a.tokens as f64 / 1000.0,
        pct,
        a.cost_usd
    );
    let session_for_focus = a.session_id.clone();

    if let Some(ref prompt) = a.pending_permission {
        let risk_color = to_rune(prompt.risk.badge_color());
        let risk_label = match prompt.risk {
            RiskLevel::Low => "LOW",
            RiskLevel::Medium => "MED",
            RiskLevel::High => "HIGH",
            RiskLevel::Critical => "CRITICAL",
        };
        let req_allow = prompt.request_id.clone();
        let ses_allow = prompt.session_id.clone();
        let req_deny = prompt.request_id.clone();
        let ses_deny = prompt.session_id.clone();

        col()
            .key(format!("agent-{}", a.session_id))
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(8.0)
            .radius(16.0)
            .fill(p.card_bg)
            .border(1.0, p.hairline)
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(pharos_orb(
                        format!("orb-{}", a.session_id),
                        24.0,
                        orb_color,
                        s.cursor_norm,
                        p.is_dark,
                    ))
                    .child(
                        col()
                            .grow(1.0)
                            .gap(4.0)
                            .child(
                                row()
                                    .w_full()
                                    .center_y()
                                    .child(
                                        text(format!(
                                            "{} · {}",
                                            a.display_agent_name(),
                                            a.workspace
                                        ))
                                        .font(TextStyle::new(12.5, 650.0))
                                        .color(p.text),
                                    )
                                    .child(el().grow(1.0))
                                    .child(
                                        text(tok_label)
                                            .font(TextStyle::new(10.5, 500.0))
                                            .color(p.text_muted),
                                    ),
                            )
                            .child(
                                el().w_full().h(2.5).radius(1.5).fill(p.chip_bg).child(
                                    el().w((pct / 100.0) * 484.0)
                                        .h(2.5)
                                        .radius(1.5)
                                        .fill(if pct >= 80.0 {
                                            p.coral
                                        } else if pct >= 60.0 {
                                            p.amber
                                        } else {
                                            p.emerald
                                        }),
                                ),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .px(9.0)
                    .py(6.0)
                    .gap(8.0)
                    .center_y()
                    .radius(10.0)
                    .fill(p.shell_bg)
                    .border(1.0, p.hairline)
                    .child(
                        el().px(6.0)
                            .py(2.0)
                            .radius(6.0)
                            .fill(risk_color.alpha(0.18))
                            .child(
                                text(risk_label)
                                    .font(TextStyle::new(9.5, 750.0))
                                    .color(risk_color),
                            ),
                    )
                    .child(
                        text(prompt.command_preview.clone())
                            .grow(1.0)
                            .truncate()
                            .font(TextStyle::new(11.5, 500.0))
                            .color(p.text),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(7.0)
                    .center_y()
                    .child(
                        el().key(format!("btn-allow-{}", prompt.request_id))
                            .role("button")
                            .label("Permitir")
                            .hit()
                            .px(13.0)
                            .py(5.0)
                            .radius(9.0)
                            .fill(p.emerald.alpha(0.18))
                            .on_press(move |s: &mut IslandUiState| {
                                s.dispatch(UiAction::ApprovePermission {
                                    request_id: req_allow.clone(),
                                    session_id: ses_allow.clone(),
                                });
                            })
                            .child(
                                text("Permitir")
                                    .font(TextStyle::new(11.0, 650.0))
                                    .color(p.emerald),
                            ),
                    )
                    .child(
                        el().key(format!("btn-deny-{}", prompt.request_id))
                            .role("button")
                            .label("Negar")
                            .hit()
                            .px(13.0)
                            .py(5.0)
                            .radius(9.0)
                            .fill(p.coral.alpha(0.18))
                            .on_press(move |s: &mut IslandUiState| {
                                s.dispatch(UiAction::DenyPermission {
                                    request_id: req_deny.clone(),
                                    session_id: ses_deny.clone(),
                                    reason: Some("Negado no Pharos".into()),
                                });
                            })
                            .child(
                                text("Negar")
                                    .font(TextStyle::new(11.0, 650.0))
                                    .color(p.coral),
                            ),
                    )
                    .child(
                        el().key(format!("btn-focus-{}", a.session_id))
                            .role("button")
                            .label("Terminal")
                            .hit()
                            .px(11.0)
                            .py(5.0)
                            .radius(9.0)
                            .fill(p.chip_bg)
                            .on_press(move |s: &mut IslandUiState| {
                                s.dispatch(UiAction::FocusAgentWindow {
                                    session_id: session_for_focus.clone(),
                                });
                            })
                            .child(
                                text("Terminal")
                                    .font(TextStyle::new(11.0, 550.0))
                                    .color(p.text_muted),
                            ),
                    ),
            )
    } else {
        row()
            .key(format!("agent-{}", a.session_id))
            .role("button")
            .label(format!("Focar {}", a.display_agent_name()))
            .hit()
            .w_full()
            .px(12.0)
            .py(9.0)
            .gap(10.0)
            .center_y()
            .radius(14.0)
            .fill(p.card_bg)
            .border(1.0, p.hairline)
            .on_press(move |s: &mut IslandUiState| {
                s.dispatch(UiAction::FocusAgentWindow {
                    session_id: session_for_focus.clone(),
                });
            })
            .child(pharos_orb(
                format!("orb-{}", a.session_id),
                16.0,
                orb_color,
                s.cursor_norm,
                p.is_dark,
            ))
            .child(
                text(format!("{} · {}", a.display_agent_name(), a.workspace))
                    .font(TextStyle::new(12.0, 600.0))
                    .color(p.text),
            )
            .child(
                text(a.summary)
                    .grow(1.0)
                    .truncate()
                    .font(TextStyle::new(11.0, 450.0))
                    .color(p.text_muted),
            )
            .child(
                text(format!("{:.1}k tok", a.tokens as f64 / 1000.0))
                    .font(TextStyle::new(10.5, 500.0))
                    .color(p.text_dim),
            )
    }
}

// ============================================================================
// Dedicated Tab 2: GitHub
// ============================================================================

fn github_view(s: &IslandUiState, p: &Palette) -> El {
    let gh = &s.snapshot.github;
    let repo_line = match &gh.local_repo {
        Some(r) => format!(
            "{} · {} alterações · ↑{} ↓{}",
            r.branch,
            r.dirty_count(),
            r.ahead,
            r.behind
        ),
        None => "Nenhum repositório local detectado".to_string(),
    };

    let header = row()
        .w_full()
        .px(4.0)
        .py(4.0)
        .gap(8.0)
        .center_y()
        .child(icon(&ICON_GITHUB, 14.0).color(p.text_muted))
        .child(
            text(repo_line)
                .grow(1.0)
                .truncate()
                .font(TextStyle::new(12.0, 550.0))
                .color(p.text),
        )
        .child(
            el().key("btn-gh-refresh")
                .role("button")
                .label("Atualizar GitHub")
                .hit()
                .size(26.0, 26.0)
                .radius(13.0)
                .center()
                .fill(p.chip_bg)
                .on_press(|s: &mut IslandUiState| s.dispatch(UiAction::RefreshGithub))
                .child(icon(&ICON_REFRESH, 13.0).color(p.text_muted)),
        );

    let prs = col()
        .w_full()
        .gap(7.0)
        .children(gh.open_prs.iter().take(3).map(|pr| {
            let (ci_label, ci_color) = match pr.ci_state {
                CiState::Passing => ("CI OK", p.emerald),
                CiState::Failing => ("CI FALHOU", p.coral),
                CiState::Pending => ("RODANDO", p.amber),
                CiState::None => ("SEM CI", p.text_dim),
            };
            let url = pr.url.clone();
            row()
                .key(format!("pr-{}", pr.number))
                .role("button")
                .label(format!("Abrir PR #{}", pr.number))
                .hit()
                .w_full()
                .px(12.0)
                .py(9.0)
                .gap(10.0)
                .center_y()
                .radius(14.0)
                .fill(p.card_bg)
                .border(1.0, p.hairline)
                .on_press(move |s: &mut IslandUiState| {
                    s.dispatch(UiAction::OpenUrl { url: url.clone() });
                })
                .child(icon(&ICON_GITHUB, 15.0).color(ci_color))
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(
                            text(format!("#{} {}", pr.number, pr.title))
                                .truncate()
                                .font(TextStyle::new(12.0, 600.0))
                                .color(p.text),
                        )
                        .child(
                            text(format!(
                                "{} · +{} -{}",
                                pr.head_branch, pr.additions, pr.deletions
                            ))
                            .truncate()
                            .font(TextStyle::new(10.5, 450.0))
                            .color(p.text_muted),
                        ),
                )
                .child(
                    row()
                        .px(8.0)
                        .py(3.5)
                        .gap(5.0)
                        .center_y()
                        .radius(9.0)
                        .fill(ci_color.alpha(0.16))
                        .child(el().size(5.5, 5.5).radius(3.0).fill(ci_color))
                        .child(
                            text(ci_label)
                                .font(TextStyle::new(9.5, 700.0))
                                .color(ci_color),
                        ),
                )
        }));

    let footer = row().w_full().px(4.0).pt(4.0).child(
        text(format!(
            "{} review pendente · {} notificação",
            gh.review_requests_count,
            gh.unread_notifications.len()
        ))
        .font(TextStyle::new(11.0, 450.0))
        .color(p.text_dim),
    );

    col().w_full().gap(8.0).child(header).child(prs).child(footer)
}

// ============================================================================
// Dedicated Tab 3: Clipboard (PastePlus / Win+V)
// ============================================================================

fn clipboard_view(s: &IslandUiState, p: &Palette) -> El {
    let filters = [
        (ClipboardFilter::All, "clip-f-all", "Todos"),
        (ClipboardFilter::Text, "clip-f-text", "Texto"),
        (ClipboardFilter::Images, "clip-f-img", "Imagens"),
        (ClipboardFilter::Pinned, "clip-f-pin", "Fixados"),
    ];

    let filter_bar = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            row()
                .grow(1.0)
                .px(10.0)
                .py(6.0)
                .radius(10.0)
                .fill(p.card_bg)
                .border(1.0, p.hairline)
                .child(
                    text("Histórico protegido (senhas ignoradas)")
                        .truncate()
                        .font(TextStyle::new(11.0, 450.0))
                        .color(p.text_dim),
                ),
        )
        .children(filters.into_iter().map(|(f, key, label)| {
            let on = s.clipboard_filter == f;
            el().key(key)
                .role("button")
                .label(label)
                .hit()
                .px(9.0)
                .py(5.0)
                .radius(9.0)
                .fill(if on { p.chip_bg } else { Color::TRANSPARENT })
                .on_press(move |s: &mut IslandUiState| {
                    s.clipboard_filter = f;
                })
                .child(
                    text(label)
                        .font(TextStyle::new(10.5, if on { 650.0 } else { 500.0 }))
                        .color(if on { p.text } else { p.text_muted }),
                )
        }));

    let items = s.snapshot.clipboard_items.iter().filter(|item| match s.clipboard_filter {
        ClipboardFilter::All => true,
        ClipboardFilter::Text => item.kind == ClipboardContentKind::Text,
        ClipboardFilter::Images => item.kind == ClipboardContentKind::ImagePng,
        ClipboardFilter::Pinned => item.pinned,
    });

    let rows = col().w_full().gap(6.0).children(items.take(4).map(|item| {
        let id = item.id;
        row()
            .key(format!("clip-{id}"))
            .role("button")
            .label("Copiar do histórico")
            .hit()
            .w_full()
            .px(11.0)
            .py(8.0)
            .gap(9.0)
            .center_y()
            .radius(12.0)
            .fill(p.card_bg)
            .border(1.0, p.hairline)
            .on_press(move |s: &mut IslandUiState| {
                s.dispatch(UiAction::CopyClipboardItem { id });
            })
            .child(icon(&ICON_PIN, 13.0).color(if item.pinned { p.amber } else { p.text_dim }))
            .child(
                text(item.preview_text.clone())
                    .grow(1.0)
                    .truncate()
                    .font(TextStyle::new(11.5, 500.0))
                    .color(p.text),
            )
            .child(
                text(item.source_app.clone().unwrap_or_else(|| "Windows".into()))
                    .font(TextStyle::new(10.0, 450.0))
                    .color(p.text_dim),
            )
    }));

    col().w_full().gap(9.0).child(filter_bar).child(rows)
}

// ============================================================================
// Dedicated Tab 4: File Shelf (NotchNook style)
// ============================================================================

fn shelf_view(s: &IslandUiState, p: &Palette) -> El {
    let dropzone = col()
        .key("shelf-dropzone")
        .w(210.0)
        .h(178.0)
        .padding(12.0)
        .gap(8.0)
        .center()
        .radius(16.0)
        .fill(if s.drop_hover {
            p.sky.alpha(0.14)
        } else {
            p.card_bg
        })
        .border(1.2, if s.drop_hover { p.sky } else { p.hairline })
        .border_dash(5.0, 4.0)
        .child(icon(&ICON_SHELF, 22.0).color(if s.drop_hover { p.sky } else { p.text_muted }))
        .child(
            text(if s.drop_hover {
                "Solte para guardar"
            } else {
                "Arraste arquivos"
            })
            .font(TextStyle::new(11.5, 600.0))
            .color(if s.drop_hover { p.sky } else { p.text_muted }),
        )
        .child(
            text("Referência sem duplicar")
                .font(TextStyle::new(10.0, 450.0))
                .color(p.text_dim),
        );

    let list = col()
        .grow(1.0)
        .gap(6.0)
        .children(s.snapshot.shelf_items.iter().take(4).map(|item| {
            let id_rm = item.id.clone();
            let id_pin = item.id.clone();
            let is_pinned = s.pinned_shelf_ids.contains(&item.id);
            let detail = match item.image_dimensions {
                Some((w, h)) => format!("{w}×{h} · {}", format_bytes(item.byte_size)),
                None => format_bytes(item.byte_size),
            };
            row()
                .key(format!("shelf-{}", item.id))
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(8.0)
                .center_y()
                .radius(12.0)
                .fill(p.card_bg)
                .border(1.0, p.hairline)
                .child(
                    col()
                        .grow(1.0)
                        .gap(1.5)
                        .child(
                            text(item.file_name.clone())
                                .truncate()
                                .font(TextStyle::new(11.5, 550.0))
                                .color(p.text),
                        )
                        .child(
                            text(detail)
                                .font(TextStyle::new(10.0, 450.0))
                                .color(p.text_dim),
                        ),
                )
                .child(
                    el().key(format!("btn-pin-shelf-{}", item.id))
                        .role("button")
                        .label("Fixar na bandeja")
                        .hit()
                        .size(22.0, 22.0)
                        .radius(11.0)
                        .center()
                        .on_press(move |s: &mut IslandUiState| {
                            s.dispatch(UiAction::PinShelfItem {
                                id: id_pin.clone(),
                                pinned: !is_pinned,
                            });
                        })
                        .child(icon(&ICON_PIN, 12.0).color(if is_pinned {
                            p.amber
                        } else {
                            p.text_dim
                        })),
                )
                .child(
                    el().key(format!("btn-rm-shelf-{}", item.id))
                        .role("button")
                        .label("Remover da bandeja")
                        .hit()
                        .size(22.0, 22.0)
                        .radius(11.0)
                        .center()
                        .on_press(move |s: &mut IslandUiState| {
                            s.dispatch(UiAction::RemoveShelfItem { id: id_rm.clone() });
                        })
                        .child(icon(&ICON_CLOSE, 11.0).color(p.text_dim)),
                )
        }));

    let ids_files: Vec<String> = s.snapshot.shelf_items.iter().map(|i| i.id.clone()).collect();
    let ids_paths = ids_files.clone();
    let ids_zip = ids_files.clone();

    let actions = row()
        .w_full()
        .center()
        .gap(8.0)
        .child(shelf_action_btn("btn-copy-shelf", "Copiar arquivos", p, move |s| {
            s.dispatch(UiAction::CopyShelfFiles {
                ids: ids_files.clone(),
            });
        }))
        .child(shelf_action_btn("btn-copy-paths", "Copiar @paths", p, move |s| {
            s.dispatch(UiAction::CopyShelfPaths {
                ids: ids_paths.clone(),
            });
        }))
        .child(shelf_action_btn("btn-zip-shelf", "Empacotar .zip", p, move |s| {
            s.dispatch(UiAction::BundleShelfZip {
                ids: ids_zip.clone(),
            });
        }))
        .child(shelf_action_btn("btn-clear-shelf", "Limpar", p, |s| {
            s.dispatch(UiAction::ClearShelf);
        }));

    col()
        .w_full()
        .gap(10.0)
        .child(row().w_full().gap(12.0).child(dropzone).child(list))
        .child(actions)
}

fn shelf_action_btn(
    key: &'static str,
    label: &'static str,
    p: &Palette,
    on_press: impl Fn(&mut IslandUiState) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .hit()
        .px(11.0)
        .py(5.5)
        .radius(9.0)
        .fill(p.card_bg)
        .border(1.0, p.hairline)
        .on_press(on_press)
        .child(text(label).font(TextStyle::new(10.5, 550.0)).color(p.text))
}

// ============================================================================
// Dedicated Tab 5: Media & Synced Translated Lyrics (Pulse Equalizer)
// ============================================================================

fn media_view(s: &IslandUiState, p: &Palette) -> El {
    let media = &s.snapshot.media;
    let Some(track) = &media.track else {
        return col().w_full().h_full().center().gap(8.0).child(
            text("Nenhuma mídia tocando no Windows")
                .font(TextStyle::new(12.5, 550.0))
                .color(p.text_muted),
        );
    };

    let playing = track.playback == PlaybackState::Playing;
    let eq_color = track.accent_color.map(to_rune).unwrap_or(p.violet);
    let prog = track.progress_0_to_1();

    let left_deck = col()
        .w(215.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    el().size(56.0, 56.0)
                        .radius(14.0)
                        .center()
                        .fill(eq_color.alpha(0.22))
                        .radial_gradient(
                            [0.3, 0.25],
                            48.0,
                            [
                                (0.0, eq_color.alpha(0.65)),
                                (0.7, eq_color.alpha(0.18)),
                                (1.0, p.card_bg),
                            ],
                        )
                        .child(pulse_equalizer(
                            "media-cover-eq",
                            eq_color,
                            s.anim_time,
                            playing,
                            false,
                        )),
                )
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(
                            text(track.title.clone())
                                .truncate()
                                .font(TextStyle::new(14.0, 700.0))
                                .color(p.text),
                        )
                        .child(
                            text(track.artist.clone())
                                .truncate()
                                .font(TextStyle::new(11.5, 500.0))
                                .color(p.text_muted),
                        )
                        .child(
                            text(track.source_app.clone())
                                .font(TextStyle::new(10.0, 450.0))
                                .color(p.text_dim),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(media_ctrl_btn("btn-prev", &ICON_PREV, MediaControlCmd::Previous, p))
                .child(media_ctrl_btn(
                    "btn-play",
                    if playing { &ICON_PAUSE } else { &ICON_PLAY },
                    MediaControlCmd::TogglePlayPause,
                    p,
                ))
                .child(media_ctrl_btn("btn-next", &ICON_NEXT, MediaControlCmd::Next, p)),
        )
        .child(
            el().w_full().h(3.0).radius(1.5).fill(p.chip_bg).child(
                el().w(prog * 215.0)
                    .h(3.0)
                    .radius(1.5)
                    .fill(p.icon_active),
            ),
        );

    let prev_text = media
        .previous_lyric
        .as_ref()
        .map(|l| l.original.clone())
        .unwrap_or_default();
    let curr_orig = media
        .current_lyric
        .as_ref()
        .map(|l| l.original.clone())
        .unwrap_or_else(|| "Letra sincronizada indisponível".into());
    let curr_pt = media
        .current_lyric
        .as_ref()
        .and_then(|l| l.translated.clone())
        .unwrap_or_default();
    let next_text = media
        .next_lyric
        .as_ref()
        .map(|l| l.original.clone())
        .unwrap_or_default();

    let right_lyrics = col()
        .grow(1.0)
        .h(184.0)
        .px(14.0)
        .gap(7.0)
        .center()
        .radius(16.0)
        .fill(p.card_bg)
        .border(1.0, p.hairline)
        .child(
            text(prev_text)
                .truncate()
                .font(TextStyle::new(11.5, 450.0))
                .color(p.text_dim),
        )
        .child(
            text(curr_orig)
                .truncate()
                .font(TextStyle::new(14.5, 700.0))
                .color(p.text),
        )
        .child(
            text(curr_pt)
                .truncate()
                .font(TextStyle::new(12.0, 500.0))
                .color(eq_color),
        )
        .child(
            text(next_text)
                .truncate()
                .font(TextStyle::new(11.5, 450.0))
                .color(p.text_dim),
        );

    row()
        .w_full()
        .gap(16.0)
        .center_y()
        .child(left_deck)
        .child(right_lyrics)
}

fn media_ctrl_btn(
    key: &'static str,
    glyph: &'static Icon,
    cmd: MediaControlCmd,
    p: &Palette,
) -> El {
    el().key(key)
        .role("button")
        .label(key)
        .hit()
        .size(34.0, 34.0)
        .radius(17.0)
        .center()
        .fill(p.card_bg)
        .border(1.0, p.hairline)
        .on_press(move |s: &mut IslandUiState| {
            s.dispatch(UiAction::MediaControl(cmd));
        })
        .child(icon(glyph, 14.0).color(p.text))
}

// ============================================================================
// Dedicated Tab 6: Capture & Native Windows OCR
// ============================================================================

fn capture_view(s: &IslandUiState, p: &Palette) -> El {
    let btns = row()
        .w_full()
        .gap(8.0)
        .child(capture_card("cap-region", "Região", "Congelar tela", CaptureMode::RegionFreeze, p))
        .child(capture_card("cap-window", "Janela", "Captura limpa", CaptureMode::CleanWindow, p))
        .child(capture_card("cap-ocr", "OCR", "Extrair texto", CaptureMode::OcrRegion, p))
        .child(capture_card("cap-gif", "GIF", "Gravar região", CaptureMode::GifRecord, p));

    let ocr = s.snapshot.capture.last_ocr.as_ref().map(|o| {
        col()
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(4.0)
            .radius(14.0)
            .fill(p.card_bg)
            .border(1.0, p.hairline)
            .child(
                text("Último OCR offline")
                    .font(TextStyle::new(10.0, 600.0))
                    .color(p.text_dim),
            )
            .child(
                text(o.full_text.clone())
                    .truncate()
                    .font(TextStyle::new(11.5, 500.0))
                    .color(p.text),
            )
    });

    let mut out = col().w_full().gap(10.0).child(btns);
    if let Some(ocr_el) = ocr {
        out = out.child(ocr_el);
    }
    out
}

fn capture_card(
    key: &'static str,
    title: &'static str,
    sub: &'static str,
    mode: CaptureMode,
    p: &Palette,
) -> El {
    col()
        .key(key)
        .role("button")
        .label(title)
        .hit()
        .grow(1.0)
        .py(14.0)
        .gap(4.0)
        .center()
        .radius(14.0)
        .fill(p.card_bg)
        .border(1.0, p.hairline)
        .on_press(move |s: &mut IslandUiState| {
            s.dispatch(UiAction::TriggerCapture { mode });
        })
        .child(icon(&ICON_CAPTURE, 16.0).color(p.text))
        .child(text(title).font(TextStyle::new(12.0, 650.0)).color(p.text))
        .child(
            text(sub)
                .font(TextStyle::new(9.5, 450.0))
                .color(p.text_dim),
        )
}

// ============================================================================
// Dedicated Tab 7: Settings (OLED Dark / Light Mode + Module Switches)
// ============================================================================

fn settings_view(s: &IslandUiState, p: &Palette) -> El {
    let theme_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(theme_pill(
            "theme-oled",
            "OLED Escuro",
            &ICON_MOON,
            ThemeMode::OledDark,
            s.theme.mode == ThemeMode::OledDark,
            p,
        ))
        .child(theme_pill(
            "theme-light",
            "Modo Claro",
            &ICON_SUN,
            ThemeMode::Light,
            s.theme.mode == ThemeMode::Light,
            p,
        ))
        .child(
            el().key("btn-test-farol")
                .role("button")
                .label("Testar Farol")
                .hit()
                .px(12.0)
                .py(7.0)
                .radius(11.0)
                .fill(p.card_bg)
                .border(1.0, p.hairline)
                .on_press(|s: &mut IslandUiState| {
                    s.lighthouse.retrigger();
                    s.last_toast = Some("Farol acionado (2 passadas)".into());
                })
                .child(
                    text("Rever Farol")
                        .font(TextStyle::new(11.0, 600.0))
                        .color(p.sky),
                ),
        );

    let r1 = row()
        .w_full()
        .gap(7.0)
        .children(ALL_MODULES[0..3].iter().copied().map(|m| module_switch(s, m, p)));
    let r2 = row()
        .w_full()
        .gap(7.0)
        .children(ALL_MODULES[3..6].iter().copied().map(|m| module_switch(s, m, p)));

    col()
        .w_full()
        .gap(10.0)
        .child(
            text("Aparência · Pharos")
                .font(TextStyle::new(11.0, 600.0))
                .color(p.text_muted),
        )
        .child(theme_row)
        .child(
            text("Módulos ativos na barra")
                .font(TextStyle::new(11.0, 600.0))
                .color(p.text_muted),
        )
        .child(r1)
        .child(r2)
}

fn theme_pill(
    key: &'static str,
    label: &'static str,
    glyph: &'static Icon,
    mode: ThemeMode,
    active: bool,
    p: &Palette,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .hit()
        .grow(1.0)
        .px(11.0)
        .py(7.0)
        .gap(7.0)
        .center()
        .radius(11.0)
        .fill(if active { p.chip_bg } else { p.card_bg })
        .border(1.0, if active { p.icon_active.alpha(0.35) } else { p.hairline })
        .on_press(move |s: &mut IslandUiState| {
            s.dispatch(UiAction::SetThemeMode { mode });
        })
        .child(icon(glyph, 13.5).color(if active { p.icon_active } else { p.text_muted }))
        .child(
            text(label)
                .font(TextStyle::new(11.0, if active { 650.0 } else { 500.0 }))
                .color(if active { p.text } else { p.text_muted }),
        )
}

fn module_switch(s: &IslandUiState, module: ilha_core::ModuleId, p: &Palette) -> El {
    let on = s.snapshot.enabled_modules.is_enabled(module);
    let knob = el()
        .key(format!("knob-{}", module.slug()))
        .size(14.0, 14.0)
        .radius(7.0)
        .fill(Color::WHITE)
        .absolute(if on { 16.0 } else { 2.0 }, 2.0)
        .motion(motion::SNAPPY);

    row()
        .key(format!("toggle-{}", module.slug()))
        .role("switch")
        .label(module.display_name())
        .checked(on)
        .hit()
        .grow(1.0)
        .px(10.0)
        .py(8.0)
        .gap(6.0)
        .center_y()
        .radius(12.0)
        .fill(p.card_bg)
        .border(1.0, p.hairline)
        .on_press(move |s: &mut IslandUiState| {
            s.dispatch(UiAction::ToggleModule {
                module,
                enabled: Some(!on),
            });
        })
        .child(
            text(module.display_name())
                .grow(1.0)
                .truncate()
                .font(TextStyle::new(10.5, 550.0))
                .color(if on { p.text } else { p.text_dim }),
        )
        .child(
            el().size(32.0, 18.0)
                .radius(9.0)
                .fill(if on { p.emerald } else { p.chip_bg })
                .motion(motion::SNAPPY)
                .child(knob),
        )
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}
