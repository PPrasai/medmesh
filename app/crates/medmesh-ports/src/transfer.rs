//! `TransferPort` (04_architecture.md §4, finalized M6 T2): start/resume a transfer session —
//! by this point `TransferSessionStorePort` already holds a `transfer_sessions` row (created by
//! the M6 T1 negotiation step) naming the peer, spool path, negotiated chunk size, total bytes,
//! and expected integrity hash, so `send`/`receive` need only a `transfer_id` and look
//! everything else up. Bounded memory: an implementation must read/write at most one negotiated
//! chunk at a time, never the whole spool file (`04_architecture.md` §5).

use medmesh_core::TransferId;

#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error("transfer session {0} not found")]
    SessionNotFound(TransferId),
    #[error("transfer session {0} is missing required field: {1}")]
    IncompleteSession(TransferId, &'static str),
    #[error("integrity mismatch on transfer {transfer_id}: expected {expected}, got {actual}")]
    IntegrityMismatch {
        transfer_id: TransferId,
        expected: String,
        actual: String,
    },
    #[error("transfer failed: {0}")]
    Failed(String),
}

#[async_trait::async_trait]
pub trait TransferPort: Send + Sync {
    /// Streams the session's spool file to its peer, resuming from
    /// `transfer_sessions.bytes_transferred`, and marks the session `COMPLETED` on success.
    async fn send(&self, transfer_id: TransferId) -> Result<(), TransferError>;

    /// Receives the session's peer bytes into its spool file, resuming from
    /// `bytes_transferred`, then verifies the reassembled canonical payload's `SHA-256` against
    /// `transfer_sessions.integrity_hash` before marking the session `COMPLETED` (ADR-0008). On
    /// mismatch, marks the session `FAILED` and returns `TransferError::IntegrityMismatch` —
    /// never a partial success (UC-6).
    async fn receive(&self, transfer_id: TransferId) -> Result<(), TransferError>;
}
