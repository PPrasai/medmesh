//! Federated patient merge control messages (UC-17, ADR-0027/ADR-0034): matches
//! `merge_session.schema.json`'s three shapes exactly. Carried as envelope payloads
//! (message_type `RequestMerge`/`AcceptMerge`/`RejectMerge`, `message_envelope.schema.json`'s
//! enum). `operation_id` is minted by the initiator in `RequestMergePayload` and echoed by the
//! counterparty (ADR-0055) so the counterparty's `AcceptMergePayload.counterparty_signature` can
//! cover the exact tuple `pallet_medmesh_ledger::merge_patients` verifies.

use medmesh_core::{FederationPatientId, OperationId, OrganizationId};
use parity_scale_codec::{Decode, Encode};

#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub struct RequestMergePayload {
    pub operation_id: OperationId,
    /// The FPID the initiator believes is a duplicate.
    pub alias_patient_id: FederationPatientId,
    /// The FPID the initiator proposes as the survivor.
    pub canonical_patient_id_candidate: FederationPatientId,
    pub requesting_org_id: OrganizationId,
    /// Operator-authored reason + matching evidence (PHI-bearing; peer-to-peer only, never
    /// on-ledger, ADR-0024).
    pub justification: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub struct AcceptMergePayload {
    pub operation_id: OperationId,
    pub alias_patient_id: FederationPatientId,
    pub canonical_patient_id: FederationPatientId,
    pub counterparty_org_id: OrganizationId,
    /// Ed25519 signature (hex), by the counterparty's org key, over `signable_bytes()` -- the
    /// pallet's exact `merge_patients` verification tuple. Becomes
    /// `PatientMerged.counterparty_signature` (dual-signature, ADR-0027).
    pub counterparty_signature: String,
}

impl AcceptMergePayload {
    /// The exact byte layout `pallet_medmesh_ledger::merge_patients` verifies both signatures
    /// against (ADR-0055): `(b"PatientMerged", operation_id, alias_patient_id,
    /// canonical_patient_id)`, SCALE-encoded as a tuple of fixed-size byte arrays -- not this
    /// struct's own derived `Encode` (the wire shape for the whole message, a different
    /// concern).
    pub fn signable_bytes(&self) -> Vec<u8> {
        (
            b"PatientMerged",
            self.operation_id.as_uuid().into_bytes(),
            self.alias_patient_id.as_uuid().into_bytes(),
            self.canonical_patient_id.as_uuid().into_bytes(),
        )
            .encode()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub struct RejectMergePayload {
    /// Echoes `RequestMergePayload.operation_id` for correlation only -- not part of any
    /// signature (a reject commits nothing on-ledger).
    pub operation_id: OperationId,
    pub alias_patient_id: FederationPatientId,
    pub canonical_patient_id_candidate: FederationPatientId,
    pub counterparty_org_id: OrganizationId,
    pub reason: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_merge_signable_bytes_matches_the_pallet_tuple_shape() {
        let payload = AcceptMergePayload {
            operation_id: OperationId::new_v4(),
            alias_patient_id: FederationPatientId::new_v4(),
            canonical_patient_id: FederationPatientId::new_v4(),
            counterparty_org_id: OrganizationId::new_v4(),
            counterparty_signature: "00".repeat(64),
        };
        let expected = (
            b"PatientMerged",
            payload.operation_id.as_uuid().into_bytes(),
            payload.alias_patient_id.as_uuid().into_bytes(),
            payload.canonical_patient_id.as_uuid().into_bytes(),
        )
            .encode();
        assert_eq!(payload.signable_bytes(), expected);
    }
}
