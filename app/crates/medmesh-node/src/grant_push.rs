//! `GrantPushPort` impl (M8 T1 UC-2/UC-3 task f): the concrete "export -> propose -> send" glue
//! for the confirmed "custodian auto-pushes on grant" design decision. Lives in `medmesh-node`
//! (not `medmesh-application`) because it needs `PacsPort::export` and
//! `medmesh-transfer::build_proposal`, both forbidden dependencies for `application`
//! (`04_architecture.md` §3: "talk to ports, not adapters").

use std::sync::Arc;

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, NodeId, OperationId};
use medmesh_ports::{GrantPushError, GrantPushPort, PacsPort, StudyStorePort, TransportPort};
use parity_scale_codec::Encode;

use medmesh_transport::Libp2pTransport;

use crate::dispatch::{PendingProposal, PendingProposals};

/// Holds the individual pieces it needs from the node's identity/transport rather than a full
/// `DispatchContext` -- `DispatchContext` now carries a `grant_push: Arc<dyn GrantPushPort>`
/// field (UC-18's emergency auto-release), so `GrantPusher` depending on the whole
/// `DispatchContext` would be circular: `bootstrap` couldn't finish building either without the
/// other already existing.
pub struct GrantPusher {
    pub pacs: Arc<dyn PacsPort>,
    pub studies: Arc<dyn StudyStorePort>,
    pub transport: Arc<Libp2pTransport>,
    pub node_secret_key: Arc<[u8; 32]>,
    pub own_node_id: NodeId,
    pub pending_proposals: PendingProposals,
    /// Proposed chunk size for a freshly built proposal (`config.schema.json`
    /// `transport_limits.chunk_size_max_bytes` is a reasonable default -- the Consumer clamps
    /// it into its own bounds via `negotiate_chunk_size` regardless).
    pub proposed_chunk_size_bytes: u32,
}

#[async_trait]
impl GrantPushPort for GrantPusher {
    async fn push_transfer(
        &self,
        federation_study_id: FederationStudyId,
        grant_operation_id: OperationId,
        consumer_node_id: NodeId,
    ) -> Result<(), GrantPushError> {
        let study = self
            .studies
            .get(federation_study_id)
            .await
            .map_err(|e| GrantPushError::Session(e.to_string()))?
            .ok_or(GrantPushError::UnknownStudy(federation_study_id))?;

        let spool_path = self
            .pacs
            .export(&study.local_pacs_reference)
            .await
            .map_err(|e| GrantPushError::Pacs(e.to_string()))?;

        let proposal = medmesh_transfer::build_proposal(
            federation_study_id,
            grant_operation_id,
            &spool_path,
            self.proposed_chunk_size_bytes,
            0,
        )
        .await
        .map_err(|e| GrantPushError::Session(e.to_string()))?;

        self.pending_proposals.lock().unwrap().insert(
            grant_operation_id,
            PendingProposal {
                proposal: proposal.clone(),
                spool_path: spool_path.to_string_lossy().to_string(),
            },
        );

        let envelope = medmesh_application::build_signed_envelope(
            self.node_secret_key.as_ref(),
            self.own_node_id,
            "TransferSessionProposal",
            OperationId::new_v4(),
            proposal.encode(),
        )
        .map_err(|e| GrantPushError::Session(e.to_string()))?;

        self.transport
            .send(consumer_node_id, envelope.encode())
            .await
            .map_err(|e| GrantPushError::Session(e.to_string()))?;
        Ok(())
    }
}
