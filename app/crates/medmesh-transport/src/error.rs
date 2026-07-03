//! Adapter-local errors (construction/listen failures). Distinct from
//! `medmesh_ports::TransportError`, which is the port-facing error surface this adapter maps
//! into once its send/subscribe methods are wired up (M2 T2+).

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to build the libp2p swarm: {0}")]
    Build(String),
    #[error("failed to listen on {0}: {1}")]
    Listen(libp2p::Multiaddr, String),
}
