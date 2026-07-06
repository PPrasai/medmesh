//! Best-effort P2P notifications layered on top of the ledger-authoritative workflows in
//! `workflows::ledger_workflows` (M8 T1 UC-2/UC-3, per the confirmed design in
//! `.claude/specs/plans/08_federation-workflow-and-hardening.md`'s T1 sub-breakdown). The
//! `TransferRequested` event already committed by `request_transfer` is authoritative
//! regardless of whether this notification is delivered (UC-9) -- callers must log a failure
//! here, never fail the caller-facing workflow because of it.

use medmesh_core::{
    FederationPatientId, FederationStudyId, MessageId, NodeId, OperationId, OrganizationId,
    PatientMatchingPayload,
};
use medmesh_ports::{TransportError, TransportPort};
use medmesh_protocol::{
    sign_ed25519, AcceptMergePayload, Envelope, RejectMergePayload, RequestMergePayload,
    SignatureError,
};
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
/// by `medmesh-node`'s inbound dispatcher) -- `federation_study_id` + `consumer_org_id`, plus
/// `emergency`/`reason_for_access` (UC-18) and an optional `patient_matching_payload` (UC-15,
/// identified pull, PHI-bearing, peer-to-peer only, ADR-0024) so the Custodian's dispatch can
/// decide whether to auto-release or attempt a deterministic FPID match, SCALE-encoded.
#[allow(clippy::too_many_arguments)]
pub async fn notify_request_transfer(
    transport: &dyn TransportPort,
    node_secret_key: &[u8],
    sender_node_id: NodeId,
    custodian_node_id: NodeId,
    operation_id: OperationId,
    federation_study_id: FederationStudyId,
    consumer_org_id: OrganizationId,
    emergency: bool,
    reason_for_access: Option<String>,
    patient_matching_payload: Option<PatientMatchingPayload>,
) -> Result<(), NotifyError> {
    let payload = (
        federation_study_id,
        consumer_org_id,
        emergency,
        reason_for_access,
        patient_matching_payload,
    )
        .encode();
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

/// Builds, signs, and sends an `AccessGranted` envelope to the consumer's node for a
/// **grant-first push** (ADR-0025, UC-14, M8 T1 task j): a best-effort heads-up so the Consumer
/// records a `PENDING_ACCEPT` `inbound_shares` row immediately instead of waiting on ledger
/// sync. Never sent for a pull (`in_response_to.is_some()`) -- a request is its own acceptance,
/// so that path still auto-pushes the transfer session proposal directly (task f), no
/// accept-gate involved. Payload: `federation_study_id`, `grant_operation_id`, `from_org` (the
/// Custodian, this node), and `expires_at` (RFC3339, or `None` for no TTL), SCALE-encoded.
#[allow(clippy::too_many_arguments)]
pub async fn notify_access_granted(
    transport: &dyn TransportPort,
    node_secret_key: &[u8],
    sender_node_id: NodeId,
    consumer_node_id: NodeId,
    operation_id: OperationId,
    federation_study_id: FederationStudyId,
    grant_operation_id: OperationId,
    from_org: OrganizationId,
    expires_at: Option<String>,
) -> Result<(), NotifyError> {
    let payload = (
        federation_study_id,
        grant_operation_id,
        from_org,
        expires_at,
    )
        .encode();
    let envelope = build_signed_envelope(
        node_secret_key,
        sender_node_id,
        "AccessGranted",
        operation_id,
        payload,
    )?;
    transport.send(consumer_node_id, envelope.encode()).await?;
    Ok(())
}

/// Builds, signs, and sends an `AcceptTransfer` envelope to the custodian's node (ADR-0025,
/// UC-14, M8 T1 task k): the Consumer's operator decision that turns a `PENDING_ACCEPT`
/// `inbound_shares` row into an actual transfer, triggering the Custodian to auto-push the
/// transfer session proposal (reusing `GrantPusher`, same as the pull path). Payload: bare
/// `grant_operation_id`, SCALE-encoded -- that's all the Custodian needs to look up the grant.
pub async fn notify_accept_transfer(
    transport: &dyn TransportPort,
    node_secret_key: &[u8],
    sender_node_id: NodeId,
    custodian_node_id: NodeId,
    operation_id: OperationId,
    grant_operation_id: OperationId,
) -> Result<(), NotifyError> {
    let payload = grant_operation_id.encode();
    let envelope = build_signed_envelope(
        node_secret_key,
        sender_node_id,
        "AcceptTransfer",
        operation_id,
        payload,
    )?;
    transport.send(custodian_node_id, envelope.encode()).await?;
    Ok(())
}

/// Builds, signs, and sends a `RejectTransfer` envelope to the custodian's node (ADR-0025,
/// UC-14, M8 T1 task k): the Consumer's operator decision that a `PENDING_ACCEPT`
/// `inbound_shares` row should not proceed, triggering the Custodian to revoke the grant (no
/// transfer ever streams). Payload: bare `grant_operation_id`, SCALE-encoded, same shape as
/// `notify_accept_transfer`.
pub async fn notify_reject_transfer(
    transport: &dyn TransportPort,
    node_secret_key: &[u8],
    sender_node_id: NodeId,
    custodian_node_id: NodeId,
    operation_id: OperationId,
    grant_operation_id: OperationId,
) -> Result<(), NotifyError> {
    let payload = grant_operation_id.encode();
    let envelope = build_signed_envelope(
        node_secret_key,
        sender_node_id,
        "RejectTransfer",
        operation_id,
        payload,
    )?;
    transport.send(custodian_node_id, envelope.encode()).await?;
    Ok(())
}

/// Builds, signs, and sends a `RequestMerge` envelope to the counterparty's node (UC-17,
/// ADR-0027): proposes that `alias_patient_id` and `canonical_patient_id_candidate` are the same
/// person. Takes raw fields (not a pre-built `RequestMergePayload`) so callers outside
/// `medmesh-application` -- namely `medmesh-api`, which may not depend on `medmesh-protocol`
/// (`04_architecture.md` §3) -- never construct a protocol-layer type themselves. The envelope's
/// own `operation_id` is `operation_id` -- the same id reused end-to-end through `AcceptMerge`
/// and the eventual `PatientMerged` ledger event (ADR-0055), not a fresh one.
#[allow(clippy::too_many_arguments)]
pub async fn notify_request_merge(
    transport: &dyn TransportPort,
    node_secret_key: &[u8],
    sender_node_id: NodeId,
    counterparty_node_id: NodeId,
    operation_id: OperationId,
    alias_patient_id: FederationPatientId,
    canonical_patient_id_candidate: FederationPatientId,
    requesting_org_id: OrganizationId,
    justification: String,
) -> Result<(), NotifyError> {
    let payload = RequestMergePayload {
        operation_id,
        alias_patient_id,
        canonical_patient_id_candidate,
        requesting_org_id,
        justification,
    };
    let envelope = build_signed_envelope(
        node_secret_key,
        sender_node_id,
        "RequestMerge",
        operation_id,
        payload.encode(),
    )?;
    transport
        .send(counterparty_node_id, envelope.encode())
        .await?;
    Ok(())
}

/// Builds, signs, and sends an `AcceptMerge` envelope back to the initiator's node (UC-17,
/// ADR-0027): the counterparty's confirmation. Computes `counterparty_signature` itself (org
/// key, ADR-0011) over `AcceptMergePayload::signable_bytes()` -- the exact tuple
/// `pallet_medmesh_ledger::merge_patients` verifies (ADR-0055) -- so callers outside
/// `medmesh-application` never touch protocol-layer signing directly.
#[allow(clippy::too_many_arguments)]
pub async fn notify_accept_merge(
    transport: &dyn TransportPort,
    node_secret_key: &[u8],
    org_secret_key: &[u8],
    sender_node_id: NodeId,
    initiator_node_id: NodeId,
    operation_id: OperationId,
    alias_patient_id: FederationPatientId,
    canonical_patient_id: FederationPatientId,
    counterparty_org_id: OrganizationId,
) -> Result<(), NotifyError> {
    let unsigned = AcceptMergePayload {
        operation_id,
        alias_patient_id,
        canonical_patient_id,
        counterparty_org_id,
        counterparty_signature: String::new(),
    };
    let signature = sign_ed25519(org_secret_key, &unsigned.signable_bytes())?;
    let payload = AcceptMergePayload {
        counterparty_signature: hex_encode(&signature),
        ..unsigned
    };
    let envelope = build_signed_envelope(
        node_secret_key,
        sender_node_id,
        "AcceptMerge",
        operation_id,
        payload.encode(),
    )?;
    transport.send(initiator_node_id, envelope.encode()).await?;
    Ok(())
}

/// Builds, signs, and sends a `RejectMerge` envelope back to the initiator's node (UC-17,
/// ADR-0027): the counterparty declines: no ledger event is produced, both FPIDs remain
/// distinct.
#[allow(clippy::too_many_arguments)]
pub async fn notify_reject_merge(
    transport: &dyn TransportPort,
    node_secret_key: &[u8],
    sender_node_id: NodeId,
    initiator_node_id: NodeId,
    operation_id: OperationId,
    alias_patient_id: FederationPatientId,
    canonical_patient_id_candidate: FederationPatientId,
    counterparty_org_id: OrganizationId,
    reason: Option<String>,
) -> Result<(), NotifyError> {
    let payload = RejectMergePayload {
        operation_id,
        alias_patient_id,
        canonical_patient_id_candidate,
        counterparty_org_id,
        reason,
    };
    let envelope = build_signed_envelope(
        node_secret_key,
        sender_node_id,
        "RejectMerge",
        operation_id,
        payload.encode(),
    )?;
    transport.send(initiator_node_id, envelope.encode()).await?;
    Ok(())
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
