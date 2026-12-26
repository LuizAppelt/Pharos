//! # ilha-shelf
//!
//! NotchNook-inspired temporary drag-and-drop File Shelf for the Ilha Dynamic Island:
//! - References local files in place without duplicating large files on disk.
//! - Stages transient text snippets and in-memory images under `~/.ilha/shelf/items/<id>/`.
//! - Supports item **pinning**, **integrity detection** for moved/deleted files, and safe
//!   expiration pruning that never touches pinned items or external user files.
//! - Formats & copies paths (`Lines`, `@mentions`, `QuotedSpaces`) for AI agents/terminals.
//! - Bundles multiple staged files/folders into a single `.zip` archive in one call.
//! - Exports staged files to the Windows clipboard via native `CF_HDROP`.

pub mod bundle;
pub mod error;
pub mod manager;
pub mod metadata;
pub mod models;
pub mod win32_hdrop;

pub use error::{Result, ShelfError};
pub use manager::{ShelfManager, DEFAULT_TEMP_EXPIRY_MS};
pub use metadata::{classify_path, probe_image_dimensions, probe_image_dimensions_bytes};
pub use models::{PathFormat, ShelfCategory, ShelfIndex, ShelfItem, ShelfOrigin};
pub use win32_hdrop::{
    decode_hdrop_bytes, encode_hdrop_bytes, encode_utf16_text, write_hdrop_to_clipboard,
    write_text_to_clipboard,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::io::Read;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use zip::ZipArchive;

    static TEST_DIR_SEQ: AtomicUsize = AtomicUsize::new(1);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ilha_shelf_test_{}_{}_{}",
                label,
                std::process::id(),
                seq
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn minimal_png_header(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(32);
        bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0]); // bit depth, color type, etc.
        bytes
    }

    #[test]
    fn stages_external_files_by_reference_and_never_deletes_user_files() {
        let tmp = TempDir::new("ext_ref");
        let shelf_dir = tmp.0.join("shelf");
        let user_file = tmp.0.join("report.rs");
        fs::write(&user_file, "fn main() {}\n").unwrap();

        let mut mgr = ShelfManager::open(&shelf_dir).unwrap();
        let staged = mgr.stage_files(&[&user_file]).unwrap();
        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].category, ShelfCategory::Code);
        assert_eq!(staged[0].origin, ShelfOrigin::ExternalReference);
        assert_eq!(staged[0].byte_size, 13);

        // Re-staging the same path deduplicates instead of creating a duplicate entry.
        let restaged = mgr.stage_files(&[&user_file]).unwrap();
        assert_eq!(restaged[0].id, staged[0].id);
        assert_eq!(mgr.items().len(), 1);

        // Removing from shelf must NOT delete the original file on disk.
        mgr.remove_item(&staged[0].id).unwrap();
        assert!(user_file.exists(), "external file must never be deleted");
        assert!(mgr.items().is_empty());
    }

    #[test]
    fn stages_snippets_and_images_and_cleans_up_managed_temp_files() {
        let tmp = TempDir::new("managed");
        let mut mgr = ShelfManager::open(tmp.0.join("shelf")).unwrap();

        let snip = mgr.stage_snippet("prompt:notes", "hello agent").unwrap();
        assert_eq!(snip.category, ShelfCategory::Snippet);
        assert_eq!(snip.origin, ShelfOrigin::ManagedTemp);
        assert!(snip.file_path.exists());

        let png = minimal_png_header(1280, 720);
        let img = mgr.stage_image_bytes("screenshot", &png).unwrap();
        assert_eq!(img.category, ShelfCategory::Image);
        assert_eq!(img.image_dimensions, Some((1280, 720)));
        assert!(img.file_path.exists());

        // Persistence across re-open.
        drop(mgr);
        let mut reopened = ShelfManager::open(tmp.0.join("shelf")).unwrap();
        assert_eq!(reopened.items().len(), 2);

        // Removing managed item deletes its temp file.
        let removed = reopened.remove_item(&snip.id).unwrap();
        assert!(!removed.file_path.exists());
    }

    #[test]
    fn pin_protects_items_from_clear_unpinned_and_expiry() {
        let tmp = TempDir::new("pin_expiry");
        let ext = tmp.0.join("keep.pdf");
        fs::write(&ext, b"%PDF-1.7").unwrap();

        let mut mgr = ShelfManager::open(tmp.0.join("shelf")).unwrap();
        let ext_item = mgr.stage_files(&[&ext]).unwrap().pop().unwrap();
        let pinned_snip = mgr.stage_snippet("pinned", "stay forever").unwrap();
        let temp_snip = mgr.stage_snippet("ephemeral", "expire me").unwrap();
        mgr.set_pinned(&pinned_snip.id, true).unwrap();

        // Pinned item sorts first.
        assert_eq!(mgr.items()[0].id, pinned_snip.id);
        assert!(mgr.items()[0].pinned);

        // Expiry removes ONLY unpinned ManagedTemp items; pinned & external survive.
        let future = temp_snip.staged_at_ms + DEFAULT_TEMP_EXPIRY_MS + 1000;
        let expired = mgr.prune_expired_at(future, DEFAULT_TEMP_EXPIRY_MS).unwrap();
        assert_eq!(expired, 1);
        assert!(!temp_snip.file_path.exists());
        assert!(pinned_snip.file_path.exists());
        assert!(mgr.get(&ext_item.id).is_some());

        // clear_unpinned removes unpinned external ref (without deleting file) and keeps pinned.
        let cleared = mgr.clear_unpinned().unwrap();
        assert_eq!(cleared, 1);
        assert!(ext.exists());
        assert_eq!(mgr.items().len(), 1);
        assert_eq!(mgr.items()[0].id, pinned_snip.id);
    }

    #[test]
    fn detects_and_prunes_missing_external_files() {
        let tmp = TempDir::new("integrity");
        let f = tmp.0.join("vanish.txt");
        fs::write(&f, "temp").unwrap();

        let mut mgr = ShelfManager::open(tmp.0.join("shelf")).unwrap();
        let item = mgr.stage_files(&[&f]).unwrap().pop().unwrap();
        assert!(!item.missing);

        fs::remove_file(&f).unwrap();
        let missing = mgr.refresh_integrity().unwrap();
        assert_eq!(missing, vec![item.id.clone()]);
        assert!(mgr.get(&item.id).unwrap().missing);

        let pruned = mgr.prune_missing().unwrap();
        assert_eq!(pruned, 1);
        assert!(mgr.items().is_empty());
    }

    #[test]
    fn formats_paths_for_ai_agents_and_terminals() {
        let tmp = TempDir::new("paths");
        let a = tmp.0.join("main.rs");
        let b = tmp.0.join("my doc.md");
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();

        let mut mgr = ShelfManager::open(tmp.0.join("shelf")).unwrap();
        let staged = mgr.stage_files(&[&a, &b]).unwrap();
        let ids = [staged[0].id.as_str(), staged[1].id.as_str()];

        let lines = mgr.format_paths(Some(&ids), PathFormat::Lines).unwrap();
        assert_eq!(lines.lines().count(), 2);

        let at = mgr.format_paths(Some(&ids), PathFormat::AtMentions).unwrap();
        let at_lines: Vec<&str> = at.lines().collect();
        assert!(at_lines[0].starts_with('@'));
        assert!(at_lines[1].starts_with("@\""));
        assert!(at_lines[1].ends_with('"'));

        let quoted = mgr
            .format_paths(Some(&ids), PathFormat::QuotedSpaces)
            .unwrap();
        assert!(quoted.contains("main.rs"));
        assert!(quoted.contains("\"") && quoted.contains("my doc.md"));
    }

    #[test]
    fn bundles_multiple_files_and_duplicate_names_into_zip() {
        let tmp = TempDir::new("zip_bundle");
        let d1 = tmp.0.join("dir1");
        let d2 = tmp.0.join("dir2");
        fs::create_dir_all(&d1).unwrap();
        fs::create_dir_all(&d2).unwrap();
        let f1 = d1.join("notes.txt");
        let f2 = d2.join("notes.txt");
        fs::write(&f1, "first version").unwrap();
        fs::write(&f2, "second version").unwrap();

        let mut mgr = ShelfManager::open(tmp.0.join("shelf")).unwrap();
        let staged = mgr.stage_files(&[&f1, &f2]).unwrap();
        let ids = [staged[0].id.as_str(), staged[1].id.as_str()];

        let bundle = mgr.bundle_to_zip(Some(&ids), Some("release-pack")).unwrap();
        assert_eq!(bundle.file_name, "release-pack.zip");
        assert_eq!(bundle.category, ShelfCategory::Archive);
        assert_eq!(bundle.origin, ShelfOrigin::ManagedTemp);
        assert!(bundle.byte_size > 0);

        let mut archive = ZipArchive::new(File::open(&bundle.file_path).unwrap()).unwrap();
        assert_eq!(archive.len(), 2);
        let mut contents = Vec::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let mut s = String::new();
            entry.read_to_string(&mut s).unwrap();
            contents.push((entry.name().to_string(), s));
        }
        assert_eq!(contents[0], ("notes.txt".to_string(), "first version".to_string()));
        assert_eq!(contents[1], ("notes_2.txt".to_string(), "second version".to_string()));
    }

    #[test]
    fn hdrop_binary_layout_roundtrips_unicode_paths() {
        let paths = vec![
            PathBuf::from(r"C:\Users\user\Desktop\relatório final.pdf"),
            PathBuf::from(r"C:\Users\user\IdeaProjects\ilha\crates\ilha-shelf\src\lib.rs"),
        ];
        let encoded = encode_hdrop_bytes(&paths).unwrap();
        assert_eq!(
            u32::from_le_bytes([encoded[0], encoded[1], encoded[2], encoded[3]]),
            20
        );
        assert_eq!(
            i32::from_le_bytes([encoded[16], encoded[17], encoded[18], encoded[19]]),
            1
        );
        let decoded = decode_hdrop_bytes(&encoded).unwrap();
        assert_eq!(decoded, paths);
    }
}
