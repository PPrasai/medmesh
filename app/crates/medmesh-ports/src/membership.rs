//! `MembershipPort` (04_architecture.md §4): is org X currently an active consortium member?
//! Ledger-derived read-through cache; never authoritative on its own (ADR-0007). Real impl
//! (storage, refreshed by the ledger sync task) arrives with M7; M2's handshake calls this
//! port rather than inlining membership logic in the transport adapter (plan
//! `02_peer-networking.md` T2).

use async_trait::async_trait;
use medmesh_core::OrganizationId;

#[async_trait]
pub trait MembershipPort: Send + Sync {
    /// Is `org` currently an active consortium member at the current ledger height?
    async fn is_active_member(&self, org: OrganizationId) -> bool;
}
