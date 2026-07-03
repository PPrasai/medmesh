//! Async trait definitions — the hexagon's ports (04_architecture.md §4). `core` types in/out
//! only; `medmesh-application` depends on these traits, adapters implement them.

mod membership;
mod peer_cache;
mod transport;

pub use membership::MembershipPort;
pub use peer_cache::{PeerCacheError, PeerCachePort, PeerCacheRow};
pub use transport::{TransportError, TransportEvent, TransportPort};
