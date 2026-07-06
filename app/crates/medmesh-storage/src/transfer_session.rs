//! `SqliteTransferSessionStore`: `TransferSessionStorePort` over the `transfer_sessions` table
//! (`db_schema.sql`, M6 T1/T3).

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, OperationId, TransferDirection, TransferId, TransferStatus};
use medmesh_ports::{TransferSessionRow, TransferSessionStoreError, TransferSessionStorePort};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

pub struct SqliteTransferSessionStore {
    pool: SqlitePool,
}

impl SqliteTransferSessionStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn storage_err(e: sqlx::Error) -> TransferSessionStoreError {
    TransferSessionStoreError::Storage(e.to_string())
}

const SELECT_COLUMNS: &str = "transfer_id, federation_study_id, grant_id, from_peer, to_peer,
     direction, status, negotiated_chunk_size, bytes_transferred, total_bytes, integrity_hash,
     spool_path, retry_count";

#[async_trait]
impl TransferSessionStorePort for SqliteTransferSessionStore {
    async fn create(&self, session: TransferSessionRow) -> Result<(), TransferSessionStoreError> {
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO transfer_sessions
                (transfer_id, federation_study_id, grant_id, from_peer, to_peer, direction,
                 status, negotiated_chunk_size, bytes_transferred, total_bytes, integrity_hash,
                 spool_path, retry_count, started_at, completed_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)",
        )
        .bind(session.transfer_id.as_uuid().to_string())
        .bind(session.federation_study_id.as_uuid().to_string())
        .bind(session.grant_id.as_uuid().to_string())
        .bind(&session.from_peer)
        .bind(&session.to_peer)
        .bind(session.direction.as_str())
        .bind(session.status.as_str())
        .bind(session.negotiated_chunk_size)
        .bind(session.bytes_transferred as i64)
        .bind(session.total_bytes.map(|b| b as i64))
        .bind(&session.integrity_hash)
        .bind(&session.spool_path)
        .bind(session.retry_count)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn update_progress(
        &self,
        transfer_id: TransferId,
        bytes_transferred: u64,
        status: TransferStatus,
    ) -> Result<(), TransferSessionStoreError> {
        let completed_at = matches!(status, TransferStatus::Completed | TransferStatus::Failed)
            .then(|| chrono::Utc::now().to_rfc3339());
        sqlx::query(
            "UPDATE transfer_sessions
             SET bytes_transferred = ?, status = ?, completed_at = COALESCE(?, completed_at)
             WHERE transfer_id = ?",
        )
        .bind(bytes_transferred as i64)
        .bind(status.as_str())
        .bind(completed_at)
        .bind(transfer_id.as_uuid().to_string())
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn get(
        &self,
        transfer_id: TransferId,
    ) -> Result<Option<TransferSessionRow>, TransferSessionStoreError> {
        let row = sqlx::query(&format!(
            "SELECT {SELECT_COLUMNS} FROM transfer_sessions WHERE transfer_id = ?"
        ))
        .bind(transfer_id.as_uuid().to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        row.map(row_to_session).transpose()
    }

    async fn list_in_progress(&self) -> Result<Vec<TransferSessionRow>, TransferSessionStoreError> {
        let rows = sqlx::query(&format!(
            "SELECT {SELECT_COLUMNS} FROM transfer_sessions WHERE status IN ('PENDING', 'IN_PROGRESS')"
        ))
        .fetch_all(&self.pool)
        .await
        .map_err(storage_err)?;

        rows.into_iter().map(row_to_session).collect()
    }

    async fn list_all(&self) -> Result<Vec<TransferSessionRow>, TransferSessionStoreError> {
        let rows = sqlx::query(&format!("SELECT {SELECT_COLUMNS} FROM transfer_sessions"))
            .fetch_all(&self.pool)
            .await
            .map_err(storage_err)?;

        rows.into_iter().map(row_to_session).collect()
    }
}

fn row_to_session(
    row: sqlx::sqlite::SqliteRow,
) -> Result<TransferSessionRow, TransferSessionStoreError> {
    let parse_uuid = |s: String| -> Result<Uuid, TransferSessionStoreError> {
        Uuid::from_str(&s).map_err(|e| TransferSessionStoreError::Storage(e.to_string()))
    };

    Ok(TransferSessionRow {
        transfer_id: TransferId::from(parse_uuid(
            row.try_get::<String, _>("transfer_id")
                .map_err(storage_err)?,
        )?),
        federation_study_id: FederationStudyId::from(parse_uuid(
            row.try_get::<String, _>("federation_study_id")
                .map_err(storage_err)?,
        )?),
        grant_id: OperationId::from(parse_uuid(
            row.try_get::<String, _>("grant_id").map_err(storage_err)?,
        )?),
        from_peer: row.try_get("from_peer").map_err(storage_err)?,
        to_peer: row.try_get("to_peer").map_err(storage_err)?,
        direction: TransferDirection::from_str(
            &row.try_get::<String, _>("direction").map_err(storage_err)?,
        )
        .map_err(|e| TransferSessionStoreError::Storage(e.to_string()))?,
        status: TransferStatus::from_str(&row.try_get::<String, _>("status").map_err(storage_err)?)
            .map_err(|e| TransferSessionStoreError::Storage(e.to_string()))?,
        negotiated_chunk_size: row
            .try_get::<i64, _>("negotiated_chunk_size")
            .map_err(storage_err)? as u32,
        bytes_transferred: row
            .try_get::<i64, _>("bytes_transferred")
            .map_err(storage_err)? as u64,
        total_bytes: row
            .try_get::<Option<i64>, _>("total_bytes")
            .map_err(storage_err)?
            .map(|b| b as u64),
        integrity_hash: row.try_get("integrity_hash").map_err(storage_err)?,
        spool_path: row.try_get("spool_path").map_err(storage_err)?,
        retry_count: row.try_get::<i64, _>("retry_count").map_err(storage_err)? as u32,
    })
}
