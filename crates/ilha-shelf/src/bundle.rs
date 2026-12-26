use crate::error::{Result, ShelfError};
use crate::models::ShelfItem;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Bundles the given shelf items (files or directories) into a single compressed `.zip` archive.
///
/// Missing files are skipped; returns `ShelfError::EmptySelection` if no existing files are found.
/// Returns the final compressed `.zip` file size in bytes.
pub fn create_zip_bundle(items: &[&ShelfItem], dest_zip: &Path) -> Result<u64> {
    let existing: Vec<&ShelfItem> = items
        .iter()
        .copied()
        .filter(|item| item.file_path.exists())
        .collect();
    if existing.is_empty() {
        return Err(ShelfError::EmptySelection);
    }

    if let Some(parent) = dest_zip.parent() {
        fs::create_dir_all(parent)?;
    }

    let file = File::create(dest_zip)?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut used_names: HashSet<String> = HashSet::new();
    let mut files_written = 0usize;

    for item in existing {
        if item.file_path.is_dir() {
            let root_name = unique_entry_name(&item.file_name, &mut used_names);
            add_dir_recursive(&mut writer, &item.file_path, &root_name, options, &mut files_written)?;
        } else if item.file_path.is_file() {
            let entry_name = unique_entry_name(&item.file_name, &mut used_names);
            write_single_file(&mut writer, &item.file_path, &entry_name, options)?;
            files_written += 1;
        }
    }

    if files_written == 0 {
        drop(writer);
        let _ = fs::remove_file(dest_zip);
        return Err(ShelfError::EmptySelection);
    }

    writer.finish()?;
    Ok(fs::metadata(dest_zip)?.len())
}

fn write_single_file(
    writer: &mut ZipWriter<File>,
    src_path: &Path,
    entry_name: &str,
    options: SimpleFileOptions,
) -> Result<()> {
    writer.start_file(entry_name, options)?;
    let mut src = File::open(src_path)?;
    io::copy(&mut src, writer)?;
    Ok(())
}

fn add_dir_recursive(
    writer: &mut ZipWriter<File>,
    dir: &Path,
    prefix: &str,
    options: SimpleFileOptions,
    files_written: &mut usize,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let zip_path = format!("{prefix}/{name}");
        if path.is_dir() {
            add_dir_recursive(writer, &path, &zip_path, options, files_written)?;
        } else if path.is_file() {
            write_single_file(writer, &path, &zip_path, options)?;
            *files_written += 1;
        }
    }
    Ok(())
}

fn unique_entry_name(raw_name: &str, used: &mut HashSet<String>) -> String {
    let base = raw_name.replace('\\', "/");
    if used.insert(base.clone()) {
        return base;
    }

    let path = Path::new(&base);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&base);
    let ext = path.extension().and_then(|e| e.to_str());

    let mut counter = 2usize;
    loop {
        let candidate = match ext {
            Some(e) if !e.is_empty() => format!("{stem}_{counter}.{e}"),
            _ => format!("{stem}_{counter}"),
        };
        if used.insert(candidate.clone()) {
            return candidate;
        }
        counter += 1;
    }
}
