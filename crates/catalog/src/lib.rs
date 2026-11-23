#![cfg(target_os = "windows")]

mod storage;
mod windows;

#[cfg(feature = "probe")]
pub mod probe;

#[cfg(feature = "runtime")]
mod cache;
#[cfg(feature = "runtime")]
mod catalog;
mod model;
#[cfg(feature = "runtime")]
mod synthetic;
#[cfg(feature = "runtime")]
mod worker;
#[cfg(feature = "runtime")]
pub use synthetic::{SyntheticFile, SyntheticLease, SyntheticWorkspace};

#[cfg(feature = "runtime")]
pub use catalog::{Catalog, ProgressReader};
pub use model::*;
#[cfg(feature = "runtime")]
pub use worker::MediaWorker;
#[cfg(feature = "runtime")]
#[doc(hidden)]
pub use worker::worker_stdio;
