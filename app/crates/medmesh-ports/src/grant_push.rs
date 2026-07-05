//! `GrantPushPort` (M8 T1 UC-2/UC-3 task f, confirmed design decision #1 "custodian auto-pushes
//! on grant"): exports the study via `PacsPort`, builds a transfer session proposal, and sends
//! it to the consumer's node -- best-effort, never blocking or failing the grant HTTP response,
//! since the `AccessGranted` ledger event already committed is authoritative (UC-9). Defined as
//! a port (rather than called directly from `medmesh-api`) because the real implementation
//! needs `PacsPort::export` + `medmesh-transfer`'s session-building, both forbidden
//! dependencies for `api`/`application` (`04_architecture.md` §3); `medmesh-node` implements it.

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, NodeId, OperationId};

#[derive(Debug, thiserror::Error)]
pub enum GrantPushError {
    #[error("no local study record for {0} -- cannot resolve its local PACS reference")]
    UnknownStudy(FederationStudyId),
    #[error("PACS export failed: {0}")]
    Pacs(String),
    #[error("failed to build or send the transfer session proposal: {0}")]
    Session(String),
}

#[async_trait]
pub trait GrantPushPort: Send + Sync {
    async fn push_transfer(
        &self,
        federation_study_id: FederationStudyId,
        grant_operation_id: OperationId,
        consumer_node_id: NodeId,
    ) -> Result<(), GrantPushError>;
}
