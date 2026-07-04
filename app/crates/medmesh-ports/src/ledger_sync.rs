//! `LedgerSyncPort` (part of the `StoragePort` surface, `04_architecture.md` §4): the
//! `ledger_sync_state` cursor row (M7 T3). `medmesh-ledger` never touches SQLite directly
//! (`ledger→storage` is forbidden, §3) -- the node's composition root persists the cursor
//! through this port after folding each new block's events (ADR-0006/ADR-0037: the actual
//! background sync loop that drives this is wired in M8 T1, alongside the rest of the live
//! node event loop; this port and the adapter's event-decoding capability are what M7 T3
//! proves in isolation).

use async_trait::async_trait;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LedgerSyncCursor {
    pub last_processed_block_hash: Option<String>,
    pub last_processed_event_id: Option<String>,
    pub last_synced_at: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum LedgerSyncStoreError {
    #[error("ledger sync store failure: {0}")]
    Storage(String),
}

#[async_trait]
pub trait LedgerSyncPort: Send + Sync {
    /// The single persisted cursor row. `None` fields mean "never synced" (UC-8: a fresh node
    /// reconciles from genesis).
    async fn get_cursor(&self) -> Result<LedgerSyncCursor, LedgerSyncStoreError>;

    /// Advances the cursor after a block's events have been folded into derived state. Callers
    /// must persist this *after* the fold succeeds, never before -- a crash between fold and
    /// persist re-processes that block on restart, which the fold's own idempotency
    /// (`duplicate_operation_id`) makes safe.
    async fn advance_cursor(&self, cursor: LedgerSyncCursor) -> Result<(), LedgerSyncStoreError>;
}
