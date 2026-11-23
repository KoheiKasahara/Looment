//! Compile-time-only read binding for an externally seeded generated catalog.
use crate::{
    DEFAULT_NAMESPACE, demo,
    protocol::{Fault, Result},
};
use momentia_catalog::{Catalog, SyntheticWorkspace};
use momentia_projects::{self as projects, ProjectId};
use rusqlite::params;
use std::os::windows::ffi::OsStrExt;

const PROJECT_NAME: &str = "合成索引 50,000 件";

pub fn check_namespace(namespace: &str) -> Result<()> {
    // Do not touch the normal sandbox, even in a misconfigured test build.
    if namespace == DEFAULT_NAMESPACE || cfg!(feature = "local-source-test") {
        return Err(Fault::new("scale_fixture_invalid"));
    }
    Ok(())
}

pub fn check_scope(
    catalog: &mut Catalog,
    workspace: &SyntheticWorkspace,
    scope: Option<&demo::Scope>,
) -> Result<()> {
    let scope = scope
        .filter(|scope| scope.files.is_empty())
        .ok_or_else(|| Fault::new("scale_fixture_invalid"))?;
    let root: Vec<u8> = workspace
        .source_path(&scope.directory)?
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    catalog.project_transaction(|tx| {
        let admitted: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sources WHERE id=?1 AND kind=0 AND root=?2 AND completed>0)
                AND NOT EXISTS(SELECT 1 FROM desktop_encoder)",
            params![scope.source, root], |row| row.get(0),
        )?;
        let project = projects::current_project(tx, ProjectId(scope.project))?;
        if !admitted || project.settings.name != PROJECT_NAME {
            return Err(Fault::new("scale_fixture_invalid"));
        }
        Ok(())
    })
}

pub fn read_operation(operation: &str) -> bool {
    matches!(
        operation,
        "hello"
            | "local_sources_get"
            | "projects_page"
            | "project_get"
            | "sources_page"
            | "source_entries_page"
            | "catalog_page"
            | "project_candidates_page"
            | "plan_page"
            | "notices_page"
            | "burst_members_page"
            | "thumbnail"
            | "encoder_get"
    )
}

#[cfg(test)]
mod seed;
