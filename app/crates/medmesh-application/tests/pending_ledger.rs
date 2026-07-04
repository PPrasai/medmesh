//! M4 T4 acceptance (UC-9): "ledger-down -> queue a grant -> ledger-up -> exactly one
//! committed event; local reads remain available throughout."

use medmesh_application::{drain_pending, submit_or_queue, SubmitOutcome};
use medmesh_core::{
    FederationStudyId, LedgerEventBase, OnLedgerEventPayload, OperationId, OrganizationId,
    PendingOperationStatus,
};
use medmesh_ports::mocks::{MockIdempotencyStore, MockLedger, MockOutbox};
use medmesh_ports::OutboxPort;

fn access_granted_event(
    operation_id: OperationId,
    federation_study_id: FederationStudyId,
    custodian: OrganizationId,
    consumer: OrganizationId,
) -> OnLedgerEventPayload {
    OnLedgerEventPayload::AccessGranted {
        base: LedgerEventBase {
            operation_id,
            federation_study_id,
            writer_org_id: custodian,
            timestamp: "2026-07-04T00:00:00+00:00".to_string(),
            protocol_version: "1.0.0".to_string(),
            writer_signature: String::new(),
        },
        consumer_org_id: consumer,
        in_response_to: None,
        emergency: false,
        reason_for_access_hash: None,
    }
}

#[tokio::test]
async fn ledger_down_then_up_drains_the_queued_grant_exactly_once() {
    let ledger = MockLedger::new();
    ledger.set_available(false);
    let outbox = MockOutbox::new();
    let idempotency_store = MockIdempotencyStore::new();

    let operation_id = OperationId::new_v4();
    let event = access_granted_event(
        operation_id,
        FederationStudyId::new_v4(),
        OrganizationId::new_v4(),
        OrganizationId::new_v4(),
    );

    let outcome = submit_or_queue(&ledger, &outbox, "AccessGranted", event)
        .await
        .expect("queues cleanly while the ledger is down");
    assert_eq!(outcome, SubmitOutcome::QueuedPendingLedger);
    assert!(
        ledger.submitted_events().is_empty(),
        "nothing reaches the ledger while it's down"
    );

    // Local reads remain available throughout the outage (UC-9): the outbox is a local SQLite-
    // backed store (a real Mutex/HashMap here), never gated on ledger reachability.
    let pending = outbox.pending().await.expect("local read succeeds");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].operation_id, operation_id);
    assert_eq!(pending[0].status, PendingOperationStatus::Pending);

    ledger.set_available(true);
    let drained = drain_pending(&ledger, &outbox, &idempotency_store)
        .await
        .expect("drain succeeds once the ledger recovers");
    assert_eq!(drained, 1);
    assert_eq!(ledger.submitted_events().len(), 1);
    assert!(outbox.pending().await.unwrap().is_empty());

    // A second, overlapping recovery signal must not resubmit (exactly-once, reusing the M3
    // idempotency store as the authoritative "already drained" gate).
    let drained_again = drain_pending(&ledger, &outbox, &idempotency_store)
        .await
        .expect("draining an empty queue is a no-op, not an error");
    assert_eq!(drained_again, 0);
    assert_eq!(
        ledger.submitted_events().len(),
        1,
        "exactly one committed event overall"
    );
}

#[tokio::test]
async fn ledger_available_submits_immediately_without_touching_the_outbox() {
    let ledger = MockLedger::new();
    let outbox = MockOutbox::new();

    let event = access_granted_event(
        OperationId::new_v4(),
        FederationStudyId::new_v4(),
        OrganizationId::new_v4(),
        OrganizationId::new_v4(),
    );

    let outcome = submit_or_queue(&ledger, &outbox, "AccessGranted", event)
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Submitted);
    assert_eq!(ledger.submitted_events().len(), 1);
    assert!(outbox.pending().await.unwrap().is_empty());
}
