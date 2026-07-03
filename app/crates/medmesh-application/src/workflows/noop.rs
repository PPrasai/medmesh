//! T1 acceptance (`04_application-workflows.md`): "constructs the full app service with mocks
//! and drives a no-op workflow to completion." Proves the `AppService` plumbing — every port
//! reachable, `WorkflowStorePort` round-trips a real state transition — before T2 builds the
//! real saga/outbox engine on top of it.

use medmesh_core::{WorkflowId, WorkflowStatus};
use medmesh_ports::WorkflowStoreError;

use crate::service::AppService;

pub async fn run_noop_workflow(service: &AppService<'_>) -> Result<WorkflowId, WorkflowStoreError> {
    let workflow_id = WorkflowId::new_v4();

    service
        .workflow_store
        .create(medmesh_ports::WorkflowInstance {
            workflow_id,
            workflow_type: "NoOp".to_string(),
            current_state: "STARTED".to_string(),
            federation_study_id: None,
            context: "{}".to_string(),
            status: WorkflowStatus::Running,
        })
        .await?;

    service
        .workflow_store
        .update(workflow_id, "COMPLETED", WorkflowStatus::Completed, "{}")
        .await?;

    Ok(workflow_id)
}
