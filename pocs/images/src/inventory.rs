use std::fs::{self, ReadDir};
use std::path::Path;

use crate::{Skip, source};

const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jfif", "png", "heic", "heif", "hif", "avif", "webp", "gif", "tif", "tiff",
    "bmp", "dng", "cr2", "cr3", "nef", "arw", "orf", "raf", "rw2", "other",
];
const MAX_DEPTH: usize = 128;

pub struct ExtensionCounts([u64; EXTENSIONS.len()]);

impl ExtensionCounts {
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, u64)> + '_ {
        EXTENSIONS.iter().copied().zip(self.0)
    }
}

/// Inventory filenames with a fixed set of output buckets. File content is never opened.
pub fn count_extensions(root: &Path) -> Result<ExtensionCounts, Skip> {
    let root = source::local_path(root, true).map_err(|_| Skip::InventoryFailed)?;
    let mut directories: Vec<ReadDir> =
        vec![fs::read_dir(root).map_err(|_| Skip::InventoryFailed)?];
    let mut counts = ExtensionCounts([0; EXTENSIONS.len()]);
    while let Some(directory) = directories.last_mut() {
        let Some(entry) = directory.next() else {
            directories.pop();
            continue;
        };
        let entry = entry.map_err(|_| Skip::InventoryFailed)?;
        let kind = entry.file_type().map_err(|_| Skip::InventoryFailed)?;
        if kind.is_dir() {
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path).map_err(|_| Skip::InventoryFailed)?;
            if source::redirected(&metadata) {
                continue;
            }
            if directories.len() >= MAX_DEPTH {
                return Err(Skip::InventoryFailed);
            }
            directories.push(fs::read_dir(path).map_err(|_| Skip::InventoryFailed)?);
        } else if kind.is_file() {
            let name = entry.file_name();
            let extension = Path::new(&name)
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("");
            let slot = EXTENSIONS[..EXTENSIONS.len() - 1]
                .iter()
                .position(|candidate| candidate.eq_ignore_ascii_case(extension))
                .unwrap_or(EXTENSIONS.len() - 1);
            counts.0[slot] = counts.0[slot].checked_add(1).ok_or(Skip::InventoryFailed)?;
        }
    }
    Ok(counts)
}
