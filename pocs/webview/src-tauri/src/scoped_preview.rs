use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED, FILE_SHARE_READ, FILE_SHARE_WRITE,
        GETFINALPATHNAMEBYHANDLE_FLAGS, GetFileInformationByHandle, GetFinalPathNameByHandleW,
        VOLUME_NAME_DOS,
    },
};

const ID: &str = "synthetic-preview";
const LEAF: &str = "synthetic.png";
const FIXTURE: &[u8] = include_bytes!("../fixtures/synthetic.png");

pub struct PreviewRoot {
    directory: File,
    path: PathBuf,
}

impl PreviewRoot {
    pub fn create(path: &Path) -> io::Result<Self> {
        fs::create_dir(path)?;
        let root = Self::open(path)?;
        use std::io::Write;
        File::create_new(root.path.join(LEAF))?.write_all(FIXTURE)?;
        Ok(root)
    }

    fn open(path: &Path) -> io::Result<Self> {
        let directory = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)?;
        let metadata = directory.metadata()?;
        if !metadata.is_dir() || is_reparse(&metadata) {
            return Err(denied());
        }
        let path = final_path(&directory)?;
        Ok(Self { directory, path })
    }

    pub fn preview(&self, id: &str) -> io::Result<String> {
        if id != ID || final_path(&self.directory)? != self.path {
            return Err(denied());
        }
        let candidate = self.path.join(LEAF);
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&candidate)?;

        // Every file check applies to the same handle that supplies the bytes.
        let metadata = file.metadata()?;
        if !metadata.is_file()
            || is_reparse(&metadata)
            || final_path(&file)? != candidate
            || link_count(&file)? != 1
            || metadata.len() != FIXTURE.len() as u64
        {
            return Err(denied());
        }

        let mut bytes = Vec::with_capacity(FIXTURE.len());
        file.take(FIXTURE.len() as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes != FIXTURE {
            return Err(denied());
        }
        Ok(format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
    }
}

fn is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

fn final_path(file: &File) -> io::Result<PathBuf> {
    let handle = HANDLE(file.as_raw_handle());
    let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0);
    // Windows keeps the borrowed handle valid while this call runs.
    let required = unsafe { GetFinalPathNameByHandleW(handle, &mut [], flags) };
    if required == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0; required as usize];
    let len = unsafe { GetFinalPathNameByHandleW(handle, &mut buffer, flags) };
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    if len >= required {
        return Err(denied());
    }
    Ok(std::ffi::OsString::from_wide(&buffer[..len as usize]).into())
}

fn link_count(file: &File) -> io::Result<u32> {
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // The handle is live and the API initializes the provided structure.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut information) }?;
    Ok(information.nNumberOfLinks)
}

fn denied() -> io::Error {
    io::Error::from(io::ErrorKind::PermissionDenied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_only_the_fixed_synthetic_id() {
        let temp = tempfile::tempdir().unwrap();
        let root = PreviewRoot::create(&temp.path().join("media")).unwrap();

        assert_eq!(
            root.preview(ID).unwrap(),
            format!("data:image/png;base64,{}", STANDARD.encode(FIXTURE))
        );
        for id in [
            "",
            "unknown",
            "../outside.png",
            "C:\\outside.png",
            "https://invalid.invalid/",
        ] {
            assert!(root.preview(id).is_err(), "accepted {id:?}");
        }
    }

    #[test]
    fn rejects_a_hard_link_even_when_the_contents_match() {
        let temp = tempfile::tempdir().unwrap();
        let media = temp.path().join("media");
        let root = PreviewRoot::create(&media).unwrap();
        let outside = temp.path().join("outside.png");
        fs::write(&outside, FIXTURE).unwrap();
        fs::remove_file(media.join(LEAF)).unwrap();
        fs::hard_link(outside, media.join(LEAF)).unwrap();

        assert!(root.preview(ID).is_err());
    }

    #[test]
    fn rejects_junctions_at_the_root_and_preview_leaf() {
        let temp = tempfile::tempdir().unwrap();
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join(LEAF), FIXTURE).unwrap();

        // mklink /J only creates a synthetic directory junction inside this fixture.
        let junction = temp.path().join("junction");
        create_junction(&junction, &outside);
        assert!(PreviewRoot::open(&junction).is_err());
        fs::remove_dir(junction).unwrap();

        let media = temp.path().join("media");
        let root = PreviewRoot::create(&media).unwrap();
        fs::remove_file(media.join(LEAF)).unwrap();
        let leaf = media.join(LEAF);
        create_junction(&leaf, &outside);
        assert!(root.preview(ID).is_err());
        fs::remove_dir(leaf).unwrap();
    }

    fn create_junction(link: &Path, target: &Path) {
        let output = std::process::Command::new("cmd.exe")
            .args(["/D", "/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "fixture junction could not be created"
        );
    }
}
