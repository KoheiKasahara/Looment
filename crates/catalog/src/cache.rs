use crate::model::{CatalogError as Error, JobId, Result, RevisionId};
use crate::storage::is_id;
use crate::windows::{self, Guard, Root};
use crate::worker::{MAX_THUMBNAIL, SNAPSHOT, THUMBNAIL};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub(crate) const CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const TOUCH_FLUSH_LIMIT: usize = 64;

pub(crate) struct Work {
    root: Option<Root>,
}

impl Work {
    pub(crate) fn create(root: &Root) -> Result<Self> {
        let directory = root.path.join(format!("work-{}", windows::new_id()?));
        fs::create_dir(&directory)?;
        Ok(Self {
            root: Some(Root::local(&directory, true)?),
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self
            .root
            .as_ref()
            .expect("work root remains live until drop")
            .path
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        if let Some(root) = self.root.take() {
            clean_work(root);
        }
    }
}

fn clean_work(held: Root) {
    let directory = held.path.clone();
    for name in [SNAPSHOT, THUMBNAIL] {
        let path = held.path.join(name);
        if windows::verify_existing_plain(&path).is_ok() {
            let _ = fs::remove_file(path);
        }
    }
    drop(held);
    let _ = fs::remove_dir(directory);
}

pub(crate) fn recover_work(root: &Root) -> Result<()> {
    for entry in fs::read_dir(&root.path)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix("work-"))
            .is_some_and(is_id)
            && let Ok(root) = Root::local(&entry.path(), true)
        {
            clean_work(root);
        }
    }
    Ok(())
}

pub(crate) struct Cache {
    root: Root,
    limit: u64,
    pending_touches: RefCell<Vec<i64>>,
}

impl Cache {
    pub(crate) fn new(root: Root, limit: u64) -> Self {
        Self {
            root,
            limit,
            pending_touches: RefCell::new(Vec::new()),
        }
    }

    fn path(&self, key: &str) -> Result<PathBuf> {
        if !is_id(key) {
            return Err(Error::Corrupt);
        }
        Ok(self.root.path.join(format!("cache-{key}.png")))
    }

    pub(crate) fn recover(&self, connection: &Connection) -> Result<()> {
        self.pending_touches.borrow_mut().clear();
        for entry in fs::read_dir(&self.root.path)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(key) = name
                .to_str()
                .and_then(|name| name.strip_prefix("cache-")?.strip_suffix(".png"))
            else {
                continue;
            };
            if !is_id(key) {
                continue;
            }
            let indexed: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM cache WHERE key=?1)",
                [key],
                |r| r.get(0),
            )?;
            if !indexed && windows::verify_existing_plain(&entry.path()).is_ok() {
                let _ = fs::remove_file(entry.path());
            }
        }
        let mut cursor = 0;
        loop {
            let rows = connection
                .prepare_cached("SELECT id,key FROM cache WHERE id>?1 ORDER BY id LIMIT 500")?
                .query_map([cursor], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if rows.is_empty() {
                break;
            }
            for (id, key) in rows {
                cursor = id;
                let path = self.path(&key)?;
                if windows::verify_existing_plain(&path).is_err()
                    || fs::symlink_metadata(&path).is_err()
                {
                    connection.execute("DELETE FROM cache WHERE id=?1", [id])?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn publish(
        &self,
        db: &Connection,
        revision: RevisionId,
        version: &str,
        work: &Work,
        bytes: u64,
    ) -> Result<()> {
        if bytes == 0 || bytes > MAX_THUMBNAIL {
            return Err(Error::Corrupt);
        }
        let source = work.path().join(THUMBNAIL);
        let thumbnail = read_checked(&source, bytes)?;
        let sha: [u8; 32] = Sha256::digest(&thumbnail).into();
        self.flush_touches_in(db)?;
        if self.verified_entry(db, revision, version)?.is_some() || !self.make_room(db, bytes)? {
            return Ok(());
        }
        let key = windows::new_id()?;
        let path = self.path(&key)?;
        let tick = next_tick(db)?;
        fs::rename(source, &path)?;
        if let Err(error) = db.execute("INSERT INTO cache(revision_id,version,key,bytes,sha256,last_used) VALUES (?1,?2,?3,?4,?5,?6)",
            params![revision.0, version, key, bytes as i64, &sha[..], tick]) {
            let _ = fs::remove_file(path);
            return Err(error.into());
        }
        Ok(())
    }

    fn make_room(&self, db: &Connection, required: u64) -> Result<bool> {
        if required > self.limit {
            return Ok(false);
        }
        loop {
            let size: i64 =
                db.query_row("SELECT coalesce(sum(bytes),0) FROM cache", [], |row| {
                    row.get(0)
                })?;
            if size.max(0) as u64 <= self.limit - required {
                return Ok(true);
            }
            let oldest = db.query_row("SELECT id,key FROM cache WHERE NOT EXISTS(SELECT 1 FROM cache_pins WHERE cache_id=cache.id)
                ORDER BY last_used,id LIMIT 1", [], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))).optional()?;
            let Some((id, key)) = oldest else {
                return Ok(false);
            };
            let path = self.path(&key)?;
            windows::verify_existing_plain(&path)?;
            match fs::remove_file(path) {
                Ok(()) => (),
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
            db.execute("DELETE FROM cache WHERE id=?1", [id])?;
        }
    }

    pub(crate) fn read(
        &self,
        db: &mut Connection,
        revision: RevisionId,
        version: &str,
    ) -> Result<Option<Vec<u8>>> {
        let Some((id, data)) = self.verified_entry(db, revision, version)? else {
            return Ok(None);
        };
        if self.record_touch(id) >= TOUCH_FLUSH_LIMIT {
            self.flush_touches(db)?;
        }
        Ok(Some(data))
    }

    pub(crate) fn read_in(
        &self,
        db: &rusqlite::Transaction<'_>,
        revision: RevisionId,
        version: &str,
    ) -> Result<Option<Vec<u8>>> {
        self.flush_touches_in(db)?;
        let Some((id, data)) = self.verified_entry(db, revision, version)? else {
            return Ok(None);
        };
        db.execute(
            "UPDATE cache SET last_used=?2 WHERE id=?1",
            params![id, next_tick(db)?],
        )?;
        Ok(Some(data))
    }

    pub(crate) fn flush_touches(&self, db: &mut Connection) -> Result<()> {
        if self.pending_touches.borrow().is_empty() {
            return Ok(());
        }
        let tx = db.transaction()?;
        self.flush_touches_in(&tx)?;
        tx.commit()?;
        Ok(())
    }

    fn record_touch(&self, id: i64) -> usize {
        let mut pending = self.pending_touches.borrow_mut();
        if let Some(pos) = pending.iter().position(|&existing| existing == id) {
            pending.remove(pos);
        }
        pending.push(id);
        pending.len()
    }

    fn flush_touches_in(&self, db: &Connection) -> Result<()> {
        if self.pending_touches.borrow().is_empty() {
            return Ok(());
        }
        let ids = self.pending_touches.borrow().clone();
        let count = ids.len() as i64;
        let end_tick: i64 = db.query_row(
            "UPDATE cache_clock SET tick=tick+?1 WHERE id=1 RETURNING tick",
            [count],
            |row| row.get(0),
        )?;
        let start_tick = end_tick - count + 1;
        let mut update = db.prepare_cached("UPDATE cache SET last_used=?2 WHERE id=?1")?;
        for (offset, id) in ids.into_iter().enumerate() {
            update.execute(params![id, start_tick + offset as i64])?;
        }
        self.pending_touches.borrow_mut().clear();
        Ok(())
    }

    fn verified_entry(
        &self,
        db: &Connection,
        revision: RevisionId,
        version: &str,
    ) -> Result<Option<(i64, Vec<u8>)>> {
        let row = db
            .query_row(
                "SELECT id,key,bytes,sha256 FROM cache WHERE revision_id=?1 AND version=?2",
                params![revision.0, version],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, Vec<u8>>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, key, bytes, sha256)) = row else {
            return Ok(None);
        };
        let path = self.path(&key)?;
        let data = match read_checked(&path, u64::try_from(bytes).map_err(|_| Error::Corrupt)?) {
            Ok(data) if Sha256::digest(&data).as_slice() == sha256 => data,
            Ok(_) | Err(Error::Corrupt | Error::Storage(io::ErrorKind::NotFound)) => {
                db.execute("DELETE FROM cache WHERE id=?1", [id])?;
                if windows::verify_existing_plain(&path).is_ok() {
                    let _ = fs::remove_file(path);
                }
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        Ok(Some((id, data)))
    }
}

fn next_tick(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "UPDATE cache_clock SET tick=tick+1 WHERE id=1 RETURNING tick",
        [],
        |row| row.get(0),
    )?)
}

pub(crate) fn set_pin(
    db: &Connection,
    job: JobId,
    revision: RevisionId,
    version: &str,
) -> Result<bool> {
    let pinned = db.execute(
        "INSERT OR IGNORE INTO cache_pins(cache_id,job_id)
        SELECT cache.id,jobs.id FROM cache,jobs WHERE cache.revision_id=?1 AND cache.version=?2
        AND jobs.id=?3 AND jobs.state IN (0,1)",
        params![revision.0, version, job.0],
    )?;
    Ok(pinned == 1)
}

fn read_checked(path: &Path, bytes: u64) -> Result<Vec<u8>> {
    if bytes == 0 || bytes > MAX_THUMBNAIL {
        return Err(Error::Corrupt);
    }
    windows::verify_existing_plain(path)?;
    let file = Guard::at(path, false, true)?.file;
    windows::plain_single_link(&file)?;
    if file.metadata()?.len() != bytes {
        return Err(Error::Corrupt);
    }
    let mut data = Vec::with_capacity(bytes as usize);
    file.take(bytes + 1).read_to_end(&mut data)?;
    if data.len() as u64 != bytes || !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(Error::Corrupt);
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage;

    #[test]
    fn lru_respects_pins_and_recovers_evicted_entries() -> Result<()> {
        let local = storage::app_directory(&format!("LoomentLruTest-{}", windows::new_id()?))?;
        let work_root = storage::subdirectory(&local, "work")?;
        let png = include_bytes!("../tests/fixtures/synthetic.png");
        let cache = Cache::new(
            storage::subdirectory(&local, "cache")?,
            2 * png.len() as u64,
        );
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("PRAGMA foreign_keys=ON;")?;
        db.execute_batch(include_str!("catalog.sql"))?;
        db.execute_batch("INSERT INTO content_groups(id,byte_length,sha256,byte_variant) VALUES (1,1,zeroblob(32),0);
            INSERT INTO media(id) VALUES(1),(2),(3),(4);
            INSERT INTO revisions(id,media_id,group_id,analysis_ok) VALUES (1,1,1,1),(2,2,1,1),(3,3,1,1),(4,4,1,1);
            INSERT INTO jobs(id,kind) VALUES(1,2);")?;

        let publish = |db: &Connection, number| -> Result<()> {
            let work = Work::create(&work_root)?;
            fs::write(work.path().join(THUMBNAIL), png)?;
            cache.publish(db, RevisionId(number), "version", &work, png.len() as u64)
        };
        publish(&db, 1)?;
        publish(&db, 2)?;
        assert!(cache.read(&mut db, RevisionId(1), "version")?.is_some());
        assert!(set_pin(&db, JobId(1), RevisionId(2), "version")?);
        publish(&db, 3)?;
        assert!(cache.read(&mut db, RevisionId(1), "version")?.is_none());
        assert!(cache.read(&mut db, RevisionId(2), "version")?.is_some());
        assert!(cache.read(&mut db, RevisionId(3), "version")?.is_some());
        db.execute("DELETE FROM cache_pins WHERE job_id=1", [])?;
        publish(&db, 4)?;
        assert!(cache.read(&mut db, RevisionId(2), "version")?.is_none());
        let key: String = db.query_row("SELECT key FROM cache WHERE revision_id=3", [], |row| {
            row.get(0)
        })?;
        fs::remove_file(cache.path(&key)?)?;
        cache.recover(&db)?;
        assert!(cache.read(&mut db, RevisionId(3), "version")?.is_none());
        assert_eq!(
            db.query_row("SELECT sum(bytes) FROM cache", [], |row| row
                .get::<_, i64>(0))?,
            png.len() as i64
        );
        Ok(())
    }

    #[test]
    fn deferred_read_touches_preserve_lru_without_per_read_commits() -> Result<()> {
        let local = storage::app_directory(&format!("LoomentTouchTest-{}", windows::new_id()?))?;
        let work_root = storage::subdirectory(&local, "work")?;
        let png = include_bytes!("../tests/fixtures/synthetic.png");
        let cache = Cache::new(
            storage::subdirectory(&local, "cache")?,
            2 * png.len() as u64,
        );
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("PRAGMA foreign_keys=ON;")?;
        db.execute_batch(include_str!("catalog.sql"))?;
        db.execute_batch(
            "INSERT INTO content_groups(id,byte_length,sha256,byte_variant) VALUES (1,1,zeroblob(32),0);
            INSERT INTO media(id) VALUES(1),(2),(3);
            INSERT INTO revisions(id,media_id,group_id,analysis_ok) VALUES (1,1,1,1),(2,2,1,1),(3,3,1,1);",
        )?;
        let publish = |db: &Connection, number| -> Result<()> {
            let work = Work::create(&work_root)?;
            fs::write(work.path().join(THUMBNAIL), png)?;
            cache.publish(db, RevisionId(number), "version", &work, png.len() as u64)
        };
        let clock = |db: &Connection| -> Result<i64> {
            Ok(db.query_row("SELECT tick FROM cache_clock WHERE id=1", [], |r| r.get(0))?)
        };

        publish(&db, 1)?;
        publish(&db, 2)?;
        let tick_before_read = clock(&db)?;
        // Reading revision 1 defers the LRU write instead of committing immediately.
        assert!(cache.read(&mut db, RevisionId(1), "version")?.is_some());
        assert_eq!(clock(&db)?, tick_before_read);

        // Publishing revision 3 flushes the deferred touch first, so revision 2
        // (older than the read of revision 1) is evicted rather than revision 1.
        publish(&db, 3)?;
        assert!(clock(&db)? > tick_before_read);
        assert!(cache.read(&mut db, RevisionId(1), "version")?.is_some());
        assert!(cache.read(&mut db, RevisionId(2), "version")?.is_none());
        assert!(cache.read(&mut db, RevisionId(3), "version")?.is_some());
        Ok(())
    }
}
