//! T2 acceptance (`04_application-workflows.md`): proves the saga/outbox pattern generically
//! — `workflow_instances` (orchestration state) and `pending_operations` (execution queue)
//! stay conceptually separate, and a step records intent to the outbox, then executes, then
//! confirms, all crash-safe. The real Register/Grant/Revoke/DeletionAck workflows (T3) follow
//! this same shape with real ledger submissions in place of the stub steps here.

use medmesh_core::{OperationId, PendingOperationStatus, WorkflowId, WorkflowStatus};
use medmesh_ports::{OutboxPort, PendingOperation, WorkflowStorePort};

const STEP_1_PENDING: &str = "STEP_1_PENDING";
const STEP_2_PENDING: &str = "STEP_2_PENDING";
const COMPLETED: &str = "COMPLETED";

#[derive(Debug, thiserror::Error)]
pub enum SagaError {
    #[error("workflow store failure: {0}")]
    Workflow(#[from] medmesh_ports::WorkflowStoreError),
    #[error("outbox failure: {0}")]
    Outbox(#[from] medmesh_ports::OutboxError),
    #[error("no such workflow instance: {0}")]
    NotFound(WorkflowId),
    #[error("workflow instance in unrecognized state: {0}")]
    UnknownState(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SagaProgress {
    AdvancedTo(&'static str),
    Completed,
}

pub struct TwoStepSaga<'a> {
    pub workflow_store: &'a dyn WorkflowStorePort,
    pub outbox: &'a dyn OutboxPort,
}

/// Deterministic per-workflow-per-step id: calling `advance` again after a crash must refer to
/// the *same* outbox entry for that step, not enqueue a duplicate.
fn step_operation_id(workflow_id: WorkflowId, step: u8) -> OperationId {
    let namespace = uuid::Uuid::NAMESPACE_OID;
    let name = format!("{workflow_id}:step{step}");
    OperationId::from(uuid::Uuid::new_v5(&namespace, name.as_bytes()))
}

impl TwoStepSaga<'_> {
    /// Starts the saga: creates the workflow instance and records intent for step 1.
    pub async fn start(&self, workflow_id: WorkflowId) -> Result<(), SagaError> {
        self.workflow_store
            .create(medmesh_ports::WorkflowInstance {
                workflow_id,
                workflow_type: "TwoStep".to_string(),
                current_state: STEP_1_PENDING.to_string(),
                federation_study_id: None,
                context: "{}".to_string(),
                status: WorkflowStatus::Running,
            })
            .await?;

        self.outbox
            .enqueue(PendingOperation {
                operation_id: step_operation_id(workflow_id, 1),
                operation_type: "TwoStepStep1".to_string(),
                payload: "{}".to_string(),
                status: PendingOperationStatus::Pending,
            })
            .await?;

        Ok(())
    }

    /// Advances the saga by exactly one step, reading the currently *persisted* state fresh —
    /// safe to call again after a crash, since it never assumes what already ran in memory.
    pub async fn advance(&self, workflow_id: WorkflowId) -> Result<SagaProgress, SagaError> {
        let instance = self
            .workflow_store
            .get(workflow_id)
            .await?
            .ok_or(SagaError::NotFound(workflow_id))?;

        match instance.current_state.as_str() {
            STEP_1_PENDING => {
                // "Execute" step 1 (a stub effect — the real workflows in T3 submit an
                // on-ledger event here instead).
                self.outbox
                    .mark_confirmed(step_operation_id(workflow_id, 1))
                    .await?;
                self.outbox
                    .enqueue(PendingOperation {
                        operation_id: step_operation_id(workflow_id, 2),
                        operation_type: "TwoStepStep2".to_string(),
                        payload: "{}".to_string(),
                        status: PendingOperationStatus::Pending,
                    })
                    .await?;
                self.workflow_store
                    .update(workflow_id, STEP_2_PENDING, WorkflowStatus::Running, "{}")
                    .await?;
                Ok(SagaProgress::AdvancedTo(STEP_2_PENDING))
            }
            STEP_2_PENDING => {
                self.outbox
                    .mark_confirmed(step_operation_id(workflow_id, 2))
                    .await?;
                self.workflow_store
                    .update(workflow_id, COMPLETED, WorkflowStatus::Completed, "{}")
                    .await?;
                Ok(SagaProgress::Completed)
            }
            COMPLETED => Ok(SagaProgress::Completed),
            other => Err(SagaError::UnknownState(other.to_string())),
        }
    }
}
