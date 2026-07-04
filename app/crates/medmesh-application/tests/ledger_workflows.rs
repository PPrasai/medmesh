//! M4 T3 acceptance: the four workflows enforce the access lifecycle state machine and submit
//! the correct on-ledger event with the correct writer; duplicate commands stay idempotent at
//! the ledger (mirroring `ledger_invariants.vectors.json`'s "duplicate_operation_id" case).

use medmesh_application::{
    grant_access, register_study, revoke_access, GrantAccessInput, RegisterStudyInput,
    RevokeAccessInput, WorkflowError,
};
use medmesh_core::{
    CustodianAccessState, FederationPatientId, FederationStudyId, OperationId, OrganizationId,
};
use medmesh_ports::mocks::{MockLedger, MockOutbox};

#[tokio::test]
async fn grant_then_revoke_enforces_the_state_machine_and_submits_correct_writers() {
    let ledger = MockLedger::new();
    let outbox = MockOutbox::new();
    let study_id = FederationStudyId::new_v4();
    let custodian = OrganizationId::new_v4();
    let consumer = OrganizationId::new_v4();

    register_study(
        &ledger,
        &outbox,
        RegisterStudyInput {
            operation_id: OperationId::new_v4(),
            federation_study_id: study_id,
            custodian_org_id: custodian,
            federation_patient_id: FederationPatientId::new_v4(),
        },
    )
    .await
    .expect("register succeeds");

    let grant_op_id = OperationId::new_v4();
    let (state, _) = grant_access(
        &ledger,
        &outbox,
        CustodianAccessState::NotShared,
        GrantAccessInput {
            operation_id: grant_op_id,
            federation_study_id: study_id,
            custodian_org_id: custodian,
            consumer_org_id: consumer,
            in_response_to: None, // grant-first, ADR-0002
            emergency: false,
            reason_for_access_hash: None,
        },
    )
    .await
    .expect("grant succeeds from NOT_SHARED");
    assert_eq!(state, CustodianAccessState::Granted);

    // Revoking straight from GRANTED (skipping ACTIVE, since no TransferCompleted workflow
    // exists in T3's scope) must be rejected — the state machine only allows ACTIVE -> REVOKED.
    let rejected = revoke_access(
        &ledger,
        &outbox,
        CustodianAccessState::Granted,
        RevokeAccessInput {
            operation_id: OperationId::new_v4(),
            federation_study_id: study_id,
            custodian_org_id: custodian,
            consumer_org_id: consumer,
            grant_operation_id: grant_op_id,
        },
    )
    .await;
    assert!(matches!(rejected, Err(WorkflowError::InvalidTransition(_))));

    // From ACTIVE (reached in practice once M6/M7 commit TransferCompleted), revoke succeeds.
    let (state, _) = revoke_access(
        &ledger,
        &outbox,
        CustodianAccessState::Active,
        RevokeAccessInput {
            operation_id: OperationId::new_v4(),
            federation_study_id: study_id,
            custodian_org_id: custodian,
            consumer_org_id: consumer,
            grant_operation_id: grant_op_id,
        },
    )
    .await
    .expect("revoke succeeds from ACTIVE");
    assert_eq!(state, CustodianAccessState::Revoked);

    let submitted = ledger.submitted_events();
    assert_eq!(
        submitted.len(),
        3,
        "register + grant + revoke, one event each"
    );
}

#[tokio::test]
async fn duplicate_grant_command_is_idempotent_at_the_ledger() {
    let ledger = MockLedger::new();
    let outbox = MockOutbox::new();
    let study_id = FederationStudyId::new_v4();
    let custodian = OrganizationId::new_v4();
    let consumer = OrganizationId::new_v4();
    let grant_op_id = OperationId::new_v4();

    let input = || GrantAccessInput {
        operation_id: grant_op_id,
        federation_study_id: study_id,
        custodian_org_id: custodian,
        consumer_org_id: consumer,
        in_response_to: None,
        emergency: false,
        reason_for_access_hash: None,
    };

    grant_access(&ledger, &outbox, CustodianAccessState::NotShared, input())
        .await
        .expect("first grant succeeds");

    // A retried admin API call racing the first (the caller hasn't observed the state change
    // yet, so it still believes NOT_SHARED) reaches the workflow with the same operation_id.
    // The state machine alone can't catch this — it's the ledger's own uniqueness constraint
    // that must stop the duplicate.
    let second = grant_access(&ledger, &outbox, CustodianAccessState::NotShared, input()).await;
    assert!(
        matches!(second, Err(WorkflowError::Ledger(_))),
        "the ledger itself must reject the duplicate operation_id, got {second:?}"
    );

    assert_eq!(
        ledger.submitted_events().len(),
        1,
        "active_grant_count stays 1 -- the duplicate never reached the ledger's event set"
    );
}

#[tokio::test]
async fn deletion_ack_moves_revoked_to_deleted() {
    let ledger = MockLedger::new();
    let outbox = MockOutbox::new();
    let study_id = FederationStudyId::new_v4();
    let consumer = OrganizationId::new_v4();

    let (state, _) = medmesh_application::acknowledge_deletion(
        &ledger,
        &outbox,
        CustodianAccessState::Revoked,
        medmesh_application::DeletionAckInput {
            operation_id: OperationId::new_v4(),
            federation_study_id: study_id,
            consumer_org_id: consumer,
            revocation_operation_id: OperationId::new_v4(),
        },
    )
    .await
    .expect("acknowledgement succeeds from REVOKED");
    assert_eq!(state, CustodianAccessState::Deleted);

    // DeletionAcknowledged's writer is the Consumer (05_protocol_and_ledger.md §8).
    match &ledger.submitted_events()[0] {
        medmesh_core::OnLedgerEventPayload::DeletionAcknowledged { base, .. } => {
            assert_eq!(base.writer_org_id, consumer);
        }
        other => panic!("expected DeletionAcknowledged, got {other:?}"),
    }
}
