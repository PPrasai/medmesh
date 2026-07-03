//! `SqliteWorkflowStore`: `WorkflowStorePort` over `workflow_instances`.

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, WorkflowId, WorkflowStatus};
use medmesh_ports::{WorkflowInstance, WorkflowStoreError, WorkflowStorePort};
use sqlx::SqlitePool;

pub struct SqliteWorkflowStore {
    pool: SqlitePool,
}

impl SqliteWorkflowStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl WorkflowStorePort for SqliteWorkflowStore {
    async fn create(&self, instance: WorkflowInstance) -> Result<(), WorkflowStoreError> {
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO workflow_instances
                (workflow_id, workflow_type, current_state, federation_study_id, context, status, started_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(instance.workflow_id.as_uuid().to_string())
        .bind(&instance.workflow_type)
        .bind(&instance.current_state)
        .bind(instance.federation_study_id.map(|id| id.as_uuid().to_string()))
        .bind(&instance.context)
        .bind(instance.status.as_str())
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn update(
        &self,
        workflow_id: WorkflowId,
        current_state: &str,
        status: WorkflowStatus,
        context: &str,
    ) -> Result<(), WorkflowStoreError> {
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE workflow_instances
             SET current_state = ?, status = ?, context = ?, updated_at = ?
             WHERE workflow_id = ?",
        )
        .bind(current_state)
        .bind(status.as_str())
        .bind(context)
        .bind(&now)
        .bind(workflow_id.as_uuid().to_string())
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn get(
        &self,
        workflow_id: WorkflowId,
    ) -> Result<Option<WorkflowInstance>, WorkflowStoreError> {
        let row: Option<(String, String, String, Option<String>, String, String)> = sqlx::query_as(
            "SELECT workflow_type, current_state, status, federation_study_id, context, workflow_id
             FROM workflow_instances WHERE workflow_id = ?",
        )
        .bind(workflow_id.as_uuid().to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        row.map(
            |(workflow_type, current_state, status, federation_study_id, context, _)| {
                Ok(WorkflowInstance {
                    workflow_id,
                    workflow_type,
                    current_state,
                    federation_study_id: federation_study_id
                        .map(|s| {
                            uuid::Uuid::from_str(&s)
                                .map(FederationStudyId::from)
                                .map_err(|e| WorkflowStoreError::Storage(e.to_string()))
                        })
                        .transpose()?,
                    context,
                    status: WorkflowStatus::from_str(&status)
                        .map_err(|e| WorkflowStoreError::Storage(e.to_string()))?,
                })
            },
        )
        .transpose()
    }
}

fn storage_err(e: sqlx::Error) -> WorkflowStoreError {
    WorkflowStoreError::Storage(e.to_string())
}
