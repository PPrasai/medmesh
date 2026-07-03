//! `TransferPort` (04_architecture.md §4): stream the canonical payload to/from a peer.
//! Minimal placeholder shape — M4's workflows don't call it (bulk transfer is M6); M6 pins the
//! real streaming signature (spool-based `AsyncRead`/`AsyncWrite`, never a whole study in
//! memory, `04_architecture.md` §5).

use std::path::Path;

use async_trait::async_trait;
use medmesh_core::NodeId;

#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error("transfer failed: {0}")]
    Failed(String),
}

#[async_trait]
pub trait TransferPort: Send + Sync {
    /// Streams the spooled canonical payload at `spool_path` to `peer`.
    async fn send(&self, peer: NodeId, spool_path: &Path) -> Result<(), TransferError>;

    /// Receives a canonical payload from `peer` into a spool file, returning its path.
    async fn receive(&self, peer: NodeId) -> Result<std::path::PathBuf, TransferError>;
}
