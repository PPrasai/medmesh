//! libp2p control plane + transfer-stream multiplexing (implements `TransportPort`).
//! Milestone 2.

mod codec;
mod error;
mod handshake;
mod lifecycle;
mod node_loop;
mod port;
mod swarm;

pub use codec::{ControlCodec, CONTROL_PROTOCOL, TRANSFER_PROTOCOL};
pub use error::Error;
pub use handshake::{accept_handshake, dial_and_handshake, HandshakeError, LocalIdentity};
pub use lifecycle::{run_as_dialer, run_as_listener, LifecycleContext, RECONNECT_BACKOFF};
pub use node_loop::{run_node, OutboundCommand};
pub use port::Libp2pTransport;
pub use swarm::{build_swarm, MedMeshBehaviour, MedMeshBehaviourEvent};

// Re-exported so callers (node composition root, tests) don't need a direct libp2p
// dependency just to construct a node identity or listen address.
pub use libp2p::identity::Keypair;
pub use libp2p::{Multiaddr, PeerId};
