//! `WorkflowStorePort` (part of the `StoragePort` surface, `04_architecture.md` §4):
//! `workflow_instances` — the saga/orchestration state (M4 T2). Distinct from
//! `OutboxPort`/`pending_operations`, the execution queue (`db_schema.sql` §3.7 note).

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, WorkflowId, WorkflowStatus};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowInstance {
    pub workflow_id: WorkflowId,
    pub workflow_type: String,
    pub current_state: String,
    pub federation_study_id: Option<FederationStudyId>,
    /// JSON; NO PHI (`db_schema.sql`).
    pub context: String,
    pub status: WorkflowStatus,
}

#[derive(Debug, thiserror::Error)]
pub enum WorkflowStoreError {
    #[error("workflow store failure: {0}")]
    Storage(String),
}

#[async_trait]
pub trait WorkflowStorePort: Send + Sync {
    async fn create(&self, instance: WorkflowInstance) -> Result<(), WorkflowStoreError>;

    /// Updates `current_state`/`status`/`context` for an existing workflow instance.
    async fn update(
        &self,
        workflow_id: WorkflowId,
        current_state: &str,
        status: WorkflowStatus,
        context: &str,
    ) -> Result<(), WorkflowStoreError>;

    async fn get(
        &self,
        workflow_id: WorkflowId,
    ) -> Result<Option<WorkflowInstance>, WorkflowStoreError>;
}
