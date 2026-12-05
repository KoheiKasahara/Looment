//! Project revisions and selection plans on the caller's protected SQLite writer.
mod chapters;
mod edits;
mod model;
mod planner;
mod store;

pub use chapters::*;
pub use edits::{apply_edits, edits_at, redo, undo};
pub use model::*;
pub use planner::{CatalogItem, CatalogSnapshot, FeatureRecord, regenerate};
pub use store::{
    DuplicateOptions, burst_members_page, create_project, current_project, delete_project,
    duplicate_project, duplicate_project_with_options, get_revision, manifest_seed, migrate,
    migrate_with_project_id_floor, plan_header, project_page, review_page, saved_slots,
    update_settings,
};

use std::fmt;

#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    CorruptData,
    ForeignKeysRequired,
    UnsupportedSchema(i64),
    InvalidSettings,
    InvalidCatalogRow(AssetKey),
    InvalidPage,
    EmptyEdits,
    InvalidEdit,
    InvalidBurstSplit,
    RevisionExhausted,
    MissingProject,
    MissingPlan,
    EmptyPlan,
    NeedsReview,
    ProjectChanged { current: Revision },
    MissingAsset(AssetKey),
    AssetChanged { current: AssetKey },
    StaleEdit { base: AssetKey },
    DuplicateAsset(i64),
    NoUndo,
    NoRedo,
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::CorruptData
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Sqlite(_) => "project_database_error",
            Self::CorruptData => "project_data_invalid",
            Self::ForeignKeysRequired => "project_foreign_keys_required",
            Self::UnsupportedSchema(_) => "project_schema_unsupported",
            Self::InvalidSettings => "project_settings_invalid",
            Self::InvalidCatalogRow(_) => "selection_catalog_row_invalid",
            Self::InvalidPage => "project_page_invalid",
            Self::EmptyEdits => "project_edits_empty",
            Self::InvalidEdit => "project_edit_invalid",
            Self::InvalidBurstSplit => "selection_burst_split_invalid",
            Self::RevisionExhausted => "project_revision_exhausted",
            Self::MissingProject => "project_missing",
            Self::MissingPlan => "selection_plan_missing",
            Self::EmptyPlan => "selection_plan_empty",
            Self::NeedsReview => "selection_plan_needs_review",
            Self::ProjectChanged { .. } => "project_revision_changed",
            Self::MissingAsset(_) => "selection_asset_missing",
            Self::AssetChanged { .. } => "selection_asset_changed",
            Self::StaleEdit { .. } => "selection_edit_stale",
            Self::DuplicateAsset(_) => "selection_asset_repeated",
            Self::NoUndo => "project_undo_empty",
            Self::NoRedo => "project_redo_empty",
        })
    }
}

impl std::error::Error for Error {}
