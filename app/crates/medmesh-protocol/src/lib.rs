//! Envelope, serde, signature verification, and replay/idempotency pure checks (ADR-0004).
//! Pure, no IO — state lives in `medmesh-storage` behind ports.

mod envelope;
mod handshake;
mod merge_session;
mod message_type;
mod replay;
mod signature;
mod transfer_session;
mod version;

// Lives in `core`, not here: both `ports` (`LedgerPort::submit`) and `protocol` (envelope
// payload encoding) need it, and `core` is the only crate both may depend on.
pub use medmesh_core::{LedgerEventBase, OnLedgerEventPayload};

pub use envelope::{Envelope, ENVELOPE_FIELDS};
pub use handshake::{
    validate_handshake, HandshakeCheck, HandshakeMessage, HandshakePayload, HandshakeRejection,
    HandshakeResponse, SignedHandshake,
};
pub use merge_session::{AcceptMergePayload, RejectMergePayload, RequestMergePayload};
pub use message_type::{is_known_message_type, KNOWN_MESSAGE_TYPES};
pub use replay::{check_replay, ReplayCheck, ReplayRejection};
pub use signature::{decode_hex, sign_ed25519, verify_ed25519, SignatureError};
pub use transfer_session::{
    negotiate_chunk_size, TransferReceipt, TransferSessionAccept, TransferSessionProposal,
    TRANSFER_PROTOCOL_ID,
};
pub use version::is_major_compatible;
