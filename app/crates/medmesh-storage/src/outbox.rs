//! `SqliteOutbox`: `OutboxPort` over `pending_operations`.

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::{OperationId, PendingOperationStatus};
use medmesh_ports::{OutboxError, OutboxPort, PendingOperation};
use sqlx::SqlitePool;

pub struct SqliteOutbox {
    pool: SqlitePool,
}

impl SqliteOutbox {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl OutboxPort for SqliteOutbox {
    async fn enqueue(&self, op: PendingOperation) -> Result<(), OutboxError> {
        let now = chrono::Utc::now().to_rfc3339();
        // A crash-safe caller may re-enqueue the same operation_id on resume (it doesn't know
        // whether the first enqueue committed before the crash) — the first write wins.
        sqlx::query(
            "INSERT INTO pending_operations
                (operation_id, operation_type, payload, status, retry_count, created_at, updated_at)
             VALUES (?, ?, ?, ?, 0, ?, ?)
             ON CONFLICT(operation_id) DO NOTHING",
        )
        .bind(op.operation_id.as_uuid().to_string())
        .bind(&op.operation_type)
        .bind(&op.payload)
        .bind(op.status.as_str())
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn mark_confirmed(&self, operation_id: OperationId) -> Result<(), OutboxError> {
        set_status(
            &self.pool,
            operation_id,
            PendingOperationStatus::Confirmed,
            None,
        )
        .await
    }

    async fn mark_failed(&self, operation_id: OperationId, error: &str) -> Result<(), OutboxError> {
        set_status(
            &self.pool,
            operation_id,
            PendingOperationStatus::Failed,
            Some(error),
        )
        .await
    }

    async fn pending(&self) -> Result<Vec<PendingOperation>, OutboxError> {
        let rows: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT operation_id, operation_type, payload, status
             FROM pending_operations WHERE status = 'PENDING'",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(storage_err)?;

        rows.into_iter()
            .map(|(operation_id, operation_type, payload, status)| {
                Ok(PendingOperation {
                    operation_id: uuid::Uuid::from_str(&operation_id)
                        .map(OperationId::from)
                        .map_err(|e| OutboxError::Storage(e.to_string()))?,
                    operation_type,
                    payload,
                    status: PendingOperationStatus::from_str(&status)
                        .map_err(|e| OutboxError::Storage(e.to_string()))?,
                })
            })
            .collect()
    }
}

async fn set_status(
    pool: &SqlitePool,
    operation_id: OperationId,
    status: PendingOperationStatus,
    error: Option<&str>,
) -> Result<(), OutboxError> {
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE pending_operations SET status = ?, last_error = ?, updated_at = ? WHERE operation_id = ?",
    )
    .bind(status.as_str())
    .bind(error)
    .bind(&now)
    .bind(operation_id.as_uuid().to_string())
    .execute(pool)
    .await
    .map_err(storage_err)?;
    Ok(())
}

fn storage_err(e: sqlx::Error) -> OutboxError {
    OutboxError::Storage(e.to_string())
}
