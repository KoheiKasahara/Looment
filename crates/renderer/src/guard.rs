use std::{
    ffi::OsStr,
    io,
    os::windows::ffi::OsStrExt,
    path::{Component, Path, PathBuf, Prefix},
};

use windows_sys::Win32::{Globalization::CompareStringOrdinal, Storage::FileSystem::GetDriveTypeW};

use crate::{
    Error,
    winfs::{Directory, check_name},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RootKind {
    Local,
    DeclaredProvider,
}

/// A registered source boundary supplied by the trusted catalog, including
/// unselected sources. Never probe the filesystem for a declared provider.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProtectedRoot {
    pub path: PathBuf,
    pub kind: RootKind,
}

pub(crate) fn validate_lexical(
    work: &Path,
    destination: &Path,
    protected: &[ProtectedRoot],
) -> Result<(), Error> {
    let work = LexicalPath::new(work)?;
    let output = LexicalPath::new(destination)?;
    for root in protected {
        let root = LexicalPath::new(&root.path)?;
        if overlaps(&root, &work, &output) {
            return Err(Error::UnsafePath);
        }
    }
    Ok(())
}

pub(crate) fn validate(
    work: &Directory,
    destination: &Directory,
    protected: &[ProtectedRoot],
) -> Result<(), Error> {
    let work = LexicalPath::new(work.path())?;
    let output = LexicalPath::new(destination.path())?;
    for root in protected {
        let lexical = LexicalPath::new(&root.path)?;
        if overlaps(&lexical, &work, &output) {
            return Err(Error::UnsafePath);
        }
        if root.kind == RootKind::Local
            && let Some(canonical) = canonical_local_root(&root.path)?
            && overlaps(&LexicalPath::new(canonical.path())?, &work, &output)
        {
            return Err(Error::UnsafePath);
        }
    }
    Ok(())
}

fn overlaps(root: &LexicalPath, work: &LexicalPath, output: &LexicalPath) -> bool {
    root.contains(work) || work.contains(root) || root.contains(output)
}

fn canonical_local_root(root: &Path) -> Result<Option<Directory>, Error> {
    let drive = match root.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive,
            _ => return Err(Error::UnsafePath),
        },
        _ => return Err(Error::UnsafePath),
    };
    let drive = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    // A disconnected drive has no live canonical identity. The catalog's
    // recorded lexical boundary still applies to this request.
    const DRIVE_NO_ROOT_DIR: u32 = 1;
    if unsafe { GetDriveTypeW(drive.as_ptr()) } == DRIVE_NO_ROOT_DIR {
        return Ok(None);
    }
    match Directory::open(root, true) {
        Ok(root) => Ok(Some(root)),
        Err(Error::Io(io::ErrorKind::NotFound)) => Ok(None),
        Err(error) => Err(error),
    }
}

struct LexicalPath(Vec<Vec<u16>>);

impl LexicalPath {
    fn new(path: &Path) -> Result<Self, Error> {
        let mut path = path.components();
        let mut components = match (path.next(), path.next()) {
            (Some(Component::Prefix(prefix)), Some(Component::RootDir)) => match prefix.kind() {
                Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
                    vec![vec![u16::from(drive.to_ascii_uppercase()), b':' as u16]]
                }
                Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                    vec![vec![b'\\' as u16], utf16(server), utf16(share)]
                }
                _ => return Err(Error::UnsafePath),
            },
            _ => return Err(Error::UnsafePath),
        };
        for component in path {
            let Component::Normal(name) = component else {
                return Err(Error::UnsafePath);
            };
            check_name(name)?;
            components.push(utf16(name));
        }
        Ok(Self(components))
    }

    fn contains(&self, other: &Self) -> bool {
        self.0.len() <= other.0.len()
            && self.0.iter().zip(&other.0).all(|(left, right)| {
                const CSTR_EQUAL: i32 = 2;
                unsafe {
                    CompareStringOrdinal(
                        left.as_ptr(),
                        left.len() as i32,
                        right.as_ptr(),
                        right.len() as i32,
                        1,
                    ) == CSTR_EQUAL
                }
            })
    }
}

fn utf16(value: &OsStr) -> Vec<u16> {
    value.encode_wide().collect()
}
