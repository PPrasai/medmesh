//! `AuditLogPort` (M8 T2, `GET /audit`): append-only local `audit_log` rows -- the fixed set of
//! on-ledger events (mirrored for local query convenience) and local-only audit events
//! (`05_protocol_and_ledger.md` §1: `TransferStarted, TransferProgress, TransferFailed,
//! ConnectionEstablished, ConnectionLost`), plus attributed automated actions (ADR-0042, e.g.
//! `system:emergency-auto-release`). Never carries PHI (`db_schema.sql`: `metadata_hash` is a
//! hash, not the details themselves).

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, OperationId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditLogRow {
    pub event_id: OperationId,
    pub event_type: String,
    pub actor: String,
    pub federation_study_id: Option<FederationStudyId>,
    pub timestamp: String,
    pub metadata_hash: Option<String>,
    pub ledger_reference: Option<String>,
    /// Caller-supplied local attribution (ADR-0032/ADR-0042); never on-ledger.
    pub acting_user: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum AuditLogStoreError {
    #[error("audit log store failure: {0}")]
    Storage(String),
}

#[async_trait]
pub trait AuditLogPort: Send + Sync {
    async fn record(&self, row: AuditLogRow) -> Result<(), AuditLogStoreError>;

    async fn list_all(&self) -> Result<Vec<AuditLogRow>, AuditLogStoreError>;
}
