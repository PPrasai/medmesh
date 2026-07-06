//! `SqliteOrganizationsStore`: `OrganizationsPort` over the `organizations` table
//! (`db_schema.sql`) -- the ledger-derived membership cache (ADR-0007).

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::{OrganizationId, TrustStatus};
use medmesh_ports::{OrganizationRow, OrganizationStoreError, OrganizationsPort};
use sqlx::{Row, SqlitePool};

pub struct SqliteOrganizationsStore {
    pool: SqlitePool,
}

impl SqliteOrganizationsStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn storage_err(e: sqlx::Error) -> OrganizationStoreError {
    OrganizationStoreError::Storage(e.to_string())
}

#[async_trait]
impl OrganizationsPort for SqliteOrganizationsStore {
    async fn list_all(&self) -> Result<Vec<OrganizationRow>, OrganizationStoreError> {
        let rows = sqlx::query("SELECT organization_id, name, trust_status FROM organizations")
            .fetch_all(&self.pool)
            .await
            .map_err(storage_err)?;

        rows.into_iter()
            .map(|row| {
                let organization_id: String =
                    row.try_get("organization_id").map_err(storage_err)?;
                let trust_status: String = row.try_get("trust_status").map_err(storage_err)?;
                Ok(OrganizationRow {
                    organization_id: OrganizationId::from(
                        uuid::Uuid::from_str(&organization_id)
                            .map_err(|e| OrganizationStoreError::Storage(e.to_string()))?,
                    ),
                    name: row.try_get("name").map_err(storage_err)?,
                    trust_status: TrustStatus::from_str(&trust_status)
                        .map_err(|e| OrganizationStoreError::Storage(e.to_string()))?,
                })
            })
            .collect()
    }
}
