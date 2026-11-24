use crate::model::{CatalogError, Result};
use crate::{storage, windows};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Generated fixtures, separate from the catalog and renderer scratch storage.
pub struct SyntheticWorkspace {
    app: windows::Root,
    render: windows::Root,
    personal_test: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SyntheticFile {
    pub name: String,
    pub(crate) identity: windows::Identity,
    pub(crate) bytes: u64,
    sha256: [u8; 32],
}

impl SyntheticFile {
    pub(crate) fn verify_hash(&self, actual: [u8; 32]) -> Result<()> {
        if self.sha256 != actual {
            return Err(CatalogError::Unavailable);
        }
        Ok(())
    }

    pub fn matches_content(&self, bytes: u64, sha256: [u8; 32]) -> bool {
        self.bytes == bytes && self.sha256 == sha256
    }
}

impl SyntheticWorkspace {
    pub fn open(namespace: &str) -> Result<Self> {
        Self::open_for(namespace, false)
    }

    pub fn open_personal_test(namespace: &str) -> Result<Self> {
        Self::open_for(namespace, true)
    }

    fn open_for(namespace: &str, personal_test: bool) -> Result<Self> {
        if !storage::is_id(namespace) {
            return Err(CatalogError::InvalidRequest);
        }
        let prefix = if personal_test {
            "MomentiaPersonalTestDesktop"
        } else {
            "MomentiaDesktopDemo"
        };
        let app = storage::app_directory(&format!("{prefix}-{namespace}"))?;
        let render = storage::subdirectory(&app, "render")?;
        Ok(Self {
            app,
            render,
            personal_test,
        })
    }

    pub fn render_path(&self) -> &Path {
        &self.render.path
    }

    pub fn live_catalog_path(&self) -> Result<PathBuf> {
        Ok(windows::local_app_data()?.join("Momentia"))
    }

    pub fn catalog_sandbox_path(&self, namespace: &str) -> Result<PathBuf> {
        if !storage::is_id(namespace) {
            return Err(CatalogError::InvalidRequest);
        }
        let prefix = if self.personal_test {
            "MomentiaPersonalTestCatalog"
        } else {
            "MomentiaCatalogSandbox"
        };
        Ok(windows::local_app_data()?.join(format!("{prefix}-{namespace}")))
    }

    pub fn create_source_directory(&self) -> Result<String> {
        let id = windows::new_id()?;
        fs::create_dir(self.app.path.join(&id))?;
        Ok(id)
    }

    pub(crate) fn source(&self, id: &str) -> Result<windows::Root> {
        Ok(windows::Root::native(&self.source_path(id)?)?)
    }

    pub fn source_path(&self, id: &str) -> Result<PathBuf> {
        if !storage::is_id(id) {
            return Err(CatalogError::InvalidRequest);
        }
        Ok(self.app.path.join(id))
    }

    pub fn create_file(&self, directory: &str, name: &str, bytes: &[u8]) -> Result<SyntheticFile> {
        if !valid_name(name) || bytes.is_empty() || bytes.len() > 4 * 1024 * 1024 {
            return Err(CatalogError::InvalidRequest);
        }
        let source = self.source(directory)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(source.path.join(name))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        windows::plain_single_link(&file)?;
        Ok(SyntheticFile {
            name: name.into(),
            identity: windows::identity(&file)?,
            bytes: bytes.len() as u64,
            sha256: Sha256::digest(bytes).into(),
        })
    }

    /// Pin all generated objects and ancestors against rename and write while a
    /// scanner or renderer reads. Check identity before any payload access.
    pub fn pin_source(&self, directory: &str, files: &[SyntheticFile]) -> Result<SyntheticLease> {
        validate_files(files)?;
        let root = self.source(directory)?;
        let mut handles = Vec::with_capacity(files.len());
        for permit in files {
            let path = root.path.join(&permit.name);
            let info = windows::Guard::at(&path, false, false)?;
            check_file(permit, &info)?;
            let supported = crate::model::MediaFormat::for_path(&path)
                .is_some_and(crate::model::MediaFormat::supports_analysis);
            if supported {
                let data = windows::Guard::at(&path, false, true)?;
                check_file(permit, &data)?;
                handles.push(data.file);
            } else {
                handles.push(info.file);
            }
        }
        Ok(SyntheticLease {
            _root: root,
            _files: handles,
        })
    }
}

fn check_file(permit: &SyntheticFile, file: &windows::Guard) -> Result<()> {
    windows::plain_single_link(&file.file)?;
    if file.id != permit.identity || file.file.metadata()?.len() != permit.bytes {
        return Err(CatalogError::Unavailable);
    }
    Ok(())
}

pub struct SyntheticLease {
    _root: windows::Root,
    _files: Vec<File>,
}

pub(crate) fn validate_files(files: &[SyntheticFile]) -> Result<()> {
    if files.is_empty() || files.len() > 64 {
        return Err(CatalogError::InvalidRequest);
    }
    let mut names = std::collections::BTreeSet::new();
    if files.iter().any(|file| {
        !valid_name(&file.name)
            || file.bytes == 0
            || file.bytes > 4 * 1024 * 1024
            || !names.insert(file.name.to_ascii_lowercase())
    }) {
        return Err(CatalogError::InvalidRequest);
    }
    Ok(())
}

fn valid_name(name: &str) -> bool {
    name.len() <= 64
        && name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && !name.ends_with('.')
        && crate::model::MediaFormat::for_path(Path::new(name)).is_some()
}
