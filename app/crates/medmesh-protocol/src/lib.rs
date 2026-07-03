//! Envelope, serde, signature verification, and replay/idempotency pure checks (ADR-0004).
//! Pure, no IO — state lives in `medmesh-storage` behind ports.

mod envelope;
mod event_payloads;
mod handshake;
mod message_type;
mod replay;
mod signature;
mod version;

pub use envelope::{Envelope, ENVELOPE_FIELDS};
pub use event_payloads::{LedgerEventBase, OnLedgerEventPayload};
pub use handshake::{
    validate_handshake, HandshakeCheck, HandshakeMessage, HandshakePayload, HandshakeRejection,
    HandshakeResponse, SignedHandshake,
};
pub use message_type::{is_known_message_type, KNOWN_MESSAGE_TYPES};
pub use replay::{check_replay, ReplayCheck, ReplayRejection};
pub use signature::{verify_ed25519, SignatureError};
pub use version::is_major_compatible;
