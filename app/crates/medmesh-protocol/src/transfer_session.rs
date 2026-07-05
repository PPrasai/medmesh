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
    /// Minted by the Consumer (ADR-0050) and reused verbatim as both the envelope's own
    /// `operation_id` and the eventual `TransferCompleted` ledger event's `operation_id` --
    /// never regenerated downstream. Required so `consumer_receipt_signature` can cover the
    /// exact byte layout `pallet_medmesh_ledger::complete_transfer` verifies, which embeds this
    /// id.
    pub operation_id: OperationId,
    pub federation_study_id: FederationStudyId,
    pub grant_operation_id: OperationId,
    pub verified_integrity_hash: String,
    pub consumer_org_id: OrganizationId,
    /// Ed25519 signature (hex), by the Consumer's org key (ADR-0011), over `signable_bytes()`
    /// (M8 T1 UC-2/UC-3, ADR-0050). The Custodian verifies it against the same org's
    /// ledger-registered public key before embedding it as
    /// `TransferCompleted.consumer_receipt_signature` (dual-signature non-repudiation).
    pub consumer_receipt_signature: String,
}

impl TransferReceipt {
    /// The exact byte layout `pallet_medmesh_ledger::complete_transfer` verifies
    /// `consumer_receipt_signature` against (ADR-0050): `(b"TransferCompleted", operation_id,
    /// federation_study_id, grant_operation_id, transfer_integrity_hash)`, SCALE-encoded as a
    /// tuple of fixed-size byte arrays exactly like the pallet's own `.encode()` call and
    /// `SubstrateLedger::submit`'s `TransferCompleted` branch -- not `TransferReceipt`'s own
    /// derived `Encode` (which is the wire shape for the whole message, a different concern).
    pub fn signable_bytes(&self) -> Result<Vec<u8>, crate::signature::SignatureError> {
        let hash_bytes = crate::signature::decode_hex(&self.verified_integrity_hash)?;
        let hash: [u8; 32] = hash_bytes
            .try_into()
            .map_err(|_| crate::signature::SignatureError::MalformedSignature)?;
        Ok((
            b"TransferCompleted",
            self.operation_id.as_uuid().into_bytes(),
            self.federation_study_id.as_uuid().into_bytes(),
            self.grant_operation_id.as_uuid().into_bytes(),
            hash,
        )
            .encode())
    }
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
    use crate::signature::{sign_ed25519, verify_ed25519};

    #[test]
    fn receipt_signature_verifies_and_a_tampered_field_invalidates_it() {
        let secret = [5u8; 32];
        let public_key = ed25519_dalek::SigningKey::from_bytes(&secret)
            .verifying_key()
            .to_bytes();

        let mut receipt = TransferReceipt {
            operation_id: OperationId::new_v4(),
            federation_study_id: FederationStudyId::new_v4(),
            grant_operation_id: OperationId::new_v4(),
            verified_integrity_hash: "a".repeat(64),
            consumer_org_id: OrganizationId::new_v4(),
            consumer_receipt_signature: String::new(),
        };
        let signature = sign_ed25519(&secret, &receipt.signable_bytes().unwrap()).unwrap();
        receipt.consumer_receipt_signature = signature.iter().map(|b| format!("{b:02x}")).collect();

        assert!(
            verify_ed25519(&public_key, &receipt.signable_bytes().unwrap(), &signature).unwrap()
        );

        receipt.verified_integrity_hash = "b".repeat(64);
        assert!(
            !verify_ed25519(&public_key, &receipt.signable_bytes().unwrap(), &signature).unwrap()
        );
    }

    #[test]
    fn signable_bytes_rejects_malformed_hex_hash() {
        let receipt = TransferReceipt {
            operation_id: OperationId::new_v4(),
            federation_study_id: FederationStudyId::new_v4(),
            grant_operation_id: OperationId::new_v4(),
            verified_integrity_hash: "not-hex".to_string(),
            consumer_org_id: OrganizationId::new_v4(),
            consumer_receipt_signature: String::new(),
        };
        assert!(receipt.signable_bytes().is_err());
    }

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
