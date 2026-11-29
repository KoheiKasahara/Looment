#![cfg(target_os = "windows")]

mod storage;
mod windows;

#[cfg(feature = "probe")]
pub mod probe;

#[cfg(feature = "runtime")]
mod cache;
#[cfg(feature = "runtime")]
mod catalog;
#[cfg(feature = "runtime")]
mod filename_order;
#[cfg(feature = "runtime")]
mod local_source;
mod model;
#[cfg(feature = "runtime")]
mod synthetic;
#[cfg(feature = "runtime")]
mod worker;
#[cfg(feature = "runtime")]
pub use synthetic::{SyntheticFile, SyntheticLease, SyntheticWorkspace};

#[cfg(feature = "runtime")]
pub use catalog::{
    ANALYSIS_PREVIEW_PAGE, Catalog, MAX_PERSONAL_ITEMS, MAX_PERSONAL_SOURCES, ProgressReader,
};
#[cfg(feature = "runtime")]
pub use local_source::{
    GeneratedLocalProof, LocalAnalysisApproval, LocalAnalysisPrompt, LocalSourceEnrollment,
    LocalSourceIntent, LocalSourceOperation, LocalSourcePrompt, LocalSourceState,
};
pub use model::*;
#[cfg(feature = "runtime")]
pub use worker::MediaWorker;
#[cfg(feature = "runtime")]
#[doc(hidden)]
pub use worker::worker_stdio;
