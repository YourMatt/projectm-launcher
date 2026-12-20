//! Reading the presets folder from disk. No database access, so it can run on any thread.

use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use walkdir::{DirEntry, WalkDir};

/// A preset file found in the presets folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundPreset {
    /// Relative to the presets folder.
    pub path: String,
    pub content_hash: String,
}

/// What a presets folder contains.
#[derive(Debug, Default)]
pub struct Scan {
    pub presets: Vec<FoundPreset>,
    /// The folder itself doesn't exist.
    pub folder_missing: bool,
    /// Files and folders that couldn't be read. Presets among them count as not found.
    pub unreadable: Vec<String>,
}

/// How many presets a folder has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    pub presets: u64,
    /// Top-level subfolders that contain presets.
    pub collections: u64,
}

/// Counts the presets [`scan`] would look at, without reading them. Fails if `folder` itself can't
/// be read; subfolders that can't be are left out.
pub fn count(folder: &Path) -> io::Result<Count> {
    fs::read_dir(folder)?;
    let mut presets = 0;
    let mut collections = HashSet::new();
    for entry in walk(folder).flatten().filter(is_preset) {
        presets += 1;
        let relative = entry.path().strip_prefix(folder).unwrap_or(entry.path());
        if entry.depth() > 1 {
            collections.extend(relative.iter().next().map(ToOwned::to_owned));
        }
    }
    Ok(Count { presets, collections: collections.len() as u64 })
}

fn walk(folder: &Path) -> walkdir::IntoIter {
    WalkDir::new(folder).follow_links(true).into_iter()
}

fn is_preset(entry: &DirEntry) -> bool {
    entry.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("milk")) && entry.file_type().is_file()
}

/// Finds and hashes every preset in `folder` and its subfolders, following symbolic links.
///
/// Every file is read: modification times aren't reliable after a folder is moved or copied.
pub fn scan(folder: &Path) -> Scan {
    let mut result = Scan { folder_missing: !folder.is_dir(), ..Default::default() };
    if result.folder_missing {
        return result;
    }
    for entry in walk(folder) {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                result.unreadable.push(e.to_string());
                continue;
            }
        };
        if !is_preset(&entry) {
            continue;
        }
        let relative = entry.path().strip_prefix(folder).unwrap_or(entry.path());
        let Some(path) = relative.to_str() else {
            result.unreadable.push(format!("{}: file name is not UTF-8", relative.display()));
            continue;
        };
        match hash_file(entry.path()) {
            Ok(content_hash) => result.presets.push(FoundPreset { path: path.to_owned(), content_hash }),
            Err(e) => result.unreadable.push(format!("{path}: {e}")),
        }
    }
    result
}

/// SHA-256 of a file, in hex. Also identifies the preview audio.
pub fn hash_file(path: &Path) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)?;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        match io::Read::read(&mut file, &mut buffer)? {
            0 => return Ok(hex(&hasher.finalize())),
            n => hasher.update(&buffer[..n]),
        }
    }
}

/// Name, without extension, of a preset's preview files: its path and contents, hashed.
pub(crate) fn preview_stem(path: &str, content_hash: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.as_bytes());
    hasher.update([0]);
    hasher.update(content_hash.as_bytes());
    hex(&hasher.finalize()[..16])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
