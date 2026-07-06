//! `SqliteAuditLogStore`: `AuditLogPort` over the `audit_log` table (`db_schema.sql`, M8 T2).
//! Append-only; never carries PHI (`metadata_hash` is a hash, not the details).

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, OperationId};
use medmesh_ports::{AuditLogPort, AuditLogRow, AuditLogStoreError};
use sqlx::{Row, SqlitePool};

pub struct SqliteAuditLogStore {
    pool: SqlitePool,
}

impl SqliteAuditLogStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn storage_err(e: sqlx::Error) -> AuditLogStoreError {
    AuditLogStoreError::Storage(e.to_string())
}

#[async_trait]
impl AuditLogPort for SqliteAuditLogStore {
    async fn record(&self, row: AuditLogRow) -> Result<(), AuditLogStoreError> {
        sqlx::query(
            "INSERT INTO audit_log
                (event_id, event_type, actor, federation_study_id, timestamp, metadata_hash,
                 ledger_reference, acting_user)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(row.event_id.as_uuid().to_string())
        .bind(&row.event_type)
        .bind(&row.actor)
        .bind(row.federation_study_id.map(|id| id.as_uuid().to_string()))
        .bind(&row.timestamp)
        .bind(&row.metadata_hash)
        .bind(&row.ledger_reference)
        .bind(&row.acting_user)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn list_all(&self) -> Result<Vec<AuditLogRow>, AuditLogStoreError> {
        let rows = sqlx::query(
            "SELECT event_id, event_type, actor, federation_study_id, timestamp, metadata_hash,
                    ledger_reference, acting_user
             FROM audit_log ORDER BY timestamp ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(storage_err)?;

        rows.into_iter()
            .map(|row| {
                let event_id: String = row.try_get("event_id").map_err(storage_err)?;
                let federation_study_id: Option<String> =
                    row.try_get("federation_study_id").map_err(storage_err)?;
                Ok(AuditLogRow {
                    event_id: OperationId::from(
                        uuid::Uuid::from_str(&event_id)
                            .map_err(|e| AuditLogStoreError::Storage(e.to_string()))?,
                    ),
                    event_type: row.try_get("event_type").map_err(storage_err)?,
                    actor: row.try_get("actor").map_err(storage_err)?,
                    federation_study_id: federation_study_id
                        .map(|s| {
                            uuid::Uuid::from_str(&s)
                                .map(FederationStudyId::from)
                                .map_err(|e| AuditLogStoreError::Storage(e.to_string()))
                        })
                        .transpose()?,
                    timestamp: row.try_get("timestamp").map_err(storage_err)?,
                    metadata_hash: row.try_get("metadata_hash").map_err(storage_err)?,
                    ledger_reference: row.try_get("ledger_reference").map_err(storage_err)?,
                    acting_user: row.try_get("acting_user").map_err(storage_err)?,
                })
            })
            .collect()
    }
}
