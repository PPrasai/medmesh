//! Transfer-session control messages (M6 T1, ADR-0009): matches
//! `transfer_session.schema.json`'s three shapes exactly. Carried as envelope payloads over
//! `/medmesh/protocol/1.0.0` (message_type `TransferSessionProposal`/`TransferSessionAccept`/
//! `TransferReceipt`, already in `message_envelope.schema.json`'s enum) -- only the negotiated
//! bulk bytes move over `/medmesh/transfer/1.0.0`.

use medmesh_core::{FederationStudyId, OperationId, OrganizationId};
use parity_scale_codec::{Decode, Encode};

pub const TRANSFER_PROTOCOL_ID: &str = "/medmesh/transfer/1.0.0";

#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub struct TransferSessionProposal {
    pub federation_study_id: FederationStudyId,
    pub grant_operation_id: OperationId,
    /// SHA-256 hex, delivered before the bytes so the Consumer can verify after (ADR-0008).
    pub expected_integrity_hash: String,
    pub total_bytes: u64,
    pub proposed_chunk_size_bytes: u32,
    pub transfer_protocol: String,
    pub resume_from_byte: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub struct TransferSessionAccept {
    pub federation_study_id: FederationStudyId,
    pub grant_operation_id: OperationId,
    pub accepted: bool,
    pub negotiated_chunk_size_bytes: u32,
    pub reject_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub struct TransferReceipt {
    pub federation_study_id: FederationStudyId,
    pub grant_operation_id: OperationId,
    pub verified_integrity_hash: String,
    pub consumer_org_id: OrganizationId,
    /// Real org-key signing is M7's job (ADR-0011), same deferral already established for
    /// `LedgerEventBase.writer_signature` (`medmesh-application::workflows::ledger_workflows`).
    pub consumer_receipt_signature: String,
}

/// Negotiates a chunk size within the receiver's own `[local_min, local_max]` bounds
/// (`config.schema.json` `transport_limits`). Per `transfer_session.schema.json`'s own formula
/// ("min(proposed, receiver.max) clamped to receiver.min") this always resolves to a valid
/// in-bounds value rather than rejecting -- an out-of-range proposal is *adjusted*, not refused;
/// the sender then decides whether the returned value also fits its own bounds before
/// proceeding (ADR-0009: chunk size is per-session, not federation-global, and integrity never
/// depends on it).
pub fn negotiate_chunk_size(proposed: u32, local_min: u32, local_max: u32) -> u32 {
    proposed.clamp(local_min, local_max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposal_within_bounds_is_accepted_unchanged() {
        assert_eq!(negotiate_chunk_size(65536, 4096, 1_048_576), 65536);
    }

    #[test]
    fn proposal_above_local_max_is_clamped_down() {
        assert_eq!(negotiate_chunk_size(10_000_000, 4096, 1_048_576), 1_048_576);
    }

    #[test]
    fn proposal_below_local_min_is_clamped_up() {
        assert_eq!(negotiate_chunk_size(100, 4096, 1_048_576), 4096);
    }

    #[test]
    fn negotiated_size_is_always_within_local_bounds() {
        for proposed in [0u32, 1, 4095, 4096, 500_000, 1_048_576, 1_048_577, u32::MAX] {
            let negotiated = negotiate_chunk_size(proposed, 4096, 1_048_576);
            assert!((4096..=1_048_576).contains(&negotiated));
        }
    }
}
