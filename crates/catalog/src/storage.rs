use crate::model::{BackupId, CatalogError, Result};
use crate::windows::{Root, local_app_data, new_id, plain_single_link, verify_existing_plain};
use rusqlite::{Connection, OpenFlags, backup::Backup};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub(crate) fn app_directory(component: &str) -> Result<Root> {
    let local = Root::local(&local_app_data()?, true)?;
    subdirectory(&local, component)
}

pub(crate) fn subdirectory(parent: &Root, name: &str) -> Result<Root> {
    let path = parent.path.join(name);
    match fs::create_dir(&path) {
        Ok(()) => (),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
        Err(error) => return Err(error.into()),
    }
    Ok(Root::local(&path, true)?)
}

pub(crate) fn verify_database_files(db: &Path) -> Result<()> {
    for path in [
        db.to_path_buf(),
        db.with_extension("sqlite-wal"),
        db.with_extension("sqlite-shm"),
        db.with_extension("sqlite-journal"),
    ] {
        verify_existing_plain(&path)?;
    }
    Ok(())
}

pub(crate) fn writer(storage: &Root, stem: &str) -> Result<File> {
    let lock = storage.path.join(format!("{stem}.writer"));
    verify_existing_plain(&lock)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(lock)
        .map_err(|error| {
            if error.raw_os_error() == Some(32) {
                CatalogError::Busy
            } else {
                error.into()
            }
        })?;
    plain_single_link(&file)?;
    Ok(file)
}

pub(crate) fn connect(db: &Path) -> Result<Connection> {
    verify_database_files(db)?;
    let connection =
        Connection::open_with_flags(db, OpenFlags::default() | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    connection.busy_timeout(Duration::from_secs(2))?;
    connection.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;
        PRAGMA trusted_schema=OFF; PRAGMA cache_size=-4096;",
    )?;
    let mode: String = connection.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    if mode != "wal" {
        return Err(CatalogError::Database);
    }
    Ok(connection)
}

pub(crate) fn checked(connection: &Connection) -> Result<()> {
    let integrity: String = connection.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if integrity != "ok" {
        return Err(CatalogError::Corrupt);
    }
    let broken: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",
        [],
        |row| row.get(0),
    )?;
    if broken {
        return Err(CatalogError::Corrupt);
    }
    Ok(())
}

pub(crate) fn copy_db(source: &Connection, destination: &mut Connection) -> Result<()> {
    Backup::new(source, destination)?.run_to_completion(32, Duration::from_millis(5), None)?;
    Ok(())
}

#[cfg(feature = "runtime")]
pub(crate) fn is_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub(crate) fn backup(source: &Connection, storage: &Root) -> Result<(BackupId, PathBuf)> {
    let id = BackupId(new_id()?);
    let path = storage.path.join(format!("backup-{}.sqlite", id.0));
    let temporary = path.with_extension("part");
    let owned = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&temporary)?;
    let prepared = (|| -> Result<()> {
        plain_single_link(&owned)?;
        let mut destination = Connection::open_with_flags(
            &temporary,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        copy_db(source, &mut destination)?;
        let journal: String =
            destination.query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))?;
        if journal != "delete" {
            return Err(CatalogError::Corrupt);
        }
        checked(&destination)?;
        drop(destination);
        owned.sync_all()?;
        Ok(())
    })();
    drop(owned);
    if let Err(error) = prepared.and_then(|()| fs::rename(&temporary, &path).map_err(Into::into)) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok((id, path))
}
