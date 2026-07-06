//! Workflow handlers for inbound P2P messages that don't need a live transfer engine (M8 T1
//! UC-2/UC-3 task e). `TransferSessionProposal`/`TransferSessionAccept` DO need one (spawning
//! `medmesh-transfer::StreamingTransfer::receive`/`send` against a concrete `TransportPort`) and
//! are therefore orchestrated by `medmesh-node` directly, never here: `application → transfer`
//! is a forbidden dependency edge (`04_architecture.md` §3, "talk to ports, not adapters").
//! `medmesh-node`'s inbound dispatch coordinator calls into this module for the two message
//! types that only need ports + protocol: `RequestTransfer` and `TransferReceipt`.

use medmesh_core::{
    AccessRequestStatus, CustodianAccessState, FederationStudyId, OperationId, OrganizationId,
    PatientMatchingPayload, TransferDirection,
};
use medmesh_ports::{
    AccessRequestRow, AccessRequestStoreError, AccessRequestStorePort, LedgerPort, OutboxPort,
};
use medmesh_protocol::{decode_hex, verify_ed25519, SignatureError, TransferReceipt};
use parity_scale_codec::Decode;

use crate::pending_ledger::SubmitOutcome;
use crate::workflows::{commit_transfer_completed, TransferCompletedInput, WorkflowError};

#[derive(Debug, thiserror::Error)]
pub enum TransferWorkflowError {
    #[error("failed to decode inbound payload: {0}")]
    Decode(String),
    #[error(transparent)]
    AccessRequestStore(#[from] AccessRequestStoreError),
    #[error("transfer receipt signature verification failed")]
    InvalidReceiptSignature,
    #[error(transparent)]
    Signature(#[from] SignatureError),
    #[error(transparent)]
    Workflow(#[from] WorkflowError),
}

/// Handles an inbound `RequestTransfer` P2P notification (UC-2/UC-15/UC-18): decodes the
/// `(FederationStudyId, OrganizationId, emergency, reason_for_access,
/// patient_matching_payload)` payload `notify_request_transfer` sends and records a durable
/// INBOUND `access_requests` row, so the Custodian operator sees it in `GET /access-requests`
/// without waiting on ledger sync. `request_id` is the envelope's `operation_id`, shared with
/// the `TransferRequested` ledger event this notification mirrors. Returns the created row so
/// the caller (`medmesh-node`'s dispatch coordinator) can decide whether an `emergency` request
/// also triggers UC-18's auto-release, or an identified pull (UC-15) triggers a deterministic
/// FPID match -- both decisions need ports (`GrantPushPort`/`PatientRepositoryPort`) this
/// port-only layer doesn't have access to.
pub async fn handle_request_transfer_notification(
    access_requests: &dyn AccessRequestStorePort,
    request_id: OperationId,
    payload: &[u8],
) -> Result<AccessRequestRow, TransferWorkflowError> {
    let (
        federation_study_id,
        consumer_org_id,
        emergency,
        reason_for_access,
        patient_matching_payload,
    ): (
        FederationStudyId,
        OrganizationId,
        bool,
        Option<String>,
        Option<PatientMatchingPayload>,
    ) = Decode::decode(&mut &payload[..])
        .map_err(|e| TransferWorkflowError::Decode(e.to_string()))?;

    let row = AccessRequestRow {
        request_id,
        direction: TransferDirection::Inbound,
        federation_patient_id: None,
        federation_study_id: Some(federation_study_id),
        counterparty_org_id: consumer_org_id,
        reason_for_access,
        emergency,
        status: AccessRequestStatus::Pending,
        requested_by_user: None,
        patient_matching_payload,
        match_type: None,
        matched_by_user: None,
    };
    access_requests.create(row.clone()).await?;
    Ok(row)
}

/// Handles an inbound `TransferReceipt` (UC-2/UC-3 dual-signature non-repudiation): verifies
/// the Consumer's signature against its ledger-registered org public key (looked up by the
/// caller via `LedgerPort::organization_public_key`, supplied here already-fetched so this
/// function stays a pure, directly testable unit), then commits `TransferCompleted` (moving the
/// custodian view `GRANTED -> ACTIVE`).
pub async fn handle_transfer_receipt(
    ledger: &dyn LedgerPort,
    outbox: &dyn OutboxPort,
    current_custodian_state: CustodianAccessState,
    custodian_org_id: OrganizationId,
    consumer_public_key: &[u8],
    receipt: &TransferReceipt,
) -> Result<(CustodianAccessState, SubmitOutcome), TransferWorkflowError> {
    let signature_bytes = decode_hex(&receipt.consumer_receipt_signature)?;
    let valid = verify_ed25519(
        consumer_public_key,
        &receipt.signable_bytes()?,
        &signature_bytes,
    )?;
    if !valid {
        return Err(TransferWorkflowError::InvalidReceiptSignature);
    }

    // `receipt.operation_id` (ADR-0050) is the single source of truth for the TransferCompleted
    // ledger event's operation_id -- it's the exact id the Consumer's signature covers, so
    // reusing any other value here would desync the signed message from what's actually
    // committed and reintroduce the bug ADR-0050 fixed.
    let (next_state, outcome) = commit_transfer_completed(
        ledger,
        outbox,
        current_custodian_state,
        TransferCompletedInput {
            operation_id: receipt.operation_id,
            federation_study_id: receipt.federation_study_id,
            custodian_org_id,
            consumer_org_id: receipt.consumer_org_id,
            grant_operation_id: receipt.grant_operation_id,
            transfer_integrity_hash: receipt.verified_integrity_hash.clone(),
            consumer_receipt_signature: receipt.consumer_receipt_signature.clone(),
        },
    )
    .await?;
    Ok((next_state, outcome))
}
