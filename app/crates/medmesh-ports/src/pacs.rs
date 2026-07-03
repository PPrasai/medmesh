//! `PacsPort` (04_architecture.md §4): discover, export, import, delete against the local PACS
//! (Orthanc). Minimal placeholder shape — M4's workflows don't call it (registration just
//! records the `local_pacs_reference` the admin API already supplies); M5 pins the real
//! signature against actual Orthanc responses (CLAUDE.md §5: spike first, don't guess).

use std::path::{Path, PathBuf};

use async_trait::async_trait;

#[derive(Debug, thiserror::Error)]
pub enum PacsError {
    #[error("PACS unavailable")]
    Unavailable,
    #[error("PACS operation failed: {0}")]
    Failed(String),
}

#[async_trait]
pub trait PacsPort: Send + Sync {
    /// Exports the study to a spool file (never a whole-study `Vec<u8>`, `04_architecture.md`
    /// §5) and returns its path.
    async fn export(&self, local_pacs_reference: &str) -> Result<PathBuf, PacsError>;

    /// Imports a spooled study, returning its new `local_pacs_reference`.
    async fn import(&self, staged_path: &Path) -> Result<String, PacsError>;

    async fn delete(&self, local_pacs_reference: &str) -> Result<(), PacsError>;
}
