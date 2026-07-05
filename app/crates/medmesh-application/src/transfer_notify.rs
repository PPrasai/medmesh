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

/// A single clock read shared by `timestamp` and `sequence_number` -- nanoseconds since the
/// epoch, dependency-free (no chrono in medmesh-application). `ReplayGuardPort::advance`
/// requires the latter to be strictly increasing per `sender_node_id` (`05_protocol_and_ledger.md`
/// §3); wall-clock nanos survive a node restart, unlike an in-memory counter that would reset
/// to 0 and be rejected as stale against the receiver's already-recorded sequence. The
/// (theoretical) risk of two envelopes landing on the same nanosecond is accepted here as a
/// reference-implementation simplification -- a real deployment would persist a per-peer
/// outbound counter instead.
fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock before epoch")
        .as_nanos()
}

/// Builds and signs (node key, ADR-0016) a control-plane envelope. Shared by every P2P
/// notification this module sends (`notify_request_transfer`) and by `medmesh-node`'s inbound
/// dispatch coordinator, which needs the same primitive to build its `TransferSessionProposal`/
/// `TransferSessionAccept` messages -- those need a live `StreamingTransfer<Libp2pTransport>`
/// (`application -> transfer` is a forbidden edge, `04_architecture.md` §3) so they're
/// orchestrated in `medmesh-node` directly, not here, but envelope construction itself is
/// adapter-agnostic and belongs in one place.
pub fn build_signed_envelope(
    node_secret_key: &[u8],
    sender_node_id: NodeId,
    message_type: &str,
    operation_id: OperationId,
    payload: Vec<u8>,
) -> Result<Envelope, SignatureError> {
    let nanos = now_nanos();
    let mut envelope = Envelope {
        protocol_version: "1.0.0".to_string(),
        message_type: message_type.to_string(),
        message_id: MessageId::new_v4(),
        operation_id,
        sequence_number: nanos as u64,
        sender_node_id,
        timestamp: nanos.to_string(),
        payload,
        signature: Vec::new(),
    };
    let signature = sign_ed25519(node_secret_key, &envelope.signable_bytes())?;
    envelope.signature = signature.to_vec();
    Ok(envelope)
}

/// Builds, signs, and sends a `RequestTransfer` envelope to the custodian's node: a best-effort
/// heads-up so `GET /access-requests` shows it immediately instead of waiting on ledger sync.
/// Payload mirrors the `TransferRequested` event it accompanies (same `operation_id`, matched
/// by `medmesh-node`'s inbound dispatcher) -- `federation_study_id` + `consumer_org_id`,
/// SCALE-encoded.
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
    let envelope = build_signed_envelope(
        node_secret_key,
        sender_node_id,
        "RequestTransfer",
        operation_id,
        payload,
    )?;
    transport.send(custodian_node_id, envelope.encode()).await?;
    Ok(())
}

/// Builds, signs, and sends an `AccessRevoked` envelope to the consumer's node (UC-4, M8 T1
/// task i): a best-effort heads-up so the Consumer deletes its managed copy and commits
/// `DeletionAcknowledged` promptly instead of waiting on ledger sync (not built yet). Payload
/// mirrors the `AccessRevoked` event it accompanies (same `operation_id`, matched by
/// `medmesh-node`'s inbound dispatcher) -- `federation_study_id` + `grant_operation_id`,
/// SCALE-encoded.
pub async fn notify_access_revoked(
    transport: &dyn TransportPort,
    node_secret_key: &[u8],
    sender_node_id: NodeId,
    consumer_node_id: NodeId,
    operation_id: OperationId,
    federation_study_id: FederationStudyId,
    grant_operation_id: OperationId,
) -> Result<(), NotifyError> {
    let payload = (federation_study_id, grant_operation_id).encode();
    let envelope = build_signed_envelope(
        node_secret_key,
        sender_node_id,
        "AccessRevoked",
        operation_id,
        payload,
    )?;
    transport.send(consumer_node_id, envelope.encode()).await?;
    Ok(())
}
