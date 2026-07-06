//! `OrganizationsPort` (M8 T2, `GET /organizations`): read-only view of the local
//! `organizations` table -- the ledger-derived membership cache (ADR-0007). Populated by
//! `seed_own_organization`/`peer_cache.rs`'s placeholder-seed today; this port only reads it.

use async_trait::async_trait;
use medmesh_core::{OrganizationId, TrustStatus};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrganizationRow {
    pub organization_id: OrganizationId,
    pub name: String,
    pub trust_status: TrustStatus,
}

#[derive(Debug, thiserror::Error)]
pub enum OrganizationStoreError {
    #[error("organization store failure: {0}")]
    Storage(String),
}

#[async_trait]
pub trait OrganizationsPort: Send + Sync {
    async fn list_all(&self) -> Result<Vec<OrganizationRow>, OrganizationStoreError>;
}
