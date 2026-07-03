//! `IdempotencyStorePort` (04_architecture.md §4, ADR-0004): "return the original result for a
//! repeated Operation ID" (`idempotency_results`, `db_schema.sql`).

use async_trait::async_trait;
use medmesh_core::OperationId;

#[derive(Debug, thiserror::Error)]
pub enum IdempotencyError {
    #[error("idempotency store failure: {0}")]
    Storage(String),
}

#[async_trait]
pub trait IdempotencyStorePort: Send + Sync {
    /// The cached result for `operation_id`, if this operation has already run.
    async fn get_result(
        &self,
        operation_id: OperationId,
    ) -> Result<Option<String>, IdempotencyError>;

    /// Records the result for `operation_id`. A second call for the same id is a no-op —
    /// the *first* recorded result is what every later duplicate replays (ADR-0004).
    async fn record_result(
        &self,
        operation_id: OperationId,
        result_json: String,
    ) -> Result<(), IdempotencyError>;
}
