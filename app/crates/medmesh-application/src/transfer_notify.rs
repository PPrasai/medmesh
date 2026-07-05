//! Best-effort P2P notifications layered on top of the ledger-authoritative workflows in
//! `workflows::ledger_workflows` (M8 T1 UC-2/UC-3, per the confirmed design in
//! `.claude/specs/plans/08_federation-workflow-and-hardening.md`'s T1 sub-breakdown). The
//! `TransferRequested` event already committed by `request_transfer` is authoritative
//! regardless of whether this notification is delivered (UC-9) -- callers must log a failure
//! here, never fail the caller-facing workflow because of it.

use medmesh_core::{FederationStudyId, MessageId, NodeId, OperationId, OrganizationId};
use medmesh_ports::{TransportError, TransportPort};
use medmesh_protocol::{sign_ed25519, Envelope, SignatureError};
use parity_scale_codec::Encode;

#[derive(Debug, thiserror::Error)]
pub enum NotifyError {
    #[error("failed to sign envelope: {0}")]
    Signing(#[from] SignatureError),
    #[error("failed to send envelope: {0}")]
    Transport(#[from] TransportError),
}

fn now_rfc3339_ish() -> String {
    // Kept dependency-free here (no chrono in medmesh-application) -- RFC3339-shaped and
    // monotonic enough for the envelope timestamp, which this implementation never parses.
    format!(
        "{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock before epoch")
            .as_nanos()
    )
}

/// Builds, signs (node key, ADR-0016), and sends a `RequestTransfer` envelope to the
/// custodian's node: a best-effort heads-up so `GET /access-requests` shows it immediately
/// instead of waiting on ledger sync. Payload mirrors the `TransferRequested` event it
/// accompanies (same `operation_id`, matched by `medmesh-node`'s inbound dispatcher) --
/// `federation_study_id` + `consumer_org_id`, SCALE-encoded.
pub async fn notify_request_transfer(
    transport: &dyn TransportPort,
    node_secret_key: &[u8],
    sender_node_id: NodeId,
    custodian_node_id: NodeId,
    operation_id: OperationId,
    federation_study_id: FederationStudyId,
    consumer_org_id: OrganizationId,
) -> Result<(), NotifyError> {
    let payload = (federation_study_id, consumer_org_id).encode();
    let mut envelope = Envelope {
        protocol_version: "1.0.0".to_string(),
        message_type: "RequestTransfer".to_string(),
        message_id: MessageId::new_v4(),
        operation_id,
        sequence_number: 0,
        sender_node_id,
        timestamp: now_rfc3339_ish(),
        payload,
        signature: Vec::new(),
    };
    let signature = sign_ed25519(node_secret_key, &envelope.signable_bytes())?;
    envelope.signature = signature.to_vec();
    transport.send(custodian_node_id, envelope.encode()).await?;
    Ok(())
}
