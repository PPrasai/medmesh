//! Streaming DICOM transfer engine — spool, resume, integrity (implements `TransferPort`).
//! Milestone 6.

mod engine;
mod hash;
mod session;

pub use engine::StreamingTransfer;
pub use hash::sha256_hex_of_file;
pub use session::{accept_proposal, build_proposal, create_outbound_session, SessionError};
