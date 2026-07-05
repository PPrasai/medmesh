//! `PacsPort` (04_architecture.md §4, M5 T1: finalized): discover, export, import, delete,
//! metadata against the local PACS (Orthanc). `export` produces the canonical transfer payload
//! (ADR-0008) as a staging artifact (a spool file — never a whole-study `Vec<u8>`,
//! `04_architecture.md` §5).

use std::path::{Path, PathBuf};

use async_trait::async_trait;

#[derive(Debug, thiserror::Error)]
pub enum PacsError {
    #[error("PACS unavailable")]
    Unavailable,
    #[error("no such study: {0}")]
    NotFound(String),
    #[error("PACS operation failed: {0}")]
    Failed(String),
}

/// Non-PHI technical metadata about one PACS study (`05_protocol_and_ledger.md` §10: no
/// patient name, birth date, accession number, or description).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacsStudyMetadata {
    pub local_pacs_reference: String,
    pub modality: Option<String>,
    pub instance_count: u32,
}

#[async_trait]
pub trait PacsPort: Send + Sync {
    /// Downcast hook (test-only convenience): lets an integration test that knows it booted a
    /// real node with `pacs.backend_type: "mock"` reach the concrete `MockPacs` to seed a study
    /// via `register_study` before triggering a flow that exports it (M8 T1 UC-2/UC-3 task g).
    /// Every real backend just returns `self`.
    fn as_any(&self) -> &dyn std::any::Any;

    /// Lists studies currently available in the PACS (technical metadata only, no PHI).
    async fn discover(&self) -> Result<Vec<PacsStudyMetadata>, PacsError>;

    /// Non-PHI technical metadata for one study.
    async fn metadata(&self, local_pacs_reference: &str) -> Result<PacsStudyMetadata, PacsError>;

    /// Exports the study as the canonical transfer payload (ADR-0008: a deterministic,
    /// uncompressed ustar archive of its instances sorted by SOPInstanceUID, normalized
    /// headers) staged to a spool file, and returns its path.
    async fn export(&self, local_pacs_reference: &str) -> Result<PathBuf, PacsError>;

    /// Imports a staged canonical payload, returning the new study's `local_pacs_reference`.
    async fn import(&self, staged_path: &Path) -> Result<String, PacsError>;

    async fn delete(&self, local_pacs_reference: &str) -> Result<(), PacsError>;
}
