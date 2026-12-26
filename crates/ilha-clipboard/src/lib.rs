//! `ilha-clipboard` — Persistent SQLite Clipboard History Manager with Password-Manager
//! Privacy Shield and Win32 Clipboard Integration (`CF_UNICODETEXT`, `CF_HDROP`, `CF_DIB`).

pub mod dib;
pub mod error;
pub mod privacy;
pub mod store;
pub mod win32;

pub use dib::{dib_to_png, encode_rgba_to_png, png_to_dib, read_png_dimensions, EncodedPng};
pub use error::ClipboardError;
pub use privacy::{
    extract_process_basename, ClipboardPrivacySnapshot, PrivacyBlockReason, PrivacyDecision,
    PrivacyShield, SourceAppInfo, DEFAULT_BLOCKED_PROCESSES, FMT_CAN_INCLUDE_IN_CLIPBOARD_HISTORY,
    FMT_CLIPBOARD_VIEWER_IGNORE, FMT_EXCLUDE_MONITOR_PROCESSING,
};
pub use store::{
    ClipboardEntry, ClipboardKind, ClipboardPayload, ClipboardStore, StoreCaptureResult,
    DEFAULT_MAX_UNPINNED_ITEMS,
};
pub use win32::{
    decode_hdrop_bytes, decode_unicodetext_bytes, encode_hdrop_bytes, encode_unicodetext_bytes,
    get_clipboard_sequence_number, inspect_foreground_source_app, read_system_clipboard_snapshot,
    restore_entry_to_clipboard, send_ctrl_v_paste, ClipboardMonitor, PollOutcome,
    SystemClipboardSnapshot, CF_DIB_FORMAT, CF_HDROP_FORMAT, CF_UNICODETEXT_FORMAT,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_dedup_bumps_timestamp_without_duplicating_rows() {
        let store = ClipboardStore::open(":memory:").expect("open in-memory db");

        let first = store
            .upsert_text("cargo build --release", Some("WindowsTerminal.exe"))
            .expect("insert first");
        let second = store
            .upsert_text("https://rust-lang.org", Some("firefox.exe"))
            .expect("insert second");

        assert_eq!(store.count().expect("count"), 2);
        assert!(second.last_used_at > first.last_used_at);

        // Re-copying identical text must NOT create a 3rd row — it must bump `last_used_at`
        // so `first` moves ahead of `second` in history order while preserving `created_at` and `id`.
        let recopied = store
            .upsert_text("cargo build --release", Some("Code.exe — Cargo.toml"))
            .expect("re-insert duplicate");

        assert_eq!(store.count().expect("count after dedup"), 2);
        assert_eq!(recopied.id, first.id);
        assert_eq!(recopied.created_at, first.created_at);
        assert!(recopied.last_used_at > second.last_used_at);
        assert_eq!(
            recopied.source_app.as_deref(),
            Some("Code.exe — Cargo.toml")
        );

        let recent = store.list_recent(10).expect("list recent");
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].id, first.id);
        assert_eq!(recent[1].id, second.id);
    }

    #[test]
    fn search_filters_by_query_kind_and_escapes_like_wildcards() {
        let store = ClipboardStore::open_in_memory().expect("open db");

        store
            .upsert_text("SELECT 100% FROM user_metrics", Some("DataGrip.exe"))
            .expect("insert sql");
        store
            .upsert_text("SELECT 1000 FROM userXmetrics", Some("notepad.exe"))
            .expect("insert decoy");
        store
            .upsert_files(
                vec![
                    r"C:\Users\user\Docs\architecture.pdf".to_string(),
                    r"C:\Users\user\Docs\budget_100%.xlsx".to_string(),
                ],
                Some("explorer.exe"),
            )
            .expect("insert files");

        let rgba = vec![
            255, 0, 0, 255, // red
            0, 255, 0, 255, // green
            0, 0, 255, 255, // blue
            255, 255, 255, 255, // white
        ];
        let encoded = encode_rgba_to_png(&rgba, 2, 2).expect("encode png");
        store
            .upsert_image_png(encoded.png_bytes, Some("mspaint.exe"))
            .expect("insert png");

        // Escaped `%` and `_` in query should match literal `100%` and `user_metrics`, NOT `1000` / `userXmetrics`!
        let exact_wildcard = store
            .search("100% FROM user_metrics", Some(ClipboardKind::Text), 10)
            .expect("search text");
        assert_eq!(exact_wildcard.len(), 1);
        assert!(exact_wildcard[0]
            .text_content
            .as_deref()
            .unwrap()
            .contains("100%"));

        // Kind filter only returns ImagePng
        let images = store
            .search("", Some(ClipboardKind::ImagePng), 10)
            .expect("search images");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].width, Some(2));
        assert_eq!(images[0].height, Some(2));
        assert_eq!(images[0].preview_label(40), "Image (2x2)");

        // Source app search works too
        let from_explorer = store.search("explorer", None, 10).expect("search source");
        assert_eq!(from_explorer.len(), 1);
        assert_eq!(from_explorer[0].kind, ClipboardKind::FileList);
        assert_eq!(from_explorer[0].file_paths().len(), 2);
    }

    #[test]
    fn retention_pruning_and_clear_unpinned_preserve_all_pinned_items_forever() {
        let store = ClipboardStore::open_in_memory()
            .expect("open db")
            .with_max_unpinned(3);

        let p1 = store.upsert_text("Pinned API doc URL", None).expect("p1");
        let p2 = store.upsert_text("Pinned SSH host", None).expect("p2");
        assert!(store.pin(p1.id, true).expect("pin p1"));
        assert!(store.pin(p2.id, true).expect("pin p2"));

        // Insert 5 unpinned items with max_unpinned = 3 -> oldest 2 unpinned must be pruned,
        // while BOTH pinned items remain untouched!
        let u1 = store.upsert_text("unpinned-1", None).expect("u1");
        let u2 = store.upsert_text("unpinned-2", None).expect("u2");
        let u3 = store.upsert_text("unpinned-3", None).expect("u3");
        let u4 = store.upsert_text("unpinned-4", None).expect("u4");
        let u5 = store.upsert_text("unpinned-5", None).expect("u5");

        assert_eq!(store.count_pinned().expect("pinned count"), 2);
        assert_eq!(store.count().expect("total count"), 5); // 2 pinned + 3 newest unpinned
        assert!(store.get(p1.id).expect("get p1").is_some());
        assert!(store.get(p2.id).expect("get p2").is_some());
        assert!(store.get(u1.id).expect("get u1").is_none());
        assert!(store.get(u2.id).expect("get u2").is_none());
        assert!(store.get(u3.id).expect("get u3").is_some());
        assert!(store.get(u4.id).expect("get u4").is_some());
        assert!(store.get(u5.id).expect("get u5").is_some());

        // Pinned items sort before unpinned items in search/recent
        let all = store.list_recent(10).expect("recent");
        assert!(all[0].pinned && all[1].pinned);
        assert!(!all[2].pinned);

        // clear_unpinned removes only the 3 unpinned items, leaving both pinned items
        let cleared = store.clear_unpinned().expect("clear unpinned");
        assert_eq!(cleared, 3);
        assert_eq!(store.count().expect("remaining count"), 2);
        assert_eq!(store.count_pinned().expect("remaining pinned"), 2);

        // Explicit delete removes an item
        assert!(store.delete(p1.id).expect("delete p1"));
        assert_eq!(store.count().expect("count after delete"), 1);
    }

    #[test]
    fn privacy_shield_blocks_windows_privacy_formats_and_password_managers() {
        let shield = PrivacyShield::new();

        // 1. ExcludeClipboardContentFromMonitorProcessing format
        let snap_exclude = ClipboardPrivacySnapshot {
            has_exclude_monitor_processing: true,
            ..Default::default()
        };
        assert_eq!(
            shield.evaluate(&snap_exclude),
            PrivacyDecision::Blocked(PrivacyBlockReason::ExcludeMonitorProcessingFormat)
        );

        // 2. CanIncludeInClipboardHistory == 0 vs == 1
        let snap_no_history = ClipboardPrivacySnapshot {
            can_include_in_history: Some(0),
            ..Default::default()
        };
        assert_eq!(
            shield.evaluate(&snap_no_history),
            PrivacyDecision::Blocked(PrivacyBlockReason::CanIncludeInHistoryZero)
        );
        let snap_yes_history = ClipboardPrivacySnapshot {
            can_include_in_history: Some(1),
            foreground_process: Some(r"C:\Program Files\Microsoft VS Code\Code.exe".to_string()),
            ..Default::default()
        };
        assert_eq!(shield.evaluate(&snap_yes_history), PrivacyDecision::Allowed);

        // 3. Clipboard Viewer Ignore format
        let snap_viewer_ignore = ClipboardPrivacySnapshot {
            has_clipboard_viewer_ignore: true,
            ..Default::default()
        };
        assert_eq!(
            shield.evaluate(&snap_viewer_ignore),
            PrivacyDecision::Blocked(PrivacyBlockReason::ClipboardViewerIgnoreFormat)
        );

        // 4. All required password managers (full paths, mixed casing, owner or foreground)
        let password_managers = [
            r"C:\Users\user\AppData\Local\1Password\app\8\1Password.exe",
            r"C:\Program Files\Bitwarden\Bitwarden.exe",
            r"C:\Program Files\KeePass Password Safe 2\KeePass.exe",
            r"C:\Program Files\KeePassXC\keepassxc.exe",
            r"C:\Users\user\AppData\Roaming\Dashlane\Dashlane.exe",
        ];

        let store = ClipboardStore::open_in_memory().expect("open db");
        for pm_path in password_managers {
            let snap_fg = ClipboardPrivacySnapshot {
                foreground_process: Some(pm_path.to_string()),
                ..Default::default()
            };
            assert!(
                shield.evaluate(&snap_fg).is_blocked(),
                "Expected foreground {pm_path} to be blocked"
            );

            let snap_owner = ClipboardPrivacySnapshot {
                owner_process: Some(pm_path.to_string()),
                foreground_process: Some("chrome.exe".to_string()),
                ..Default::default()
            };
            assert!(
                shield.evaluate(&snap_owner).is_blocked(),
                "Expected clipboard owner {pm_path} to be blocked"
            );

            let src = SourceAppInfo::new(Some(pm_path.to_string()), Some("Vault".to_string()));
            let res = store
                .capture_from_source(
                    ClipboardPayload::Text("super-secret-password".to_string()),
                    Some(&src),
                )
                .expect("capture_from_source should not error");
            assert!(matches!(res, StoreCaptureResult::Blocked(_)));
        }

        assert_eq!(store.count().expect("zero secrets stored"), 0);
    }

    #[test]
    fn dib_to_png_and_png_to_dib_roundtrip_preserves_pixels() {
        // Construct a 2x2 RGBA test image with distinct corner colors and non-trivial alpha
        let orig_rgba = vec![
            220, 40, 60, 255, // top-left
            30, 180, 90, 200, // top-right
            15, 95, 240, 128, // bottom-left
            250, 210, 10, 255, // bottom-right
        ];
        let png1 = encode_rgba_to_png(&orig_rgba, 2, 2).expect("encode rgba to png");
        assert_eq!((png1.width, png1.height), (2, 2));

        let dib = png_to_dib(&png1.png_bytes).expect("convert png to dib");
        assert_eq!(dib.len(), 40 + 2 * 2 * 4);

        let png2 = dib_to_png(&dib).expect("convert dib back to png");
        assert_eq!((png2.width, png2.height), (2, 2));
        assert_eq!(png1.png_bytes, png2.png_bytes);
    }

    #[test]
    fn unicodetext_and_hdrop_binary_codecs_roundtrip_and_query_win32_seq() {
        let sample = "Olá Ilha 🏝️ — Rust Dynamic Island";
        let utf16_buf = encode_unicodetext_bytes(sample);
        assert_eq!(decode_unicodetext_bytes(&utf16_buf), sample);

        let files = vec![
            r"C:\Users\user\Desktop\screenshot.png".to_string(),
            r"C:\Users\user\IdeaProjects\ilha\Cargo.toml".to_string(),
        ];
        let hdrop = encode_hdrop_bytes(&files).expect("encode hdrop");
        assert_eq!(&hdrop[0..4], &20u32.to_le_bytes());
        assert_eq!(&hdrop[16..20], &1i32.to_le_bytes());
        assert_eq!(decode_hdrop_bytes(&hdrop).expect("decode hdrop"), files);

        // Read-only Win32 FFI sanity check (never mutates user's live clipboard)
        let _seq = get_clipboard_sequence_number();
        let _fg = inspect_foreground_source_app();
    }
}
