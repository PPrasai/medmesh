//! `SqliteReplayGuard`: `ReplayGuardPort` over `replay_state` + `seen_messages`.

use async_trait::async_trait;
use medmesh_core::{MessageId, NodeId};
use medmesh_ports::{ReplayGuardError, ReplayGuardPort};
use sqlx::SqlitePool;

pub struct SqliteReplayGuard {
    pool: SqlitePool,
}

impl SqliteReplayGuard {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl ReplayGuardPort for SqliteReplayGuard {
    async fn last_sequence(&self, sender: NodeId) -> Result<Option<u64>, ReplayGuardError> {
        let row: Option<(i64,)> =
            sqlx::query_as("SELECT last_sequence FROM replay_state WHERE sender_node_id = ?")
                .bind(sender.as_uuid().to_string())
                .fetch_optional(&self.pool)
                .await
                .map_err(storage_err)?;
        Ok(row.map(|(v,)| v as u64))
    }

    async fn is_message_seen(&self, message_id: MessageId) -> Result<bool, ReplayGuardError> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT message_id FROM seen_messages WHERE message_id = ?")
                .bind(message_id.as_uuid().to_string())
                .fetch_optional(&self.pool)
                .await
                .map_err(storage_err)?;
        Ok(row.is_some())
    }

    async fn advance(
        &self,
        sender: NodeId,
        sequence_number: u64,
        message_id: MessageId,
    ) -> Result<(), ReplayGuardError> {
        let now = chrono::Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await.map_err(storage_err)?;

        sqlx::query(
            "INSERT INTO replay_state (sender_node_id, last_sequence, updated_at) VALUES (?, ?, ?)
             ON CONFLICT(sender_node_id) DO UPDATE SET
                last_sequence = excluded.last_sequence,
                updated_at = excluded.updated_at",
        )
        .bind(sender.as_uuid().to_string())
        .bind(sequence_number as i64)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(storage_err)?;

        sqlx::query("INSERT INTO seen_messages (message_id, seen_at) VALUES (?, ?)")
            .bind(message_id.as_uuid().to_string())
            .bind(&now)
            .execute(&mut *tx)
            .await
            .map_err(storage_err)?;

        tx.commit().await.map_err(storage_err)
    }
}

fn storage_err(e: sqlx::Error) -> ReplayGuardError {
    ReplayGuardError::Storage(e.to_string())
}
