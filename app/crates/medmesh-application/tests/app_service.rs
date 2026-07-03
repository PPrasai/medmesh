//! M4 T1 acceptance (`04_application-workflows.md`): "constructs the full app service with
//! mocks and drives a no-op workflow to completion."

use medmesh_application::{run_noop_workflow, AppService};
use medmesh_core::WorkflowStatus;
use medmesh_ports::mocks::{
    MockIdempotencyStore, MockLedger, MockMembership, MockOutbox, MockPacs, MockReplayGuard,
    MockTransfer, MockWorkflowStore,
};
use medmesh_ports::WorkflowStorePort;

#[tokio::test]
async fn constructs_the_full_app_service_and_drives_a_noop_workflow_to_completion() {
    let ledger = MockLedger::new();
    let workflow_store = MockWorkflowStore::new();
    let outbox = MockOutbox::new();
    let membership = MockMembership;
    let pacs = MockPacs;
    let transfer = MockTransfer;
    let replay_guard = MockReplayGuard::new();
    let idempotency_store = MockIdempotencyStore::new();

    let service = AppService {
        ledger: &ledger,
        workflow_store: &workflow_store,
        outbox: &outbox,
        membership: &membership,
        pacs: &pacs,
        transfer: &transfer,
        replay_guard: &replay_guard,
        idempotency_store: &idempotency_store,
    };

    let workflow_id = run_noop_workflow(&service)
        .await
        .expect("no-op workflow completes");

    let instance = workflow_store
        .get(workflow_id)
        .await
        .expect("get succeeds")
        .expect("workflow instance exists");

    assert_eq!(instance.status, WorkflowStatus::Completed);
    assert_eq!(instance.current_state, "COMPLETED");
}
