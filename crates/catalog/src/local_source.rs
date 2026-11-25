use crate::model::Result;
use crate::{Catalog, CatalogError, ExactContent, MediaWorker, SourceId, windows};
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
    pub container: Option<windows::Identity>,
    pub files: Option<Vec<MetadataPermit>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MetadataPermit {
    pub identity: windows::Identity,
    pub bytes: u64,
    #[serde(default)]
    pub sha256: Option<[u8; 32]>,
}

impl MetadataScope {
    pub(crate) fn personal() -> Self {
        Self {
            container: None,
            files: None,
        }
    }

    pub(crate) fn is_personal(&self) -> bool {
        self.container.is_none() && self.files.is_none()
    }

    pub(crate) fn file(&self, identity: &[u8], bytes: u64) -> Option<&MetadataPermit> {
        self.files
            .as_ref()?
            .iter()
            .find(|file| file.identity == identity && file.bytes == bytes)
    }

    pub(crate) fn validate(&self, root: windows::Identity) -> Result<()> {
        let (Some(container), Some(files)) = (self.container, &self.files) else {
            return Err(CatalogError::IneligibleSource);
        };
        let mut unique = BTreeSet::new();
        if files.is_empty()
            || files.len() > 512
            || container == root
            || container[..8] != root[..8]
            || files.iter().any(|file| {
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
        if let Some(container) = self.container
            && (ancestors.len() < 2 || ancestors[ancestors.len() - 2] != container)
        {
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
    PersonalLocal,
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
    personal: bool,
    sources: Vec<SourceId>,
    pending: Option<Pending>,
    analysis: Option<(String, Instant, LocalAnalysisApproval)>,
}

#[derive(Serialize)]
pub struct LocalAnalysisPrompt {
    pub confirmation_id: String,
    pub source_id: String,
    pub eligible_count: u32,
}

pub struct LocalAnalysisApproval {
    pub(crate) source: SourceId,
    pub(crate) generation: i64,
    pub(crate) count: u32,
}

impl LocalAnalysisApproval {
    pub fn source(&self) -> &SourceId {
        &self.source
    }
    pub fn count(&self) -> u32 {
        self.count
    }
}

impl LocalSourceEnrollment {
    pub fn locked() -> Self {
        Self {
            proof: None,
            personal: false,
            sources: Vec::new(),
            pending: None,
            analysis: None,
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
            personal: false,
            sources: source.into_iter().collect(),
            pending: None,
            analysis: None,
        })
    }

    pub fn personal_local(catalog: &mut Catalog) -> Result<Self> {
        Ok(Self {
            personal: true,
            sources: catalog.restore_personal_sources()?,
            ..Self::locked()
        })
    }

    pub fn state(&self) -> LocalSourceState {
        if self.personal {
            LocalSourceState::PersonalLocal
        } else if self.proof.is_some() {
            LocalSourceState::SyntheticTest
        } else {
            LocalSourceState::PrivacyGatePending
        }
    }

    /// The first registered folder (the only one outside personal mode).
    pub fn source(&self) -> Option<&SourceId> {
        self.sources.first()
    }

    /// Every registered folder, in registration order.
    pub fn sources(&self) -> &[SourceId] {
        &self.sources
    }

    pub fn contains(&self, id: &SourceId) -> bool {
        self.sources.contains(id)
    }

    pub fn contains_content(&self, id: &SourceId, evidence: ExactContent) -> bool {
        self.source() == Some(id)
            && self.proof.as_ref().is_some_and(|proof| {
                proof.scope.files.as_ref().is_some_and(|files| {
                    files.iter().any(|file| {
                        file.bytes == evidence.byte_length && file.sha256 == Some(evidence.sha256)
                    })
                })
            })
    }

    fn require_enabled(&self) -> Result<()> {
        if self.personal || self.proof.is_some() {
            Ok(())
        } else {
            Err(CatalogError::PrivacyGatePending)
        }
    }

    pub fn prepare_analysis(
        &mut self,
        catalog: &Catalog,
        source: &SourceId,
    ) -> Result<LocalAnalysisPrompt> {
        self.require_enabled()?;
        self.analysis = None;
        if !self.contains(source) {
            return Err(CatalogError::IneligibleSource);
        }
        let approval = catalog.prepare_external_analysis(source)?;
        let id = windows::new_id()?;
        let reply = LocalAnalysisPrompt {
            confirmation_id: id.clone(),
            source_id: source.0.clone(),
            eligible_count: approval.count(),
        };
        self.analysis = Some((id, Instant::now() + CONFIRMATION_LIFETIME, approval));
        Ok(reply)
    }

    pub fn confirm_analysis(
        &mut self,
        catalog: &Catalog,
        token: &str,
    ) -> Result<LocalAnalysisApproval> {
        self.require_enabled()?;
        if self
            .analysis
            .as_ref()
            .is_none_or(|(id, expires, _)| id != token || *expires <= Instant::now())
        {
            return Err(CatalogError::InvalidConfirmation);
        }
        let (_, _, approved) = self
            .analysis
            .take()
            .ok_or(CatalogError::InvalidConfirmation)?;
        let live = catalog.prepare_external_analysis(approved.source())?;
        if live.generation != approved.generation || live.count != approved.count {
            return Err(CatalogError::InvalidConfirmation);
        }
        Ok(approved)
    }

    pub fn prepare(
        &mut self,
        path: PathBuf,
        intent: LocalSourceIntent,
    ) -> Result<LocalSourcePrompt> {
        self.require_enabled()?;
        self.pending = None;
        self.analysis = None;
        if !local_folder(&path)
            || self
                .proof
                .as_ref()
                .is_some_and(|proof| path.parent() != Some(proof.container.as_path()))
        {
            return Err(CatalogError::IneligibleSource);
        }
        let operation = match &intent {
            LocalSourceIntent::Register
                if self.sources.is_empty()
                    || (self.personal && self.sources.len() < crate::MAX_PERSONAL_SOURCES) =>
            {
                LocalSourceOperation::Register
            }
            LocalSourceIntent::Reconnect(requested) if self.contains(requested) => {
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
        self.require_enabled()?;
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
                catalog.register_metadata_source(worker, &pending.path, self.proof.as_ref())?
            }
            LocalSourceIntent::Reconnect(source) => {
                catalog.rebind_source(worker, &source, &pending.path)?;
                source
            }
        };
        if !self.contains(&source) {
            self.sources.push(source.clone());
        }
        Ok(source)
    }

    /// Remove a personal folder from Momentia. Files are never touched.
    pub fn detach(&mut self, catalog: &mut Catalog, source: &SourceId) -> Result<()> {
        if !self.personal || !self.contains(source) {
            return Err(CatalogError::IneligibleSource);
        }
        self.pending = None;
        self.analysis = None;
        catalog.detach_personal_source(source)?;
        self.sources.retain(|known| known != source);
        Ok(())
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
