use crate::model::Result;
use crate::{Catalog, CatalogError, MediaWorker, SourceId, windows};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf, Prefix},
    time::{Duration, Instant},
};

const CONFIRMATION_LIFETIME: Duration = Duration::from_secs(90);

/// Trusted test issuer writes these receipts at creation time. This is never
/// deserialized from a desktop request. Desktop production does not issue grants.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneratedLocalProof {
    container: PathBuf,
    pub(crate) root: windows::Identity,
    pub(crate) scope: MetadataScope,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MetadataScope {
    pub container: windows::Identity,
    pub files: Vec<MetadataPermit>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MetadataPermit {
    pub identity: windows::Identity,
    pub bytes: u64,
}

impl MetadataScope {
    pub(crate) fn validate(&self, root: windows::Identity) -> Result<()> {
        let mut unique = BTreeSet::new();
        if self.files.is_empty()
            || self.files.len() > 512
            || self.container == root
            || self.container[..8] != root[..8]
            || self.files.iter().any(|file| {
                file.identity[..8] != root[..8]
                    || file.bytes > i64::MAX as u64
                    || !unique.insert(file.identity)
            })
        {
            return Err(CatalogError::IneligibleSource);
        }
        Ok(())
    }

    pub(crate) fn check_parent(&self, ancestors: &[windows::Identity]) -> Result<()> {
        if ancestors.len() < 2 || ancestors[ancestors.len() - 2] != self.container {
            return Err(CatalogError::IneligibleSource);
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalSourceState {
    PrivacyGatePending,
    SyntheticTest,
}

pub enum LocalSourceIntent {
    Register,
    Reconnect(SourceId),
}

#[derive(Serialize)]
pub struct LocalSourcePrompt {
    pub confirmation_id: String,
    pub display_name: String,
    pub intent: LocalSourceOperation,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalSourceOperation {
    Register,
    Reconnect,
}

struct Pending {
    path: PathBuf,
    intent: LocalSourceIntent,
    id: String,
    expires: Instant,
}

/// Native confirmation state for metadata-only local enrollment. Dropping the
/// session discards every pending confirmation; approved IDs live in Catalog.
pub struct LocalSourceEnrollment {
    proof: Option<GeneratedLocalProof>,
    source: Option<SourceId>,
    pending: Option<Pending>,
}

impl LocalSourceEnrollment {
    pub fn locked() -> Self {
        Self {
            proof: None,
            source: None,
            pending: None,
        }
    }

    pub fn generated_test(proof: GeneratedLocalProof, catalog: &mut Catalog) -> Result<Self> {
        if !local_folder(&proof.container) {
            return Err(CatalogError::IneligibleSource);
        }
        proof.scope.validate(proof.root)?;
        let source = catalog.restore_metadata_scope(&proof)?;
        Ok(Self {
            proof: Some(proof),
            source,
            pending: None,
        })
    }

    pub fn state(&self) -> LocalSourceState {
        if self.proof.is_some() {
            LocalSourceState::SyntheticTest
        } else {
            LocalSourceState::PrivacyGatePending
        }
    }

    pub fn source(&self) -> Option<&SourceId> {
        self.source.as_ref()
    }

    pub fn prepare(
        &mut self,
        path: PathBuf,
        intent: LocalSourceIntent,
    ) -> Result<LocalSourcePrompt> {
        let proof = self
            .proof
            .as_ref()
            .ok_or(CatalogError::PrivacyGatePending)?;
        self.pending = None;
        if !local_folder(&path) || path.parent() != Some(proof.container.as_path()) {
            return Err(CatalogError::IneligibleSource);
        }
        let operation = match (&intent, &self.source) {
            (LocalSourceIntent::Register, None) => LocalSourceOperation::Register,
            (LocalSourceIntent::Reconnect(requested), Some(approved)) if requested == approved => {
                LocalSourceOperation::Reconnect
            }
            _ => return Err(CatalogError::InvalidRequest),
        };
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(CatalogError::InvalidRequest)?;
        let id = windows::new_id()?;
        let reply = LocalSourcePrompt {
            confirmation_id: id.clone(),
            display_name: name.into(),
            intent: operation,
        };
        self.pending = Some(Pending {
            path,
            intent,
            id,
            expires: Instant::now() + CONFIRMATION_LIFETIME,
        });
        Ok(reply)
    }

    pub fn confirm(
        &mut self,
        catalog: &mut Catalog,
        worker: &MediaWorker,
        token: &str,
    ) -> Result<SourceId> {
        let proof = self
            .proof
            .as_ref()
            .ok_or(CatalogError::PrivacyGatePending)?;
        if self
            .pending
            .as_ref()
            .is_none_or(|pending| pending.id != token || pending.expires <= Instant::now())
        {
            return Err(CatalogError::InvalidConfirmation);
        }
        let pending = self
            .pending
            .take()
            .ok_or(CatalogError::InvalidConfirmation)?;
        let source = match pending.intent {
            LocalSourceIntent::Register => {
                catalog.register_metadata_source(worker, &pending.path, proof)?
            }
            LocalSourceIntent::Reconnect(source) => {
                catalog.rebind_source(worker, &source, &pending.path)?;
                source
            }
        };
        self.source = Some(source.clone());
        Ok(source)
    }
}

fn local_folder(path: &Path) -> bool {
    let mut names = path.components();
    matches!(names.next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
        && names.next() == Some(Component::RootDir)
        && names.clone().next().is_some()
        && names.all(|part| {
            matches!(part, Component::Normal(name) if name.to_str().is_some_and(|name|
            name.encode_utf16().count() <= 255 && !name.ends_with([' ', '.'])
                && !name.contains([':', '\0', '/', '\\', '*', '?', '<', '>', '|', '"'])
            ))
        })
}
