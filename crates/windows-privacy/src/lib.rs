#![cfg(windows)]

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, REG_EXPAND_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_Profile, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath,
};
use windows_sys::core::GUID;

pub const SYNC_ROOTS: [&str; 3] = ["OneDrive", "OneDriveCommercial", "OneDriveConsumer"];
const LOCAL_DUMPS: &str = r"SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Image {
    DesktopHost,
    MediaWorker,
    Ffmpeg,
    Ffprobe,
}

impl Image {
    pub const fn name(self) -> &'static str {
        match self {
            Self::DesktopHost => "momentia-desktop-host.exe",
            Self::MediaWorker => "momentia-media-worker.exe",
            Self::Ffmpeg => "ffmpeg.exe",
            Self::Ffprobe => "ffprobe.exe",
        }
    }

    pub fn is_running_image(self) -> bool {
        std::env::current_exe().is_ok_and(|path| {
            path.file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(self.name()))
        })
    }
}

pub struct DumpEnvironment {
    pub local_app_data: PathBuf,
    pub user_profile: PathBuf,
}

struct Setting {
    value: String,
    expandable: bool,
}

/// Check the effective destination for one installed x64 executable. The
/// returned known folders are the values to supply in a bounded child environment.
pub fn check_local_dumps(image: Image) -> io::Result<DumpEnvironment> {
    let folders = DumpEnvironment {
        local_app_data: known_folder(&FOLDERID_LocalAppData)?,
        user_profile: known_folder(&FOLDERID_Profile)?,
    };
    let synchronized: Vec<_> = SYNC_ROOTS.iter().filter_map(std::env::var_os).collect();
    let destination = destination(
        image,
        &folders,
        |name| std::env::var_os(name),
        &synchronized,
        read_setting,
    )?;
    let drive = wide(
        destination
            .ancestors()
            .last()
            .ok_or_else(rejected)?
            .as_os_str(),
    );
    // DRIVE_FIXED per GetDriveTypeW. Never query a UNC/device path.
    if unsafe { GetDriveTypeW(drive.as_ptr()) } != 3 {
        return Err(rejected());
    }
    check_ancestors(&destination, |path| {
        std::fs::symlink_metadata(path).map(|info| info.file_attributes())
    })?;
    Ok(folders)
}

fn rejected() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "local dump policy rejected",
    )
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    let mut value = null_mut();
    // Fetch the configured path without creating it or verifying a redirected folder.
    unsafe {
        let status = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut value);
        let output = if status < 0 || value.is_null() {
            Err(rejected())
        } else {
            let length = (0..32767).find(|offset| *value.add(*offset) == 0);
            length
                .map(|length| {
                    PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(
                        value, length,
                    )))
                })
                .ok_or_else(rejected)
        };
        CoTaskMemFree(value.cast());
        output
    }
}

fn read_setting(image: Option<Image>) -> io::Result<Option<Setting>> {
    let key = match image {
        Some(image) => format!(r"{LOCAL_DUMPS}\{}", image.name()),
        None => LOCAL_DUMPS.into(),
    };
    let key = wide(OsStr::new(&key));
    let name = wide(OsStr::new("DumpFolder"));
    let mut buffer = vec![0u16; 32768];
    let mut bytes = (size_of::<u16>() * buffer.len()) as u32;
    let mut kind = 0;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_SUBKEY_WOW6464KEY | RRF_NOEXPAND | RRF_RT_REG_EXPAND_SZ | RRF_RT_REG_SZ,
            &mut kind,
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match status {
        ERROR_FILE_NOT_FOUND => Ok(None),
        ERROR_SUCCESS => {
            let bytes = bytes as usize;
            if bytes == 0 || bytes % size_of::<u16>() != 0 {
                return Err(rejected());
            }
            let value = buffer
                .get(..bytes / size_of::<u16>())
                .and_then(|value| value.strip_suffix(&[0]))
                .ok_or_else(rejected)?;
            Ok(Some(Setting {
                value: String::from_utf16(value).map_err(|_| rejected())?,
                expandable: kind == REG_EXPAND_SZ,
            }))
        }
        _ => Err(rejected()),
    }
}

fn destination(
    image: Image,
    folders: &DumpEnvironment,
    mut environment: impl FnMut(&str) -> Option<OsString>,
    synchronized: &[OsString],
    mut read: impl FnMut(Option<Image>) -> io::Result<Option<Setting>>,
) -> io::Result<PathBuf> {
    let setting = match read(Some(image))? {
        Some(setting) => Some(setting),
        None => read(None)?,
    };
    let local = ordinary_absolute(folders.local_app_data.as_os_str())?;
    let path = match setting {
        None => local.join("CrashDumps"),
        Some(Setting {
            mut value,
            expandable,
        }) => {
            if expandable {
                for (name, folder) in [
                    ("LOCALAPPDATA", &folders.local_app_data),
                    ("USERPROFILE", &folders.user_profile),
                ] {
                    let token = format!("%{name}%");
                    if value
                        .get(..token.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&token))
                    {
                        let known = ordinary_absolute(folder.as_os_str())?;
                        let supplied = environment(name).ok_or_else(rejected)?;
                        let supplied = ordinary_absolute(&supplied)?;
                        if !within(&known, &supplied) || !within(&supplied, &known) {
                            return Err(rejected());
                        }
                        let rest = &value[token.len()..];
                        if !rest.is_empty() && !rest.starts_with(['\\', '/']) {
                            return Err(rejected());
                        }
                        value = format!("{}{rest}", known.to_str().ok_or_else(rejected)?);
                        break;
                    }
                }
            }
            ordinary_absolute(OsStr::new(&value))?
        }
    };
    if !within(&path, &local) {
        return Err(rejected());
    }
    for root in synchronized.iter().filter(|root| !root.is_empty()) {
        let root = ordinary_absolute(root)?;
        if within(&path, &root) || within(&root, &path) {
            return Err(rejected());
        }
    }
    Ok(path)
}

fn ordinary_absolute(value: &OsStr) -> io::Result<PathBuf> {
    let value = value.to_str().ok_or_else(rejected)?.replace('/', "\\");
    let bytes = value.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || &bytes[1..3] != b":\\" {
        return Err(rejected());
    }
    let suffix = value[3..].trim_end_matches('\\');
    if !suffix.is_empty()
        && suffix.split('\\').any(|component| {
            component.is_empty()
                || component.ends_with([' ', '.'])
                || component
                    .chars()
                    .any(|ch| ch.is_control() || ":<>\"|?*%".contains(ch))
        })
    {
        return Err(rejected());
    }
    Ok(PathBuf::from(&value[..3 + suffix.len()]))
}

fn within(path: &Path, root: &Path) -> bool {
    let mut components = path.components();
    root.components().all(|part| {
        components.next().is_some_and(|other| {
            let a: Vec<_> = part.as_os_str().encode_wide().collect();
            let b: Vec<_> = other.as_os_str().encode_wide().collect();
            unsafe {
                CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1)
                    == CSTR_EQUAL
            }
        })
    })
}

fn check_ancestors(
    destination: &Path,
    mut attributes: impl FnMut(&Path) -> io::Result<u32>,
) -> io::Result<()> {
    const UNSAFE: u32 = FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    let ancestors: Vec<_> = destination.ancestors().collect();
    for ancestor in ancestors.into_iter().rev() {
        match attributes(ancestor) {
            Ok(value) if value & UNSAFE == 0 && value & FILE_ATTRIBUTE_DIRECTORY != 0 => {}
            Ok(_) => return Err(rejected()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => break,
            Err(_) => return Err(rejected()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: &str = r"C:\Users\Fixture\AppData\Local";
    const USER: &str = r"C:\Users\Fixture";

    fn read_fixture(
        image: Image,
        ambient_local: Option<&str>,
        synchronized: &[OsString],
        read: impl FnMut(Option<Image>) -> io::Result<Option<Setting>>,
    ) -> io::Result<PathBuf> {
        destination(
            image,
            &DumpEnvironment {
                local_app_data: LOCAL.into(),
                user_profile: USER.into(),
            },
            |name| match name {
                "LOCALAPPDATA" => ambient_local.map(OsString::from),
                "USERPROFILE" => Some(USER.into()),
                _ => unreachable!(),
            },
            synchronized,
            read,
        )
    }

    fn setting(value: &str, expandable: bool) -> io::Result<Option<Setting>> {
        Ok(Some(Setting {
            value: value.into(),
            expandable,
        }))
    }

    #[test]
    fn effective_value_is_per_executable_then_global_then_default() {
        for image in [
            Image::DesktopHost,
            Image::MediaWorker,
            Image::Ffmpeg,
            Image::Ffprobe,
        ] {
            let specific = read_fixture(image, Some(LOCAL), &[], |key| {
                assert_eq!(key, Some(image), "an override must bypass the global value");
                setting(r"%LOCALAPPDATA%\ChildDumps", true)
            })
            .unwrap();
            assert_eq!(specific, Path::new(LOCAL).join("ChildDumps"));
            let mut checked = Vec::new();
            let global = read_fixture(image, Some(LOCAL), &[], |key| {
                checked.push(key);
                match key {
                    None => setting(r"%USERPROFILE%\AppData\Local\GlobalDumps", true),
                    Some(_) => Ok(None),
                }
            })
            .unwrap();
            assert_eq!(checked, [Some(image), None]);
            assert_eq!(global, Path::new(LOCAL).join("GlobalDumps"));
            assert_eq!(
                read_fixture(image, None, &[], |_| Ok(None)).unwrap(),
                Path::new(LOCAL).join("CrashDumps"),
            );
        }
    }

    #[test]
    fn an_unsafe_override_or_read_error_never_falls_back() {
        for (raw, expandable, approved) in [
            (r"\\invalid.invalid\remote", false, false),
            (r"\\?\C:\Users\Fixture\AppData\Local\Dumps", false, false),
            (r"%TEMP%\Dumps", true, false),
            (r"%LOCALAPPDATA%\%CUSTOM%\Dumps", true, false),
            (r"%LOCALAPPDATA%\Dumps", false, false),
            (r"%LOCALAPPDATA%\..\Roaming", true, false),
            (r"%LOCALAPPDATA%\Sync\Dumps", true, true),
            (r"%LOCALAPPDATA%\Sync\Nested\Dumps", true, false),
            (r"%LOCALAPPDATA%\Sync", true, false),
            (r"C:\Users\Fixture\AppData\LocalOther", false, false),
            (r"C:\Users\Fixture\AppData\Local\Dumps:stream", false, false),
            (r"C:\Users\Fixture\AppData\Local\Dumps", false, true),
            (r"c:/Users/fixture/AppData/Local/Dumps", true, true),
        ] {
            let result = read_fixture(
                Image::Ffprobe,
                Some(LOCAL),
                &[Path::new(LOCAL).join(r"sync\nested").into_os_string()],
                |key| {
                    assert_eq!(key, Some(Image::Ffprobe));
                    setting(raw, expandable)
                },
            );
            assert_eq!(result.is_ok(), approved, "{raw}");
        }
        for ambient in [None, Some(r"C:\OtherProfile\Local")] {
            assert!(
                read_fixture(Image::MediaWorker, ambient, &[], |_| {
                    setting(r"%LOCALAPPDATA%\Dumps", true)
                })
                .is_err()
            );
        }
        assert!(
            read_fixture(Image::Ffmpeg, Some(LOCAL), &[], |key| {
                assert_eq!(key, Some(Image::Ffmpeg));
                Err(rejected())
            })
            .is_err()
        );
    }

    #[test]
    fn attributes_are_checked_root_first_without_following_redirections() {
        let parent = Path::new(LOCAL);
        let child = parent.join(r"New\Dumps");
        for blocked in [
            FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        ] {
            assert!(
                check_ancestors(&child, |path| {
                    assert!(!path.starts_with(parent.join("New")));
                    Ok(FILE_ATTRIBUTE_DIRECTORY | if path == parent { blocked } else { 0 })
                })
                .is_err()
            );
        }
        assert!(
            check_ancestors(&child, |path| {
                if path == parent.join("New") {
                    Err(io::ErrorKind::NotFound.into())
                } else {
                    assert_ne!(path, child);
                    Ok(FILE_ATTRIBUTE_DIRECTORY)
                }
            })
            .is_ok()
        );
    }
}
