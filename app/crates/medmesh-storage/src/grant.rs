//! `SqliteGrantStore`: `GrantStorePort` over the `access_grants` table (`db_schema.sql`).

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::{FederationStudyId, GrantStatus, NodeId, OperationId, OrganizationId};
use medmesh_ports::{GrantRow, GrantStoreError, GrantStorePort};
use sqlx::{Row, SqlitePool};

pub struct SqliteGrantStore {
    pool: SqlitePool,
}

impl SqliteGrantStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn storage_err(e: sqlx::Error) -> GrantStoreError {
    GrantStoreError::Storage(e.to_string())
}

fn parse_uuid(s: &str) -> Result<uuid::Uuid, GrantStoreError> {
    uuid::Uuid::from_str(s).map_err(|e| GrantStoreError::Storage(e.to_string()))
}

fn row_to_grant(row: sqlx::sqlite::SqliteRow) -> Result<GrantRow, GrantStoreError> {
    let grant_id: String = row.try_get("grant_id").map_err(storage_err)?;
    let federation_study_id: String = row.try_get("federation_study_id").map_err(storage_err)?;
    let from_org: String = row.try_get("from_org").map_err(storage_err)?;
    let to_org: String = row.try_get("to_org").map_err(storage_err)?;
    let in_response_to: Option<String> = row.try_get("in_response_to").map_err(storage_err)?;
    let status: String = row.try_get("status").map_err(storage_err)?;
    let granted_at: String = row.try_get("granted_at").map_err(storage_err)?;
    let emergency: i64 = row.try_get("emergency").map_err(storage_err)?;
    let non_deterministic_match: i64 = row
        .try_get("non_deterministic_match")
        .map_err(storage_err)?;
    let consumer_node_id: Option<String> = row.try_get("consumer_node_id").map_err(storage_err)?;

    Ok(GrantRow {
        grant_id: OperationId::from(parse_uuid(&grant_id)?),
        federation_study_id: FederationStudyId::from(parse_uuid(&federation_study_id)?),
        from_org: OrganizationId::from(parse_uuid(&from_org)?),
        to_org: OrganizationId::from(parse_uuid(&to_org)?),
        in_response_to: in_response_to
            .map(|s| parse_uuid(&s).map(OperationId::from))
            .transpose()?,
        status: GrantStatus::from_str(&status)
            .map_err(|e| GrantStoreError::Storage(e.to_string()))?,
        granted_at,
        emergency: emergency != 0,
        non_deterministic_match: non_deterministic_match != 0,
        consumer_node_id: consumer_node_id
            .map(|s| parse_uuid(&s).map(NodeId::from))
            .transpose()?,
    })
}

const SELECT_COLUMNS: &str = "grant_id, federation_study_id, from_org, to_org, in_response_to,
     status, granted_at, emergency, non_deterministic_match, consumer_node_id";

#[async_trait]
impl GrantStorePort for SqliteGrantStore {
    async fn create(&self, row: GrantRow) -> Result<(), GrantStoreError> {
        // `access_grants.to_org` is FK-enforced, but the consumer org may have no
        // ledger-derived row yet (arrives with M7's ledger sync) if this node has never
        // handshaked with one of its peers -- seed a placeholder, same pattern
        // `peer_cache.rs`'s `upsert_peer` and `seed_placeholder_study`/`seed_placeholder_grant`
        // already use; `ON CONFLICT DO NOTHING` never clobbers a real row a later sync adds.
        sqlx::query(
            "INSERT INTO organizations (organization_id, name, public_key, trust_status, ledger_height, created_at)
             VALUES (?, ?, 'pending-ledger-sync', 'PENDING', 0, ?)
             ON CONFLICT(organization_id) DO NOTHING",
        )
        .bind(row.to_org.as_uuid().to_string())
        .bind(format!("unknown-org-{}", row.to_org.as_uuid()))
        .bind(&row.granted_at)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;

        sqlx::query(
            "INSERT INTO access_grants
                (grant_id, federation_study_id, from_org, to_org, in_response_to, status,
                 granted_at, emergency, non_deterministic_match, consumer_node_id)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(row.grant_id.as_uuid().to_string())
        .bind(row.federation_study_id.as_uuid().to_string())
        .bind(row.from_org.as_uuid().to_string())
        .bind(row.to_org.as_uuid().to_string())
        .bind(row.in_response_to.map(|id| id.as_uuid().to_string()))
        .bind(row.status.as_str())
        .bind(&row.granted_at)
        .bind(row.emergency)
        .bind(row.non_deterministic_match)
        .bind(row.consumer_node_id.map(|id| id.as_uuid().to_string()))
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn get(&self, grant_id: OperationId) -> Result<Option<GrantRow>, GrantStoreError> {
        let row = sqlx::query(&format!(
            "SELECT {SELECT_COLUMNS} FROM access_grants WHERE grant_id = ?"
        ))
        .bind(grant_id.as_uuid().to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        row.map(row_to_grant).transpose()
    }

    async fn revoke(&self, grant_id: OperationId) -> Result<(), GrantStoreError> {
        // Distinguish "doesn't exist" from "exists but already revoked/expired" -- a single
        // UPDATE ... WHERE status = 'ACTIVE' can't tell them apart from rows_affected() alone
        // (mirrors `SqliteAccessRequestStore::decide`).
        if self.get(grant_id).await?.is_none() {
            return Err(GrantStoreError::NotFound(grant_id));
        }

        let now = chrono::Utc::now().to_rfc3339();
        let result = sqlx::query(
            "UPDATE access_grants SET status = 'REVOKED', revoked_at = ?
             WHERE grant_id = ? AND status = 'ACTIVE'",
        )
        .bind(&now)
        .bind(grant_id.as_uuid().to_string())
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;

        if result.rows_affected() == 0 {
            return Err(GrantStoreError::NotActive(grant_id));
        }
        Ok(())
    }
}
