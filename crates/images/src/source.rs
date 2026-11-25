use std::fs::{self, File, Metadata, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use crate::{Analysis, Skip};

#[cfg(windows)]
const OPEN_REPARSE_POINT: u32 = 0x00200000;
#[cfg(windows)]
const OPEN_NO_RECALL: u32 = 0x00100000;

pub(crate) fn open_source(path: &Path) -> Result<File, Skip> {
    let path = local_path(path, false)?;
    let metadata = fs::symlink_metadata(&path).map_err(|_| Skip::ReadFailed)?;
    if !metadata.is_file() || redirected(&metadata) {
        return Err(Skip::UnsafeSource);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_READ: u32 = 0x00000001;
        options
            .custom_flags(OPEN_REPARSE_POINT | OPEN_NO_RECALL)
            .share_mode(SHARE_READ);
    }
    options.open(path).map_err(|_| Skip::ReadFailed)
}

/// Save the completed PNG only to a new regular path. Existing names (including
/// hard links) and Windows alternate data stream paths cannot become outputs.
pub fn write_new_thumbnail(path: &Path, analysis: &Analysis<'_>) -> Result<(), Skip> {
    let path = local_path(path, false).map_err(|_| Skip::ThumbnailFailed)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(OPEN_REPARSE_POINT | OPEN_NO_RECALL);
    }
    options
        .open(path)
        .and_then(|mut file| file.write_all(analysis.thumbnail_png()))
        .map_err(|_| Skip::ThumbnailFailed)
}

pub(crate) fn local_path(path: &Path, directory: bool) -> Result<PathBuf, Skip> {
    let absolute = std::path::absolute(path).map_err(|_| Skip::ReadFailed)?;
    let valid_components = absolute.components().all(|component| match component {
        Component::ParentDir => false,
        #[cfg(windows)]
        Component::Normal(name) => !name.as_encoded_bytes().contains(&b':'),
        _ => true,
    });
    if !valid_components {
        return Err(Skip::UnsafeSource);
    }
    #[cfg(windows)]
    if !is_local_drive(&absolute) {
        return Err(Skip::UnsafeSource);
    }
    let parent_dirs: Vec<_> = absolute.ancestors().skip(usize::from(!directory)).collect();
    for ancestor in parent_dirs.into_iter().rev() {
        let metadata = fs::symlink_metadata(ancestor).map_err(|_| Skip::ReadFailed)?;
        if !metadata.is_dir() || redirected(&metadata) {
            return Err(Skip::UnsafeSource);
        }
    }
    Ok(absolute)
}

pub(crate) fn redirected(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const OFFLINE: u32 = 0x1000;
        const REPARSE_POINT: u32 = 0x400;
        const RECALL_ON_OPEN: u32 = 0x40000;
        const RECALL_ON_DATA_ACCESS: u32 = 0x400000;
        if metadata.file_attributes()
            & (REPARSE_POINT | OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS)
            != 0
        {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

#[cfg(windows)]
fn is_local_drive(path: &Path) -> bool {
    use std::path::Prefix;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    // The string is a four-unit drive root (including the terminator) and lives through the call.
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3)
}
