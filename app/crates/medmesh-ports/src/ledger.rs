//! `LedgerPort` (04_architecture.md §4): submit an on-ledger event, await confirmation, check
//! reachability. Real impl (Substrate) is M7's spike-first adapter (ADR-0017); M4's workflows
//! run against an in-memory mock (`04_application-workflows.md` T1).

use async_trait::async_trait;
use medmesh_core::{OnLedgerEventPayload, OperationId};

#[derive(Debug, thiserror::Error)]
pub enum LedgerError {
    #[error("ledger unavailable")]
    Unavailable,
    #[error("ledger rejected the event: {0}")]
    Rejected(String),
}

#[async_trait]
pub trait LedgerPort: Send + Sync {
    /// Submits `event` and blocks until it is confirmed (or rejected). A real adapter's
    /// "confirmation" is a block inclusion; the mock can confirm immediately.
    async fn submit(&self, event: OnLedgerEventPayload) -> Result<(), LedgerError>;

    /// Has `operation_id`'s event already been submitted (idempotency at the ledger,
    /// `ledger_invariants.vectors.json` "duplicate_operation_id")?
    async fn is_submitted(&self, operation_id: OperationId) -> bool;

    /// Is the ledger currently reachable? Drives PENDING_LEDGER queueing (T4).
    async fn is_available(&self) -> bool;
}
