//! The message envelope (M3 T1): matches `message_envelope.schema.json`'s field set exactly.
//! `payload` is carried as pre-encoded bytes — the concrete SCALE encoding of whatever type
//! `message_type` implies (`HandshakePayload`, an on-ledger event payload, ...). This crate
//! never interprets payload semantics, only the envelope shell (signature, replay, version).
//!
//! `signable_bytes()` is ADR-0016's canonical signed content: every field except `signature`,
//! SCALE-encoded in struct declaration order.

use medmesh_core::{MessageId, NodeId, OperationId};
use parity_scale_codec::{Decode, Encode};
use serde::{Deserialize, Serialize};

use crate::signature::{verify_ed25519, SignatureError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct Envelope {
    pub protocol_version: String,
    pub message_type: String,
    pub message_id: MessageId,
    pub operation_id: OperationId,
    pub sequence_number: u64,
    pub sender_node_id: NodeId,
    pub timestamp: String,
    pub payload: Vec<u8>,
    pub signature: Vec<u8>,
}

/// Mirrors `Envelope` minus `signature` — the exact bytes ADR-0016 says get signed. A private
/// twin rather than reusing `Envelope` with a stripped signature field, so a stray field
/// addition to one can't silently desync from the other without a compile error here too.
#[derive(Encode)]
struct SignablePart<'a> {
    protocol_version: &'a str,
    message_type: &'a str,
    message_id: MessageId,
    operation_id: OperationId,
    sequence_number: u64,
    sender_node_id: NodeId,
    timestamp: &'a str,
    payload: &'a [u8],
}

impl Envelope {
    pub fn signable_bytes(&self) -> Vec<u8> {
        SignablePart {
            protocol_version: &self.protocol_version,
            message_type: &self.message_type,
            message_id: self.message_id,
            operation_id: self.operation_id,
            sequence_number: self.sequence_number,
            sender_node_id: self.sender_node_id,
            timestamp: &self.timestamp,
            payload: &self.payload,
        }
        .encode()
    }

    /// Pure signature check (M3 T2): does `signature` verify against `signable_bytes()` under
    /// `public_key`? The caller supplies the key — this crate never manages key material
    /// (`04_architecture.md` §5, ADR-0011).
    pub fn verify_signature(&self, public_key: &[u8]) -> Result<bool, SignatureError> {
        verify_ed25519(public_key, &self.signable_bytes(), &self.signature)
    }
}

/// The top-level keys `message_envelope.schema.json` requires — used by the round-trip test
/// to assert no extra/missing field (T1 acceptance) without re-parsing the schema file's JSON
/// Schema structure by hand.
pub const ENVELOPE_FIELDS: &[&str] = &[
    "protocol_version",
    "message_type",
    "message_id",
    "operation_id",
    "sequence_number",
    "sender_node_id",
    "timestamp",
    "payload",
    "signature",
];

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};
    use medmesh_core::{MessageId, NodeId, OperationId};

    use super::*;

    fn signed_envelope(signing_key: &SigningKey) -> Envelope {
        let mut envelope = Envelope {
            protocol_version: "1.0.0".to_string(),
            message_type: "Heartbeat".to_string(),
            message_id: MessageId::new_v4(),
            operation_id: OperationId::new_v4(),
            sequence_number: 1,
            sender_node_id: NodeId::new_v4(),
            timestamp: "2026-07-03T00:00:00+00:00".to_string(),
            payload: vec![],
            signature: Vec::new(),
        };
        envelope.signature = signing_key
            .sign(&envelope.signable_bytes())
            .to_bytes()
            .to_vec();
        envelope
    }

    #[test]
    fn accepts_a_genuine_signature_and_rejects_a_tampered_envelope() {
        let signing_key = SigningKey::from_bytes(&[3u8; 32]);
        let public_key = signing_key.verifying_key().to_bytes();
        let envelope = signed_envelope(&signing_key);

        assert!(envelope.verify_signature(&public_key).unwrap());

        let mut tampered = envelope.clone();
        tampered.sequence_number += 1;
        assert!(!tampered.verify_signature(&public_key).unwrap());
    }

    #[test]
    fn rejects_a_signature_from_the_wrong_key() {
        let signing_key = SigningKey::from_bytes(&[3u8; 32]);
        let other_public_key = SigningKey::from_bytes(&[9u8; 32])
            .verifying_key()
            .to_bytes();
        let envelope = signed_envelope(&signing_key);

        assert!(!envelope.verify_signature(&other_public_key).unwrap());
    }
}
