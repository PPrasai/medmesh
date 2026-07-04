//! `SqliteLedgerSyncStore`: `LedgerSyncPort` over the single-row `ledger_sync_state` table
//! (`db_schema.sql`, M7 T3).

use async_trait::async_trait;
use medmesh_ports::{LedgerSyncCursor, LedgerSyncPort, LedgerSyncStoreError};
use sqlx::SqlitePool;

pub struct SqliteLedgerSyncStore {
    pool: SqlitePool,
}

impl SqliteLedgerSyncStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl LedgerSyncPort for SqliteLedgerSyncStore {
    async fn get_cursor(&self) -> Result<LedgerSyncCursor, LedgerSyncStoreError> {
        let row: Option<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT last_processed_block_hash, last_processed_event_id, last_synced_at
             FROM ledger_sync_state WHERE id = 1",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        Ok(match row {
            Some((last_processed_block_hash, last_processed_event_id, last_synced_at)) => {
                LedgerSyncCursor {
                    last_processed_block_hash,
                    last_processed_event_id,
                    last_synced_at,
                }
            }
            None => LedgerSyncCursor::default(),
        })
    }

    async fn advance_cursor(&self, cursor: LedgerSyncCursor) -> Result<(), LedgerSyncStoreError> {
        sqlx::query(
            "INSERT INTO ledger_sync_state (id, last_processed_block_hash, last_processed_event_id, last_synced_at)
             VALUES (1, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
                last_processed_block_hash = excluded.last_processed_block_hash,
                last_processed_event_id = excluded.last_processed_event_id,
                last_synced_at = excluded.last_synced_at",
        )
        .bind(&cursor.last_processed_block_hash)
        .bind(&cursor.last_processed_event_id)
        .bind(&cursor.last_synced_at)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }
}

fn storage_err(e: sqlx::Error) -> LedgerSyncStoreError {
    LedgerSyncStoreError::Storage(e.to_string())
}
