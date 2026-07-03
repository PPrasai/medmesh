//! M4 T2 acceptance: "a two-step workflow persists the right rows at each step; killing after
//! step 1 and resuming reaches the same terminal state (UC-8)." Real SQLite, reopened mid-test
//! to simulate a crash — not mocks (CLAUDE.md §3a: this is exactly the seam a mock would hide).

use std::path::PathBuf;

use medmesh_application::{SagaProgress, TwoStepSaga};
use medmesh_core::{PendingOperationStatus, WorkflowId, WorkflowStatus};
use medmesh_ports::{OutboxPort, WorkflowStorePort};
use medmesh_storage::{init_db, SqliteOutbox, SqliteWorkflowStore};

fn temp_db_path(name: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    let unique = format!(
        "medmesh_test_{name}_{}_{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock before epoch")
            .as_nanos()
    );
    path.push(unique);
    path
}

#[tokio::test]
async fn killing_after_step_one_and_resuming_reaches_completed() {
    let path = temp_db_path("t2_two_step_saga");
    let workflow_id = WorkflowId::new_v4();

    // Phase 1: start the saga and advance through step 1, then simulate a crash by dropping
    // the pool entirely.
    {
        let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
        let workflow_store = SqliteWorkflowStore::new(pool.clone());
        let outbox = SqliteOutbox::new(pool.clone());
        let saga = TwoStepSaga {
            workflow_store: &workflow_store,
            outbox: &outbox,
        };

        saga.start(workflow_id).await.expect("start succeeds");

        let instance = workflow_store
            .get(workflow_id)
            .await
            .unwrap()
            .expect("instance exists after start");
        assert_eq!(instance.current_state, "STEP_1_PENDING");
        assert_eq!(instance.status, WorkflowStatus::Running);

        let progress = saga.advance(workflow_id).await.expect("advance step 1");
        assert_eq!(progress, SagaProgress::AdvancedTo("STEP_2_PENDING"));

        let instance = workflow_store.get(workflow_id).await.unwrap().unwrap();
        assert_eq!(instance.current_state, "STEP_2_PENDING");
        assert_eq!(instance.status, WorkflowStatus::Running);

        let pending = outbox.pending().await.unwrap();
        assert_eq!(
            pending.len(),
            1,
            "step 1's operation is confirmed, only step 2's is still pending"
        );
        assert_eq!(pending[0].operation_type, "TwoStepStep2");

        pool.close().await;
    }

    // Phase 2: reopen the same file (a fresh process would do exactly this) and resume.
    let pool = init_db(path.to_str().unwrap())
        .await
        .expect("reopen init_db");
    let workflow_store = SqliteWorkflowStore::new(pool.clone());
    let outbox = SqliteOutbox::new(pool.clone());
    let saga = TwoStepSaga {
        workflow_store: &workflow_store,
        outbox: &outbox,
    };

    // Resuming re-reads persisted state; it must not re-run step 1 or double-enqueue step 2.
    let progress = saga.advance(workflow_id).await.expect("advance step 2");
    assert_eq!(progress, SagaProgress::Completed);

    let instance = workflow_store
        .get(workflow_id)
        .await
        .unwrap()
        .expect("instance survives the reopen");
    assert_eq!(instance.current_state, "COMPLETED");
    assert_eq!(instance.status, WorkflowStatus::Completed);

    let pending = outbox.pending().await.unwrap();
    assert!(
        pending.is_empty(),
        "both steps are confirmed; nothing should remain pending"
    );

    // Calling advance again on an already-completed saga is a safe no-op, not an error.
    let progress = saga
        .advance(workflow_id)
        .await
        .expect("advance on completed");
    assert_eq!(progress, SagaProgress::Completed);

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn each_step_persists_exactly_the_expected_rows() {
    let path = temp_db_path("t2_two_step_rows");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let workflow_store = SqliteWorkflowStore::new(pool.clone());
    let outbox = SqliteOutbox::new(pool.clone());
    let saga = TwoStepSaga {
        workflow_store: &workflow_store,
        outbox: &outbox,
    };
    let workflow_id = WorkflowId::new_v4();

    saga.start(workflow_id).await.unwrap();
    let pending = outbox.pending().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].operation_type, "TwoStepStep1");
    assert_eq!(pending[0].status, PendingOperationStatus::Pending);

    saga.advance(workflow_id).await.unwrap();
    let pending = outbox.pending().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].operation_type, "TwoStepStep2");

    saga.advance(workflow_id).await.unwrap();
    assert!(outbox.pending().await.unwrap().is_empty());

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}
