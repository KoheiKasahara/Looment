use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Com::{CoCreateGuid, CoTaskMemFree};
use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath};
use windows_sys::core::GUID;

pub(crate) const MAX_DEPTH: usize = 64;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOVABLE: u32 = 2;

pub(crate) fn path_bytes(path: &Path) -> Vec<u8> {
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

pub(crate) fn stored_path(bytes: &[u8]) -> rusqlite::Result<PathBuf> {
    let (units, partial) = bytes.as_chunks::<2>();
    if !partial.is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let wide: Vec<_> = units.iter().copied().map(u16::from_le_bytes).collect();
    Ok(PathBuf::from(OsString::from_wide(&wide)))
}

pub fn new_id() -> io::Result<String> {
    let mut value = GUID::default();
    // CoCreateGuid initializes a writable GUID and does not require an apartment.
    let result = unsafe { CoCreateGuid(&mut value) };
    if result < 0 {
        return Err(io::Error::other(format!(
            "CoCreateGuid HRESULT 0x{result:08x}"
        )));
    }
    Ok(format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        value.data1,
        value.data2,
        value.data3,
        value.data4[0],
        value.data4[1],
        value.data4[2],
        value.data4[3],
        value.data4[4],
        value.data4[5],
        value.data4[6],
        value.data4[7],
    ))
}

pub(crate) fn local_app_data() -> io::Result<PathBuf> {
    let mut wide = null_mut();
    // The shell allocates a terminated WCHAR path on success. Free its buffer
    // with CoTaskMemFree after making the owned Rust copy.
    unsafe {
        let result = SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, null_mut(), &mut wide);
        if result < 0 || wide.is_null() {
            CoTaskMemFree(wide.cast());
            return Err(io::Error::other(format!(
                "LocalAppData HRESULT 0x{result:08x}"
            )));
        }
        let mut length = 0;
        while *wide.add(length) != 0 {
            length += 1;
        }
        let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(
            wide, length,
        )));
        CoTaskMemFree(wide.cast());
        Ok(path)
    }
}

pub(crate) fn plain_single_link(file: &File) -> io::Result<()> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The valid file handle and writable structure are used only for this call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.nNumberOfLinks != 1
        || blocked(info.dwFileAttributes)
        || info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsafe or aliased catalog file",
        ));
    }
    Ok(())
}

pub(crate) fn verify_existing_plain(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() || blocked(meta.file_attributes()) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsafe catalog path",
        )),
        Ok(_) => plain_single_link(&open(path, false)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn terminated(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub(crate) fn blocked(attributes: u32) -> bool {
    attributes
        & (FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_UNPINNED)
        != 0
}

fn open(path: &Path, read_data: bool) -> io::Result<File> {
    let name = terminated(path);
    let (access, share) = if read_data {
        (FILE_GENERIC_READ, FILE_SHARE_READ)
    } else {
        (FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE)
    };
    // Use an extended Win32 path and keep its UTF-16 buffer alive for the call.
    // Excluding FILE_SHARE_DELETE pins the object against external rename/unlink.
    // OPEN_NO_RECALL is supplementary. The catalog refuses unknown providers.
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            access,
            share,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // CreateFileW transferred ownership of a valid handle to this File.
    let file = unsafe { File::from_raw_handle(handle) };
    if blocked(file.metadata()?.file_attributes()) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "unavailable or reparse path",
        ));
    }
    Ok(file)
}

pub(crate) type Identity = [u8; 24];

pub(crate) fn fixed_drive(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
        return false;
    };
    let drive = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    // The buffer names a drive root only; provider directories are never entered.
    unsafe { GetDriveTypeW(drive.as_ptr()) == DRIVE_FIXED }
}

pub(crate) fn identity(file: &File) -> io::Result<Identity> {
    let mut info = FILE_ID_INFO::default();
    // FileIdInfo requires a writable FILE_ID_INFO of exactly this size.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut id = [0; 24];
    id[..8].copy_from_slice(&info.VolumeSerialNumber.to_le_bytes());
    id[8..].copy_from_slice(&info.FileId.Identifier);
    Ok(id)
}

pub(crate) struct Guard {
    pub(crate) file: File,
    pub(crate) id: Identity,
}

impl Guard {
    pub(crate) fn at(path: &Path, directory: bool, read_data: bool) -> io::Result<Self> {
        let file = open(path, read_data)?;
        if file.metadata()?.is_dir() != directory {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "path type changed",
            ));
        }
        let id = identity(&file)?;
        Ok(Self { file, id })
    }
}

pub(crate) struct Root {
    pub(crate) path: PathBuf,
    // Keep each component open throughout a walk so a parent cannot be renamed
    // out from under a later path-based call.
    guards: Vec<Guard>,
}

impl Root {
    pub(crate) fn local(path: &Path, fixed_only: bool) -> io::Result<Self> {
        Self::open(path, fixed_only, false)
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn native(path: &Path) -> io::Result<Self> {
        Self::open(path, false, true)
    }

    fn open(path: &Path, fixed_only: bool, direct_mount: bool) -> io::Result<Self> {
        let unsupported = || {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "absolute local NTFS path required",
            )
        };
        let mut components = path.components();
        let Some(Component::Prefix(prefix)) = components.next() else {
            return Err(unsupported());
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            return Err(unsupported());
        };
        if components.next() != Some(Component::RootDir) {
            return Err(unsupported());
        }
        let drive = format!("{}:\\", char::from(letter));
        let drive_name = terminated(Path::new(&drive));
        // The UTF-16 buffer is terminated and represents a drive root.
        let drive_type = unsafe { GetDriveTypeW(drive_name.as_ptr()) };
        if drive_type != DRIVE_FIXED && (fixed_only || drive_type != DRIVE_REMOVABLE) {
            return Err(unsupported());
        }

        let mut absolute = PathBuf::from(format!("\\\\?\\{drive}"));
        let drive_guard = Guard::at(&absolute, true, false)?;
        if direct_mount {
            verify_direct_mount(&drive_name, &drive_guard.file)?;
        }
        let mut volume_type = [0u16; 32];
        // Only filesystem name is requested. Other output parameters are optional.
        let ok = unsafe {
            GetVolumeInformationByHandleW(
                drive_guard.file.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                volume_type.as_mut_ptr(),
                volume_type.len() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if !volume_type.starts_with(&[78, 84, 70, 83, 0]) {
            // NTFS
            return Err(unsupported());
        }

        let mut guards = vec![drive_guard];
        for component in components {
            let Component::Normal(name) = component else {
                return Err(unsupported());
            };
            if guards.len() >= MAX_DEPTH || name.encode_wide().any(|unit| matches!(unit, 0 | 58)) {
                return Err(unsupported());
            }
            absolute.push(name);
            if blocked(fs::symlink_metadata(&absolute)?.file_attributes()) {
                return Err(unsupported());
            }
            guards.push(Guard::at(&absolute, true, false)?);
        }
        Ok(Self {
            path: absolute,
            guards,
        })
    }

    pub(crate) fn id(&self) -> Identity {
        self.guards
            .last()
            .expect("the drive root is always pinned")
            .id
    }

    pub(crate) fn ancestors(&self) -> impl Iterator<Item = Identity> + '_ {
        self.guards.iter().map(|guard| guard.id)
    }
}

// A provider/redirector that resembles a fixed drive must still identify the
// same native volume mount as the drive-root handle. A SUBST of a subdirectory
// and drives without a usable local volume GUID fail before descent.
fn verify_direct_mount(mount: &[u16], handle: &File) -> io::Result<()> {
    let (mut volume, mut final_path) = ([0u16; 64], [0u16; 64]);
    // Buffer capacities are in WCHARs. The mount and queried handle remain live.
    let (exists, length) = unsafe {
        (
            GetVolumeNameForVolumeMountPointW(
                mount.as_ptr(),
                volume.as_mut_ptr(),
                volume.len() as u32,
            ),
            GetFinalPathNameByHandleW(
                handle.as_raw_handle(),
                final_path.as_mut_ptr(),
                final_path.len() as u32,
                VOLUME_NAME_GUID | FILE_NAME_NORMALIZED,
            ) as usize,
        )
    };
    if exists == 0
        || length == 0
        || length >= volume.len()
        || volume[length] != 0
        || volume[..length] != final_path[..length]
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "native volume identity unavailable",
        ));
    }
    Ok(())
}

#[cfg_attr(not(feature = "probe"), allow(dead_code))]
pub(crate) enum WalkItem<'a> {
    Checkpoint(&'a Path),
    Blocked,
    File {
        path: &'a Path,
        relative: &'a Path,
        guard: &'a Guard,
    },
}

#[cfg(feature = "probe")]
pub(crate) fn walk<E: From<io::Error>>(
    root: &Root,
    visit: impl FnMut(WalkItem<'_>) -> Result<(), E>,
) -> Result<(), E> {
    walk_with(root, is_candidate, visit)
}

pub(crate) fn walk_with<E: From<io::Error>>(
    root: &Root,
    matches: fn(&Path) -> bool,
    mut visit: impl FnMut(WalkItem<'_>) -> Result<(), E>,
) -> Result<(), E> {
    walk_dir(
        &root.path,
        Path::new(""),
        &root.id()[..8],
        0,
        matches,
        &mut visit,
    )
}

fn walk_dir<E: From<io::Error>>(
    directory: &Path,
    relative: &Path,
    volume: &[u8],
    depth: usize,
    matches: fn(&Path) -> bool,
    visit: &mut impl FnMut(WalkItem<'_>) -> Result<(), E>,
) -> Result<(), E> {
    if depth >= MAX_DEPTH {
        return visit(WalkItem::Blocked);
    }
    visit(WalkItem::Checkpoint(directory))?;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        visit(WalkItem::Checkpoint(&path))?;
        let metadata = entry.metadata()?;
        if blocked(metadata.file_attributes()) {
            visit(WalkItem::Blocked)?;
            continue;
        }
        let relative = relative.join(entry.file_name());
        if metadata.is_dir() {
            let guard = Guard::at(&path, true, false)?;
            same_volume(&guard, volume)?;
            walk_dir(&path, &relative, volume, depth + 1, matches, visit)?;
            drop(guard);
        } else if metadata.is_file() && matches(&relative) {
            let guard = Guard::at(&path, false, false)?;
            same_volume(&guard, volume)?;
            visit(WalkItem::File {
                path: &path,
                relative: &relative,
                guard: &guard,
            })?;
        }
    }
    Ok(())
}

fn same_volume(guard: &Guard, volume: &[u8]) -> io::Result<()> {
    if guard.id[..8] != *volume {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "source volume changed",
        ));
    }
    Ok(())
}

#[cfg(feature = "probe")]
fn is_candidate(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["jpg", "jpeg", "png"]
                .iter()
                .any(|format| ext.eq_ignore_ascii_case(format))
        })
}
