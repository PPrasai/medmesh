//! `SqliteIdempotencyStore`: `IdempotencyStorePort` over `idempotency_results`.

use async_trait::async_trait;
use medmesh_core::OperationId;
use medmesh_ports::{IdempotencyError, IdempotencyStorePort};
use sqlx::SqlitePool;

pub struct SqliteIdempotencyStore {
    pool: SqlitePool,
}

impl SqliteIdempotencyStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl IdempotencyStorePort for SqliteIdempotencyStore {
    async fn get_result(
        &self,
        operation_id: OperationId,
    ) -> Result<Option<String>, IdempotencyError> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT result_json FROM idempotency_results WHERE operation_id = ?")
                .bind(operation_id.as_uuid().to_string())
                .fetch_optional(&self.pool)
                .await
                .map_err(storage_err)?;
        Ok(row.map(|(v,)| v))
    }

    async fn record_result(
        &self,
        operation_id: OperationId,
        result_json: String,
    ) -> Result<(), IdempotencyError> {
        let now = chrono::Utc::now().to_rfc3339();
        // The *first* recorded result wins (ADR-0004): a duplicate operation_id must replay
        // the original result, never overwrite it with a second execution's output.
        sqlx::query(
            "INSERT INTO idempotency_results (operation_id, result_json, created_at)
             VALUES (?, ?, ?)
             ON CONFLICT(operation_id) DO NOTHING",
        )
        .bind(operation_id.as_uuid().to_string())
        .bind(result_json)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }
}

fn storage_err(e: sqlx::Error) -> IdempotencyError {
    IdempotencyError::Storage(e.to_string())
}
