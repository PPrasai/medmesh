//! Pure Ed25519 signature verification (ADR-0016: the SCALE-encoded bytes are what gets
//! signed). Deliberately independent of libp2p — `medmesh-transport` owns key *management*
//! (ADR-0011, the node identity keypair); this crate only checks whether a signature over
//! given bytes matches a given public key.

use ed25519_dalek::{Signature, Verifier, VerifyingKey};

#[derive(Debug, thiserror::Error)]
pub enum SignatureError {
    #[error("malformed public key")]
    MalformedPublicKey,
    #[error("malformed signature")]
    MalformedSignature,
}

/// `Ok(true)`/`Ok(false)` for well-formed inputs; `Err` only when the key or signature bytes
/// themselves are malformed (wrong length / invalid encoding) — itself a rejection case, never
/// a panic.
pub fn verify_ed25519(
    public_key: &[u8],
    message: &[u8],
    signature: &[u8],
) -> Result<bool, SignatureError> {
    let public_key: [u8; 32] = public_key
        .try_into()
        .map_err(|_| SignatureError::MalformedPublicKey)?;
    let signature: [u8; 64] = signature
        .try_into()
        .map_err(|_| SignatureError::MalformedSignature)?;
    let verifying_key =
        VerifyingKey::from_bytes(&public_key).map_err(|_| SignatureError::MalformedPublicKey)?;
    let signature = Signature::from_bytes(&signature);
    Ok(verifying_key.verify(message, &signature).is_ok())
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};

    use super::*;

    #[test]
    fn accepts_a_genuine_signature_and_rejects_a_tampered_message() {
        let signing_key = SigningKey::from_bytes(&[7u8; 32]);
        let public_key = signing_key.verifying_key().to_bytes();
        let message = b"medmesh handshake";
        let signature = signing_key.sign(message).to_bytes();

        assert!(verify_ed25519(&public_key, message, &signature).unwrap());
        assert!(!verify_ed25519(&public_key, b"tampered", &signature).unwrap());
    }

    #[test]
    fn malformed_key_or_signature_is_a_rejection_not_a_panic() {
        assert!(verify_ed25519(&[0u8; 4], b"msg", &[0u8; 64]).is_err());
        assert!(verify_ed25519(&[0u8; 32], b"msg", &[0u8; 4]).is_err());
    }
}
