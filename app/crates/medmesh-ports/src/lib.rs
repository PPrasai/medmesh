//! Async trait definitions — the hexagon's ports (04_architecture.md §4). `core` types in/out
//! only; `medmesh-application` depends on these traits, adapters implement them.

mod transport;

pub use transport::{TransportError, TransportEvent, TransportPort};
