//! T3 acceptance (`04_application-workflows.md`): the four custodian/consumer workflows —
//! Register, Grant, Revoke, DeletionAck — each enforcing the access lifecycle state machine
//! (`medmesh_core::custodian_transition`/`consumer_transition`) before submitting the
//! corresponding on-ledger event with the correct writer (`05_protocol_and_ledger.md` §8).
//! T4/UC-9 wraps each submission with `submit_or_queue` so a ledger outage queues the event
//! (`pending_operations`, drained later) instead of failing the whole workflow.

use medmesh_core::{
    custodian_transition, CustodianAccessState, CustodianEvent, FederationPatientId,
    FederationStudyId, LedgerEventBase, OnLedgerEventPayload, OperationId, OrganizationId,
    PatientMergedPayload, TransitionRejection,
};
use medmesh_ports::{LedgerError, LedgerPort, OutboxPort};

use crate::pending_ledger::{submit_or_queue, PendingLedgerError, SubmitOutcome};

#[derive(Debug, thiserror::Error)]
pub enum WorkflowError {
    #[error("invalid access lifecycle transition: {0}")]
    InvalidTransition(#[from] TransitionRejection),
    #[error("ledger submission failed: {0}")]
    Ledger(#[from] PendingLedgerError),
    /// `merge_patients` submits directly via `LedgerPort::submit_patient_merge` -- a distinct
    /// method from `submit`, with no `pending_operations`/outbox story (UC-9 resilience is out
    /// of scope for UC-17, ADR-0054-style deferral).
    #[error("patient merge submission failed: {0}")]
    MergeLedger(#[from] LedgerError),
}

fn base(
    operation_id: OperationId,
    federation_study_id: FederationStudyId,
    writer_org_id: OrganizationId,
) -> LedgerEventBase {
    LedgerEventBase {
        operation_id,
        federation_study_id,
        writer_org_id,
        timestamp: chrono_now(),
        protocol_version: "1.0.0".to_string(),
        // A real org-key signature is M7's job (ADR-0011); the mock ledger doesn't verify one.
        writer_signature: String::new(),
    }
}

fn chrono_now() -> String {
    // Kept dependency-free here (no chrono in medmesh-application) — RFC3339-shaped and
    // monotonic enough for the mock ledger, which never inspects the value.
    format!(
        "{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock before epoch")
            .as_nanos()
    )
}

pub struct RegisterStudyInput {
    pub operation_id: OperationId,
    pub federation_study_id: FederationStudyId,
    pub custodian_org_id: OrganizationId,
    /// Opaque FPID (ADR-0023). Callers mint a fresh one on first federation of a patient, or
    /// pass an existing one from their local `patients` mapping when re-federating a known
    /// patient (that lookup is not this workflow's job — it's the caller's).
    pub federation_patient_id: FederationPatientId,
}

/// The Custodian mints `federation_study_id` and commits `StudyRegistered`
/// (`05_protocol_and_ledger.md` §5). No prior state to enforce — registration is always valid.
pub async fn register_study(
    ledger: &dyn LedgerPort,
    outbox: &dyn OutboxPort,
    input: RegisterStudyInput,
) -> Result<SubmitOutcome, WorkflowError> {
    let event = OnLedgerEventPayload::StudyRegistered {
        base: base(
            input.operation_id,
            input.federation_study_id,
            input.custodian_org_id,
        ),
        federation_patient_id: input.federation_patient_id,
    };
    Ok(submit_or_queue(ledger, outbox, "StudyRegistered", event).await?)
}

pub struct RequestTransferInput {
    pub operation_id: OperationId,
    pub federation_study_id: FederationStudyId,
    /// The requesting Consumer -- also `TransferRequested`'s writer (`05_protocol_and_ledger.md`
    /// §8).
    pub consumer_org_id: OrganizationId,
}

/// The Consumer commits `TransferRequested` (request-first, UC-2). No prior state to enforce --
/// like registration, a request is always valid to submit; the Custodian's `AccessGranted`
/// decision is what the access-lifecycle state machine actually gates.
pub async fn request_transfer(
    ledger: &dyn LedgerPort,
    outbox: &dyn OutboxPort,
    input: RequestTransferInput,
) -> Result<SubmitOutcome, WorkflowError> {
    let event = OnLedgerEventPayload::TransferRequested {
        base: base(
            input.operation_id,
            input.federation_study_id,
            input.consumer_org_id,
        ),
        consumer_org_id: input.consumer_org_id,
    };
    Ok(submit_or_queue(ledger, outbox, "TransferRequested", event).await?)
}

pub struct GrantAccessInput {
    pub operation_id: OperationId,
    pub federation_study_id: FederationStudyId,
    pub custodian_org_id: OrganizationId,
    pub consumer_org_id: OrganizationId,
    /// `Some(request_operation_id)` for request-first, `None` for grant-first (ADR-0002).
    pub in_response_to: Option<OperationId>,
    /// Break-glass grant (ADR-0028); `false` for an ordinary operator-issued grant.
    pub emergency: bool,
    /// Optional hash of the local reason-for-access record (ADR-0029, default off).
    pub reason_for_access_hash: Option<String>,
}

/// The Custodian commits `AccessGranted`, moving the custodian view `NOT_SHARED -> GRANTED`.
pub async fn grant_access(
    ledger: &dyn LedgerPort,
    outbox: &dyn OutboxPort,
    current_state: CustodianAccessState,
    input: GrantAccessInput,
) -> Result<(CustodianAccessState, SubmitOutcome), WorkflowError> {
    let next_state = custodian_transition(current_state, CustodianEvent::GrantAccess)?;
    let event = OnLedgerEventPayload::AccessGranted {
        base: base(
            input.operation_id,
            input.federation_study_id,
            input.custodian_org_id,
        ),
        consumer_org_id: input.consumer_org_id,
        in_response_to: input.in_response_to,
        emergency: input.emergency,
        reason_for_access_hash: input.reason_for_access_hash,
    };
    let outcome = submit_or_queue(ledger, outbox, "AccessGranted", event).await?;
    Ok((next_state, outcome))
}

pub struct TransferCompletedInput {
    pub operation_id: OperationId,
    pub federation_study_id: FederationStudyId,
    pub custodian_org_id: OrganizationId,
    pub consumer_org_id: OrganizationId,
    pub grant_operation_id: OperationId,
    pub transfer_integrity_hash: String,
    /// Ed25519-over-hex (ADR-0011), by the Consumer's org key. Verifying it against the
    /// Consumer's ledger-registered public key is the caller's job (`transfer_workflows`,
    /// M8 T1 UC-2/UC-3) -- this workflow only commits the already-verified receipt.
    pub consumer_receipt_signature: String,
}

/// The Custodian commits `TransferCompleted` after verifying the Consumer's signed receipt
/// (dual-signature non-repudiation, M8 T1 UC-2/UC-3), moving the custodian view
/// `GRANTED -> ACTIVE`.
pub async fn commit_transfer_completed(
    ledger: &dyn LedgerPort,
    outbox: &dyn OutboxPort,
    current_state: CustodianAccessState,
    input: TransferCompletedInput,
) -> Result<(CustodianAccessState, SubmitOutcome), WorkflowError> {
    let next_state = custodian_transition(current_state, CustodianEvent::TransferCompleted)?;
    let event = OnLedgerEventPayload::TransferCompleted {
        base: base(
            input.operation_id,
            input.federation_study_id,
            input.custodian_org_id,
        ),
        consumer_org_id: input.consumer_org_id,
        grant_operation_id: input.grant_operation_id,
        transfer_integrity_hash: input.transfer_integrity_hash,
        consumer_receipt_signature: input.consumer_receipt_signature,
    };
    let outcome = submit_or_queue(ledger, outbox, "TransferCompleted", event).await?;
    Ok((next_state, outcome))
}

pub struct RevokeAccessInput {
    pub operation_id: OperationId,
    pub federation_study_id: FederationStudyId,
    pub custodian_org_id: OrganizationId,
    pub consumer_org_id: OrganizationId,
    pub grant_operation_id: OperationId,
}

/// The Custodian commits `AccessRevoked`, moving the custodian view `ACTIVE -> REVOKED`.
pub async fn revoke_access(
    ledger: &dyn LedgerPort,
    outbox: &dyn OutboxPort,
    current_state: CustodianAccessState,
    input: RevokeAccessInput,
) -> Result<(CustodianAccessState, SubmitOutcome), WorkflowError> {
    let next_state = custodian_transition(current_state, CustodianEvent::RevokeAccess)?;
    let event = OnLedgerEventPayload::AccessRevoked {
        base: base(
            input.operation_id,
            input.federation_study_id,
            input.custodian_org_id,
        ),
        consumer_org_id: input.consumer_org_id,
        grant_operation_id: input.grant_operation_id,
    };
    let outcome = submit_or_queue(ledger, outbox, "AccessRevoked", event).await?;
    Ok((next_state, outcome))
}

pub struct DeletionAckInput {
    pub operation_id: OperationId,
    pub federation_study_id: FederationStudyId,
    pub consumer_org_id: OrganizationId,
    pub revocation_operation_id: OperationId,
}

/// The Consumer commits `DeletionAcknowledged` (writer: Consumer, `05_protocol_and_ledger.md`
/// §8), moving the custodian view `REVOKED -> DELETED`.
pub async fn acknowledge_deletion(
    ledger: &dyn LedgerPort,
    outbox: &dyn OutboxPort,
    current_state: CustodianAccessState,
    input: DeletionAckInput,
) -> Result<(CustodianAccessState, SubmitOutcome), WorkflowError> {
    let next_state = custodian_transition(current_state, CustodianEvent::DeletionAcknowledged)?;
    let event = OnLedgerEventPayload::DeletionAcknowledged {
        base: base(
            input.operation_id,
            input.federation_study_id,
            input.consumer_org_id,
        ),
        revocation_operation_id: input.revocation_operation_id,
    };
    let outcome = submit_or_queue(ledger, outbox, "DeletionAcknowledged", event).await?;
    Ok((next_state, outcome))
}

/// UC-17: the merge initiator commits the dual-signed `PatientMerged` event once the
/// counterparty's `AcceptMerge` supplies `counterparty_signature`. No access-lifecycle state
/// machine involved (a merge is patient-level, not scoped to one study's grant lifecycle) and no
/// outbox queueing (`LedgerPort::submit_patient_merge` is a distinct method from `submit`, with
/// no `pending_operations` story -- UC-9 resilience for merges is out of scope here, ADR-0054-
/// style deferral).
pub async fn merge_patients(
    ledger: &dyn LedgerPort,
    event: PatientMergedPayload,
) -> Result<(), WorkflowError> {
    ledger.submit_patient_merge(event).await?;
    Ok(())
}
