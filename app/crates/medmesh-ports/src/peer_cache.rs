//! `PeerCachePort` (part of the `StoragePort` surface, `04_architecture.md` §4): persist and
//! read peer connection state (`peers` table, `db_schema.sql`). M2 T3 needs just enough of
//! this to pin `connection_state` transitions with a real state-transition test instead of
//! eyeballing them (CLAUDE.md §1a).

use async_trait::async_trait;
use medmesh_core::{ConnectionState, OrganizationId};

#[derive(Debug, Clone)]
pub struct PeerCacheRow {
    /// libp2p `PeerId`, base58 text (the `peers.peer_id` primary key). Kept as a plain
    /// `String` here — `ports` never depends on libp2p (`04_architecture.md` §3).
    pub peer_id: String,
    pub organization_id: OrganizationId,
    /// Ed25519 public key, hex.
    pub public_key: String,
    pub multiaddr: String,
    pub connection_state: ConnectionState,
}

#[derive(Debug, thiserror::Error)]
pub enum PeerCacheError {
    #[error("peer cache storage failure: {0}")]
    Storage(String),
}

#[async_trait]
pub trait PeerCachePort: Send + Sync {
    /// Upserts the peer's cache row (and its `last_seen` timestamp).
    async fn upsert_peer(&self, row: PeerCacheRow) -> Result<(), PeerCacheError>;

    /// The peer's currently persisted `connection_state`, if the peer has ever been seen.
    async fn connection_state(
        &self,
        peer_id: &str,
    ) -> Result<Option<ConnectionState>, PeerCacheError>;
}
