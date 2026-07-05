//! Pure Ed25519 signature verification (ADR-0016: the SCALE-encoded bytes are what gets
//! signed). Deliberately independent of libp2p — `medmesh-transport` owns key *management*
//! (ADR-0011, the node identity keypair); this crate only checks whether a signature over
//! given bytes matches a given public key.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

#[derive(Debug, thiserror::Error)]
pub enum SignatureError {
    #[error("malformed public key")]
    MalformedPublicKey,
    #[error("malformed signature")]
    MalformedSignature,
    #[error("malformed secret key")]
    MalformedSecretKey,
}

/// Signs `message` with the given 32-byte Ed25519 secret key seed. Used for the Consumer's
/// Transfer Receipt (UC-2/UC-3, dual-signature non-repudiation) — the counterpart to
/// `verify_ed25519`, which is how the Custodian checks the receipt it comes back on.
pub fn sign_ed25519(secret_key: &[u8], message: &[u8]) -> Result<[u8; 64], SignatureError> {
    let secret_key: [u8; 32] = secret_key
        .try_into()
        .map_err(|_| SignatureError::MalformedSecretKey)?;
    let signing_key = SigningKey::from_bytes(&secret_key);
    Ok(signing_key.sign(message).to_bytes())
}

/// Decodes a lowercase-hex signature (the wire representation
/// `TransferReceipt.consumer_receipt_signature` uses) back into raw bytes for `verify_ed25519`.
/// An odd length or a non-hex character is `MalformedSignature`, never a panic -- no `hex`
/// crate dependency exists in this workspace, so this mirrors the manual encode already used by
/// `transfer_session.rs`'s tests.
pub fn decode_hex_signature(hex: &str) -> Result<Vec<u8>, SignatureError> {
    if !hex.len().is_multiple_of(2) {
        return Err(SignatureError::MalformedSignature);
    }
    hex.as_bytes()
        .chunks(2)
        .map(|chunk| {
            let hi = (chunk[0] as char)
                .to_digit(16)
                .ok_or(SignatureError::MalformedSignature)?;
            let lo = (chunk[1] as char)
                .to_digit(16)
                .ok_or(SignatureError::MalformedSignature)?;
            Ok(((hi << 4) | lo) as u8)
        })
        .collect()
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

    #[test]
    fn sign_ed25519_round_trips_with_verify_ed25519() {
        let secret = [9u8; 32];
        let public_key = SigningKey::from_bytes(&secret).verifying_key().to_bytes();
        let message = b"transfer receipt";

        let signature = sign_ed25519(&secret, message).expect("valid secret key signs");

        assert!(verify_ed25519(&public_key, message, &signature).unwrap());
        assert!(!verify_ed25519(&public_key, b"tampered", &signature).unwrap());
    }

    #[test]
    fn sign_ed25519_rejects_a_malformed_secret_key() {
        assert!(matches!(
            sign_ed25519(&[0u8; 4], b"msg"),
            Err(SignatureError::MalformedSecretKey)
        ));
    }

    #[test]
    fn decode_hex_signature_round_trips_a_real_signature() {
        let signing_key = SigningKey::from_bytes(&[11u8; 32]);
        let signature = signing_key.sign(b"receipt bytes").to_bytes();
        let hex: String = signature.iter().map(|b| format!("{b:02x}")).collect();

        let decoded = decode_hex_signature(&hex).expect("valid hex decodes");
        assert_eq!(decoded, signature.to_vec());
    }

    #[test]
    fn decode_hex_signature_rejects_odd_length_and_non_hex() {
        assert!(matches!(
            decode_hex_signature("abc"),
            Err(SignatureError::MalformedSignature)
        ));
        assert!(matches!(
            decode_hex_signature("zz"),
            Err(SignatureError::MalformedSignature)
        ));
    }
}
