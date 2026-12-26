use rune::Icon;

/// Minimalist thin-stroke 24x24 outline icons (Lucide / PixelPerch style).
pub static ICON_AGENTS: Icon = Icon {
    name: "pharos-agents",
    view: 24.0,
    body: r#"<rect x="4" y="8" width="16" height="12" rx="4" fill="none" stroke="currentColor" stroke-width="1.75"/><path d="M12 4v4M9 14h.01M15 14h.01M9.5 17.5h5" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/>"#,
};

pub static ICON_GITHUB: Icon = Icon {
    name: "pharos-github",
    view: 24.0,
    body: r#"<circle cx="6" cy="6" r="2.5" fill="none" stroke="currentColor" stroke-width="1.75"/><circle cx="18" cy="8" r="2.5" fill="none" stroke="currentColor" stroke-width="1.75"/><circle cx="6" cy="18" r="2.5" fill="none" stroke="currentColor" stroke-width="1.75"/><path d="M6 8.5v7M18 10.5c0 3.5-2.5 5-6 5H8.5" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/>"#,
};

pub static ICON_CLIPBOARD: Icon = Icon {
    name: "pharos-clipboard",
    view: 24.0,
    body: r#"<rect x="8" y="3" width="8" height="3.5" rx="1.2" fill="none" stroke="currentColor" stroke-width="1.75"/><path d="M16 5h2a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h2" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/><path d="M8.5 11.5h7M8.5 15.5h5" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/>"#,
};

pub static ICON_SHELF: Icon = Icon {
    name: "pharos-shelf",
    view: 24.0,
    body: r#"<path d="M4 13V7a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v6l-2 6H6l-2-6Z" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linejoin="round"/><path d="M4 13h4.5l1.5 2.2h4L15.5 13H20" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ICON_MEDIA: Icon = Icon {
    name: "pharos-media",
    view: 24.0,
    body: r#"<path d="M9 18V6l10-2v12" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/><circle cx="6.5" cy="18" r="2.5" fill="none" stroke="currentColor" stroke-width="1.75"/><circle cx="16.5" cy="16" r="2.5" fill="none" stroke="currentColor" stroke-width="1.75"/>"#,
};

pub static ICON_CAPTURE: Icon = Icon {
    name: "pharos-capture",
    view: 24.0,
    body: r#"<path d="M4 8.5a2 2 0 0 1 2-2h2.2l1.4-2h4.8l1.4 2H18a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-9Z" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linejoin="round"/><circle cx="12" cy="13" r="3.2" fill="none" stroke="currentColor" stroke-width="1.75"/>"#,
};

pub static ICON_SETTINGS: Icon = Icon {
    name: "pharos-settings",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="3" fill="none" stroke="currentColor" stroke-width="1.75"/><path d="M12 3.5v2M12 18.5v2M3.5 12h2M18.5 12h2M6 6l1.4 1.4M16.6 16.6L18 18M18 6l-1.4 1.4M7.4 16.6L6 18" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/>"#,
};

pub static ICON_CHECK: Icon = Icon {
    name: "pharos-check",
    view: 24.0,
    body: r#"<path d="M5.5 12.5 10 17l8.5-9.5" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ICON_CLOSE: Icon = Icon {
    name: "pharos-close",
    view: 24.0,
    body: r#"<path d="M6.5 6.5 17.5 17.5M17.5 6.5 6.5 17.5" fill="none" stroke="currentColor" stroke-width="2.0" stroke-linecap="round"/>"#,
};

pub static ICON_REFRESH: Icon = Icon {
    name: "pharos-refresh",
    view: 24.0,
    body: r#"<path d="M20 11a8 8 0 1 0 2 5.3M20 4v7h-7" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ICON_PIN: Icon = Icon {
    name: "pharos-pin",
    view: 24.0,
    body: r#"<path d="M15 4.5 19.5 9l-2.5 2.5-1.5-.5-3 3 .5 3-1.5 1.5-3-3-3.5 3.5-1-1 3.5-3.5-3-3L6 10l3 .5 3-3-.5-1.5L15 4.5Z" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linejoin="round"/>"#,
};

pub static ICON_PREV: Icon = Icon {
    name: "pharos-prev",
    view: 24.0,
    body: r#"<path d="M6 6v12M18 6l-9 6 9 6V6Z" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ICON_NEXT: Icon = Icon {
    name: "pharos-next",
    view: 24.0,
    body: r#"<path d="M18 6v12M6 6l9 6-9 6V6Z" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ICON_PLAY: Icon = Icon {
    name: "pharos-play",
    view: 24.0,
    body: r#"<path d="M8 5.5 19 12 8 18.5V5.5Z" fill="currentColor" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#,
};

pub static ICON_PAUSE: Icon = Icon {
    name: "pharos-pause",
    view: 24.0,
    body: r#"<rect x="6.5" y="5.5" width="3.8" height="13" rx="1.2" fill="currentColor"/><rect x="13.7" y="5.5" width="3.8" height="13" rx="1.2" fill="currentColor"/>"#,
};

pub static ICON_SUN: Icon = Icon {
    name: "pharos-sun",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="4" fill="none" stroke="currentColor" stroke-width="1.75"/><path d="M12 2.5v2.2M12 19.3v2.2M4.9 4.9l1.6 1.6M17.5 17.5l1.6 1.6M2.5 12h2.2M19.3 12h2.2M4.9 19.1l1.6-1.6M17.5 6.5l1.6-1.6" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/>"#,
};

pub static ICON_MOON: Icon = Icon {
    name: "pharos-moon",
    view: 24.0,
    body: r#"<path d="M20 14.5A8 8 0 1 1 9.5 4a6.4 6.4 0 0 0 10.5 10.5Z" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linejoin="round"/>"#,
};
