use crate::{
    demo,
    protocol::{Fault, Result, page},
};
use base64::Engine;
use looment_catalog::{
    CaptureMetadata, ExactContent, FeatureRow, LocationId, MediaId, MediaRow, RevisionId,
    SelectionRow, SourceEntry, SourceId, SourceRow, TrustedCapture,
};
use looment_catalog::{
    Catalog, GeneratedLocalProof, LocalAnalysisApproval, LocalSourceEnrollment, LocalSourceIntent,
    MAX_PERSONAL_ITEMS, MediaWorker, SourceGuidance, SourceKind, SyntheticWorkspace,
};
use looment_projects as projects;
use projects::{
    AssetKey, CatalogItem, CatalogSnapshot, ContentEvidence, Edit, FeatureRecord, LocalCapture,
    LocalDay, PlanHeader, ProjectId, ProjectSettings, ProjectState, Quality, Revision,
};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

/// Photos and videos the selection may consider across every folder.
const MAX_SCOPE_ITEMS: usize = 20_000;

pub struct Core {
    pub catalog: Catalog,
    pub workspace: Arc<SyntheticWorkspace>,
    pub scope: Option<demo::Scope>,
    workspace_project: Option<i64>,
    project_ids: BTreeSet<i64>,
    enrollment: LocalSourceEnrollment,
    candidate_edits: CandidateEdits,
    photo_previews: looment_renderer::PhotoPreviewCache,
}

#[derive(Default)]
struct CandidateEdits {
    plan: Option<(ProjectId, Revision)>,
    decisions: BTreeMap<AssetKey, Option<projects::Decision>>,
}

#[derive(Serialize)]
struct ProjectView {
    project: ProjectState,
    plan: Option<PlanHeader>,
}

#[derive(Deserialize)]
pub struct ProjectArgs {
    pub project_id: ProjectId,
}

#[derive(Deserialize)]
struct CreateProjectArgs {
    #[serde(default)]
    select_folders: bool,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct DuplicateProjectArgs {
    project_id: ProjectId,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    include_plan: bool,
    #[serde(default)]
    output: Option<projects::OutputLayout>,
}

#[derive(Deserialize)]
pub struct RevisionArgs {
    pub project_id: ProjectId,
    pub expected_revision: Revision,
}

#[derive(Deserialize)]
struct PageArgs<T> {
    after: Option<T>,
    limit: u32,
}

#[derive(Deserialize)]
struct PlanPageArgs {
    project_id: ProjectId,
    selection_revision: Revision,
    after: Option<u32>,
    limit: u32,
}

#[derive(Deserialize)]
struct CandidatePageArgs {
    project_id: ProjectId,
    selection_revision: Revision,
    after: Option<i64>,
    limit: u32,
    filter: CandidateFilter,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CandidateFilter {
    All,
    Selected,
    NotSelected,
}

#[derive(Serialize)]
struct CandidateRow {
    #[serde(flatten)]
    media: CatalogRow,
    selected: bool,
    slot: Option<u32>,
    has_manual_edit: bool,
    manual_decision: Option<projects::Decision>,
}

#[derive(Serialize)]
struct CatalogRow {
    media_id: i64,
    revision_id: Option<i64>,
    available: bool,
    pending_analysis: bool,
    thumbnail_ready: bool,
    format: &'static str,
    capture: Option<LocalCapture>,
    reason: Option<&'static str>,
}

impl From<MediaRow> for CatalogRow {
    fn from(row: MediaRow) -> Self {
        Self {
            media_id: row.media_id.0,
            revision_id: row.revision_id.map(|id| id.0),
            available: row.available,
            pending_analysis: row.pending_analysis,
            thumbnail_ready: row.has_thumbnail,
            format: row.format.code(),
            capture: row.capture.wall_time.map(capture),
            reason: row.reason.map(|issue| issue.code()),
        }
    }
}

#[derive(Deserialize)]
struct BurstPageArgs {
    #[serde(flatten)]
    page: PlanPageArgs,
    anchor: AssetKey,
}

#[derive(Deserialize)]
struct SourceEntryArgs {
    source_id: String,
    after: Option<i64>,
    limit: u32,
}

#[derive(Deserialize)]
struct LocalPrepareArgs {
    directory: PathBuf,
    reconnect_source_id: Option<String>,
}

#[derive(Deserialize)]
struct LocalConfirmationArgs {
    confirmation_id: String,
}

#[derive(Deserialize)]
struct ThumbnailArgs {
    asset: AssetKey,
}

#[derive(Deserialize)]
struct PreviewArgs {
    asset: AssetKey,
    output: projects::OutputLayout,
    #[serde(default)]
    photo_fit: projects::PhotoFit,
    #[serde(default)]
    view: looment_renderer::PreviewView,
    #[serde(default)]
    focus: Option<projects::FocusPoint>,
    #[serde(default)]
    smart_crop: bool,
}

#[derive(Deserialize)]
struct SettingsArgs {
    project_id: ProjectId,
    expected_revision: Revision,
    settings: ProjectSettings,
    #[serde(default)]
    reselect: bool,
}

#[derive(Deserialize)]
struct EditArgs {
    project_id: ProjectId,
    expected_revision: Revision,
    edits: Vec<Edit>,
    #[serde(default)]
    reselect: bool,
}

// `reselect:true` saves the following selection in the same transaction, so an
// edit is never committed without its plan.
#[derive(Deserialize)]
struct HistoryArgs {
    project_id: ProjectId,
    expected_revision: Revision,
    #[serde(default)]
    reselect: bool,
}

fn migrate_database(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(include_str!("host.sql"))?;
    projects::migrate_with_project_id_floor(tx, || {
        // A deleted project's ID may still be used by a workspace or retryable export.
        tx.query_row(
            "SELECT coalesce(max(id), 0) FROM (
                SELECT project_id AS id FROM desktop_workspace
                UNION ALL SELECT json_extract(CAST(scope AS TEXT), '$.project') FROM desktop_demo
                UNION ALL SELECT project_id FROM desktop_job_projects
                UNION ALL SELECT json_extract(CAST(plan AS TEXT), '$.project_id')
                    FROM desktop_jobs WHERE kind='export' AND json_valid(CAST(plan AS TEXT))
                UNION ALL SELECT json_extract(CAST(plan AS TEXT), '$.project_id')
                    FROM desktop_export_plans WHERE json_valid(CAST(plan AS TEXT))
             ) WHERE typeof(id) = 'integer'",
            [],
            |row| row.get(0),
        )
    })?;
    Ok(())
}

impl Core {
    pub fn open(namespace: &str) -> Result<Self> {
        #[cfg(feature = "catalog-scale-test")]
        crate::catalog_scale::check_namespace(namespace)?;
        let (mut catalog, workspace) = if crate::PERSONAL_TEST {
            (
                Catalog::open_personal_test_sandbox(namespace)?,
                SyntheticWorkspace::open_personal_test(namespace)?,
            )
        } else {
            (
                Catalog::open_desktop_sandbox(namespace)?,
                SyntheticWorkspace::open(namespace)?,
            )
        };
        let workspace = Arc::new(workspace);
        let (scope, workspace_project, project_ids) = catalog.project_transaction(
            |tx| -> Result<(Option<demo::Scope>, Option<i64>, BTreeSet<i64>)> {
                migrate_database(tx)?;
                let scope: Option<Vec<u8>> = tx
                    .query_row("SELECT scope FROM desktop_demo WHERE id=1", [], |row| {
                        row.get(0)
                    })
                    .optional()?;
                let scope = scope
                    .map(|scope| serde_json::from_slice::<demo::Scope>(&scope).map_err(Fault::from))
                    .transpose()?;
                let mut stmt = tx.prepare("SELECT id FROM project_roots")?;
                let ids: rusqlite::Result<BTreeSet<i64>> =
                    stmt.query_map([], |row| row.get(0))?.collect();
                let workspace_project = tx
                    .query_row(
                        "SELECT project_id FROM desktop_workspace WHERE id=1",
                        [],
                        |row| row.get(0),
                    )
                    .optional()?;
                Ok((scope, workspace_project, ids?))
            },
        )?;
        #[cfg(feature = "catalog-scale-test")]
        crate::catalog_scale::check_scope(&mut catalog, &workspace, scope.as_ref())?;
        #[cfg(not(feature = "catalog-scale-test"))]
        if !crate::PERSONAL_LOCAL
            && let Some(scope) = &scope
        {
            catalog.bind_synthetic_source(
                &SourceId(scope.source.clone()),
                &workspace,
                &scope.directory,
                &scope.files,
            )?;
        }
        let enrollment = if cfg!(feature = "local-source-test")
            && let (Some(_), Some(json)) = (
                option_env!("LOOMENT_SYNTHETIC_TEST_NAMESPACE"),
                option_env!("LOOMENT_LOCAL_SOURCE_TEST_SCOPE_JSON"),
            ) {
            let proof: GeneratedLocalProof = serde_json::from_str(json)?;
            LocalSourceEnrollment::generated_test(proof, &mut catalog)?
        } else if crate::PERSONAL_LOCAL {
            LocalSourceEnrollment::personal_local(&mut catalog)?
        } else {
            LocalSourceEnrollment::locked()
        };
        Ok(Self {
            catalog,
            workspace,
            scope,
            workspace_project,
            project_ids,
            enrollment,
            candidate_edits: CandidateEdits::default(),
            photo_previews: looment_renderer::PhotoPreviewCache::default(),
        })
    }

    pub fn workspace_project(&self) -> Option<i64> {
        self.workspace_project
            .or_else(|| self.scope.as_ref().map(|scope| scope.project))
    }

    pub fn source(&self) -> Result<&demo::Scope> {
        self.scope
            .as_ref()
            .ok_or_else(|| Fault::new("source_missing"))
    }

    pub fn personal_local(&self) -> bool {
        self.enrollment.state() == looment_catalog::LocalSourceState::PersonalLocal
    }

    pub fn require_source(&self, id: &str) -> Result<&demo::Scope> {
        self.scope
            .as_ref()
            .filter(|scope| scope.source == id)
            .ok_or_else(|| Fault::new("source_missing"))
    }

    pub fn scans_metadata_only(&self, id: &str) -> bool {
        self.workspace_project().is_some()
            && self
                .enrollment
                .sources()
                .iter()
                .any(|source| source.0 == id)
    }

    pub fn require_scan_source(&self, id: &str) -> Result<()> {
        if self.scans_metadata_only(id) {
            return Ok(());
        }
        if self.personal_local() {
            return Err(Fault::new("source_missing"));
        }
        self.require_source(id).map(|_| ())
    }

    pub fn require_project(&self, id: ProjectId) -> Result<()> {
        if self.workspace_project().is_some() && self.project_ids.contains(&id.0) {
            Ok(())
        } else {
            Err(Fault::new("project_missing"))
        }
    }

    fn default_project_settings(&self, name: Option<&str>) -> ProjectSettings {
        let mut settings = if self.personal_local() {
            demo::personal_settings()
        } else {
            demo::settings()
        };
        if let Some(custom) = name
            && !custom.trim().is_empty()
        {
            settings.name = custom.trim().to_string();
        }
        settings
    }

    #[cfg(feature = "synthetic-test")]
    fn init_scope(
        &mut self,
        worker: &MediaWorker,
        settings: &ProjectSettings,
    ) -> Result<ProjectState> {
        let directory = self.workspace.create_source_directory()?;
        let files = demo::create(&self.workspace, &directory)?;
        let path = self.workspace.source_path(&directory)?;
        let source = self
            .catalog
            .register_source(worker, SourceKind::NativeLocal, &path)?;
        self.catalog
            .bind_synthetic_source(&source, &self.workspace, &directory, &files)?;
        let (scope, project) = self.catalog.project_transaction(|tx| -> Result<_> {
            let project = projects::create_project(tx, settings)?;
            let scope = demo::Scope {
                source: source.0,
                project: project.project.0,
                directory,
                files,
            };
            tx.execute(
                "INSERT INTO desktop_demo(id,scope) VALUES(1,?1)",
                [serde_json::to_vec(&scope)?],
            )?;
            Ok((scope, project))
        })?;
        self.project_ids.insert(project.project.0);
        self.scope = Some(scope);
        Ok(project)
    }

    #[cfg(feature = "synthetic-test")]
    fn create_demo(&mut self, worker: &MediaWorker) -> Result<Value> {
        if let Some(scope) = &self.scope
            && self.project_ids.contains(&scope.project)
        {
            return self.project_view(ProjectId(scope.project));
        }
        if self.scope.is_some() {
            return self.create_project(worker, None, false);
        }
        let settings = self.default_project_settings(None);
        let project = self.init_scope(worker, &settings)?;
        Ok(json!(ProjectView {
            project,
            plan: None
        }))
    }

    fn create_project(
        &mut self,
        _worker: &MediaWorker,
        name: Option<String>,
        select_folders: bool,
    ) -> Result<Value> {
        let mut settings = self.default_project_settings(name.as_deref());
        if select_folders && self.personal_local() {
            settings.source_ids = Some(Vec::new());
        }
        #[cfg(feature = "synthetic-test")]
        if self.scope.is_none() {
            let project = self.init_scope(_worker, &settings)?;
            return Ok(json!(ProjectView {
                project,
                plan: None
            }));
        }
        let first_local_project = self.personal_local() && self.workspace_project().is_none();
        let project = self.catalog.project_transaction(|tx| -> Result<_> {
            let project = projects::create_project(tx, &settings)?;
            if first_local_project {
                tx.execute(
                    "INSERT INTO desktop_workspace(id,project_id) VALUES(1,?1)",
                    [project.project.0],
                )?;
            }
            Ok(project)
        })?;
        if first_local_project {
            self.workspace_project = Some(project.project.0);
        }
        self.project_ids.insert(project.project.0);
        Ok(json!(ProjectView {
            project,
            plan: None
        }))
    }

    fn project_view(&mut self, id: ProjectId) -> Result<Value> {
        self.require_project(id)?;
        self.catalog.project_transaction(|tx| view(tx, id))
    }

    fn current_settings(
        &mut self,
        project: ProjectId,
        expected: Revision,
    ) -> Result<ProjectSettings> {
        self.require_project(project)?;
        self.catalog
            .project_transaction(|tx| -> Result<ProjectSettings> {
                let state = projects::current_project(tx, project)?;
                if state.revision != expected {
                    return Err(projects::Error::ProjectChanged {
                        current: state.revision,
                    }
                    .into());
                }
                Ok(state.settings)
            })
    }

    fn prepare_people(&mut self, args: crate::people::PrepareArgs) -> Result<Value> {
        let settings = self.current_settings(args.project_id, args.expected_revision)?;
        if !settings.prefer_people {
            return Ok(json!({"processed":0,"next_after":null,"available":true}));
        }
        let sources = self.project_sources(settings.source_ids.as_deref());
        if args.after.is_none() {
            self.scoped_members(&sources)?; // Enforce the same total scope limit as selection.
        }
        let allow_unscanned = self.personal_local();
        let pending = self.catalog.project_transaction(|tx| {
            crate::people::pending(tx, &sources, args.after, allow_unscanned)
        })?;
        for row in &pending {
            if !self.content_allowed(Some(&row.source), row.content) {
                return Err(Fault::new("demo_scope_invalid"));
            }
        }
        crate::people::prepare(&mut self.catalog, pending)
    }

    pub fn source_row(&self) -> Result<SourceRow> {
        self.source_row_by_id(&self.source()?.source)
    }

    fn source_row_by_id(&self, id: &str) -> Result<SourceRow> {
        self.catalog
            .source_row(&SourceId(id.to_owned()))?
            .ok_or_else(|| Fault::new("source_missing"))
    }

    fn entries(&self) -> Result<Vec<SourceEntry>> {
        let id = SourceId(self.source()?.source.clone());
        let rows = self.catalog.source_entries_page(&id, None, 65)?;
        if rows.len() > 64 {
            return Err(Fault::new("demo_scope_invalid"));
        }
        Ok(rows)
    }

    fn scoped_members(
        &self,
        sources: &[SourceId],
    ) -> Result<BTreeMap<MediaId, (RevisionId, SourceId)>> {
        let mut members = BTreeMap::new();
        if !self.personal_local()
            && sources
                .iter()
                .any(|s| self.scope.as_ref().is_some_and(|scope| scope.source == s.0))
        {
            members.extend(self.entries()?.into_iter().filter_map(|entry| {
                Some((entry.media_id?, (entry.revision_id?, entry.source_id)))
            }));
        }
        for source in self
            .enrollment
            .sources()
            .iter()
            .filter(|s| sources.contains(s))
        {
            let keys = self.catalog.source_revision_keys(
                source,
                MAX_PERSONAL_ITEMS + 1,
                !self.personal_local(),
            )?;
            if keys.len() > MAX_PERSONAL_ITEMS as usize {
                return Err(Fault::new("catalog_integrity_error"));
            }
            for (media, revision) in keys {
                // The same file can only be in one folder: folders never overlap.
                if members.insert(media, (revision, source.clone())).is_some() {
                    return Err(Fault::new("catalog_integrity_error"));
                }
            }
            if members.len() > MAX_SCOPE_ITEMS {
                return Err(Fault::new("catalog_scope_limit"));
            }
        }
        Ok(members)
    }

    pub fn content_allowed(&self, source: Option<&SourceId>, evidence: ExactContent) -> bool {
        if self.personal_local() {
            return self.enrollment.sources().iter().any(|registered| {
                source.is_none_or(|source| source == registered)
                    && self
                        .catalog
                        .source_has_content(registered, evidence)
                        .unwrap_or(false)
            });
        }
        self.scope.as_ref().is_some_and(|scope| {
            source.is_none_or(|source| source.0 == scope.source)
                && scope
                    .files
                    .iter()
                    .any(|file| file.matches_content(evidence.byte_length, evidence.sha256))
        }) || source
            .or_else(|| self.enrollment.source())
            .is_some_and(|source| self.enrollment.contains_content(source, evidence))
    }

    pub fn confirm_analysis(&mut self, id: &str) -> Result<LocalAnalysisApproval> {
        Ok(self.enrollment.confirm_analysis(&self.catalog, id)?)
    }

    fn read_sources(&self) -> Vec<SourceId> {
        let mut sources = Vec::with_capacity(2);
        if self.workspace_project().is_some() {
            if !self.personal_local()
                && let Some(scope) = &self.scope
            {
                sources.push(SourceId(scope.source.clone()));
            }
            sources.extend(self.enrollment.sources().iter().cloned());
        }
        sources
    }

    fn project_sources(&self, selected: Option<&[String]>) -> Vec<SourceId> {
        self.read_sources()
            .into_iter()
            .filter(|source| selected.is_none_or(|ids| ids.contains(&source.0)))
            .collect()
    }

    fn media_rows(
        &self,
        sources: &[SourceId],
        after: Option<MediaId>,
        limit: u32,
    ) -> Result<Vec<MediaRow>> {
        let mut rows = Vec::new();
        for source in sources {
            rows.extend(self.catalog.source_media_page(source, after, limit)?);
        }
        rows.sort_unstable_by_key(|row| row.media_id);
        rows.truncate(limit as usize);
        Ok(rows)
    }

    fn candidate_page(&mut self, args: CandidatePageArgs) -> Result<Value> {
        self.require_project(args.project_id)?;
        let settings = self
            .catalog
            .project_transaction(|tx| {
                projects::get_revision(tx, args.project_id, args.selection_revision)
            })?
            .settings;
        let sources = self.project_sources(settings.source_ids.as_deref());
        let selected = match args.filter {
            CandidateFilter::All => None,
            CandidateFilter::Selected => Some(true),
            CandidateFilter::NotSelected => Some(false),
        };
        let identities = self.catalog.project_transaction(|tx| -> Result<Vec<_>> {
            projects::plan_header(tx, args.project_id, args.selection_revision)?;
            // Seek adopted keys in the saved plan. The other filters seek each
            // admitted source by media ID, then merge only the bounded pages.
            let sql = if selected == Some(true) {
                "SELECT m.id,m.current_revision,s.position FROM project_slots s
                 JOIN media m ON m.id=s.selected_media_id AND m.current_revision=s.selected_revision_id
                 JOIN locations l ON l.media_id=m.id
                 WHERE s.project_id=?1 AND s.revision=?2 AND l.source_id=?3 AND s.selected_media_id>?4
                    AND ?5=1 ORDER BY s.selected_media_id LIMIT ?6"
            } else {
                "SELECT m.id,m.current_revision,s.position
                 FROM locations l JOIN media m ON m.id=l.media_id
                 LEFT JOIN project_slots s ON s.project_id=?1 AND s.revision=?2
                    AND s.selected_media_id=l.media_id AND s.selected_revision_id=m.current_revision
                 WHERE l.source_id=?3 AND l.media_id>?4 AND (?5 IS NULL OR (s.position IS NOT NULL)=?5)
                 ORDER BY l.media_id LIMIT ?6"
            };
            let mut query = tx.prepare_cached(sql)?;
            let mut identities = Vec::new();
            for source in sources {
                let rows = query.query_map(params![
                    args.project_id.0, args.selection_revision.0, source.0,
                    args.after.unwrap_or(0), selected, args.limit + 1,
                ], |row| Ok((row.get::<_,i64>(0)?, row.get::<_,Option<i64>>(1)?, row.get::<_,Option<u32>>(2)?)))?;
                identities.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
            }
            identities.sort_unstable_by_key(|entry| entry.0);
            identities.truncate((args.limit + 1) as usize);
            Ok(identities)
        })?;
        let plan = (args.project_id, args.selection_revision);
        if self.candidate_edits.plan != Some(plan) {
            // Pages of an immutable plan share the same edit history.
            let edits = self.catalog.project_transaction(|tx| {
                projects::edits_at(tx, args.project_id, args.selection_revision)
            })?;
            self.candidate_edits = CandidateEdits {
                plan: Some(plan),
                decisions: edits
                    .media
                    .into_iter()
                    .map(|edit| (edit.base, edit.decision))
                    .collect(),
            };
        }
        let mut rows = Vec::with_capacity(identities.len());
        for (id, revision, slot) in identities {
            let media = self
                .catalog
                .media_page(Some(MediaId(id - 1)), 1)?
                .into_iter()
                .find(|row| row.media_id.0 == id && row.revision_id.map(|id| id.0) == revision)
                .ok_or_else(|| Fault::new("catalog_integrity_error"))?;
            // Clear operates on the edit's original asset revision, even for identical copies.
            let edit = revision.and_then(|revision_id| {
                self.candidate_edits.decisions.get(&AssetKey {
                    media_id: id,
                    revision_id,
                })
            });
            rows.push(CandidateRow {
                media: media.into(),
                selected: slot.is_some(),
                slot,
                has_manual_edit: edit.is_some(),
                manual_decision: edit.copied().flatten(),
            });
        }
        Ok(page(rows, args.limit, |row| row.media.media_id))
    }

    fn snapshot(
        &mut self,
        settings: &ProjectSettings,
        score_people: bool,
    ) -> Result<CatalogSnapshot> {
        let sources = self.project_sources(settings.source_ids.as_deref());
        let rows = self.scoped_members(&sources)?;
        let filename_order = self.catalog.undated_filename_order(&sources)?;
        let mut snapshot = Vec::with_capacity(rows.len());
        for (media, (revision, source)) in rows {
            let Some(row) = self
                .catalog
                .selection_candidates(Some(MediaId(media.0 - 1)), 1, self.personal_local())?
                .into_iter()
                .find(|row| row.media_id == media && row.revision_id == revision)
            else {
                continue;
            };
            if row
                .exact_content
                .is_some_and(|evidence| !self.content_allowed(Some(&source), evidence))
            {
                return Err(Fault::new("demo_scope_invalid"));
            }
            let mut item = selection_item(row);
            if let Some(order) = filename_order.get(&media) {
                item.folder = order.folder;
                item.sequence = order.sequence;
            }
            snapshot.push(item);
        }
        if score_people && settings.prefer_people {
            crate::people::apply_scores(&mut self.catalog, &mut snapshot)?;
        }
        let mut snapshot = CatalogSnapshot::new(snapshot)?;
        if let Some(selected) = &settings.source_ids {
            for source in self
                .read_sources()
                .iter()
                .filter(|source| !selected.contains(&source.0))
            {
                let keys =
                    self.catalog
                        .source_revision_keys(source, MAX_PERSONAL_ITEMS + 1, true)?;
                snapshot.exclude_media(keys.into_iter().map(|(media, _)| media.0));
            }
        }
        Ok(snapshot)
    }

    fn thumbnail(&mut self, key: AssetKey) -> Result<Value> {
        let media = MediaId(key.media_id);
        let mut member = None;
        for source in self.read_sources() {
            if let Some(revision) = self.catalog.source_revision(&source, media)? {
                member = Some((revision, source));
                break;
            }
        }
        let Some((revision, source)) = member else {
            return Err(Fault::new("selection_asset_missing"));
        };
        if revision.0 != key.revision_id {
            return Err(projects::Error::AssetChanged {
                current: AssetKey {
                    media_id: key.media_id,
                    revision_id: revision.0,
                },
            }
            .into());
        }
        let row = self
            .catalog
            .selection_page(Some(MediaId(media.0 - 1)), 1)?
            .into_iter()
            .find(|row| row.media_id == media && row.revision_id == revision);
        if !row
            .and_then(|row| row.exact_content)
            .is_some_and(|evidence| self.content_allowed(Some(&source), evidence))
        {
            return Err(Fault::new("thumbnail_unavailable"));
        }
        let bytes = self
            .catalog
            .thumbnail(revision)?
            .ok_or_else(|| Fault::new("thumbnail_unavailable"))?;
        let (width, height) = png_dimensions(&bytes)?;
        Ok(
            json!({"asset": key, "mime":"image/png", "width":width,"height":height,
            "bytes": base64::engine::general_purpose::STANDARD.encode(bytes)}),
        )
    }

    /// The exact approved bytes of `key` for reading by the renderer.
    fn approved_location(
        &self,
        worker: &MediaWorker,
        key: AssetKey,
    ) -> Result<(ExactContent, looment_catalog::ApprovedRenderSource)> {
        let media = MediaId(key.media_id);
        let mut member = None;
        for source in self.read_sources() {
            if let Some(revision) = self.catalog.source_revision(&source, media)? {
                member = Some((revision, source));
                break;
            }
        }
        let Some((revision, source)) = member else {
            return Err(Fault::new("selection_asset_missing"));
        };
        if revision.0 != key.revision_id {
            return Err(projects::Error::AssetChanged {
                current: AssetKey {
                    media_id: key.media_id,
                    revision_id: revision.0,
                },
            }
            .into());
        }
        let evidence = self
            .catalog
            .selection_page(Some(MediaId(media.0 - 1)), 1)?
            .into_iter()
            .find(|row| row.media_id == media && row.revision_id == revision)
            .and_then(|row| row.exact_content)
            .filter(|evidence| self.content_allowed(Some(&source), *evidence))
            .ok_or_else(|| Fault::new("preview_unavailable"))?;
        let approved = if self.personal_local() {
            self.catalog
                .approve_selected_source(worker, media, revision, evidence)
        } else {
            self.catalog
                .approve_render_source(worker, media, revision, evidence)
        }
        .map_err(|_| Fault::new("preview_unavailable"))?;
        if !self.content_allowed(Some(&approved.source_id), evidence) {
            return Err(Fault::new("preview_unavailable"));
        }
        Ok((evidence, approved))
    }

    fn preview(&mut self, worker: &MediaWorker, args: PreviewArgs) -> Result<Value> {
        let (evidence, approved) = self.approved_location(worker, args.asset)?;
        let _lease = match &self.scope {
            Some(scope) if approved.source_id.0 == scope.source => Some(
                self.workspace
                    .pin_source(&scope.directory, &scope.files)
                    .map_err(|_| Fault::new("source_unavailable"))?,
            ),
            _ => None,
        };
        let location = looment_renderer::SourceLocation {
            approved_root: approved.root,
            relative_file: approved.relative,
            identity: Some(looment_renderer::SourceIdentity {
                root: approved.root_identity,
                file: approved.identity,
            }),
        };
        let preset = match args.output {
            projects::OutputLayout::Landscape1080p => looment_renderer::Preset::Landscape1080p,
            projects::OutputLayout::Portrait1080p => looment_renderer::Preset::Portrait1080p,
            projects::OutputLayout::Square1080p => looment_renderer::Preset::Square1080p,
        };
        let fit = match args.photo_fit {
            projects::PhotoFit::Letterbox => looment_renderer::PhotoFit::Letterbox,
            projects::PhotoFit::BlurredBackground => looment_renderer::PhotoFit::BlurredBackground,
            projects::PhotoFit::Fill => looment_renderer::PhotoFit::Fill,
        };
        let effective_focus = match args.focus {
            Some(point) if point.valid() => Some((point.x, point.y)),
            Some(_) => return Err(Fault::new("invalid_request")),
            None if args.smart_crop && args.photo_fit == projects::PhotoFit::Fill => {
                crate::people::face_focus(&mut self.catalog, RevisionId(args.asset.revision_id))
                    .ok()
                    .flatten()
            }
            None => None,
        };
        let frame = if matches!(
            args.view,
            looment_renderer::PreviewView::Photo | looment_renderer::PreviewView::Detail
        ) {
            self.photo_previews.photo(
                self.workspace.render_path(),
                &location,
                evidence.byte_length,
                evidence.sha256,
                args.view,
            )
        } else {
            looment_renderer::preview_frame_at(
                self.workspace.render_path(),
                &location,
                evidence.byte_length,
                evidence.sha256,
                preset,
                fit,
                args.view,
                effective_focus,
            )
        }
        .map_err(|_| Fault::new("preview_unavailable"))?;
        Ok(
            json!({"asset": args.asset, "mime": "image/jpeg", "width": frame.width,
            "height": frame.height,
            "bytes": base64::engine::general_purpose::STANDARD.encode(frame.jpeg)}),
        )
    }

    pub fn dispatch(
        &mut self,
        request: &crate::protocol::Request,
        worker: &MediaWorker,
    ) -> Result<Value> {
        match request.op.as_str() {
            #[cfg(feature = "synthetic-test")]
            "demo_create" => self.create_demo(worker),
            "local_sources_get" => {
                let source_id = self
                    .workspace_project()
                    .and(self.enrollment.source())
                    .map(|id| &id.0);
                let source_ids: Vec<&str> = if self.workspace_project().is_some() {
                    self.enrollment
                        .sources()
                        .iter()
                        .map(|id| id.0.as_str())
                        .collect()
                } else {
                    Vec::new()
                };
                let max_sources = if self.personal_local() {
                    looment_catalog::MAX_PERSONAL_SOURCES
                } else {
                    1
                };
                Ok(
                    json!({"state":self.enrollment.state(),"source_id":source_id,
                    "source_ids":source_ids,"max_sources":max_sources}),
                )
            }
            "local_source_remove" => {
                #[derive(Deserialize)]
                struct Args {
                    source_id: String,
                }
                let args: Args = request.decode()?;
                self.workspace_project()
                    .ok_or_else(|| Fault::new("project_missing"))?;
                self.enrollment
                    .detach(&mut self.catalog, &SourceId(args.source_id))?;
                Ok(json!({"removed":true}))
            }
            "local_source_prepare" => {
                let args: LocalPrepareArgs = request.decode()?;
                if self.enrollment.state() != looment_catalog::LocalSourceState::PrivacyGatePending
                {
                    self.workspace_project()
                        .ok_or_else(|| Fault::new("project_missing"))?;
                }
                let intent = args
                    .reconnect_source_id
                    .map_or(LocalSourceIntent::Register, |id| {
                        LocalSourceIntent::Reconnect(SourceId(id))
                    });
                Ok(json!(self.enrollment.prepare(args.directory, intent)?))
            }
            "local_source_confirm" => {
                let args: LocalConfirmationArgs = request.decode()?;
                let source =
                    self.enrollment
                        .confirm(&mut self.catalog, worker, &args.confirmation_id)?;
                Ok(json!({"source_id":source.0}))
            }
            "local_source_analysis_prepare" => {
                #[derive(Deserialize)]
                struct Args {
                    source_id: String,
                }
                let args: Args = request.decode()?;
                Ok(json!(self.enrollment.prepare_analysis(
                    &self.catalog,
                    &SourceId(args.source_id)
                )?))
            }
            "projects_page" => {
                let args: PageArgs<i64> = request.decode()?;
                let rows = if self.workspace_project().is_some() {
                    self.catalog.project_transaction(|tx| {
                        projects::project_page(tx, args.after.map(ProjectId), args.limit + 1)
                            .map_err(Fault::from)
                    })?
                } else {
                    Vec::new()
                };
                Ok(page(rows, args.limit, |row| row.project.0))
            }
            "project_create" => {
                let args: CreateProjectArgs = request.decode()?;
                self.create_project(worker, args.name, args.select_folders)
            }
            "project_duplicate" => {
                let args: DuplicateProjectArgs = request.decode()?;
                self.require_project(args.project_id)?;
                let (project_id, reply) = self.catalog.project_transaction(|tx| -> Result<_> {
                    let project = projects::duplicate_project_with_options(
                        tx,
                        args.project_id,
                        projects::DuplicateOptions {
                            name: args.name.as_deref(),
                            include_plan: args.include_plan,
                            output: args.output,
                        },
                    )?;
                    let reply = view(tx, project.project)?;
                    Ok((project.project.0, reply))
                })?;
                self.project_ids.insert(project_id);
                Ok(reply)
            }
            "project_delete" => {
                let args: ProjectArgs = request.decode()?;
                self.require_project(args.project_id)?;
                self.catalog.project_transaction(|tx| {
                    projects::delete_project(tx, args.project_id).map_err(Fault::from)
                })?;
                self.project_ids.remove(&args.project_id.0);
                Ok(json!({ "deleted": true }))
            }
            "project_get" => {
                let args: ProjectArgs = request.decode()?;
                self.project_view(args.project_id)
            }
            "project_settings" => {
                let args: SettingsArgs = request.decode()?;
                self.require_project(args.project_id)?;
                let snapshot = args
                    .reselect
                    .then(|| self.snapshot(&args.settings, true))
                    .transpose()?;
                self.catalog.project_transaction(|tx| {
                    let state = projects::update_settings(
                        tx,
                        args.project_id,
                        args.expected_revision,
                        &args.settings,
                    )?;
                    if let Some(snapshot) = &snapshot {
                        projects::regenerate(tx, args.project_id, state.revision, snapshot)?;
                    }
                    view(tx, args.project_id)
                })
            }
            "catalog_page" => {
                #[derive(Deserialize)]
                struct CatalogPageArgs {
                    project_id: Option<ProjectId>,
                    #[serde(flatten)]
                    page: PageArgs<i64>,
                }
                let request: CatalogPageArgs = request.decode()?;
                let settings = if let Some(id) = request.project_id {
                    self.require_project(id)?;
                    Some(
                        self.catalog
                            .project_transaction(|tx| projects::current_project(tx, id))?
                            .settings,
                    )
                } else {
                    None
                };
                let sources =
                    self.project_sources(settings.as_ref().and_then(|s| s.source_ids.as_deref()));
                let args = request.page;
                let rows = self
                    .media_rows(&sources, args.after.map(MediaId), args.limit + 1)?
                    .into_iter()
                    .map(CatalogRow::from)
                    .collect();
                Ok(page(rows, args.limit, |row| row.media_id))
            }
            "project_candidates_page" => self.candidate_page(request.decode()?),
            "source_entries_page" => {
                let args: SourceEntryArgs = request.decode()?;
                self.require_scan_source(&args.source_id)?;
                let rows = self.catalog.source_entries_page(
                    &SourceId(args.source_id),
                    args.after.map(LocationId),
                    args.limit + 1,
                )?;
                let rows = rows.into_iter().map(source_entry).collect();
                Ok(page(rows, args.limit, |row| row["location_id"].as_i64()))
            }
            "sources_page" => {
                let args: PageArgs<String> = request.decode()?;
                let mut approved: Vec<_> = self
                    .read_sources()
                    .into_iter()
                    .map(|source| source.0)
                    .collect();
                approved.sort_unstable();
                let mut rows = Vec::new();
                for id in approved.into_iter().filter(|id| {
                    args.after
                        .as_deref()
                        .is_none_or(|after| id.as_str() > after)
                }) {
                    let row = self.source_row_by_id(&id)?;
                    let display_name = if self.scans_metadata_only(&id) {
                        self.catalog.source_display_name(&row.id)?
                    } else {
                        None
                    };
                    rows.push(json!({"source_id":row.id.0,"kind":source_kind_code(row.kind),
                        "display_name":display_name,"has_analyzed_photos":row.has_analyzed_photos,
                        "guidance":guidance_code(row.guidance),"available":row.available,
                        "observed":row.observed,"pending":row.pending,"unsupported":row.unsupported,"skipped":row.skipped}));
                }
                Ok(page(rows, args.limit, |row| {
                    row["source_id"].as_str().map(str::to_owned)
                }))
            }
            "thumbnail" => {
                let args: ThumbnailArgs = request.decode()?;
                self.thumbnail(args.asset)
            }
            "preview_frame" => {
                let args: PreviewArgs = request.decode()?;
                self.preview(worker, args)
            }
            "plan_page" => {
                let args: PlanPageArgs = request.decode()?;
                self.require_project(args.project_id)?;
                let mut reply = self.catalog.project_transaction(|tx| -> Result<Value> {
                    let rows = projects::saved_slots(
                        tx,
                        args.project_id,
                        args.selection_revision,
                        args.after,
                        args.limit + 1,
                    )?;
                    Ok(page(rows, args.limit, |row| row.slot))
                })?;
                // Tell the UI which slots are video clips or portrait photos.
                if let Some(items) = reply["items"].as_array_mut() {
                    for item in items {
                        let revision = item["source"]["revision_id"].as_i64();
                        if let Some(revision) = revision {
                            if self.catalog.revision_format(RevisionId(revision))?
                                == Some(looment_catalog::MediaFormat::Video)
                            {
                                item["format"] = json!("video");
                            } else if let Some((w, h)) =
                                self.catalog.revision_dimensions(RevisionId(revision))?
                                && h > w
                            {
                                item["is_portrait"] = json!(true);
                            }
                        }
                    }
                }
                Ok(reply)
            }
            "notices_page" => {
                let args: PlanPageArgs = request.decode()?;
                self.require_project(args.project_id)?;
                self.catalog.project_transaction(|tx| {
                    let rows = projects::review_page(
                        tx,
                        args.project_id,
                        args.selection_revision,
                        args.after,
                        args.limit + 1,
                    )?;
                    Ok(page(rows, args.limit, |row| row.index))
                })
            }
            "burst_members_page" => {
                let args: BurstPageArgs = request.decode()?;
                self.require_project(args.page.project_id)?;
                self.catalog.project_transaction(|tx| {
                    let rows = projects::burst_members_page(
                        tx,
                        args.page.project_id,
                        args.page.selection_revision,
                        args.anchor,
                        args.page.after,
                        args.page.limit + 1,
                    )?;
                    Ok(page(rows, args.page.limit, |row| row.index))
                })
            }
            "people_prepare" => self.prepare_people(request.decode()?),
            "reselect" => {
                let args: RevisionArgs = request.decode()?;
                let settings = self.current_settings(args.project_id, args.expected_revision)?;
                let snapshot = self.snapshot(&settings, true)?;
                self.catalog.project_transaction(|tx| {
                    projects::regenerate(tx, args.project_id, args.expected_revision, &snapshot)?;
                    view(tx, args.project_id)
                })
            }
            "apply_edits" => {
                let args: EditArgs = request.decode()?;
                let settings = self.current_settings(args.project_id, args.expected_revision)?;
                let snapshot = self.snapshot(&settings, args.reselect)?;
                self.catalog.project_transaction(|tx| {
                    let state = projects::apply_edits(
                        tx,
                        args.project_id,
                        args.expected_revision,
                        &args.edits,
                        &snapshot,
                    )?;
                    if args.reselect {
                        projects::regenerate(tx, args.project_id, state.revision, &snapshot)?;
                    }
                    view(tx, args.project_id)
                })
            }
            "undo" | "redo" => {
                let args: HistoryArgs = request.decode()?;
                let settings = self.current_settings(args.project_id, args.expected_revision)?;
                let snapshot = args
                    .reselect
                    .then(|| self.snapshot(&settings, true))
                    .transpose()?;
                self.catalog.project_transaction(|tx| {
                    let operation = if request.op == "undo" {
                        projects::undo
                    } else {
                        projects::redo
                    };
                    let state = operation(tx, args.project_id, args.expected_revision)?;
                    if let Some(snapshot) = &snapshot {
                        projects::regenerate(tx, args.project_id, state.revision, snapshot)?;
                    }
                    view(tx, args.project_id)
                })
            }
            _ => Err(Fault::new("unknown_operation")),
        }
    }
}

fn view(tx: &Transaction<'_>, id: ProjectId) -> Result<Value> {
    let project = projects::current_project(tx, id)?;
    let plan = match projects::plan_header(tx, id, project.revision) {
        Ok(plan) => Some(plan),
        Err(projects::Error::MissingPlan) => None,
        Err(error) => return Err(error.into()),
    };
    Ok(json!(ProjectView { project, plan }))
}

// Wire values for the WPF client. Kept explicit so a Rust rename cannot change v1.
fn source_kind_code(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::NativeLocal => "NativeLocal",
        SourceKind::DriveMirror => "DriveMirror",
        SourceKind::DriveStream => "DriveStream",
        SourceKind::UnverifiedProvider => "UnverifiedProvider",
    }
}

fn guidance_code(guidance: SourceGuidance) -> &'static str {
    match guidance {
        SourceGuidance::None => "None",
        SourceGuidance::ReconnectLocalSource => "ReconnectLocalSource",
        SourceGuidance::PrepareLocalMirrorCopy => "PrepareLocalMirrorCopy",
        SourceGuidance::SaveSelectedFileOfflineThenCopyLocally => {
            "SaveSelectedFileOfflineThenCopyLocally"
        }
        SourceGuidance::VerifyProviderBeforeReading => "VerifyProviderBeforeReading",
    }
}

fn source_entry(row: SourceEntry) -> Value {
    let CaptureMetadata {
        provenance,
        wall_time,
        offset_status,
        source_mtime_100ns,
    } = row.capture;
    json!({
        "location_id":row.location_id.0,"source_id":row.source_id.0,
        "media_id":row.media_id.map(|id| id.0),"revision_id":row.revision_id.map(|id| id.0),
        "format":row.format.code(),"status":row.status.code(),"reason":row.reason.map(|issue| issue.code()),
        "capture":{"provenance":provenance.code(),"wall_time":wall_time.map(capture),
            "offset_status":offset_status.map(|status| status.code()),"source_mtime_100ns":source_mtime_100ns}
    })
}

fn capture(time: TrustedCapture) -> LocalCapture {
    LocalCapture {
        day: LocalDay {
            year: time.year,
            month: time.month,
            day: time.day,
        },
        millis: time.millis,
        offset_minutes: time.offset_minutes,
    }
}

pub fn project_content(evidence: ExactContent) -> ContentEvidence {
    ContentEvidence {
        byte_length: evidence.byte_length,
        sha256: evidence.sha256,
        byte_variant: evidence.byte_variant,
    }
}

pub(crate) fn selection_item(row: SelectionRow) -> CatalogItem {
    let convert_features = |features: FeatureRow| FeatureRecord {
        normalization_version: features.normalization_version,
        image_hash_version: features.image_hash_version,
        feature_version: features.feature_version,
        configuration_version: features.configuration_version,
        dhash: features.dhash,
        phash: features.phash,
        quality: Quality {
            sharpness: features.sharpness,
            exposure: features.exposure,
            resolution: features.resolution,
            high_frequency: features.high_frequency,
            motion: features.motion,
        },
        interdecile_range: features.interdecile_range,
        edge_permille: features.edge_permille,
    };
    CatalogItem {
        folder: 0,
        sequence: None,
        people_score: 0,
        place_e4: row.place_e4,
        key: AssetKey {
            media_id: row.media_id.0,
            revision_id: row.revision_id.0,
        },
        content: row.exact_content.map(project_content),
        available: row.available,
        capture: row.capture.map(capture),
        features: row.features.map(convert_features),
    }
}

pub(crate) fn png_dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    let unavailable = || Fault::new("thumbnail_unavailable");
    if bytes.len() < 33
        || bytes.len() > 512 * 1024
        || &bytes[..16] != b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"
    {
        return Err(unavailable());
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().map_err(|_| unavailable())?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().map_err(|_| unavailable())?);
    if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
        return Err(unavailable());
    }
    Ok((width, height))
}

#[cfg(test)]
#[path = "core_paging_tests.rs"]
mod paging_tests;
