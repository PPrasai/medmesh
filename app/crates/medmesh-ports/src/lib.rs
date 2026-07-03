//! Async trait definitions — the hexagon's ports (04_architecture.md §4). `core` types in/out
//! only; `medmesh-application` depends on these traits, adapters implement them.

mod membership;
mod transport;

pub use membership::MembershipPort;
pub use transport::{TransportError, TransportEvent, TransportPort};
