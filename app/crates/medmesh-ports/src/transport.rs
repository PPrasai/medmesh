//! `TransportPort` (04_architecture.md §4): send a protocol message to a peer; subscribe to
//! inbound messages + peer lifecycle. `core` types in/out only — the envelope's on-wire byte
//! representation is owned by `medmesh-protocol` (M3); this port only moves opaque payload
//! bytes between the application and whichever transport adapter implements it.

use async_trait::async_trait;
use medmesh_core::NodeId;
use tokio::sync::broadcast;

/// An inbound message or a peer lifecycle transition surfaced by the transport adapter.
#[derive(Debug, Clone)]
pub enum TransportEvent {
    /// A message payload arrived from `from` on the control protocol.
    Inbound { from: NodeId, payload: Vec<u8> },
    /// A transfer-plane chunk arrived from `from` on `/medmesh/transfer/1.0.0` (M6) -- kept
    /// distinct from `Inbound` so a subscriber can tell the two planes apart without inspecting
    /// payload bytes (`04_architecture.md` §5: QoS isolation between the two protocols).
    InboundChunk { from: NodeId, payload: Vec<u8> },
    /// `peer` reached `READY` (05_protocol_and_ledger.md §2).
    PeerConnected(NodeId),
    /// `peer` dropped out of `READY` (connection lost or deliberately closed).
    PeerDisconnected(NodeId),
}

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("peer {0} is not connected")]
    PeerNotConnected(NodeId),
    #[error("transport capability not yet implemented: {0}")]
    NotYetImplemented(&'static str),
    #[error("transport failure: {0}")]
    Failure(String),
}

#[async_trait]
pub trait TransportPort: Send + Sync {
    /// Send a message payload to `peer` over the control protocol
    /// (`/medmesh/protocol/1.0.0`). Fails if `peer` is not currently `READY`.
    async fn send(&self, peer: NodeId, payload: Vec<u8>) -> Result<(), TransportError>;

    /// Send one chunk to `peer` over the dedicated transfer protocol
    /// (`/medmesh/transfer/1.0.0`, M6) -- never the control protocol, so a large transfer can
    /// never starve control-plane traffic (`04_architecture.md` §5). Fails if `peer` is not
    /// currently `READY`.
    async fn send_chunk(&self, peer: NodeId, chunk: Vec<u8>) -> Result<(), TransportError>;

    /// Subscribe to inbound messages and peer lifecycle transitions. Each call yields an
    /// independent receiver (broadcast semantics: every subscriber sees every event).
    async fn subscribe(&self) -> Result<broadcast::Receiver<TransportEvent>, TransportError>;
}
