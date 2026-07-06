//! `TransferSessionStorePort` (part of the `StoragePort` surface, `04_architecture.md` §4):
//! `transfer_sessions` rows (M6 T1 negotiation, T3 resume/crash-recovery).

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, OperationId, TransferDirection, TransferId, TransferStatus};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferSessionRow {
    pub transfer_id: TransferId,
    pub federation_study_id: FederationStudyId,
    pub grant_id: OperationId,
    pub from_peer: String,
    pub to_peer: String,
    pub direction: TransferDirection,
    pub status: TransferStatus,
    pub negotiated_chunk_size: u32,
    pub bytes_transferred: u64,
    pub total_bytes: Option<u64>,
    pub integrity_hash: Option<String>,
    pub spool_path: String,
    pub retry_count: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum TransferSessionStoreError {
    #[error("transfer session store failure: {0}")]
    Storage(String),
}

#[async_trait]
pub trait TransferSessionStorePort: Send + Sync {
    async fn create(&self, session: TransferSessionRow) -> Result<(), TransferSessionStoreError>;

    /// Advances `bytes_transferred` (and, when reaching a terminal state, `status`) for an
    /// in-flight session -- called after each chunk lands, so a crash mid-transfer resumes from
    /// the last persisted byte count rather than restarting (M6 T3, UC-8).
    async fn update_progress(
        &self,
        transfer_id: TransferId,
        bytes_transferred: u64,
        status: TransferStatus,
    ) -> Result<(), TransferSessionStoreError>;

    async fn get(
        &self,
        transfer_id: TransferId,
    ) -> Result<Option<TransferSessionRow>, TransferSessionStoreError>;

    /// Every session not yet in a terminal state -- what a restart must resume or garbage-
    /// collect (UC-8).
    async fn list_in_progress(&self) -> Result<Vec<TransferSessionRow>, TransferSessionStoreError>;

    /// Every transfer session regardless of status (M8 T2, `GET /transfers`).
    async fn list_all(&self) -> Result<Vec<TransferSessionRow>, TransferSessionStoreError>;
}
