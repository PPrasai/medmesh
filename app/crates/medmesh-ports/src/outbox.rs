//! `OutboxPort` (part of the `StoragePort` surface, `04_architecture.md` §4):
//! `pending_operations` — the execution queue (M4 T2, T4). A step records intent here, then
//! executes, then confirms; `PENDING_LEDGER` entries drain exactly once on ledger recovery
//! (T4), reusing the idempotency store (M3) to guarantee that.

use async_trait::async_trait;
use medmesh_core::{OperationId, PendingOperationStatus};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingOperation {
    pub operation_id: OperationId,
    pub operation_type: String,
    /// JSON; NO PHI (`db_schema.sql`).
    pub payload: String,
    pub status: PendingOperationStatus,
}

#[derive(Debug, thiserror::Error)]
pub enum OutboxError {
    #[error("outbox storage failure: {0}")]
    Storage(String),
}

#[async_trait]
pub trait OutboxPort: Send + Sync {
    async fn enqueue(&self, op: PendingOperation) -> Result<(), OutboxError>;

    async fn mark_confirmed(&self, operation_id: OperationId) -> Result<(), OutboxError>;

    async fn mark_failed(&self, operation_id: OperationId, error: &str) -> Result<(), OutboxError>;

    /// Every entry still `PENDING` — what a recovery drain replays.
    async fn pending(&self) -> Result<Vec<PendingOperation>, OutboxError>;
}
