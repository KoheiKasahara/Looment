use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io,
    mem::{offset_of, size_of},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
};

use windows_sys::Win32::Foundation::GENERIC_READ;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdInfo, FileRenameInfo, GetDriveTypeW,
    GetFileInformationByHandle, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW, SetFileInformationByHandle,
};

use crate::Error;

const REPARSE_OR_REMOTE: u32 = 0x0400 | 0x1000 | 0x40000 | 0x400000;
const FIXED: u32 = 3;
const REMOVABLE: u32 = 2;

pub(crate) fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

pub(crate) struct Directory {
    path: PathBuf,
    // Pin the ancestors as well. Denying delete sharing protects these directory
    // names from being replaced between path validation and a child operation.
    _handles: Vec<File>,
}

impl Directory {
    pub(crate) fn open(path: &Path, removable: bool) -> Result<Self, Error> {
        let mut components = path.components();
        let disk = match (components.next(), components.next()) {
            (Some(Component::Prefix(prefix)), Some(Component::RootDir)) => match prefix.kind() {
                Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive,
                _ => return Err(Error::UnsafePath),
            },
            _ => return Err(Error::UnsafePath),
        };
        let root = [u16::from(disk), b':' as u16, b'\\' as u16, 0];
        let drive_type = unsafe { GetDriveTypeW(root.as_ptr()) };
        if drive_type != FIXED && !(removable && drive_type == REMOVABLE) {
            return Err(Error::UnsafePath);
        }

        let root_path = PathBuf::from(OsString::from_wide(&root[..3]));
        let root_handle = open_directory(&root_path)?;
        let mut current = final_path(&root_handle)?;
        let mut handles = vec![root_handle];
        for component in components {
            let Component::Normal(name) = component else {
                return Err(Error::UnsafePath);
            };
            check_name(name)?;
            let next = open_directory(&current.join(name))?;
            let resolved = final_path(&next)?;
            if resolved.parent() != Some(current.as_path()) {
                return Err(Error::UnsafePath);
            }
            handles.push(next);
            current = resolved;
        }
        Ok(Self {
            path: current,
            _handles: handles,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn identity(&self) -> io::Result<[u8; 24]> {
        file_identity(self._handles.last().expect("open directory handle"))
    }

    pub(crate) fn read(&self, name: &OsStr) -> Result<File, Error> {
        self.read_with_access(name, FILE_SHARE_READ, GENERIC_READ)
    }

    pub(crate) fn read_shared(&self, name: &OsStr) -> Result<File, Error> {
        self.read_with_access(name, FILE_SHARE_READ | FILE_SHARE_WRITE, GENERIC_READ)
    }

    pub(crate) fn read_for_publication(&self, name: &OsStr) -> Result<File, Error> {
        self.read_with_access(name, FILE_SHARE_READ, GENERIC_READ | DELETE)
    }

    fn read_with_access(&self, name: &OsStr, sharing: u32, access: u32) -> Result<File, Error> {
        check_name(name)?;
        let file = OpenOptions::new()
            .access_mode(access)
            .share_mode(sharing)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .open(self.path.join(name))?;
        let metadata = file.metadata()?;
        if !metadata.is_file()
            || metadata.file_attributes() & REPARSE_OR_REMOTE != 0
            || final_path(&file)?.parent() != Some(self.path())
            || link_count(&file)? != 1
        {
            return Err(Error::UnsafePath);
        }
        Ok(file)
    }

    pub(crate) fn create_child(&self, name: &str) -> Result<Self, Error> {
        check_name(OsStr::new(name))?;
        let path = self.path.join(name);
        if let Err(error) = fs::create_dir(&path)
            && error.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(error.into());
        }
        Self::open(&path, false)
    }

    pub(crate) fn lock(&self) -> Result<File, Error> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .open(self.path.join("job.lock"))
            .map_err(|error| match error.raw_os_error() {
                Some(32 | 33) => Error::Busy,
                _ => error.into(),
            })?;
        if !file.metadata()?.is_file()
            || file.metadata()?.file_attributes() & REPARSE_OR_REMOTE != 0
            || link_count(&file)? != 1
        {
            return Err(Error::UnsafePath);
        }
        Ok(file)
    }
}

pub(crate) fn file_identity(file: &File) -> io::Result<[u8; 24]> {
    let mut info = FILE_ID_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut identity = [0; 24];
    identity[..8].copy_from_slice(&info.VolumeSerialNumber.to_le_bytes());
    identity[8..].copy_from_slice(&info.FileId.Identifier);
    Ok(identity)
}

fn open_directory(path: &Path) -> Result<File, Error> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & REPARSE_OR_REMOTE != 0 {
        return Err(Error::UnsafePath);
    }
    Ok(file)
}

fn final_path(file: &File) -> Result<PathBuf, Error> {
    let handle = file.as_raw_handle();
    // FILE_NAME_NORMALIZED | VOLUME_NAME_DOS are both zero.
    let needed = unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, 0) };
    if needed == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let mut result = vec![0; needed as usize];
    let actual = unsafe { GetFinalPathNameByHandleW(handle, result.as_mut_ptr(), needed, 0) };
    if actual == 0 || actual >= needed {
        return Err(Error::UnsafePath);
    }
    Ok(PathBuf::from(OsString::from_wide(
        &result[..actual as usize],
    )))
}

fn link_count(file: &File) -> Result<u32, Error> {
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(information.nNumberOfLinks)
}

pub(crate) fn check_name(name: &OsStr) -> Result<(), Error> {
    let bytes = name.as_encoded_bytes();
    if bytes.is_empty()
        || name.encode_wide().count() > 255
        || bytes.iter().any(|byte| {
            matches!(
                byte,
                0..=31 | b':' | b'/' | b'\\' | b'"' | b'*' | b'?' | b'<' | b'>' | b'|'
            )
        })
        || matches!(bytes.last(), Some(b'.' | b' '))
    {
        return Err(Error::UnsafePath);
    }
    let stem = bytes.split(|byte| *byte == b'.').next().unwrap_or_default();
    let reserved = [b"CON".as_slice(), b"PRN", b"AUX", b"NUL"]
        .iter()
        .any(|value| stem.eq_ignore_ascii_case(value))
        || (stem.len() == 4
            && (stem[..3].eq_ignore_ascii_case(b"COM") || stem[..3].eq_ignore_ascii_case(b"LPT"))
            && stem[3].is_ascii_digit());
    if reserved {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

pub(crate) fn move_same_volume(from: &Path, to: &Path, replace_cache: bool) -> Result<(), Error> {
    let from = wide(from.as_os_str());
    let to = wide(to.as_os_str());
    let flags = MOVEFILE_WRITE_THROUGH
        | if replace_cache {
            MOVEFILE_REPLACE_EXISTING
        } else {
            0
        };
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } == 0 {
        let error = io::Error::last_os_error();
        if !replace_cache && matches!(error.raw_os_error(), Some(80 | 183)) {
            return Err(Error::OutputExists);
        }
        return Err(error.into());
    }
    Ok(())
}

pub(crate) fn publish_handle(file: &File, target: &Path) -> Result<(), Error> {
    let target = wide(target.as_os_str());
    let name_bytes = (target.len() - 1) * size_of::<u16>();
    let byte_count = offset_of!(FILE_RENAME_INFO, FileName) + target.len() * size_of::<u16>();
    let mut buffer = vec![0_usize; byte_count.div_ceil(size_of::<usize>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // RootDirectory is null and ReplaceIfExists remains false. The aligned
    // buffer has room for the length-delimited UTF-16 absolute name and NUL.
    unsafe {
        (*info).FileNameLength = name_bytes as u32;
        std::ptr::copy_nonoverlapping(
            target.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast(),
            target.len(),
        );
    }
    let moved = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            byte_count as u32,
        )
    };
    if moved == 0 {
        let error = io::Error::last_os_error();
        if matches!(error.raw_os_error(), Some(80 | 183)) {
            return Err(Error::OutputExists);
        }
        return Err(error.into());
    }
    Ok(())
}
