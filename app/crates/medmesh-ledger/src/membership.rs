//! `MembershipPort` for `SubstrateLedger` (M7 T4): reads consortium membership directly from
//! the pallet's `Members` storage on every call -- no local cache, no background refresh task.
//! ADR-0007 says the ledger-derived CACHE is what `MembershipPort` normally reads, refreshed by
//! a sync task; that cache + its refresh loop is deferred to M8 T1 alongside the rest of the
//! live node event loop (same reasoning as T3's sync loop, ADR-0037). This direct-read
//! implementation is a complete, correct `MembershipPort` on its own (always accurate, at the
//! cost of one round-trip per check) and is what M8 T1's cache will sit in front of, not a
//! stand-in for it.

use async_trait::async_trait;
use medmesh_core::OrganizationId;
use medmesh_ports::MembershipPort;
use subxt::dynamic::Value;
use subxt::ext::scale_value::{Composite, ValueDef};

use crate::SubstrateLedger;

#[async_trait]
impl MembershipPort for SubstrateLedger {
    async fn is_active_member(&self, org: OrganizationId) -> bool {
        let org_id = *org.as_uuid().as_bytes();
        let addr =
            subxt::dynamic::storage("MedMeshLedger", "Members", vec![Value::from_bytes(org_id)]);
        let Ok(client) = self.client_handle().await else {
            return false;
        };
        let Ok(storage) = client.storage().at_latest().await else {
            return false;
        };
        let Ok(Some(member_info)) = storage.fetch(&addr).await else {
            return false;
        };
        let Ok(decoded) = member_info.to_value() else {
            return false;
        };

        let ValueDef::Composite(Composite::Named(fields)) = decoded.value else {
            return false;
        };
        let Some((_, status_value)) = fields.iter().find(|(name, _)| name == "status") else {
            return false;
        };
        matches!(&status_value.value, ValueDef::Variant(v) if v.name == "Active")
    }
}
