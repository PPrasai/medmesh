//! `GrantStorePort` (part of the `StoragePort` surface, `04_architecture.md` §4): local
//! `access_grants` rows. Needed for two reasons: `transfer_sessions` has a real FK to
//! `access_grants(grant_id)` (`db_schema.sql`), so a grant must be persisted locally before any
//! transfer session negotiated under it can be; and it's the missing piece
//! `medmesh-api::admin::post_revoke` has been waiting on since M4 (a 501 stub, documented
//! there) to resolve a `grant_id` back to its `federation_study_id`/`consumer_org_id` for UC-4.

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, GrantStatus, NodeId, OperationId, OrganizationId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantRow {
    pub grant_id: OperationId,
    pub federation_study_id: FederationStudyId,
    pub from_org: OrganizationId,
    pub to_org: OrganizationId,
    pub in_response_to: Option<OperationId>,
    pub status: GrantStatus,
    pub granted_at: String,
    pub emergency: bool,
    /// ADR-0048 [SAFETY]: this study was released via a non-deterministic (no-national-ID)
    /// patient match -- flagged so an auditor can find every one without cross-referencing
    /// `access_requests`.
    pub non_deterministic_match: bool,
    /// Operator-supplied at grant time (M8 T1, no peer directory service exists yet), never
    /// ledger-carried. Needed to re-address the Consumer when an asynchronous
    /// `AcceptTransfer`/`RejectTransfer` arrives for a grant-first push (ADR-0025, UC-14, task
    /// j) -- pull (`in_response_to.is_some()`) never needs this since it streams synchronously
    /// off the grant call itself.
    pub consumer_node_id: Option<NodeId>,
}

#[derive(Debug, thiserror::Error)]
pub enum GrantStoreError {
    #[error("grant store failure: {0}")]
    Storage(String),
    #[error("grant {0} not found")]
    NotFound(OperationId),
    #[error("grant {0} is not ACTIVE (already revoked/expired)")]
    NotActive(OperationId),
}

#[async_trait]
pub trait GrantStorePort: Send + Sync {
    async fn create(&self, row: GrantRow) -> Result<(), GrantStoreError>;

    async fn get(&self, grant_id: OperationId) -> Result<Option<GrantRow>, GrantStoreError>;

    /// Transitions an `ACTIVE` grant to `REVOKED` (UC-4). Fails with `NotFound`/`NotActive` if
    /// the row is missing or already revoked/expired -- a grant is revoked exactly once.
    async fn revoke(&self, grant_id: OperationId) -> Result<(), GrantStoreError>;
}
