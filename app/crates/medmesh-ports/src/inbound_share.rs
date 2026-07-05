//! `InboundShareStorePort` (part of the `StoragePort` surface, `04_architecture.md` §4):
//! `inbound_shares` rows -- the push accept-gate (ADR-0025, M6 T5). A grant-first
//! `AccessGranted` only authorizes; the recipient's node records a `PENDING_ACCEPT` row here and
//! must see an explicit `AcceptTransfer`/`RejectTransfer` (or a TTL expiry) before any bytes
//! stream (`05_protocol_and_ledger.md` §13). Pull (request-first) never creates a row here.

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, InboundShareStatus, NodeId, OperationId, OrganizationId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundShareRow {
    pub grant_operation_id: OperationId,
    pub federation_study_id: FederationStudyId,
    pub from_org: OrganizationId,
    /// The Custodian's node_id, captured automatically from the inbound `AccessGranted`
    /// envelope's `sender_node_id` (M8 T1 UC-14, task j/k) -- lets `AcceptTransfer`/
    /// `RejectTransfer` re-address the Custodian without needing an operator-supplied node_id
    /// or a peer-directory lookup by org.
    pub custodian_node_id: NodeId,
    pub status: InboundShareStatus,
    /// Push TTL (`sharing.push_accept_ttl_ms`, ADR-0025); `None` means no expiry was set.
    pub expires_at: Option<String>,
    /// Acting user (ADR-0032) who accepted/rejected; `None` until decided.
    pub decided_by_user: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum InboundShareStoreError {
    #[error("inbound share store failure: {0}")]
    Storage(String),
    #[error("inbound share {0} not found")]
    NotFound(OperationId),
    #[error("inbound share {0} is not PENDING_ACCEPT (already decided)")]
    NotPending(OperationId),
}

#[async_trait]
pub trait InboundShareStorePort: Send + Sync {
    /// Records a new pending push. Errors if a row for this `grant_operation_id` already exists
    /// (idempotency: a re-delivered `AccessGranted` must not reset an already-decided share).
    async fn create(&self, row: InboundShareRow) -> Result<(), InboundShareStoreError>;

    async fn get(
        &self,
        grant_operation_id: OperationId,
    ) -> Result<Option<InboundShareRow>, InboundShareStoreError>;

    /// Transitions a `PENDING_ACCEPT` row to a terminal status (`ACCEPTED`/`REJECTED` from an
    /// operator decision, or `EXPIRED` from TTL expiry). Fails with `NotPending` if the row is
    /// missing or already decided -- a decision is made exactly once.
    async fn decide(
        &self,
        grant_operation_id: OperationId,
        status: InboundShareStatus,
        decided_by_user: Option<String>,
    ) -> Result<(), InboundShareStoreError>;

    /// Every row still `PENDING_ACCEPT` whose `expires_at` is at or before `now` (RFC3339).
    /// Read-only: does not mutate state -- the caller `decide`s each to `EXPIRED` and
    /// auto-revokes the underlying grant.
    async fn list_overdue(&self, now: &str)
        -> Result<Vec<InboundShareRow>, InboundShareStoreError>;

    async fn list_pending(&self) -> Result<Vec<InboundShareRow>, InboundShareStoreError>;
}
