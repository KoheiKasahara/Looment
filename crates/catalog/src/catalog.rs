use crate::cache::{self, Cache, Work};
use crate::local_source::{GeneratedLocalProof, LocalAnalysisApproval, MetadataScope};
use crate::model::*;
use crate::storage;
use crate::synthetic::{SyntheticFile, SyntheticWorkspace, validate_files};
use crate::windows::{self, Identity, Root, path_bytes};
use crate::worker::{self, Analysis, MediaWorker, Observation, Request, Response, SourceRef};
use looment_images::{HASH_VERSION, NORMALIZATION_VERSION};
use looment_selection::FEATURE_VERSION;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use std::fs::File;
use std::path::{Component, Path, PathBuf, Prefix};
use std::time::Duration;

const APPLICATION_ID: i64 = 1_297_040_201;
const VERSION: i64 = 5;
/// Formats the media worker analyzes (SQL list).
const ANALYZED_FORMATS: &str = "'jpeg','png','heic','video'";
/// Personal folders the user can register at once.
pub const MAX_PERSONAL_SOURCES: usize = 8;
/// Photos and videos one personal folder may contribute to analysis.
pub const MAX_PERSONAL_ITEMS: u32 = 10_000;
pub const ANALYSIS_PREVIEW_PAGE: usize = 8;
const PAGE: u32 = 500;
const BATCH: usize = 256;
const MAX_QUEUED: i64 = 32;
const MAX_ANALYSIS_BATCH: u32 = 64;
const IDENTIFY_TIMEOUT: Duration = Duration::from_secs(15);

pub struct Catalog {
    db: Connection,
    storage: Root,
    work: Root,
    backups: Root,
    intake: Root,
    cache: Cache,
    _writer: File,
    synthetic_only: bool,
    synthetic: Option<(SourceId, Vec<SyntheticFile>)>,
    metadata: Vec<(SourceId, Identity, MetadataScope)>,
    approved_analysis_job: Option<JobId>,
}

/// Narrow read-only job polling while the catalog's writer owns a background job.
pub struct ProgressReader {
    db: Connection,
}

impl ProgressReader {
    pub fn job(&self, id: JobId) -> Result<Option<JobRow>> {
        job_row(&self.db, id)
    }
}

impl Catalog {
    pub fn open() -> Result<Self> {
        Self::open_at(storage::app_directory("Looment")?, cache::CACHE_BYTES)
    }

    /// A separately named catalog for generated demonstration fixtures.
    pub fn open_synthetic_sandbox(namespace: &str) -> Result<Self> {
        if !storage::is_id(namespace) {
            return Err(CatalogError::InvalidRequest);
        }
        Self::open_at(
            storage::app_directory(&format!("LoomentCatalogSandbox-{namespace}"))?,
            cache::CACHE_BYTES,
        )
    }

    /// Desktop's generated-only catalog; source reads require an explicit binding.
    pub fn open_desktop_sandbox(namespace: &str) -> Result<Self> {
        Self::open_synthetic_sandbox(namespace)?.desktop_only()
    }

    /// An isolated personal-mode test uses the same policy with separate storage.
    pub fn open_personal_test_sandbox(namespace: &str) -> Result<Self> {
        if !storage::is_id(namespace) {
            return Err(CatalogError::InvalidRequest);
        }
        Self::open_at(
            storage::app_directory(&format!("LoomentPersonalTestCatalog-{namespace}"))?,
            cache::CACHE_BYTES,
        )?
        .desktop_only()
    }

    fn desktop_only(mut self) -> Result<Self> {
        self.synthetic_only = true;
        self.db
            .execute("UPDATE jobs SET state=6 WHERE state=0", [])?;
        Ok(self)
    }

    pub fn bind_synthetic_source(
        &mut self,
        id: &SourceId,
        workspace: &SyntheticWorkspace,
        directory: &str,
        files: &[SyntheticFile],
    ) -> Result<()> {
        if !self.synthetic_only {
            return Err(CatalogError::IneligibleSource);
        }
        validate_files(files)?;
        let root = workspace.source_path(directory)?;
        let (kind, stored, identity): (i64, Vec<u8>, Vec<u8>) = self.db.query_row(
            "SELECT kind,root,identity FROM sources WHERE id=?1 AND only_file IS NULL",
            [&id.0],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        if kind != 0 || stored != path_bytes(&root) || identity.len() != 24 {
            return Err(CatalogError::IneligibleSource);
        }
        self.synthetic = Some((id.clone(), files.to_vec()));
        Ok(())
    }

    fn source_permits(&self, source: &SourceId) -> Result<Option<Vec<SyntheticFile>>> {
        if !self.synthetic_only {
            return Ok(None);
        }
        match &self.synthetic {
            Some((id, files)) if id == source => Ok(Some(files.clone())),
            _ => Err(CatalogError::IneligibleSource),
        }
    }

    fn open_at(app: Root, cache_limit: u64) -> Result<Self> {
        let storage = storage::subdirectory(&app, "catalog")?;
        let writer = storage::writer(&storage, "looment-catalog")?;
        let database = storage.path.join("looment-catalog.sqlite");
        storage::verify_database_files(&database)?;
        if database.is_file() {
            let previous = Connection::open_with_flags(
                &database,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )?;
            match schema(&previous)? {
                (APPLICATION_ID, 1..=VERSION) => (),
                (0, 0) if no_tables(&previous)? => (),
                _ => return Err(CatalogError::Corrupt),
            }
        }
        let mut db = storage::connect(&database)?;
        let (app_id, version) = schema(&db)?;
        match (app_id, version) {
            (0, 0) => {
                if !no_tables(&db)? {
                    return Err(CatalogError::Corrupt);
                }
                let migration = db.transaction()?;
                migration.execute_batch(include_str!("catalog.sql"))?;
                migration.commit()?;
            }
            (APPLICATION_ID, 1..=VERSION) => (),
            _ => return Err(CatalogError::Corrupt),
        }
        migrate_catalog(&mut db)?;
        let work = storage::subdirectory(&storage, "work")?;
        let backups = storage::subdirectory(&storage, "backups")?;
        let intake = storage::subdirectory(&app, "media-intake")?;
        let cache = Cache::new(storage::subdirectory(&storage, "thumbnails")?, cache_limit);
        let mut catalog = Self {
            db,
            storage,
            work,
            backups,
            intake,
            cache,
            _writer: writer,
            synthetic_only: false,
            synthetic: None,
            metadata: Vec::new(),
            approved_analysis_job: None,
        };
        catalog.recover()?;
        Ok(catalog)
    }

    fn recover(&mut self) -> Result<()> {
        let recovery = self.db.transaction()?;
        recovery.execute(
            "UPDATE jobs SET state=6 WHERE state=1 OR (state=0 AND kind=2)",
            [],
        )?;
        recovery.execute(
            "DELETE FROM cache_pins WHERE job_id IN (SELECT id FROM jobs WHERE state NOT IN (0,1))",
            [],
        )?;
        recovery.execute("UPDATE sources SET available=0", [])?;
        recovery.commit()?;
        cache::recover_work(&self.work)?;
        self.cache.recover(&self.db)
    }

    /// The trusted Rust host and project crate share this transaction boundary.
    /// Project migrations own a separate project_* namespace in this database.
    pub fn project_transaction<T, E>(
        &mut self,
        operation: impl FnOnce(&Transaction<'_>) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E>
    where
        E: From<rusqlite::Error>,
    {
        let transaction = self.db.transaction()?;
        let output = operation(&transaction)?;
        transaction.commit()?;
        Ok(output)
    }

    pub fn register_source(
        &mut self,
        worker: &MediaWorker,
        kind: SourceKind,
        path: &Path,
    ) -> Result<SourceId> {
        if kind == SourceKind::NativeLocal {
            return self.register_native(worker, path, false, None);
        }
        let root = path_bytes(path);
        if root.is_empty() || root.len() > 65_534 {
            return Err(CatalogError::InvalidRequest);
        }
        let id = SourceId(windows::new_id()?);
        let declared = lexical(path);
        let transaction = self.db.transaction()?;
        transaction.execute(
            "INSERT INTO sources(id,kind,root) VALUES (?1,?2,?3)",
            params![id.0, code(kind), root],
        )?;
        {
            let mut query = transaction
                .prepare("SELECT id,root FROM sources WHERE kind=0 AND only_file IS NULL")?;
            let rows = query.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })?;
            for row in rows {
                let (known, root) = row?;
                if overlaps_lexically(&declared, &lexical(&windows::stored_path(&root)?)) {
                    transaction.execute("UPDATE sources SET available=0 WHERE id=?1", [known])?;
                }
            }
        }
        transaction.commit()?;
        Ok(id)
    }

    fn register_native(
        &mut self,
        worker: &MediaWorker,
        path: &Path,
        metadata_only: bool,
        proof: Option<&GeneratedLocalProof>,
    ) -> Result<SourceId> {
        let root = path_bytes(path);
        if root.is_empty() || root.len() > 65_534 {
            return Err(CatalogError::InvalidRequest);
        }
        self.verify_native_scope(path, metadata_only && proof.is_none())?;
        let (identity, ancestors) = self.identify(worker, &root)?;
        if let Some(proof) = proof {
            if proof.root != identity {
                return Err(CatalogError::Unavailable);
            }
            proof.scope.check_parent(&ancestors)?;
        }
        self.reject_overlap(&identity, &ancestors, "")?;
        let id = SourceId(windows::new_id()?);
        let transaction = self.db.transaction()?;
        transaction.execute(
            "INSERT INTO sources(id,kind,root,identity,available) VALUES (?1,0,?2,?3,?4)",
            params![id.0, root, &identity[..], !metadata_only],
        )?;
        record_ancestors(&transaction, &id, ancestors)?;
        if metadata_only {
            transaction.execute(
                "INSERT INTO metadata_only_sources(source_id) VALUES (?1)",
                [&id.0],
            )?;
        }
        transaction.commit()?;
        if metadata_only {
            let scope = proof.map_or_else(MetadataScope::personal, |proof| proof.scope.clone());
            self.metadata.push((id.clone(), identity, scope));
        }
        Ok(id)
    }

    pub(crate) fn register_metadata_source(
        &mut self,
        worker: &MediaWorker,
        path: &Path,
        proof: Option<&GeneratedLocalProof>,
    ) -> Result<SourceId> {
        let personal = self
            .metadata
            .iter()
            .all(|(_, _, scope)| scope.is_personal());
        if !self.synthetic_only
            || (proof.is_some() && !self.metadata.is_empty())
            || (proof.is_none() && (!personal || self.metadata.len() >= MAX_PERSONAL_SOURCES))
        {
            return Err(CatalogError::IneligibleSource);
        }
        if proof.is_none()
            && let Some(id) = self.reattach_personal(worker, path)?
        {
            return Ok(id);
        }
        self.register_native(worker, path, true, proof)
    }

    /// A folder the user removed earlier and now adds again keeps its ID, so
    /// its photos keep their analysis and project history.
    fn reattach_personal(&mut self, worker: &MediaWorker, path: &Path) -> Result<Option<SourceId>> {
        self.verify_native_scope(path, true)?;
        let (identity, _) = self.identify(worker, &path_bytes(path))?;
        let detached = self
            .db
            .query_row(
                "SELECT s.id FROM sources s JOIN detached_sources d ON d.source_id=s.id
                 JOIN metadata_only_sources m ON m.source_id=s.id
                 WHERE s.identity=?1 AND s.kind=0 AND s.only_file IS NULL",
                [&identity[..]],
                |row| row.get::<_, String>(0).map(SourceId),
            )
            .optional()?;
        let Some(id) = detached else {
            return Ok(None);
        };
        self.metadata
            .push((id.clone(), identity, MetadataScope::personal()));
        if let Err(error) = self.rebind_source(worker, &id, path) {
            self.metadata.retain(|(known, _, _)| *known != id);
            return Err(error);
        }
        Ok(Some(id))
    }

    /// Stop reading a personal folder. Nothing in the folder is touched and
    /// the catalog keeps its rows; adding the folder again reattaches it.
    pub(crate) fn detach_personal_source(&mut self, id: &SourceId) -> Result<()> {
        if !self.synthetic_only
            || !self
                .metadata
                .iter()
                .any(|(known, _, scope)| known == id && scope.is_personal())
        {
            return Err(CatalogError::IneligibleSource);
        }
        let busy: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE source_id=?1 AND state IN (0,1))",
            [&id.0],
            |row| row.get(0),
        )?;
        if busy {
            return Err(CatalogError::Busy);
        }
        let transaction = self.db.transaction()?;
        transaction.execute(
            "INSERT OR IGNORE INTO detached_sources(source_id) VALUES (?1)",
            [&id.0],
        )?;
        transaction.execute("UPDATE sources SET available=0 WHERE id=?1", [&id.0])?;
        transaction.commit()?;
        self.metadata.retain(|(known, _, _)| known != id);
        Ok(())
    }

    pub(crate) fn restore_personal_sources(&mut self) -> Result<Vec<SourceId>> {
        if !self.synthetic_only || !self.metadata.is_empty() {
            return Err(CatalogError::IneligibleSource);
        }
        let mut query = self.db.prepare(
            "SELECT s.id,s.identity FROM sources s JOIN metadata_only_sources m ON m.source_id=s.id
             WHERE s.kind=0 AND s.only_file IS NULL
                AND NOT EXISTS(SELECT 1 FROM detached_sources d WHERE d.source_id=s.id)
             ORDER BY m.registration_order LIMIT ?1",
        )?;
        let rows = query
            .query_map([MAX_PERSONAL_SOURCES as i64 + 1], |row| {
                Ok((SourceId(row.get(0)?), row.get::<_, Vec<u8>>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(query);
        if rows.len() > MAX_PERSONAL_SOURCES {
            return Err(CatalogError::Corrupt);
        }
        let mut sources = Vec::with_capacity(rows.len());
        for (source, identity) in rows {
            self.metadata.push((
                source.clone(),
                identity.try_into().map_err(|_| CatalogError::Corrupt)?,
                MetadataScope::personal(),
            ));
            sources.push(source);
        }
        Ok(sources)
    }

    pub(crate) fn restore_metadata_scope(
        &mut self,
        proof: &GeneratedLocalProof,
    ) -> Result<Option<SourceId>> {
        if !self.synthetic_only || !self.metadata.is_empty() {
            return Err(CatalogError::IneligibleSource);
        }
        let id = self
            .db
            .query_row(
                "SELECT s.id FROM sources s JOIN metadata_only_sources m ON m.source_id=s.id
             WHERE s.identity=?1 AND s.kind=0",
                [&proof.root[..]],
                |row| row.get::<_, String>(0).map(SourceId),
            )
            .optional()?;
        if let Some(id) = &id {
            self.metadata
                .push((id.clone(), proof.root, proof.scope.clone()));
        }
        Ok(id)
    }

    pub fn rebind_source(
        &mut self,
        worker: &MediaWorker,
        id: &SourceId,
        path: &Path,
    ) -> Result<()> {
        let previous = self.source_ref(id)?.ok_or(CatalogError::IneligibleSource)?;
        if previous.only_file.is_some() {
            return Err(CatalogError::IneligibleSource);
        }
        self.verify_native_scope(
            path,
            previous
                .metadata
                .as_ref()
                .is_some_and(MetadataScope::is_personal),
        )?;
        let root = path_bytes(path);
        let (identity, ancestors) = self.identify(worker, &root)?;
        if previous.identity != identity {
            return Err(CatalogError::Unavailable);
        }
        if let Some(scope) = previous.metadata {
            scope.check_parent(&ancestors)?;
        }
        self.reject_overlap(&identity, &ancestors, &id.0)?;
        let transaction = self.db.transaction()?;
        transaction.execute(
            "UPDATE sources SET root=?2,available=0 WHERE id=?1",
            params![id.0, root],
        )?;
        record_ancestors(&transaction, id, ancestors)?;
        // A re-added folder follows the active folders. A reconnect keeps its position.
        if transaction.execute("DELETE FROM detached_sources WHERE source_id=?1", [&id.0])? != 0 {
            transaction.execute(
                "UPDATE metadata_only_sources SET registration_order=(
                    SELECT max(registration_order)+1 FROM metadata_only_sources
                 ) WHERE source_id=?1",
                [&id.0],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// The trusted native dialog may open this empty local directory so the
    /// user can manually place an already materialized copy. The original
    /// provider path is neither opened nor returned here.
    pub fn prepare_local_copy(&self, provider: &SourceId) -> Result<PathBuf> {
        if self.source_ref(provider)?.is_some() {
            return Err(CatalogError::InvalidRequest);
        }
        let root = storage::subdirectory(&self.intake, &format!("copy-{}", windows::new_id()?))?;
        Ok(root.path)
    }

    /// Call after explicit user confirmation for the one file they copied.
    /// Other files in the chosen local intake directory remain out of scope.
    pub fn register_confirmed_copy(
        &mut self,
        worker: &MediaWorker,
        provider: &SourceId,
        file: &Path,
    ) -> Result<SourceId> {
        if self.source_ref(provider)?.is_some() || MediaFormat::for_path(file).is_none() {
            return Err(CatalogError::InvalidRequest);
        }
        let parent = file.parent().ok_or(CatalogError::InvalidRequest)?;
        if !parent
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix("copy-"))
            .is_some_and(storage::is_id)
        {
            return Err(CatalogError::IneligibleSource);
        }
        if parent.parent() != Some(self.intake.path.as_path()) {
            return Err(CatalogError::IneligibleSource);
        }
        let file = path_bytes(Path::new(
            file.file_name().ok_or(CatalogError::InvalidRequest)?,
        ));
        worker::relative_file(&file)?;
        let root = path_bytes(parent);
        let (identity, ancestors) = self.identify(worker, &root)?;
        if !self.is_intake_child(&ancestors) {
            return Err(CatalogError::IneligibleSource);
        }
        let id = SourceId(windows::new_id()?);
        let transaction = self.db.transaction()?;
        transaction.execute("INSERT INTO sources(id,kind,root,identity,only_file,materialized_from) VALUES (?1,0,?2,?3,?4,?5)",
            params![id.0,root,&identity[..],file,provider.0])?;
        record_ancestors(&transaction, &id, ancestors)?;
        transaction.commit()?;
        Ok(id)
    }

    fn is_intake_child(&self, ancestors: &[Identity]) -> bool {
        ancestors.len() >= 2 && ancestors[ancestors.len() - 2] == self.intake.id()
    }

    fn verify_provider_scope(&self, path: &Path) -> Result<()> {
        let proposed = lexical(path);
        let mut query = self
            .db
            .prepare_cached("SELECT root FROM sources WHERE kind<>0")?;
        for record in query.query_map([], |row| row.get::<_, Vec<u8>>(0))? {
            let declared = lexical(&windows::stored_path(&record?)?);
            if overlaps_lexically(&declared, &proposed) {
                return Err(CatalogError::IneligibleSource);
            }
        }
        Ok(())
    }

    fn verify_native_scope(&self, path: &Path, personal: bool) -> Result<()> {
        self.verify_provider_scope(path)?;
        if personal {
            let proposed = lexical(path);
            let local = lexical(&windows::local_app_data()?);
            let internal = proposed
                .strip_prefix(local.as_slice())
                .and_then(|rest| rest.first())
                .is_some_and(|name| {
                    name == "looment"
                        || name == "loomentdesktopscratch"
                        || name.starts_with("loomentcatalogsandbox-")
                        || name.starts_with("loomentdesktopdemo-")
                        || name.starts_with("loomentpersonaltestcatalog-")
                        || name.starts_with("loomentpersonaltestdesktop-")
                });
            let synchronized = looment_windows_privacy::SYNC_ROOTS
                .into_iter()
                .filter_map(std::env::var_os)
                .any(|root| overlaps_lexically(&lexical(Path::new(&root)), &proposed));
            if internal
                || synchronized
                || local.starts_with(&proposed)
                || !windows::fixed_drive(path)
            {
                return Err(CatalogError::IneligibleSource);
            }
        }
        Ok(())
    }

    fn identify(&self, worker: &MediaWorker, root: &[u8]) -> Result<(Identity, Vec<Identity>)> {
        let mut found = None;
        worker.run(
            &self.work.path,
            &Request::Identify(root.to_vec()),
            IDENTIFY_TIMEOUT,
            &|| false,
            |message| {
                let Response::Identified {
                    identity,
                    ancestors,
                } = message
                else {
                    return Err(CatalogError::WorkerFailed);
                };
                if found.is_some()
                    || ancestors.last() != Some(&identity)
                    || ancestors.len() > windows::MAX_DEPTH
                {
                    return Err(CatalogError::WorkerFailed);
                }
                found = Some((identity, ancestors));
                Ok(())
            },
        )?;
        found.ok_or(CatalogError::WorkerFailed)
    }

    fn reject_overlap(
        &self,
        identity: &Identity,
        ancestors: &[Identity],
        except: &str,
    ) -> Result<()> {
        // The application folder, including sibling caches and private jobs,
        // is never eligible as a source. Exclude its ancestors as well.
        let mut internal = self.storage.ancestors().collect::<Vec<_>>();
        internal.pop();
        if internal.last().is_some_and(|app| ancestors.contains(app)) || internal.contains(identity)
        {
            return Err(CatalogError::IneligibleSource);
        }
        let known_descendant: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM source_ancestors
            WHERE identity=?1 AND source_id<>?2
            AND source_id NOT IN (SELECT source_id FROM detached_sources))",
            params![&identity[..], except],
            |r| r.get(0),
        )?;
        if known_descendant {
            return Err(CatalogError::IneligibleSource);
        }
        let mut query = self.db.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM sources WHERE identity=?1 AND id<>?2
             AND id NOT IN (SELECT source_id FROM detached_sources))",
        )?;
        for ancestor in ancestors {
            if query.query_row(params![&ancestor[..], except], |r| r.get::<_, bool>(0))? {
                return Err(CatalogError::IneligibleSource);
            }
        }
        Ok(())
    }

    fn source_ref(&self, id: &SourceId) -> Result<Option<SourceRef>> {
        let row = self
            .db
            .query_row(
                "SELECT root,identity,only_file,
                        EXISTS(SELECT 1 FROM metadata_only_sources WHERE source_id=sources.id)
                 FROM sources WHERE id=?1",
                [&id.0],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, Option<Vec<u8>>>(1)?,
                        r.get::<_, Option<Vec<u8>>>(2)?,
                        r.get::<_, bool>(3)?,
                    ))
                },
            )
            .optional()?;
        let (root, identity, only_file, metadata_only) = row.ok_or(CatalogError::InvalidRequest)?;
        identity
            .map(|identity| {
                let (permits, metadata) = if metadata_only {
                    let scope = self
                        .metadata
                        .iter()
                        .find(|(approved, root, _)| approved == id && identity.as_slice() == root)
                        .map(|(_, _, scope)| scope.clone())
                        .ok_or(CatalogError::IneligibleSource)?;
                    (None, Some(scope))
                } else {
                    (self.source_permits(id)?, None)
                };
                if only_file.is_none() {
                    self.verify_native_scope(
                        &windows::stored_path(&root)?,
                        metadata.as_ref().is_some_and(MetadataScope::is_personal),
                    )?;
                }
                Ok(SourceRef {
                    root,
                    identity: identity.try_into().map_err(|_| CatalogError::Corrupt)?,
                    only_file,
                    permits,
                    metadata,
                })
            })
            .transpose()
    }

    pub fn sources_page(&self, after: Option<&SourceId>, limit: u32) -> Result<Vec<SourceRow>> {
        self.read_sources(after.map_or("", |id| &id.0), false, limit)
    }

    pub fn source_row(&self, id: &SourceId) -> Result<Option<SourceRow>> {
        Ok(self.read_sources(&id.0, true, 1)?.into_iter().next())
    }

    fn read_sources(&self, key: &str, exact: bool, limit: u32) -> Result<Vec<SourceRow>> {
        let filter = if exact { "s.id=?1" } else { "s.id>?1" };
        let mut query = self.db.prepare_cached(&format!(
            "SELECT s.id,s.kind,s.available,
             (SELECT count(*) FROM locations l WHERE l.source_id=s.id AND l.missing=0),
             (SELECT count(*) FROM locations l WHERE l.source_id=s.id AND l.missing=0 AND l.pending=1),
             (SELECT count(*) FROM locations l WHERE l.source_id=s.id AND l.missing=0 AND l.format NOT IN ({ANALYZED_FORMATS})),
             (SELECT count(*) FROM locations l WHERE l.source_id=s.id AND l.missing=0 AND l.format IN ({ANALYZED_FORMATS}) AND l.issue IS NOT NULL),
             EXISTS(SELECT 1 FROM locations l JOIN media m ON m.id=l.media_id
               JOIN features f ON f.revision_id=m.current_revision AND f.version=?3
               WHERE l.source_id=s.id AND l.verified=1 AND l.missing=0 AND l.issue IS NULL)
             FROM sources s WHERE {filter} ORDER BY s.id LIMIT ?2"
        ))?;
        let records = query.query_map(params![key, limit.min(PAGE), version_key()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, bool>(7)?,
            ))
        })?;
        records
            .map(|record| {
                let (
                    id,
                    kind,
                    available,
                    observed,
                    pending,
                    unsupported,
                    skipped,
                    has_analyzed_photos,
                ) = record?;
                let native = kind == 0;
                let (kind, guidance) = match kind {
                    0 => (
                        SourceKind::NativeLocal,
                        if available {
                            SourceGuidance::None
                        } else {
                            SourceGuidance::ReconnectLocalSource
                        },
                    ),
                    1 => (
                        SourceKind::DriveMirror,
                        SourceGuidance::PrepareLocalMirrorCopy,
                    ),
                    2 => (
                        SourceKind::DriveStream,
                        SourceGuidance::SaveSelectedFileOfflineThenCopyLocally,
                    ),
                    3 => (
                        SourceKind::UnverifiedProvider,
                        SourceGuidance::VerifyProviderBeforeReading,
                    ),
                    _ => return Err(CatalogError::Corrupt),
                };
                Ok(SourceRow {
                    id: SourceId(id),
                    kind,
                    available,
                    guidance,
                    has_analyzed_photos,
                    observed: observed as u64,
                    pending: pending as u64,
                    unsupported: native.then_some(unsupported as u64),
                    skipped: native.then_some(skipped as u64),
                })
            })
            .collect()
    }

    pub fn queue_scan(&mut self, source: &SourceId, verify_all: bool) -> Result<JobId> {
        self.queue(Some(source), 0, verify_all, 0)
    }

    pub fn queue_analysis(&mut self, source: &SourceId, limit: u32) -> Result<JobId> {
        if limit == 0 || limit > MAX_ANALYSIS_BATCH {
            return Err(CatalogError::InvalidRequest);
        }
        if self.metadata_only(source)? {
            return Err(CatalogError::IneligibleSource);
        }
        self.queue(Some(source), 1, false, limit)
    }

    fn external_scan_generation(&self, source: &SourceId) -> Result<i64> {
        self.db.query_row(
            "SELECT generation FROM sources WHERE id=?1 AND available=1 AND completed>0 AND generation=completed",
            [&source.0], |row| row.get(0),
        ).optional()?.ok_or(CatalogError::Unavailable)
    }

    fn preview_source(&self, approval: &LocalAnalysisApproval) -> Result<SourceRef> {
        if self.external_scan_generation(&approval.source)? != approval.generation {
            return Err(CatalogError::InvalidConfirmation);
        }
        self.source_ref(&approval.source)?
            .filter(|source| source.metadata.is_some())
            .ok_or(CatalogError::IneligibleSource)
    }

    /// Freeze the membership/order before the first approved analysis batch
    /// starts removing pending rows. No image data or paths leave the catalog.
    pub fn analysis_preview_locations(
        &self,
        approval: &LocalAnalysisApproval,
    ) -> Result<Vec<LocationId>> {
        self.preview_source(approval)?;
        let mut query = self.db.prepare_cached(
            "SELECT id FROM locations WHERE source_id=?1 AND missing=0 AND pending=1 ORDER BY id LIMIT ?2"
        )?;
        let ids = query
            .query_map(params![approval.source.0, approval.count + 1], |row| {
                Ok(LocationId(row.get(0)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if ids.len() != approval.count as usize {
            return Err(CatalogError::InvalidConfirmation);
        }
        Ok(ids)
    }

    /// Send only the requested visible tiles. Finished entries use their
    /// catalog image. One short-lived worker handles the pending HEIC entries
    /// of this page without retaining decoded images or writing a new cache.
    pub fn analysis_preview_page(
        &mut self,
        worker: &MediaWorker,
        approval: &LocalAnalysisApproval,
        locations: &[LocationId],
        cancelled: impl Fn() -> bool,
        mut receive: impl FnMut(LocationId, Vec<u8>),
    ) -> Result<()> {
        if locations.len() > ANALYSIS_PREVIEW_PAGE {
            return Err(CatalogError::InvalidRequest);
        }
        let source = self.preview_source(approval)?;
        let scope = source
            .metadata
            .as_ref()
            .ok_or(CatalogError::IneligibleSource)?;
        let mut observations = Vec::new();
        let mut pending_ids = Vec::new();
        for &id in locations {
            if cancelled() {
                return Err(CatalogError::Cancelled);
            }
            let row = self.db.query_row(
                "SELECT l.relative,l.identity,l.byte_size,l.mtime,l.format,l.pending,r.id,g.sha256
                 FROM locations l
                 LEFT JOIN media m ON m.id=l.media_id AND l.verified=1 AND l.pending=0 AND l.issue IS NULL
                 LEFT JOIN revisions r ON r.id=m.current_revision
                 LEFT JOIN content_groups g ON g.id=r.group_id
                 WHERE l.id=?1 AND l.source_id=?2 AND l.missing=0",
                params![id.0, approval.source.0],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get::<_, Vec<u8>>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, bool>(5)?,
                        r.get::<_, Option<i64>>(6)?,
                        r.get::<_, Option<Vec<u8>>>(7)?,
                    ))
                },
            ).optional()?;
            let Some((relative, identity, bytes, mtime, format, pending, revision, digest)) = row
            else {
                continue;
            };
            if let (Some(revision), Some(digest)) = (revision, digest) {
                let allowed = scope.is_personal()
                    || scope
                        .file(&identity, bytes as u64)
                        .and_then(|file| file.sha256)
                        .is_some_and(|hash| hash.as_slice() == digest);
                if allowed
                    && let Some(png) = self.thumbnail(RevisionId(revision))?
                    && let Ok(tile) = looment_images::catalog_list_preview(&png)
                {
                    receive(id, tile);
                }
            } else if pending
                && format == MediaFormat::Heic.code()
                && bytes >= 0
                && bytes as u64 <= looment_images::MAX_EARLY_FILE_BYTES
            {
                pending_ids.push(id);
                observations.push(Observation {
                    relative,
                    identity: identity.try_into().map_err(|_| CatalogError::Corrupt)?,
                    bytes,
                    mtime,
                    format: MediaFormat::Heic,
                });
            }
        }
        if observations.is_empty() {
            return Ok(());
        }
        let work = Work::create(&self.work)?;
        let mut last = None;
        worker.run(
            work.path(),
            &Request::EmbeddedPreviews(source, observations),
            Duration::from_secs(10),
            &cancelled,
            |response| {
                let Response::EmbeddedPreview { index, png } = response else {
                    return Err(CatalogError::WorkerFailed);
                };
                if index >= pending_ids.len()
                    || last.is_some_and(|previous| previous >= index)
                    || !png.starts_with(b"\x89PNG\r\n\x1a\n")
                    || png.len() > looment_images::MAX_EARLY_PNG_BYTES
                {
                    return Err(CatalogError::WorkerFailed);
                }
                last = Some(index);
                receive(pending_ids[index], png);
                Ok(())
            },
        )
    }

    pub(crate) fn prepare_external_analysis(
        &self,
        source: &SourceId,
    ) -> Result<LocalAnalysisApproval> {
        let scope = self
            .source_ref(source)?
            .and_then(|reference| reference.metadata)
            .ok_or(CatalogError::IneligibleSource)?;
        let generation = self.external_scan_generation(source)?;
        if scope.is_personal() {
            // Revisions of vanished files remain in history and do not consume
            // this limit. Current files count even if already analyzed.
            let present: u32 = self.db.query_row(
                &format!(
                    "SELECT count(*) FROM (SELECT 1 FROM locations
                    WHERE source_id=?1 AND missing=0 AND format IN ({ANALYZED_FORMATS}) LIMIT ?2)"
                ),
                params![source.0, MAX_PERSONAL_ITEMS + 1],
                |row| row.get(0),
            )?;
            if present > MAX_PERSONAL_ITEMS {
                return Err(CatalogError::InvalidRequest);
            }
        }
        let limit = if scope.is_personal() {
            MAX_PERSONAL_ITEMS
        } else {
            512
        };
        let mut query = self.db.prepare(
            "SELECT identity,byte_size FROM locations WHERE source_id=?1 AND missing=0 AND pending=1 LIMIT ?2",
        )?;
        let mut rows = query.query(params![source.0, limit + 1])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            let identity: Vec<u8> = row.get(0)?;
            let bytes: i64 = row.get(1)?;
            if bytes < 0
                || !scope.is_personal()
                    && scope
                        .file(&identity, bytes as u64)
                        .and_then(|file| file.sha256)
                        .is_none()
            {
                return Err(CatalogError::IneligibleSource);
            }
            count += 1;
        }
        if !(1..=limit).contains(&count) {
            return Err(CatalogError::InvalidRequest);
        }
        Ok(LocalAnalysisApproval {
            source: source.clone(),
            generation,
            count,
        })
    }

    /// Internal batches for an already confirmed metadata generation.
    pub fn queue_approved_analysis(
        &mut self,
        approval: &LocalAnalysisApproval,
        limit: u32,
    ) -> Result<JobId> {
        if !(1..=MAX_ANALYSIS_BATCH).contains(&limit)
            || self.external_scan_generation(&approval.source)? != approval.generation
            || !self.metadata_only(&approval.source)?
        {
            return Err(CatalogError::InvalidConfirmation);
        }
        if self.approved_analysis_job.is_some() {
            return Err(CatalogError::Busy);
        }
        let job = self.queue(Some(&approval.source), 1, false, limit)?;
        self.approved_analysis_job = Some(job);
        Ok(job)
    }

    fn metadata_only(&self, source: &SourceId) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata_only_sources WHERE source_id=?1)",
            [&source.0],
            |row| row.get(0),
        )?)
    }

    pub fn begin_cache_lease(&mut self) -> Result<JobId> {
        self.queue(None, 2, false, 0)
    }

    fn queue(
        &mut self,
        source: Option<&SourceId>,
        kind: i64,
        verify: bool,
        limit: u32,
    ) -> Result<JobId> {
        let in_flight: i64 =
            self.db
                .query_row("SELECT count(*) FROM jobs WHERE state IN (0,1)", [], |r| {
                    r.get(0)
                })?;
        if in_flight >= MAX_QUEUED {
            return Err(CatalogError::Busy);
        }
        if let Some(source) = source {
            self.source_ref(source)?;
            let exists: bool = self.db.query_row("SELECT EXISTS(SELECT 1 FROM jobs WHERE source_id=?1 AND kind=?2 AND state IN (0,1))",
                params![source.0, kind], |r| r.get(0))?;
            if exists {
                return Err(CatalogError::Busy);
            }
        }
        let id = self.db.query_row(
            "INSERT INTO jobs(source_id,kind,verify,batch_limit) VALUES (?1,?2,?3,?4) RETURNING id",
            params![source.map(|source| &source.0), kind, verify, limit],
            |r| r.get(0),
        )?;
        Ok(JobId(id))
    }

    pub fn cancel_queued(&mut self, id: JobId) -> Result<bool> {
        let changed = self.finish_if(id, 4, "state=0")?;
        if changed && self.approved_analysis_job == Some(id) {
            self.approved_analysis_job = None;
        }
        Ok(changed)
    }

    pub fn release_cache_lease(&mut self, id: JobId) -> Result<bool> {
        self.finish_if(id, 2, "kind=2 AND state=0")
    }

    fn finish_if(&mut self, id: JobId, state: i64, condition: &'static str) -> Result<bool> {
        let transaction = self.db.transaction()?;
        let changed = transaction.execute(
            &format!("UPDATE jobs SET state=?2 WHERE id=?1 AND {condition}"),
            params![id.0, state],
        )?;
        if changed == 1 {
            transaction.execute("DELETE FROM cache_pins WHERE job_id=?1", [id.0])?;
        }
        transaction.commit()?;
        Ok(changed == 1)
    }

    pub fn job(&self, id: JobId) -> Result<Option<JobRow>> {
        job_row(&self.db, id)
    }

    pub fn progress_reader(&self) -> Result<ProgressReader> {
        let path = self.storage.path.join("looment-catalog.sqlite");
        storage::verify_database_files(&path)?;
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_millis(100))?;
        Ok(ProgressReader { db })
    }

    /// Called on the host's background catalog owner, never the UI thread.
    /// The cancellation function can inspect an atomic flag set by the UI.
    pub fn run_next(
        &mut self,
        worker: &MediaWorker,
        timeout: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<JobRow>> {
        self.run_next_reporting(worker, timeout, cancelled, |_| ())
    }

    /// `run_next` that also reports, after each item an analysis job finishes,
    /// how many items it has finished so far. A batch can take minutes, so
    /// callers use this to show steady progress instead of one step per batch.
    pub fn run_next_reporting(
        &mut self,
        worker: &MediaWorker,
        timeout: Duration,
        cancelled: impl Fn() -> bool,
        mut processed: impl FnMut(u64),
    ) -> Result<Option<JobRow>> {
        let queued = self.db.query_row("SELECT id,source_id,kind,verify,batch_limit FROM jobs WHERE state=0 AND kind<>2 ORDER BY id LIMIT 1", [],
            |r| Ok((JobId(r.get(0)?), SourceId(r.get(1)?), r.get::<_, i64>(2)?, r.get::<_, bool>(3)?, r.get::<_, u32>(4)?))).optional()?;
        let Some((job, source, kind, verify, limit)) = queued else {
            return Ok(None);
        };
        self.db
            .execute("UPDATE jobs SET state=1 WHERE id=?1", [job.0])?;
        let approved = self.approved_analysis_job == Some(job);
        if approved {
            self.approved_analysis_job = None;
        }
        let outcome = match self.source_ref(&source) {
            Ok(Some(root)) if kind == 0 => {
                self.run_scan(worker, &source, root, job, verify, timeout, &cancelled)
            }
            Ok(Some(root)) if root.metadata.is_none() || approved => self.run_analysis(
                worker,
                &source,
                &root,
                job,
                limit,
                timeout,
                &cancelled,
                &mut processed,
            ),
            Ok(_) => Err(CatalogError::IneligibleSource),
            Err(error) => Err(error),
        };
        let state = match outcome {
            Ok(()) => 2,
            Err(CatalogError::Unavailable | CatalogError::IneligibleSource) => 3,
            Err(CatalogError::Cancelled) => 4,
            Err(CatalogError::TimedOut | CatalogError::Busy) => 6,
            Err(_) => 5,
        };
        let transaction = self.db.transaction()?;
        if state == 3 || (kind == 0 && matches!(state, 4..=6)) {
            transaction.execute("UPDATE sources SET available=0 WHERE id=?1", [&source.0])?;
        }
        transaction.execute(
            "UPDATE jobs SET state=?2 WHERE id=?1",
            params![job.0, state],
        )?;
        if state != 0 {
            transaction.execute("DELETE FROM cache_pins WHERE job_id=?1", [job.0])?;
        }
        transaction.commit()?;
        self.job(job)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_scan(
        &mut self,
        worker: &MediaWorker,
        source: &SourceId,
        root: SourceRef,
        job: JobId,
        verify: bool,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let generation: i64 = self.db.query_row(
            "UPDATE sources SET generation=generation+1 WHERE id=?1 RETURNING generation",
            [&source.0],
            |r| r.get(0),
        )?;
        self.db.execute(
            "INSERT INTO scan_runs(job_id,source_id,generation) VALUES (?1,?2,?3)",
            params![job.0, source.0, generation],
        )?;
        let mut observed = Vec::with_capacity(BATCH);
        let mut blocked = false;
        worker.run(
            &self.work.path,
            &Request::Scan(root),
            timeout,
            cancelled,
            |record| {
                match record {
                    Response::Seen(item) => {
                        worker::relative_file(&item.relative)?;
                        observed.push(item);
                        if observed.len() >= BATCH {
                            write_observations(
                                &mut self.db,
                                source,
                                job,
                                generation,
                                verify,
                                &mut observed,
                            )?;
                        }
                    }
                    Response::Blocked => blocked = true,
                    Response::Progress => (),
                    _ => return Err(CatalogError::WorkerFailed),
                }
                Ok(())
            },
        )?;
        write_observations(&mut self.db, source, job, generation, verify, &mut observed)?;
        if cancelled() {
            return Err(CatalogError::Cancelled);
        }
        if blocked {
            return Err(CatalogError::IneligibleSource);
        }
        let transaction = self.db.transaction()?;
        let missing = transaction.execute("UPDATE locations SET missing=1,verified=0 WHERE source_id=?1 AND seen<?2 AND missing=0",
            params![source.0,generation])?;
        transaction.execute("UPDATE scan_runs SET completed=1 WHERE job_id=?1", [job.0])?;
        transaction.execute(
            "UPDATE sources SET available=1,completed=?2 WHERE id=?1",
            params![source.0, generation],
        )?;
        transaction.execute(
            "UPDATE jobs SET missing=?2,state=2 WHERE id=?1",
            params![job.0, missing as i64],
        )?;
        transaction.commit()?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn run_analysis(
        &mut self,
        worker: &MediaWorker,
        id: &SourceId,
        root: &SourceRef,
        job: JobId,
        limit: u32,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
        processed: &mut dyn FnMut(u64),
    ) -> Result<()> {
        let available: bool =
            self.db
                .query_row("SELECT available FROM sources WHERE id=?1", [&id.0], |r| {
                    r.get(0)
                })?;
        if !available {
            return Err(CatalogError::Unavailable);
        }
        let pending = self.pending_batch(id, limit)?;
        let mut done = 0;
        let mut single_until = 0;
        while done < pending.len() {
            if cancelled() {
                return Err(CatalogError::Cancelled);
            }
            let remaining = &pending[done..];
            if remaining[0].over_limit() {
                self.skip_pending(job, &remaining[0], MediaIssue::EncodedLimit)?;
                done += 1;
                processed(done as u64);
                continue;
            }
            if let Some((revision, digest)) = remaining[0].cached {
                let item = &remaining[0];
                let finished = match self.reuse_cached(
                    worker, root, job, item, revision, digest, timeout, cancelled,
                ) {
                    Ok(reused) => reused,
                    Err(CatalogError::ContentChanged) if root.metadata.is_some() => {
                        self.skip_pending(job, item, MediaIssue::SourceChanged)?;
                        true
                    }
                    Err(error) => return Err(error),
                };
                if finished {
                    done += 1;
                    processed(done as u64);
                    continue;
                }
            }
            // Leave the next reusable item for its own content verification.
            let count = 1 + remaining[1..]
                .iter()
                .take_while(|item| item.cached.is_none())
                .count();
            let remaining = &remaining[..count];
            let (width, parallel) = if done < single_until
                || remaining[0].observation.format == MediaFormat::Video
                || remaining[0].over_limit()
            {
                (1, false)
            } else if remaining[0].observation.can_batch_photo() {
                let width = remaining
                    .iter()
                    .take(worker::PHOTO_BATCH_LIMIT)
                    .take_while(|item| item.observation.can_batch_photo())
                    .count()
                    .max(1);
                (width, width >= 2 && worker::can_pair_photos())
            } else {
                let parallel = remaining.len() >= 2
                    && remaining[..2].iter().all(|item| {
                        item.observation.format != MediaFormat::Video && !item.over_limit()
                    })
                    && worker::can_pair_photos();
                (if parallel { 2 } else { 1 }, parallel)
            };
            let slice = &remaining[..width];
            let mut batch_sizes = std::collections::HashMap::<i64, usize>::with_capacity(width);
            for item in slice {
                *batch_sizes.entry(item.observation.bytes).or_insert(0) += 1;
            }
            let mut has_same_size = self.db.prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM content_groups WHERE byte_length=?1)",
            )?;
            let tasks = slice
                .iter()
                .map(|item| {
                    let keep_snapshot = item.observation.format == MediaFormat::Video
                        || batch_sizes[&item.observation.bytes] > 1
                        || has_same_size
                            .query_row([item.observation.bytes], |r| r.get::<_, bool>(0))?;
                    Ok((&item.observation, Work::create(&self.work)?, keep_snapshot))
                })
                .collect::<Result<Vec<_>>>()?;
            drop(has_same_size);
            let start = done;
            let outcome = worker.analyze_items(
                root,
                &tasks,
                parallel,
                timeout,
                cancelled,
                |index, outcome| {
                    let item = &remaining[index];
                    if cancelled() {
                        return Err(CatalogError::Cancelled);
                    }
                    match outcome {
                        Err(CatalogError::ContentChanged) if root.metadata.is_some() => {
                            self.skip_pending(job, item, MediaIssue::SourceChanged)?;
                        }
                        result => self.finish_pending(
                            worker,
                            id,
                            job,
                            item,
                            &tasks[index].1,
                            &result?,
                            timeout,
                            cancelled,
                        )?,
                    }
                    done += 1;
                    processed(done as u64);
                    Ok(())
                },
            );
            if width > 1
                && done == start
                && matches!(
                    outcome,
                    Err(CatalogError::WorkerFailed | CatalogError::InvalidRequest)
                )
            {
                // A combined request can exceed the IPC frame limit, or a codec
                // can terminate its job. Retry the group once with a fresh job
                // and fresh private scratch directory for each observation.
                single_until = start + width;
                continue;
            }
            outcome?;
        }
        Ok(())
    }

    fn skip_pending(&mut self, job: JobId, item: &Pending, issue: MediaIssue) -> Result<()> {
        let transaction = self.db.transaction()?;
        transaction.execute(
            "UPDATE locations SET pending=0,verified=0,issue=?2 WHERE id=?1",
            params![item.id, issue.code()],
        )?;
        transaction.execute("UPDATE jobs SET processed=processed+1 WHERE id=?1", [job.0])?;
        transaction.commit()?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn reuse_cached(
        &mut self,
        worker: &MediaWorker,
        root: &SourceRef,
        job: JobId,
        item: &Pending,
        revision: RevisionId,
        digest: [u8; 32],
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<bool> {
        let work = Work::create(&self.work)?;
        let request = Request::VerifyCached(root.clone(), item.observation.clone(), digest);
        let mut equal = None;
        worker.run(
            work.path(),
            &request,
            timeout,
            cancelled,
            |reply| match reply {
                Response::Equal(value) if equal.replace(value).is_none() => Ok(()),
                _ => Err(CatalogError::WorkerFailed),
            },
        )?;
        if cancelled() {
            return Err(CatalogError::Cancelled);
        }
        if !equal.ok_or(CatalogError::WorkerFailed)? {
            return Ok(false);
        }
        let tx = self.db.transaction()?;
        let reusable = self.cache.read_in(&tx, revision, &version_key())?.is_some();
        if reusable {
            tx.execute(
                "UPDATE locations SET pending=0,verified=1,issue=NULL WHERE id=?1",
                [item.id],
            )?;
            tx.execute("UPDATE jobs SET processed=processed+1 WHERE id=?1", [job.0])?;
        }
        // read_in also discards a missing or corrupt thumbnail so that a
        // normal decode can publish its replacement.
        tx.commit()?;
        Ok(reusable)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_pending(
        &mut self,
        worker: &MediaWorker,
        id: &SourceId,
        job: JobId,
        item: &Pending,
        work: &Work,
        analysis: &Analysis,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let existing_media = match item.media {
            Some(media) => Some(media),
            None => self.rename_candidate(id, item, &analysis.digest)?,
        };
        let prior = existing_media
            .map(|media| self.current_content(media))
            .transpose()?
            .flatten();
        let identical = prior.as_ref().is_some_and(|(digest, bytes, _, _)| {
            *digest == analysis.digest && *bytes == item.observation.bytes
        });
        let group = if identical {
            prior.as_ref().map(|(_, _, group, _)| *group)
        } else {
            self.match_content(
                worker,
                work.path(),
                id,
                item,
                &analysis.digest,
                timeout,
                cancelled,
            )?
        };
        if cancelled() {
            return Err(CatalogError::Cancelled);
        }
        self.publish_analysis(id, job, item, existing_media, prior, group, analysis, work)
    }

    fn pending_batch(&self, id: &SourceId, limit: u32) -> Result<Vec<Pending>> {
        let mut query = self.db.prepare_cached(
            "SELECT l.id,l.media_id,l.relative,l.identity,l.byte_size,l.mtime,l.format,r.id,
                CASE WHEN g.byte_length=l.byte_size AND r.decoded_format=l.format
                    AND EXISTS(SELECT 1 FROM features WHERE revision_id=r.id AND version=?3)
                    AND EXISTS(SELECT 1 FROM cache WHERE revision_id=r.id AND version=?3)
                THEN g.sha256 END
            FROM locations l LEFT JOIN media m ON m.id=l.media_id
            LEFT JOIN revisions r ON r.id=m.current_revision
            LEFT JOIN content_groups g ON g.id=r.group_id
            WHERE l.source_id=?1 AND l.missing=0 AND l.pending=1 ORDER BY l.id LIMIT ?2",
        )?;
        let rows = query.query_map(params![id.0, limit, version_key()], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get(2)?,
                r.get::<_, Vec<u8>>(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<i64>>(7)?,
                r.get::<_, Option<[u8; 32]>>(8)?,
            ))
        })?;
        rows.map(|row| {
            let (id, media, relative, identity, bytes, mtime, format, revision, digest) = row?;
            Ok(Pending {
                id,
                media: media.map(MediaId),
                cached: revision.map(RevisionId).zip(digest),
                observation: Observation {
                    relative,
                    identity: identity.try_into().map_err(|_| CatalogError::Corrupt)?,
                    bytes,
                    mtime,
                    format: MediaFormat::from_code(&format)?,
                },
            })
        })
        .collect()
    }

    fn rename_candidate(
        &self,
        source: &SourceId,
        item: &Pending,
        digest: &[u8; 32],
    ) -> Result<Option<MediaId>> {
        let mut query = self.db.prepare_cached("SELECT l.media_id FROM locations l JOIN media m ON m.id=l.media_id
            JOIN revisions r ON r.id=m.current_revision JOIN content_groups g ON g.id=r.group_id
            WHERE l.source_id=?1 AND l.identity=?2 AND l.missing=1 AND g.sha256=?3 AND g.byte_length=?4 AND l.mtime=?5
            AND (SELECT count(*) FROM locations WHERE source_id=?1 AND identity=?2 AND missing=0)=1 LIMIT 2")?;
        let matches = query
            .query_map(
                params![
                    source.0,
                    &item.observation.identity[..],
                    &digest[..],
                    item.observation.bytes,
                    item.observation.mtime
                ],
                |r| r.get::<_, i64>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((matches.len() == 1).then(|| MediaId(matches[0])))
    }

    fn current_content(&self, media: MediaId) -> Result<Option<PriorContent>> {
        let row = self.db.query_row("SELECT g.sha256,g.byte_length,g.id,r.id FROM media m JOIN revisions r ON r.id=m.current_revision
            JOIN content_groups g ON g.id=r.group_id WHERE m.id=?1", [media.0],
            |r| Ok((r.get::<_, Vec<u8>>(0)?,r.get(1)?,r.get(2)?,RevisionId(r.get(3)?)))).optional()?;
        row.map(|(digest, bytes, group, rev)| {
            Ok((
                digest.try_into().map_err(|_| CatalogError::Corrupt)?,
                bytes,
                group,
                rev,
            ))
        })
        .transpose()
    }

    #[allow(clippy::too_many_arguments)]
    fn match_content(
        &self,
        worker: &MediaWorker,
        work: &Path,
        origin: &SourceId,
        item: &Pending,
        digest: &[u8; 32],
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<i64>> {
        let mut candidates = self.db.prepare_cached("SELECT id FROM content_groups WHERE byte_length=?1 AND sha256=?2 ORDER BY byte_variant LIMIT 64")?;
        let groups = candidates.query_map(params![item.observation.bytes, &digest[..]], |r| {
            r.get::<_, i64>(0)
        })?;
        for group in groups {
            let group = group?;
            let witness = self.db.query_row("SELECT l.relative,l.identity,l.byte_size,l.mtime,l.format,s.id FROM revisions r
                JOIN media m ON m.current_revision=r.id JOIN locations l ON l.media_id=m.id JOIN sources s ON s.id=l.source_id
                WHERE r.group_id=?1 AND s.available=1 AND l.missing=0 AND l.verified=1 AND l.id<>?2
                  AND (s.id=?3 OR NOT EXISTS(SELECT 1 FROM metadata_only_sources WHERE source_id=s.id))
                ORDER BY (s.id=?3) DESC LIMIT 1", params![group,item.id,origin.0],
                |r| Ok((r.get(0)?,r.get::<_, Vec<u8>>(1)?,r.get(2)?,r.get(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?))).optional()?;
            let Some((relative, identity, bytes, mtime, format, witness_source)) = witness else {
                continue;
            };
            let source = match self.source_ref(&SourceId(witness_source)) {
                Ok(Some(source)) => source,
                Ok(None) | Err(CatalogError::IneligibleSource) => continue,
                Err(error) => return Err(error),
            };
            let item = Observation {
                relative,
                identity: identity.try_into().map_err(|_| CatalogError::Corrupt)?,
                bytes,
                mtime,
                format: MediaFormat::from_code(&format)?,
            };
            let mut equal = None;
            match worker.run(
                work,
                &Request::Compare(source, item),
                timeout,
                cancelled,
                |reply| {
                    let Response::Equal(value) = reply else {
                        return Err(CatalogError::WorkerFailed);
                    };
                    if equal.replace(value).is_some() {
                        return Err(CatalogError::WorkerFailed);
                    }
                    Ok(())
                },
            ) {
                Ok(()) if equal == Some(true) => return Ok(Some(group)),
                Ok(()) if equal == Some(false) => (),
                Err(CatalogError::Unavailable | CatalogError::ContentChanged) => (),
                Err(error) => return Err(error),
                Ok(()) => return Err(CatalogError::WorkerFailed),
            }
        }
        Ok(None)
    }

    #[allow(clippy::too_many_arguments)]
    fn publish_analysis(
        &mut self,
        source: &SourceId,
        job: JobId,
        item: &Pending,
        media: Option<MediaId>,
        prior: Option<PriorContent>,
        group: Option<i64>,
        result: &Analysis,
        work: &Work,
    ) -> Result<()> {
        let transaction = self.db.transaction()?;
        let media = match media {
            Some(media) => media,
            None => MediaId(transaction.query_row(
                "INSERT INTO media DEFAULT VALUES RETURNING id",
                [],
                |r| r.get(0),
            )?),
        };
        let group = match group {
            Some(group) => group,
            None => transaction.query_row("INSERT INTO content_groups(byte_length,sha256,byte_variant)
                SELECT ?1,?2,coalesce(max(byte_variant),-1)+1 FROM content_groups WHERE byte_length=?1 AND sha256=?2 RETURNING id",
                params![item.observation.bytes,&result.digest[..]], |r| r.get(0))?,
        };
        let revision = if let Some((_, _, previous_group, previous_rev)) = prior
            && group == previous_group
        {
            previous_rev
        } else {
            let capture = result
                .capture
                .map(|capture| serde_json::to_string(&capture))
                .transpose()
                .map_err(|_| CatalogError::Corrupt)?;
            let details = serde_json::to_string(&result.capture_details)
                .map_err(|_| CatalogError::Corrupt)?;
            let revision = transaction.query_row("INSERT INTO revisions(media_id,group_id,capture,capture_details,decoded_format,analysis_ok)
                VALUES (?1,?2,?3,?4,?5,?6) RETURNING id",
                params![media.0,group,capture,details,result.format.map(MediaFormat::code),result.features.is_some()], |r| r.get(0))?;
            transaction.execute(
                "UPDATE media SET current_revision=?2 WHERE id=?1",
                params![media.0, revision],
            )?;
            RevisionId(revision)
        };
        if item.media.is_none() {
            transaction.execute(
                "DELETE FROM locations WHERE source_id=?1 AND media_id=?2 AND missing=1",
                params![source.0, media.0],
            )?;
        }
        transaction.execute(
            "UPDATE locations SET media_id=?2,pending=0,verified=1,issue=?3 WHERE id=?1",
            params![item.id, media.0, result.issue.map(MediaIssue::code)],
        )?;
        if let Some((lat_e4, lon_e4)) = result.gps_e4
            && (-900_000..=900_000).contains(&lat_e4)
            && (-1_800_000..=1_800_000).contains(&lon_e4)
        {
            transaction.execute(
                "INSERT OR REPLACE INTO revision_places(revision_id,lat_e4,lon_e4) VALUES (?1,?2,?3)",
                params![revision.0, lat_e4, lon_e4],
            )?;
        }
        if let Some(features) = &result.features {
            let encoded = serde_json::to_string(features).map_err(|_| CatalogError::Corrupt)?;
            transaction.execute(
                "INSERT OR IGNORE INTO features(revision_id,version,data) VALUES (?1,?2,?3)",
                params![revision.0, version_key(), encoded],
            )?;
        }
        // The cache entry (including its LRU tick), features and progress become
        // visible together with a single durable SQLite commit per item.
        if result.thumbnail_bytes != 0 {
            self.cache.publish(
                &transaction,
                revision,
                &version_key(),
                work,
                result.thumbnail_bytes,
            )?;
        }
        transaction.execute("UPDATE jobs SET processed=processed+1 WHERE id=?1", [job.0])?;
        transaction.commit()?;
        Ok(())
    }

    pub fn media_page(&self, after: Option<MediaId>, limit: u32) -> Result<Vec<MediaRow>> {
        self.read_media_page(None, after, limit)
    }

    pub fn source_media_page(
        &self,
        source: &SourceId,
        after: Option<MediaId>,
        limit: u32,
    ) -> Result<Vec<MediaRow>> {
        self.read_media_page(Some(source), after, limit)
    }

    fn read_media_page(
        &self,
        source: Option<&SourceId>,
        after: Option<MediaId>,
        limit: u32,
    ) -> Result<Vec<MediaRow>> {
        let keyset = if source.is_some() {
            "WHERE l.source_id=?4 AND l.media_id>?1 AND m.current_revision IS NOT NULL ORDER BY l.media_id LIMIT ?2"
        } else {
            "WHERE l.media_id>?1 AND ?4 IS NULL ORDER BY l.media_id LIMIT ?2"
        };
        let sql = format!("SELECT m.id,m.current_revision,
            (s.available=1 AND l.verified=1 AND l.missing=0 AND l.issue IS NULL AND f.revision_id IS NOT NULL), l.pending,
            EXISTS(SELECT 1 FROM cache WHERE revision_id=m.current_revision AND version=?3),
            coalesce(CASE WHEN l.verified=1 THEN r.decoded_format END,l.format),l.issue,
            CASE WHEN l.verified=1 THEN r.capture_details END,l.mtime
            FROM media m JOIN locations l ON l.media_id=m.id JOIN sources s ON s.id=l.source_id
            LEFT JOIN revisions r ON r.id=m.current_revision
            LEFT JOIN features f ON f.revision_id=m.current_revision AND f.version=?3 {keyset}");
        let mut query = self.db.prepare_cached(&sql)?;
        let rows = query.query_map(
            params![
                after.map_or(0, |id| id.0),
                limit.min(PAGE),
                version_key(),
                source.map(|source| &source.0)
            ],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            },
        )?;
        rows.map(|row| {
            let (media, revision, available, pending, thumbnail, format, issue, details, mtime) =
                row?;
            Ok(MediaRow {
                media_id: MediaId(media),
                revision_id: revision.map(RevisionId),
                available,
                pending_analysis: pending,
                has_thumbnail: thumbnail,
                format: MediaFormat::from_code(&format)?,
                reason: read_issue(issue.as_deref())?,
                capture: read_capture(details, mtime)?,
            })
        })
        .collect()
    }

    /// Metadata-only and skipped locations have no invented asset or revision key.
    pub fn source_entries_page(
        &self,
        source: &SourceId,
        after: Option<LocationId>,
        limit: u32,
    ) -> Result<Vec<SourceEntry>> {
        let mut query = self.db.prepare_cached("SELECT l.id,l.media_id,m.current_revision,
            coalesce(CASE WHEN l.verified=1 THEN r.decoded_format END,l.format),l.issue,l.missing,l.pending,
            (s.available=1 AND l.verified=1 AND f.revision_id IS NOT NULL),
            CASE WHEN l.verified=1 THEN r.capture_details END,l.mtime
            FROM locations l JOIN sources s ON s.id=l.source_id LEFT JOIN media m ON m.id=l.media_id
            LEFT JOIN revisions r ON r.id=m.current_revision LEFT JOIN features f ON f.revision_id=r.id AND f.version=?4
            WHERE l.source_id=?1 AND l.id>?2 ORDER BY l.id LIMIT ?3")?;
        let rows = query.query_map(
            params![
                source.0,
                after.map_or(0, |id| id.0),
                limit.min(PAGE),
                version_key()
            ],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, bool>(5)?,
                    r.get::<_, bool>(6)?,
                    r.get::<_, bool>(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            },
        )?;
        rows.map(|row| {
            let (id, media, revision, format, reason, missing, pending, ready, details, mtime) =
                row?;
            let format = MediaFormat::from_code(&format)?;
            let reason = read_issue(reason.as_deref())?;
            let status = if missing {
                EntryStatus::Missing
            } else if !format.supports_analysis() {
                EntryStatus::Unsupported
            } else if reason.is_some() {
                EntryStatus::Skipped
            } else if pending {
                EntryStatus::Pending
            } else if ready {
                EntryStatus::Ready
            } else {
                EntryStatus::Unavailable
            };
            Ok(SourceEntry {
                location_id: LocationId(id),
                source_id: source.clone(),
                media_id: media.map(MediaId),
                revision_id: revision.map(RevisionId),
                format,
                status,
                reason,
                capture: read_capture(details, mtime)?,
            })
        })
        .collect()
    }

    pub fn selection_page(&self, after: Option<MediaId>, limit: u32) -> Result<Vec<SelectionRow>> {
        self.selection_candidates(after, limit, false)
    }

    pub fn selection_candidates(
        &self,
        after: Option<MediaId>,
        limit: u32,
        allow_unscanned: bool,
    ) -> Result<Vec<SelectionRow>> {
        let mut query = self.db.prepare_cached("SELECT m.id,r.id,((s.available=1 OR ?4) AND l.verified=1 AND l.missing=0 AND l.issue IS NULL AND f.revision_id IS NOT NULL),
            g.byte_length,g.sha256,g.byte_variant,r.capture,f.data,p.lat_e4,p.lon_e4 FROM media m JOIN locations l ON l.media_id=m.id
            JOIN sources s ON s.id=l.source_id JOIN revisions r ON r.id=m.current_revision JOIN content_groups g ON g.id=r.group_id
            LEFT JOIN features f ON f.revision_id=r.id AND f.version=?3
            LEFT JOIN revision_places p ON p.revision_id=r.id WHERE l.media_id>?1 ORDER BY l.media_id LIMIT ?2")?;
        let rows = query.query_map(
            params![
                after.map_or(0, |id| id.0),
                limit.min(PAGE),
                version_key(),
                allow_unscanned
            ],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get::<_, Option<i32>>(8)?.zip(r.get::<_, Option<i32>>(9)?),
                ))
            },
        )?;
        rows.map(|row| {
            let (id, revision, available, bytes, digest, variant, capture, features, place) = row?;
            Ok(SelectionRow {
                media_id: MediaId(id),
                revision_id: RevisionId(revision),
                available,
                exact_content: Some(ExactContent {
                    byte_length: bytes as u64,
                    sha256: digest.try_into().map_err(|_| CatalogError::Corrupt)?,
                    byte_variant: variant,
                }),
                capture: read_json(capture)?,
                features: read_json(features)?,
                place_e4: place,
            })
        })
        .collect()
    }

    /// Recover filename order for ready undated items from the enrolled sources.
    /// Paths stay in the catalog; the selector receives only numeric hints.
    pub fn undated_filename_order(
        &self,
        sources: &[SourceId],
    ) -> Result<std::collections::BTreeMap<MediaId, FilenameOrder>> {
        let mut stmt = self.db.prepare_cached(
            "SELECT m.id,l.relative FROM locations l JOIN media m ON l.media_id=m.id
             JOIN revisions r ON r.id=m.current_revision
             WHERE l.source_id=?1 AND r.capture IS NULL AND l.verified=1
             AND l.missing=0 AND l.issue IS NULL ORDER BY m.id",
        )?;
        let mut files = Vec::new();
        for (index, source) in sources.iter().enumerate() {
            let rows = stmt.query_map([&source.0], |row| {
                Ok((
                    index,
                    MediaId(row.get(0)?),
                    windows::stored_path(&row.get::<_, Vec<u8>>(1)?)?,
                ))
            })?;
            files.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        Ok(crate::filename_order::classify(files))
    }

    /// Scope membership by source ID without loading historical path rows.
    pub fn source_revision_keys(
        &self,
        source: &SourceId,
        limit: u32,
        include_missing: bool,
    ) -> Result<Vec<(MediaId, RevisionId)>> {
        let mut query = self.db.prepare_cached(
            "SELECT m.id,m.current_revision FROM locations l JOIN media m ON m.id=l.media_id
             WHERE l.source_id=?1 AND l.media_id IS NOT NULL AND m.current_revision IS NOT NULL
                AND (?3 OR l.missing=0) ORDER BY l.media_id LIMIT ?2",
        )?;
        let rows = query.query_map(
            params![source.0, limit.min(MAX_PERSONAL_ITEMS + 1), include_missing],
            |row| Ok((MediaId(row.get(0)?), RevisionId(row.get(1)?))),
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Resolve one scoped current revision without materializing the source's other keys.
    pub fn source_revision(&self, source: &SourceId, media: MediaId) -> Result<Option<RevisionId>> {
        Ok(self
            .db
            .query_row(
                "SELECT m.current_revision FROM locations l JOIN media m ON m.id=l.media_id
             WHERE l.source_id=?1 AND l.media_id=?2 AND m.current_revision IS NOT NULL",
                params![source.0, media.0],
                |row| row.get::<_, i64>(0).map(RevisionId),
            )
            .optional()?)
    }

    pub fn source_has_content(&self, source: &SourceId, evidence: ExactContent) -> Result<bool> {
        let bytes =
            i64::try_from(evidence.byte_length).map_err(|_| CatalogError::InvalidRequest)?;
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM locations l JOIN media m ON m.id=l.media_id
             JOIN revisions r ON r.id=m.current_revision JOIN content_groups g ON g.id=r.group_id
             WHERE l.source_id=?1 AND g.byte_length=?2 AND g.sha256=?3 AND g.byte_variant=?4)",
            params![source.0, bytes, &evidence.sha256[..], evidence.byte_variant],
            |row| row.get(0),
        )?)
    }

    pub fn thumbnail(&mut self, revision: RevisionId) -> Result<Option<Vec<u8>>> {
        self.cache.read(&mut self.db, revision, &version_key())
    }

    /// Key of the thumbnail bytes derived by the current analysis configuration.
    pub fn thumbnail_version() -> String {
        version_key()
    }

    pub fn approve_render_source(
        &self,
        worker: &MediaWorker,
        media: MediaId,
        revision: RevisionId,
        evidence: ExactContent,
    ) -> Result<ApprovedRenderSource> {
        self.approve_source(worker, media, revision, evidence, true)
    }

    /// Resolve a selected original for byte verification without rescanning its folder.
    pub fn approve_selected_source(
        &self,
        worker: &MediaWorker,
        media: MediaId,
        revision: RevisionId,
        evidence: ExactContent,
    ) -> Result<ApprovedRenderSource> {
        self.approve_source(worker, media, revision, evidence, false)
    }

    fn approve_source(
        &self,
        worker: &MediaWorker,
        media: MediaId,
        revision: RevisionId,
        evidence: ExactContent,
        require_scanned: bool,
    ) -> Result<ApprovedRenderSource> {
        let length =
            i64::try_from(evidence.byte_length).map_err(|_| CatalogError::InvalidRequest)?;
        let row = self.db.query_row("SELECT s.id,s.root,s.identity,l.relative,l.identity,l.mtime,s.only_file FROM media m
            JOIN revisions r ON r.id=m.current_revision JOIN content_groups g ON g.id=r.group_id
            JOIN locations l ON l.media_id=m.id JOIN sources s ON s.id=l.source_id JOIN features f ON f.revision_id=r.id AND f.version=?6
            WHERE m.id=?1 AND r.id=?2 AND g.byte_length=?3 AND g.sha256=?4 AND g.byte_variant=?5
            AND l.verified=1 AND l.missing=0 AND (s.available=1 OR NOT ?7) AND l.issue IS NULL",
            params![media.0,revision.0,length,&evidence.sha256[..],evidence.byte_variant,version_key(),require_scanned], |r| {
                Ok((r.get::<_, String>(0)?,r.get::<_,Vec<u8>>(1)?,r.get::<_,Vec<u8>>(2)?,r.get::<_,Vec<u8>>(3)?,
                    r.get::<_,Vec<u8>>(4)?,r.get::<_,i64>(5)?,r.get::<_,Option<Vec<u8>>>(6)?))
            }).optional()?;
        let (source, root, expected, relative, identity, mtime_100ns, only_file) =
            row.ok_or(CatalogError::Unavailable)?;
        let origin = self
            .source_ref(&SourceId(source.clone()))?
            .ok_or(CatalogError::IneligibleSource)?;
        if let Some(scope) = &origin.metadata
            && !scope.is_personal()
            && scope
                .file(&identity, evidence.byte_length)
                .and_then(|file| file.sha256)
                != Some(evidence.sha256)
        {
            return Err(CatalogError::IneligibleSource);
        }
        if let Some(permits) = origin.permits
            && !permits.iter().any(|permit| {
                path_bytes(Path::new(&permit.name)) == relative
                    && permit.identity.as_slice() == identity
                    && permit.matches_content(evidence.byte_length, evidence.sha256)
            })
        {
            return Err(CatalogError::IneligibleSource);
        }
        if only_file.is_none() {
            self.verify_provider_scope(&windows::stored_path(&root)?)?;
        }
        let (actual, ancestors) = self.identify(worker, &root)?;
        if expected != actual {
            return Err(CatalogError::Unavailable);
        }
        if let Some(scope) = origin.metadata {
            scope.check_parent(&ancestors)?;
        }
        if let Some(file) = only_file {
            if file != relative || !self.is_intake_child(&ancestors) {
                return Err(CatalogError::IneligibleSource);
            }
        } else {
            self.reject_overlap(&actual, &ancestors, &source)?;
        }
        Ok(ApprovedRenderSource {
            source_id: SourceId(source),
            root: windows::stored_path(&root)?,
            relative: worker::relative_file(&relative)?,
            identity: identity.try_into().map_err(|_| CatalogError::Corrupt)?,
            root_identity: actual,
            mtime_100ns,
            evidence,
        })
    }

    /// The format a revision was analyzed as (photos and videos differ in
    /// how they are rendered).
    pub fn revision_format(&self, revision: RevisionId) -> Result<Option<MediaFormat>> {
        let code = self
            .db
            .query_row(
                "SELECT decoded_format FROM revisions WHERE id=?1",
                [revision.0],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        code.map(|code| MediaFormat::from_code(&code)).transpose()
    }

    /// Oriented `(width, height)` recorded when this revision was analyzed.
    pub fn revision_dimensions(&self, revision: RevisionId) -> Result<Option<(u32, u32)>> {
        let row = self
            .db
            .query_row(
                "SELECT json_extract(data, '$.width'), json_extract(data, '$.height')
                 FROM features WHERE revision_id=?1 ORDER BY rowid DESC LIMIT 1",
                [revision.0],
                |row| Ok((row.get::<_, Option<u32>>(0)?, row.get::<_, Option<u32>>(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((Some(w), Some(h))) if w > 0 && h > 0 => Some((w, h)),
            _ => None,
        })
    }

    /// The last folder name of a source, as shown when it was registered.
    /// The rest of the path is never returned to the UI.
    pub fn source_display_name(&self, id: &SourceId) -> Result<Option<String>> {
        let root = self
            .db
            .query_row("SELECT root FROM sources WHERE id=?1", [&id.0], |row| {
                row.get::<_, Vec<u8>>(0)
            })
            .optional()?;
        let Some(root) = root else {
            return Ok(None);
        };
        Ok(windows::stored_path(&root)?
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned))
    }

    pub fn protected_roots_page(
        &self,
        after: Option<&SourceId>,
        limit: u32,
    ) -> Result<Vec<ProtectedRoot>> {
        let mut query = self
            .db
            .prepare_cached("SELECT id,kind,root FROM sources WHERE id>?1 ORDER BY id LIMIT ?2")?;
        let rows = query.query_map(
            params![after.map_or("", |id| &id.0), limit.min(PAGE)],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            },
        )?;
        rows.map(|row| {
            let (id, kind, root) = row?;
            Ok(ProtectedRoot {
                source_id: SourceId(id),
                kind: decode_kind(kind)?,
                root: windows::stored_path(&root)?,
            })
        })
        .collect()
    }

    pub fn pin_thumbnail(&mut self, job: JobId, revision: RevisionId) -> Result<bool> {
        cache::set_pin(&self.db, job, revision, &version_key())
    }

    pub fn backup(&mut self) -> Result<BackupId> {
        self.cache.flush_touches(&mut self.db)?;
        Ok(storage::backup(&self.db, &self.backups)?.0)
    }

    /// Restore only a catalog-generated local backup ID. The current catalog
    /// first receives a new backup and the replacement uses SQLite's transaction.
    pub fn restore(&mut self, id: &BackupId) -> Result<BackupId> {
        if !storage::is_id(&id.0) {
            return Err(CatalogError::InvalidRequest);
        }
        let active: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE state=1 OR (kind=2 AND state=0))",
            [],
            |r| r.get(0),
        )?;
        if active {
            return Err(CatalogError::Busy);
        }
        let path = self.backups.path.join(format!("backup-{}.sqlite", id.0));
        storage::verify_database_files(&path)?;
        let source = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        if !matches!(schema(&source)?, (APPLICATION_ID, 1..=VERSION)) {
            return Err(CatalogError::Corrupt);
        }
        storage::checked(&source)?;
        let previous = self.backup()?;
        storage::copy_db(&source, &mut self.db)?;
        migrate_catalog(&mut self.db)?;
        self.metadata.clear();
        self.approved_analysis_job = None;
        self.recover()?;
        Ok(previous)
    }
}

struct Pending {
    id: i64,
    media: Option<MediaId>,
    cached: Option<(RevisionId, [u8; 32])>,
    observation: Observation,
}

impl Pending {
    fn over_limit(&self) -> bool {
        self.observation.bytes as u64 > self.observation.format.byte_limit()
    }
}
type PriorContent = ([u8; 32], i64, i64, RevisionId);

fn schema(db: &Connection) -> Result<(i64, i64)> {
    Ok((
        db.pragma_query_value(None, "application_id", |r| r.get(0))?,
        db.pragma_query_value(None, "user_version", |r| r.get(0))?,
    ))
}

fn migrate_catalog(db: &mut Connection) -> Result<()> {
    let (app_id, version) = schema(db)?;
    if app_id == APPLICATION_ID && version < 3 {
        let tx = db.transaction()?;
        if version == 1 {
            tx.execute_batch(include_str!("catalog_v2.sql"))?;
        }
        tx.execute_batch(include_str!("catalog_v3.sql"))?;
        tx.commit()?;
    }
    let (app_id, version) = schema(db)?;
    if app_id == APPLICATION_ID && version < 4 {
        // Rebuilding referenced tables needs foreign keys off; it is only a
        // no-op inside a transaction, so switch it around the transaction.
        db.execute_batch("PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON;")?;
        let migrated = (|| -> Result<()> {
            let tx = db.transaction()?;
            tx.execute_batch(include_str!("catalog_v4.sql"))?;
            let broken: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",
                [],
                |row| row.get(0),
            )?;
            if broken {
                return Err(CatalogError::Corrupt);
            }
            tx.commit()?;
            Ok(())
        })();
        db.execute_batch("PRAGMA legacy_alter_table=OFF; PRAGMA foreign_keys=ON;")?;
        migrated?;
    }
    if schema(db)? == (APPLICATION_ID, 4) {
        let tx = db.transaction()?;
        tx.execute_batch(include_str!("catalog_v5.sql"))?;
        tx.commit()?;
    }
    if schema(db)?.0 == APPLICATION_ID {
        // An added table, not a schema version: earlier releases open the
        // catalog unchanged and simply do not read it.
        db.execute_batch(include_str!("places.sql"))?;
    }
    Ok(())
}

fn no_tables(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE substr(name,1,7)<>'sqlite_')",
        [],
        |r| r.get(0),
    )?)
}

fn record_ancestors(
    transaction: &Transaction<'_>,
    id: &SourceId,
    ancestors: Vec<Identity>,
) -> Result<()> {
    transaction.execute("DELETE FROM source_ancestors WHERE source_id=?1", [&id.0])?;
    let mut insert = transaction
        .prepare_cached("INSERT INTO source_ancestors(source_id,identity) VALUES (?1,?2)")?;
    for identity in ancestors {
        insert.execute(params![id.0, &identity[..]])?;
    }
    Ok(())
}

fn write_observations(
    db: &mut Connection,
    source: &SourceId,
    job: JobId,
    generation: i64,
    verify: bool,
    batch: &mut Vec<Observation>,
) -> Result<()> {
    if batch.is_empty() {
        return Ok(());
    }
    let transaction = db.transaction()?;
    let mut changed = 0;
    let observed = batch.len();
    {
        let mut update = transaction.prepare_cached("INSERT INTO locations(source_id,relative,identity,byte_size,mtime,seen,format,pending,issue)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(source_id,relative) DO UPDATE SET identity=excluded.identity,
            byte_size=excluded.byte_size,mtime=excluded.mtime,seen=excluded.seen,missing=0,pending=excluded.pending,
            format=excluded.format,issue=excluded.issue,verified=0
            WHERE (?10 AND excluded.pending=1) OR locations.identity<>excluded.identity
            OR locations.byte_size<>excluded.byte_size OR locations.mtime<>excluded.mtime OR locations.format<>excluded.format
            OR locations.missing=1")?;
        let mut unchanged = transaction
            .prepare_cached("UPDATE locations SET seen=?3 WHERE source_id=?1 AND relative=?2")?;
        for record in batch.drain(..) {
            let analyzable = record.format.supports_analysis();
            let issue = (!analyzable).then_some(MediaIssue::UnsupportedFormat.code());
            let wrote = update.execute(params![
                source.0,
                record.relative,
                &record.identity[..],
                record.bytes,
                record.mtime,
                generation,
                record.format.code(),
                analyzable,
                issue,
                verify
            ])?;
            changed += wrote;
            if wrote == 0 {
                unchanged.execute(params![source.0, record.relative, generation])?;
            }
        }
    }
    transaction.execute(
        "UPDATE jobs SET observed=observed+?2,changed=changed+?3 WHERE id=?1",
        params![job.0, observed as i64, changed as i64],
    )?;
    transaction.commit()?;
    Ok(())
}

fn read_json<T: serde::de::DeserializeOwned>(value: Option<String>) -> Result<Option<T>> {
    value
        .map(|value| serde_json::from_str(&value).map_err(|_| CatalogError::Corrupt))
        .transpose()
}

fn read_issue(value: Option<&str>) -> Result<Option<MediaIssue>> {
    value.map(MediaIssue::from_code).transpose()
}

fn read_capture(value: Option<String>, mtime: i64) -> Result<CaptureMetadata> {
    let fallback = CaptureMetadata::from_mtime(mtime);
    Ok(match read_json::<CaptureMetadata>(value)? {
        Some(mut retained) if retained.wall_time.is_some() => {
            retained.source_mtime_100ns = fallback.source_mtime_100ns;
            retained
        }
        _ => fallback,
    })
}

fn version_key() -> String {
    format!(
        "{NORMALIZATION_VERSION}/{HASH_VERSION}/{FEATURE_VERSION}/{}",
        worker::CONFIGURATION_VERSION
    )
}

fn code(kind: SourceKind) -> i64 {
    match kind {
        SourceKind::NativeLocal => 0,
        SourceKind::DriveMirror => 1,
        SourceKind::DriveStream => 2,
        SourceKind::UnverifiedProvider => 3,
    }
}

fn lexical(path: &Path) -> Vec<String> {
    path.components()
        .map(|component| match component {
            Component::Prefix(prefix) => match prefix.kind() {
                Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
                    format!("{}:", char::from(drive).to_ascii_lowercase())
                }
                _ => prefix.as_os_str().to_string_lossy().to_lowercase(),
            },
            _ => component.as_os_str().to_string_lossy().to_lowercase(),
        })
        .collect()
}

fn overlaps_lexically(a: &[String], b: &[String]) -> bool {
    !a.is_empty() && !b.is_empty() && (a.starts_with(b) || b.starts_with(a))
}

fn decode_kind(kind: i64) -> Result<SourceKind> {
    match kind {
        0 => Ok(SourceKind::NativeLocal),
        1 => Ok(SourceKind::DriveMirror),
        2 => Ok(SourceKind::DriveStream),
        3 => Ok(SourceKind::UnverifiedProvider),
        _ => Err(CatalogError::Corrupt),
    }
}

fn job_row(db: &Connection, id: JobId) -> Result<Option<JobRow>> {
    let row = db
        .query_row(
            "SELECT source_id,state,observed,changed,missing,processed FROM jobs WHERE id=?1",
            [id.0],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            },
        )
        .optional()?;
    row.map(|(source, state, observed, changed, missing, processed)| {
        Ok(JobRow {
            id,
            source: source.map(SourceId),
            state: decode_state(state)?,
            observed: observed as u64,
            changed: changed as u64,
            missing: missing as u64,
            processed: processed as u64,
        })
    })
    .transpose()
}

fn decode_state(state: i64) -> Result<JobState> {
    match state {
        0 => Ok(JobState::Queued),
        1 => Ok(JobState::Running),
        2 => Ok(JobState::Succeeded),
        3 => Ok(JobState::Blocked),
        4 => Ok(JobState::Cancelled),
        5 => Ok(JobState::Failed),
        6 => Ok(JobState::Interrupted),
        _ => Err(CatalogError::Corrupt),
    }
}
