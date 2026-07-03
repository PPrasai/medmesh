//! Provisional `MembershipPort`: every org is treated as an active member. Real ledger-derived
//! membership (ADR-0007) arrives with M7; until then the node needs *some* impl to construct
//! the transport, and the handshake's membership seam must not be inlined away
//! (`02_peer-networking.md` T2 risk note).

use async_trait::async_trait;
use medmesh_core::OrganizationId;
use medmesh_ports::MembershipPort;

pub struct ProvisionalMembership;

#[async_trait]
impl MembershipPort for ProvisionalMembership {
    async fn is_active_member(&self, _org: OrganizationId) -> bool {
        true
    }
}
