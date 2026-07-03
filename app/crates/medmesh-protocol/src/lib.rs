//! Envelope, serde, signature verification, and replay/idempotency pure checks (ADR-0004).
//! Pure, no IO — state lives in `medmesh-storage` behind ports.
//!
//! Scoped to M2 T2 for now: `handshake` defines the concrete Handshake wire message and its
//! pure validation. The full generic multi-message-type envelope (replay/idempotency,
//! `message_envelope.schema.json`) is M3's job.

mod handshake;
mod signature;

pub use handshake::{
    validate_handshake, HandshakeCheck, HandshakeMessage, HandshakePayload, HandshakeRejection,
    HandshakeResponse, SignedHandshake,
};
pub use signature::{verify_ed25519, SignatureError};
