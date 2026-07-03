//! Async trait definitions — the hexagon's ports (04_architecture.md §4). `core` types in/out
//! only; `medmesh-application` depends on these traits, adapters implement them.

mod idempotency;
mod membership;
mod peer_cache;
mod replay_guard;
mod transport;

pub use idempotency::{IdempotencyError, IdempotencyStorePort};
pub use membership::MembershipPort;
pub use peer_cache::{PeerCacheError, PeerCachePort, PeerCacheRow};
pub use replay_guard::{ReplayGuardError, ReplayGuardPort};
pub use transport::{TransportError, TransportEvent, TransportPort};
