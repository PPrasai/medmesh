//! T3 acceptance (`04_application-workflows.md`): the four custodian/consumer workflows —
//! Register, Grant, Revoke, DeletionAck — each enforcing the access lifecycle state machine
//! (`medmesh_core::custodian_transition`/`consumer_transition`) before submitting the
//! corresponding on-ledger event with the correct writer (`05_protocol_and_ledger.md` §8).
//! Each is a single ledger submission — no saga/outbox needed here; T4 wraps these with
//! PENDING_LEDGER queueing for when the ledger is unavailable.

use medmesh_core::{
    custodian_transition, CustodianAccessState, CustodianEvent, FederationPatientId,
    FederationStudyId, LedgerEventBase, OnLedgerEventPayload, OperationId, OrganizationId,
    TransitionRejection,
};
use medmesh_ports::LedgerPort;

#[derive(Debug, thiserror::Error)]
pub enum WorkflowError {
    #[error("invalid access lifecycle transition: {0}")]
    InvalidTransition(#[from] TransitionRejection),
    #[error("ledger submission failed: {0}")]
    Ledger(#[from] medmesh_ports::LedgerError),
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
    input: RegisterStudyInput,
) -> Result<(), WorkflowError> {
    let event = OnLedgerEventPayload::StudyRegistered {
        base: base(
            input.operation_id,
            input.federation_study_id,
            input.custodian_org_id,
        ),
        federation_patient_id: input.federation_patient_id,
    };
    ledger.submit(event).await?;
    Ok(())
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
    current_state: CustodianAccessState,
    input: GrantAccessInput,
) -> Result<CustodianAccessState, WorkflowError> {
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
    ledger.submit(event).await?;
    Ok(next_state)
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
    current_state: CustodianAccessState,
    input: RevokeAccessInput,
) -> Result<CustodianAccessState, WorkflowError> {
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
    ledger.submit(event).await?;
    Ok(next_state)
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
    current_state: CustodianAccessState,
    input: DeletionAckInput,
) -> Result<CustodianAccessState, WorkflowError> {
    let next_state = custodian_transition(current_state, CustodianEvent::DeletionAcknowledged)?;
    let event = OnLedgerEventPayload::DeletionAcknowledged {
        base: base(
            input.operation_id,
            input.federation_study_id,
            input.consumer_org_id,
        ),
        revocation_operation_id: input.revocation_operation_id,
    };
    ledger.submit(event).await?;
    Ok(next_state)
}
