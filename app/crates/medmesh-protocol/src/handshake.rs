//! The Handshake wire message (M2 T2) and its pure accept/reject decision.
//! `HandshakePayload` matches `events.schema.json#/$defs/HandshakePayload` (ADR-0019);
//! `sender_node_id`/`protocol_version` live directly on `HandshakeMessage` rather than
//! duplicating what the eventual generic envelope (M3) will carry.

use medmesh_core::{NodeId, OrganizationId};
use parity_scale_codec::{Decode, Encode};

#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub struct HandshakePayload {
    pub organization_id: OrganizationId,
    /// Ed25519 public key, 32 bytes (the node identity key, ADR-0011).
    pub public_key: Vec<u8>,
    pub network_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub struct HandshakeMessage {
    pub sender_node_id: NodeId,
    pub protocol_version: String,
    pub timestamp: String,
    pub payload: HandshakePayload,
}

impl HandshakeMessage {
    /// The exact bytes that get signed (ADR-0016: SCALE encoding of everything but the
    /// signature itself — there is nothing to omit here since `signature` lives outside this
    /// struct, in `SignedHandshake`).
    pub fn signable_bytes(&self) -> Vec<u8> {
        self.encode()
    }
}

#[derive(Debug, Clone, Encode, Decode)]
pub struct SignedHandshake {
    pub message: HandshakeMessage,
    /// Ed25519 signature, 64 bytes.
    pub signature: Vec<u8>,
}

/// The wire response to a `SignedHandshake` request: either the responder's own signed
/// handshake (mutual auth in one round trip), or a rejection reason so the dialer can log why
/// before the connection is closed.
#[derive(Debug, Clone, Encode, Decode)]
pub enum HandshakeResponse {
    Accepted(SignedHandshake),
    Rejected(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HandshakeRejection {
    #[error("invalid_signature")]
    InvalidSignature,
    #[error("incompatible_major_version")]
    IncompatibleMajorVersion,
    #[error("network_id_mismatch")]
    NetworkIdMismatch,
    #[error("org_not_active_member")]
    OrgNotActiveMember,
}

impl HandshakeRejection {
    /// The canonical reason string used by the contract vectors (`04_architecture.md` §5a:
    /// "the `reason` strings are the canonical rejection codes — assert on them, don't invent
    /// new ones").
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InvalidSignature => "invalid_signature",
            Self::IncompatibleMajorVersion => "incompatible_major_version",
            Self::NetworkIdMismatch => "network_id_mismatch",
            Self::OrgNotActiveMember => "org_not_active_member",
        }
    }
}

/// Inputs to the handshake's pure accept/reject decision (`05_protocol_and_ledger.md` §2).
/// Signature verification and the membership lookup are IO/crypto the caller performs before
/// calling in; this function stays pure and directly testable against
/// `envelope_validation.vectors.json`.
pub struct HandshakeCheck<'a> {
    pub signature_valid: bool,
    pub remote_protocol_version: &'a str,
    pub local_protocol_version: &'a str,
    pub remote_network_id: &'a str,
    pub local_network_id: &'a str,
    pub org_membership_active: bool,
}

/// Order matches `05_protocol_and_ledger.md` §2: signature, then protocol version, then
/// network id, then ledger-derived membership.
pub fn validate_handshake(check: HandshakeCheck<'_>) -> Result<(), HandshakeRejection> {
    if !check.signature_valid {
        return Err(HandshakeRejection::InvalidSignature);
    }
    if major_version(check.remote_protocol_version) != major_version(check.local_protocol_version) {
        return Err(HandshakeRejection::IncompatibleMajorVersion);
    }
    if check.remote_network_id != check.local_network_id {
        return Err(HandshakeRejection::NetworkIdMismatch);
    }
    if !check.org_membership_active {
        return Err(HandshakeRejection::OrgNotActiveMember);
    }
    Ok(())
}

fn major_version(version: &str) -> &str {
    version.split('.').next().unwrap_or(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_check() -> HandshakeCheck<'static> {
        HandshakeCheck {
            signature_valid: true,
            remote_protocol_version: "1.0.0",
            local_protocol_version: "1.0.0",
            remote_network_id: "medmesh-test-network",
            local_network_id: "medmesh-test-network",
            org_membership_active: true,
        }
    }

    #[test]
    fn accepts_a_fully_valid_handshake() {
        assert!(validate_handshake(base_check()).is_ok());
    }

    #[test]
    fn rejects_invalid_signature_before_any_other_check() {
        let mut check = base_check();
        check.signature_valid = false;
        check.remote_network_id = "some-other-network"; // would also fail, but signature wins
        assert_eq!(
            validate_handshake(check).unwrap_err(),
            HandshakeRejection::InvalidSignature
        );
    }

    #[test]
    fn accepts_a_compatible_minor_version_bump() {
        let mut check = base_check();
        check.remote_protocol_version = "1.3.0";
        assert!(validate_handshake(check).is_ok());
    }
}
