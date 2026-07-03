//! `ReplayGuardPort` (04_architecture.md §4, ADR-0004): per-sender monotonic sequence +
//! globally-seen message ids (`replay_state`/`seen_messages`, `db_schema.sql`). The state is
//! durable so replay protection survives a restart; `medmesh-protocol` only makes the pure
//! accept/reject decision once this state is loaded.

use async_trait::async_trait;
use medmesh_core::{MessageId, NodeId};

#[derive(Debug, thiserror::Error)]
pub enum ReplayGuardError {
    #[error("replay guard storage failure: {0}")]
    Storage(String),
}

#[async_trait]
pub trait ReplayGuardPort: Send + Sync {
    /// `sender`'s last recorded sequence number, if any has ever been recorded.
    async fn last_sequence(&self, sender: NodeId) -> Result<Option<u64>, ReplayGuardError>;

    /// Has this exact message id been seen before (globally — `seen_messages` has no
    /// per-sender scoping, matching `message_id`'s "globally unique" contract)?
    async fn is_message_seen(&self, message_id: MessageId) -> Result<bool, ReplayGuardError>;

    /// Atomically records `message_id` as seen and advances `sender`'s last sequence to
    /// `sequence_number` — both together, so a crash between the two can't desync them.
    async fn advance(
        &self,
        sender: NodeId,
        sequence_number: u64,
        message_id: MessageId,
    ) -> Result<(), ReplayGuardError>;
}
