#![cfg(target_os = "windows")]

mod windows;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::{
    Guard, Identity, MAX_DEPTH, Root, blocked, local_app_data, path_bytes, plain_single_link,
    stored_path, verify_existing_plain,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub use windows::new_id;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const BATCH: usize = 256;
pub const MAX_PAGE: u32 = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanMode {
    Metadata,
    HashChanges,
    VerifyAll,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct ScanStats {
    pub completed: bool,
    pub candidates: u64,
    pub blocked_paths: u64,
    pub new_or_changed: u64,
    pub missing: u64,
    pub payload_bytes: u64,
    pub hashed: u64,
}

#[derive(Debug)]
pub struct Location {
    pub id: i64,
    pub relative: PathBuf,
    pub identity: Vec<u8>,
    pub byte_size: i64,
    pub mtime_100ns: i64,
    pub sha256: Option<Vec<u8>>,
    pub revision: i64,
    pub missing: bool,
}

fn rejection(message: &str) -> Box<dyn Error> {
    io::Error::new(io::ErrorKind::InvalidInput, message).into()
}

pub struct Catalog {
    connection: Connection,
    storage: Root,
    _writer: File,
}

impl Catalog {
    pub fn open_named(name: &str) -> Result<Self> {
        if name.is_empty()
            || name.len() > 80
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(rejection("invalid catalog name"));
        }
        let local = Root::local(&local_app_data()?, true)?;
        let storage = local.path.join("MomentiaCatalogPoc");
        match fs::create_dir(&storage) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error.into()),
        }
        let storage = Root::local(&storage, true)?;
        let lock = storage.path.join(format!("catalog-{name}.writer"));
        let db = storage.path.join(format!("catalog-{name}.sqlite"));
        // The application-owned directory rejects unsafe existing files. A
        // zero-share lock handle is released by Windows even after process kill.
        verify_existing_plain(&lock)?;
        let writer = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(lock)?;
        plain_single_link(&writer)?;
        for path in [
            &db,
            &db.with_extension("sqlite-wal"),
            &db.with_extension("sqlite-shm"),
            &db.with_extension("sqlite-journal"),
        ] {
            verify_existing_plain(path)?;
        }
        let mut connection = Connection::open_with_flags(
            &db,
            OpenFlags::default() | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        connection.busy_timeout(Duration::from_secs(2))?;
        connection.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;
            PRAGMA trusted_schema=OFF; PRAGMA cache_size=-4096;",
        )?;
        let mode: String = connection.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        if mode != "wal" {
            return Err(rejection("SQLite WAL unavailable"));
        }
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        match version {
            0 => {
                let transaction = connection.transaction()?;
                transaction.execute_batch(include_str!("schema.sql"))?;
                transaction.commit()?;
            }
            1 => (),
            _ => return Err(rejection("unsupported catalog schema")),
        }
        Ok(Self {
            connection,
            storage,
            _writer: writer,
        })
    }

    pub fn register_local(&mut self, path: &Path) -> Result<String> {
        let root = Root::local(path, false)?;
        self.verify_root_scope(&root, "")?;
        let id = new_id()?;
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "INSERT INTO source(id, kind, root, identity) VALUES (?1, 0, ?2, ?3)",
            params![id, path_bytes(&root.path), &root.id()[..]],
        )?;
        for ancestor in root.ancestors() {
            transaction.execute(
                "INSERT INTO ancestor(source_id, identity) VALUES (?1, ?2)",
                params![id, &ancestor[..]],
            )?;
        }
        transaction.commit()?;
        Ok(id)
    }

    /// Keep a provider declaration without touching its filesystem, including
    /// metadata and enumeration. Only the native local scanner is enabled here.
    pub fn register_unverified_provider(&self, path: &Path) -> Result<String> {
        let id = new_id()?;
        self.connection.execute(
            "INSERT INTO source(id, kind, root) VALUES (?1, 1, ?2)",
            params![id, path_bytes(path)],
        )?;
        Ok(id)
    }

    pub fn rebind_local(&mut self, id: &str, path: &Path) -> Result<()> {
        let root = Root::local(path, false)?;
        let original = self.root_identity(id)?;
        if original.as_deref() != Some(&root.id()[..]) {
            return Err(rejection("replacement root identity differs"));
        }
        self.verify_root_scope(&root, id)?;
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "UPDATE source SET root=?2 WHERE id=?1",
            params![id, path_bytes(&root.path)],
        )?;
        transaction.execute("DELETE FROM ancestor WHERE source_id=?1", [id])?;
        for ancestor in root.ancestors() {
            transaction.execute(
                "INSERT INTO ancestor(source_id, identity) VALUES (?1, ?2)",
                params![id, &ancestor[..]],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    fn root_identity(&self, id: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .connection
            .query_row("SELECT identity FROM source WHERE id=?1", [id], |row| {
                row.get(0)
            })?)
    }

    fn verify_root_scope(&self, root: &Root, except: &str) -> Result<()> {
        if root.ancestors().any(|id| id == self.storage.id())
            || self.storage.ancestors().any(|id| id == root.id())
        {
            return Err(rejection("catalog storage overlaps source"));
        }
        let new_parent_of_source: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM ancestor WHERE identity=?1 AND source_id<>?2)",
            params![&root.id()[..], except],
            |row| row.get(0),
        )?;
        if new_parent_of_source {
            return Err(rejection("source overlaps a registered root"));
        }
        let mut query = self
            .connection
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM source WHERE identity=?1 AND id<>?2)")?;
        for ancestor in root.ancestors() {
            if query.query_row(params![&ancestor[..], except], |row| row.get::<_, bool>(0))? {
                return Err(rejection("source overlaps a registered root"));
            }
        }
        Ok(())
    }

    pub fn scan(
        &mut self,
        id: &str,
        mode: ScanMode,
        mut checkpoint: impl FnMut(&Path) -> io::Result<()>,
    ) -> Result<ScanStats> {
        let (path, previous): (PathBuf, Option<Vec<u8>>) = self.connection.query_row(
            "SELECT root, identity FROM source WHERE id=?1",
            [id],
            |row| Ok((stored_path(&row.get::<_, Vec<u8>>(0)?)?, row.get(1)?)),
        )?;
        let Some(previous) = previous else {
            return Ok(ScanStats {
                blocked_paths: 1,
                ..ScanStats::default()
            });
        };
        let root = Root::local(&path, false)?;
        if previous != root.id() {
            return Err(rejection("registered root identity changed"));
        }
        self.verify_root_scope(&root, id)?;
        let generation = self.connection.query_row(
            "UPDATE source SET generation=generation+1 WHERE id=?1 RETURNING generation",
            [id],
            |row| row.get(0),
        )?;
        let mut scan = Scanner {
            connection: &mut self.connection,
            id,
            generation,
            mode,
            stats: ScanStats::default(),
            batch: Vec::with_capacity(BATCH),
            checkpoint: &mut checkpoint,
        };
        scan.walk(&root.path, Path::new(""), &root.id(), 0)?;
        scan.flush()?;
        (scan.checkpoint)(&root.path)?;
        if scan.stats.blocked_paths != 0 {
            return Ok(scan.stats);
        }
        // Refresh the live drive and directory handles after the last traversal
        // and cancellation checkpoint. A disconnected or replaced root is not
        // a completed enumeration, even when a previous handle still exists.
        let live_root = Root::local(&root.path, false)?;
        if live_root.id() != root.id() {
            return Err(rejection("registered root changed before scan completion"));
        }
        let transaction = scan.connection.transaction()?;
        scan.stats.missing = transaction.execute(
            "UPDATE location SET missing=1 WHERE source_id=?1 AND seen<?2 AND missing=0",
            params![id, generation],
        )? as u64;
        transaction.execute(
            "UPDATE source SET completed=?2 WHERE id=?1",
            params![id, generation],
        )?;
        transaction.commit()?;
        scan.stats.completed = true;
        Ok(scan.stats)
    }

    pub fn page(&self, id: &str, after: i64, limit: u32) -> Result<Vec<Location>> {
        let mut query = self.connection.prepare_cached("SELECT id, relative, identity, byte_size, mtime_100ns,
            sha256, revision, missing FROM location WHERE source_id=?1 AND id>?2 ORDER BY id LIMIT ?3")?;
        let locations = query
            .query_map(params![id, after, limit.min(MAX_PAGE)], |row| {
                Ok(Location {
                    id: row.get(0)?,
                    relative: stored_path(&row.get::<_, Vec<u8>>(1)?)?,
                    identity: row.get(2)?,
                    byte_size: row.get(3)?,
                    mtime_100ns: row.get(4)?,
                    sha256: row.get(5)?,
                    revision: row.get(6)?,
                    missing: row.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(locations)
    }

    pub fn backup(&self) -> Result<PathBuf> {
        let path = self
            .storage
            .path
            .join(format!("backup-{}.sqlite", new_id()?));
        let temporary = path.with_extension("part");
        let owned = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&temporary)?;
        let backup_result = (|| -> Result<()> {
            plain_single_link(&owned)?;
            let mut destination = Connection::open_with_flags(
                &temporary,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )?;
            let backup = rusqlite::backup::Backup::new(&self.connection, &mut destination)?;
            backup.run_to_completion(32, Duration::from_millis(5), None)?;
            drop(backup);
            let journal: String =
                destination.query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))?;
            let status: String =
                destination.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
            if journal != "delete" || status != "ok" {
                return Err(rejection("backup quick_check failed"));
            }
            drop(destination);
            owned.sync_all()?;
            Ok(())
        })();
        drop(owned);
        if let Err(error) =
            backup_result.and_then(|()| fs::rename(&temporary, &path).map_err(Into::into))
        {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        Ok(path)
    }

    pub fn sqlite_version(&self) -> Result<(String, String)> {
        Ok(self
            .connection
            .query_row("SELECT sqlite_version(), sqlite_source_id()", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?)
    }
}

struct Observation {
    relative: Vec<u8>,
    identity: Identity,
    byte_size: i64,
    mtime: i64,
    sha256: Option<Vec<u8>>,
    revision: i64,
}

struct IndexedFile {
    identity: Vec<u8>,
    byte_size: i64,
    mtime: i64,
    sha256: Option<Vec<u8>>,
    revision: i64,
}

struct Scanner<'a> {
    connection: &'a mut Connection,
    id: &'a str,
    generation: i64,
    mode: ScanMode,
    stats: ScanStats,
    batch: Vec<Observation>,
    checkpoint: &'a mut dyn FnMut(&Path) -> io::Result<()>,
}

impl Scanner<'_> {
    fn walk(
        &mut self,
        directory: &Path,
        relative: &Path,
        expected: &Identity,
        depth: usize,
    ) -> Result<()> {
        if depth >= MAX_DEPTH {
            self.stats.blocked_paths += 1;
            return Ok(());
        }
        (self.checkpoint)(directory)?;
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            (self.checkpoint)(&path)?;
            let discovered = entry.metadata()?;
            if blocked(discovered.file_attributes()) {
                self.stats.blocked_paths += 1;
                continue;
            }
            let rel = relative.join(entry.file_name());
            if discovered.is_dir() {
                let guard = Guard::at(&path, true, false)?;
                if guard.id[..8] != expected[..8] {
                    return Err(rejection("directory volume changed during scan"));
                }
                self.walk(&path, &rel, expected, depth + 1)?;
                drop(guard);
            } else if discovered.is_file() && is_candidate(&rel) {
                self.observe(&path, &rel, expected)?;
            }
        }
        Ok(())
    }

    fn observe(&mut self, path: &Path, relative: &Path, expected: &Identity) -> Result<()> {
        let guard = Guard::at(path, false, false)?;
        if guard.id[..8] != expected[..8] {
            return Err(rejection("file volume changed during scan"));
        }
        let metadata = guard.file.metadata()?;
        let relative = path_bytes(relative);
        let prior = self.connection.prepare_cached(
            "SELECT identity, byte_size, mtime_100ns, sha256, revision FROM location WHERE source_id=?1 AND relative=?2")?
            .query_row(params![self.id, relative], |row| Ok(IndexedFile {
                identity: row.get(0)?, byte_size: row.get(1)?, mtime: row.get(2)?,
                sha256: row.get(3)?, revision: row.get(4)?,
            })).optional()?;
        let byte_size = i64::try_from(metadata.len())?;
        let mtime = i64::try_from(metadata.last_write_time())?;
        let same_stat = prior.as_ref().is_some_and(|previous| {
            previous.identity == guard.id
                && previous.byte_size == byte_size
                && previous.mtime == mtime
        });
        let prior_hash = prior.as_ref().and_then(|previous| previous.sha256.as_ref());
        let read = self.mode == ScanMode::VerifyAll
            || (self.mode == ScanMode::HashChanges && (!same_stat || prior_hash.is_none()));
        let sha256 = if read {
            (self.checkpoint)(path)?;
            let mut input = Guard::at(path, false, true)?;
            let stat = input.file.metadata()?;
            if input.id != guard.id
                || stat.len() != metadata.len()
                || stat.last_write_time() != metadata.last_write_time()
            {
                return Err(rejection("file changed before hashing"));
            }
            let (digest, read_bytes) = fingerprint(&mut input.file, || (self.checkpoint)(path))?;
            let stat = input.file.metadata()?;
            if read_bytes != metadata.len()
                || stat.len() != metadata.len()
                || stat.last_write_time() != metadata.last_write_time()
                || blocked(stat.file_attributes())
            {
                return Err(rejection("file changed during hashing"));
            }
            self.stats.payload_bytes += read_bytes;
            self.stats.hashed += 1;
            Some(digest)
        } else if same_stat {
            prior_hash.cloned()
        } else {
            None
        };
        let same_hash = prior_hash.zip(sha256.as_ref()).map(|(old, new)| old == new);
        let changed = !same_stat || same_hash == Some(false);
        let revision = prior.map_or(1, |previous| previous.revision + i64::from(changed));
        self.stats.candidates += 1;
        self.stats.new_or_changed += u64::from(changed);
        self.batch.push(Observation {
            relative,
            identity: guard.id,
            byte_size,
            mtime,
            sha256,
            revision,
        });
        if self.batch.len() == BATCH {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        if self.batch.is_empty() {
            return Ok(());
        }
        let transaction = self.connection.transaction()?;
        {
            let mut query = transaction.prepare_cached("INSERT INTO location(source_id, relative, identity, byte_size,
                mtime_100ns, sha256, revision, seen, missing) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)
                ON CONFLICT(source_id, relative) DO UPDATE SET identity=excluded.identity, byte_size=excluded.byte_size,
                mtime_100ns=excluded.mtime_100ns, sha256=excluded.sha256, revision=excluded.revision,
                seen=excluded.seen, missing=0")?;
            for observation in self.batch.drain(..) {
                query.execute(params![
                    self.id,
                    observation.relative,
                    &observation.identity[..],
                    observation.byte_size,
                    observation.mtime,
                    observation.sha256,
                    observation.revision,
                    self.generation
                ])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }
}

fn is_candidate(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["jpg", "jpeg", "png"]
                .iter()
                .any(|format| ext.eq_ignore_ascii_case(format))
        })
}

fn fingerprint(
    input: &mut File,
    mut checkpoint: impl FnMut() -> io::Result<()>,
) -> io::Result<(Vec<u8>, u64)> {
    let mut sha = Sha256::new();
    let mut total = 0;
    let mut buffer = [0; 64 * 1024];
    loop {
        checkpoint()?;
        let length = input.read(&mut buffer)?;
        if length == 0 {
            return Ok((sha.finalize().to_vec(), total));
        }
        total += length as u64;
        sha.update(&buffer[..length]);
    }
}
