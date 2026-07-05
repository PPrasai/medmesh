//! `SqliteInboundShareStore`: `InboundShareStorePort` over the `inbound_shares` table
//! (`db_schema.sql`, M6 T5, ADR-0025).

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, InboundShareStatus, NodeId, OperationId, OrganizationId};
use medmesh_ports::{InboundShareRow, InboundShareStoreError, InboundShareStorePort};
use sqlx::{Row, SqlitePool};

pub struct SqliteInboundShareStore {
    pool: SqlitePool,
}

impl SqliteInboundShareStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn storage_err(e: sqlx::Error) -> InboundShareStoreError {
    InboundShareStoreError::Storage(e.to_string())
}

fn row_to_share(row: sqlx::sqlite::SqliteRow) -> Result<InboundShareRow, InboundShareStoreError> {
    let grant_operation_id: String = row.try_get("grant_operation_id").map_err(storage_err)?;
    let federation_study_id: String = row.try_get("federation_study_id").map_err(storage_err)?;
    let from_org: String = row.try_get("from_org").map_err(storage_err)?;
    let custodian_node_id: String = row.try_get("custodian_node_id").map_err(storage_err)?;
    let status: String = row.try_get("status").map_err(storage_err)?;

    Ok(InboundShareRow {
        grant_operation_id: OperationId::from(
            uuid::Uuid::from_str(&grant_operation_id)
                .map_err(|e| InboundShareStoreError::Storage(e.to_string()))?,
        ),
        federation_study_id: FederationStudyId::from(
            uuid::Uuid::from_str(&federation_study_id)
                .map_err(|e| InboundShareStoreError::Storage(e.to_string()))?,
        ),
        from_org: OrganizationId::from(
            uuid::Uuid::from_str(&from_org)
                .map_err(|e| InboundShareStoreError::Storage(e.to_string()))?,
        ),
        custodian_node_id: NodeId::from(
            uuid::Uuid::from_str(&custodian_node_id)
                .map_err(|e| InboundShareStoreError::Storage(e.to_string()))?,
        ),
        status: InboundShareStatus::from_str(&status)
            .map_err(|e| InboundShareStoreError::Storage(e.to_string()))?,
        expires_at: row.try_get("expires_at").map_err(storage_err)?,
        decided_by_user: row.try_get("decided_by_user").map_err(storage_err)?,
    })
}

const SELECT_COLUMNS: &str = "grant_operation_id, federation_study_id, from_org,
     custodian_node_id, status, expires_at, decided_by_user";

#[async_trait]
impl InboundShareStorePort for SqliteInboundShareStore {
    async fn create(&self, row: InboundShareRow) -> Result<(), InboundShareStoreError> {
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO inbound_shares
                (grant_operation_id, federation_study_id, from_org, custodian_node_id, status,
                 expires_at, decided_by_user, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(row.grant_operation_id.as_uuid().to_string())
        .bind(row.federation_study_id.as_uuid().to_string())
        .bind(row.from_org.as_uuid().to_string())
        .bind(row.custodian_node_id.as_uuid().to_string())
        .bind(row.status.as_str())
        .bind(&row.expires_at)
        .bind(&row.decided_by_user)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn get(
        &self,
        grant_operation_id: OperationId,
    ) -> Result<Option<InboundShareRow>, InboundShareStoreError> {
        let row = sqlx::query(&format!(
            "SELECT {SELECT_COLUMNS} FROM inbound_shares WHERE grant_operation_id = ?"
        ))
        .bind(grant_operation_id.as_uuid().to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        row.map(row_to_share).transpose()
    }

    async fn decide(
        &self,
        grant_operation_id: OperationId,
        status: InboundShareStatus,
        decided_by_user: Option<String>,
    ) -> Result<(), InboundShareStoreError> {
        // Distinguish "doesn't exist" from "exists but already decided" -- a single UPDATE ...
        // WHERE status = 'PENDING_ACCEPT' can't tell them apart from rows_affected() alone.
        if self.get(grant_operation_id).await?.is_none() {
            return Err(InboundShareStoreError::NotFound(grant_operation_id));
        }

        let result = sqlx::query(
            "UPDATE inbound_shares SET status = ?, decided_by_user = ?
             WHERE grant_operation_id = ? AND status = 'PENDING_ACCEPT'",
        )
        .bind(status.as_str())
        .bind(&decided_by_user)
        .bind(grant_operation_id.as_uuid().to_string())
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;

        if result.rows_affected() == 0 {
            return Err(InboundShareStoreError::NotPending(grant_operation_id));
        }
        Ok(())
    }

    async fn list_overdue(
        &self,
        now: &str,
    ) -> Result<Vec<InboundShareRow>, InboundShareStoreError> {
        let rows = sqlx::query(&format!(
            "SELECT {SELECT_COLUMNS} FROM inbound_shares
             WHERE status = 'PENDING_ACCEPT' AND expires_at IS NOT NULL AND expires_at <= ?"
        ))
        .bind(now)
        .fetch_all(&self.pool)
        .await
        .map_err(storage_err)?;

        rows.into_iter().map(row_to_share).collect()
    }

    async fn list_pending(&self) -> Result<Vec<InboundShareRow>, InboundShareStoreError> {
        let rows = sqlx::query(&format!(
            "SELECT {SELECT_COLUMNS} FROM inbound_shares WHERE status = 'PENDING_ACCEPT'"
        ))
        .fetch_all(&self.pool)
        .await
        .map_err(storage_err)?;

        rows.into_iter().map(row_to_share).collect()
    }
}
