//! `SqlitePeerCache`: `PeerCachePort` over the `peers` table (`db_schema.sql`).

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::{ConnectionState, NodeId, OrganizationId};
use medmesh_ports::{PeerCacheError, PeerCachePort, PeerCacheRow};
use sqlx::SqlitePool;

pub struct SqlitePeerCache {
    pool: SqlitePool,
}

impl SqlitePeerCache {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl PeerCachePort for SqlitePeerCache {
    async fn upsert_peer(&self, row: PeerCacheRow) -> Result<(), PeerCacheError> {
        let now = chrono::Utc::now().to_rfc3339();
        let org_id = row.organization_id.as_uuid().to_string();

        let mut tx = self.pool.begin().await.map_err(storage_err)?;

        // `peers.organization_id` is FK-enforced, but a freshly-seen peer's org has no
        // ledger-derived row yet (that arrives with M7's ledger sync) — seed a placeholder so
        // the peer row can exist at all; `ON CONFLICT DO NOTHING` leaves a real row untouched.
        sqlx::query(
            "INSERT INTO organizations (organization_id, name, public_key, trust_status, ledger_height, created_at)
             VALUES (?, ?, 'pending-ledger-sync', 'PENDING', 0, ?)
             ON CONFLICT(organization_id) DO NOTHING",
        )
        .bind(&org_id)
        .bind(format!("unknown-org-{org_id}"))
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(storage_err)?;

        sqlx::query(
            "INSERT INTO peers (peer_id, node_id, organization_id, public_key, multiaddr, last_seen, connection_state)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(peer_id) DO UPDATE SET
                node_id = excluded.node_id,
                organization_id = excluded.organization_id,
                public_key = excluded.public_key,
                multiaddr = excluded.multiaddr,
                last_seen = excluded.last_seen,
                connection_state = excluded.connection_state",
        )
        .bind(&row.peer_id)
        .bind(row.node_id.map(|id| id.as_uuid().to_string()))
        .bind(&org_id)
        .bind(&row.public_key)
        .bind(&row.multiaddr)
        .bind(&now)
        .bind(row.connection_state.as_str())
        .execute(&mut *tx)
        .await
        .map_err(storage_err)?;

        tx.commit().await.map_err(storage_err)
    }

    async fn connection_state(
        &self,
        peer_id: &str,
    ) -> Result<Option<ConnectionState>, PeerCacheError> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT connection_state FROM peers WHERE peer_id = ?")
                .bind(peer_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage_err)?;

        row.map(|(s,)| {
            ConnectionState::from_str(&s).map_err(|e| PeerCacheError::Storage(e.to_string()))
        })
        .transpose()
    }

    async fn public_key_for_node(&self, node_id: NodeId) -> Result<Option<String>, PeerCacheError> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT public_key FROM peers WHERE node_id = ?")
                .bind(node_id.as_uuid().to_string())
                .fetch_optional(&self.pool)
                .await
                .map_err(storage_err)?;
        Ok(row.map(|(key,)| key))
    }

    async fn organization_for_node(
        &self,
        node_id: NodeId,
    ) -> Result<Option<OrganizationId>, PeerCacheError> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT organization_id FROM peers WHERE node_id = ?")
                .bind(node_id.as_uuid().to_string())
                .fetch_optional(&self.pool)
                .await
                .map_err(storage_err)?;
        row.map(|(org,)| {
            uuid::Uuid::from_str(&org)
                .map(OrganizationId::from)
                .map_err(|e| PeerCacheError::Storage(e.to_string()))
        })
        .transpose()
    }
}

fn storage_err(e: sqlx::Error) -> PeerCacheError {
    PeerCacheError::Storage(e.to_string())
}
