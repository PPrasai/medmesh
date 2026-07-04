//! `TransportPort` skeleton (`04_architecture.md` §4). T2 (handshake) and T3 (connection
//! lifecycle + reconnection, see `lifecycle.rs`) built the swarm-driving event loop, but its
//! `send`/`subscribe` here still return `NotYetImplemented`: sending an arbitrary payload to a
//! `READY` peer needs a generic wire message to send, and that's M3's generic envelope
//! (`medmesh-protocol` currently only defines the Handshake message). Wiring `Libp2pTransport`
//! to `lifecycle::{run_as_dialer, run_as_listener}` as a background task belongs with that
//! work (`04_architecture.md` §4, plan `02_peer-networking.md` T1: "Expose a `TransportPort`
//! impl skeleton").

use async_trait::async_trait;
use libp2p::PeerId;
use medmesh_core::NodeId;
use medmesh_ports::{TransportError, TransportEvent, TransportPort};
use tokio::sync::broadcast;

/// A libp2p-backed `TransportPort`. Holds the local peer identity; sending and subscribing
/// are filled in once there's a generic message to send (M3+).
pub struct Libp2pTransport {
    local_peer_id: PeerId,
}

impl Libp2pTransport {
    pub fn new(local_peer_id: PeerId) -> Self {
        Self { local_peer_id }
    }

    pub fn local_peer_id(&self) -> PeerId {
        self.local_peer_id
    }
}

#[async_trait]
impl TransportPort for Libp2pTransport {
    async fn send(&self, _peer: NodeId, _payload: Vec<u8>) -> Result<(), TransportError> {
        Err(TransportError::NotYetImplemented(
            "Libp2pTransport::send needs run_node's generic envelope dispatch (deferred to M8 T1, ADR-0037)",
        ))
    }

    async fn send_chunk(&self, _peer: NodeId, _chunk: Vec<u8>) -> Result<(), TransportError> {
        Err(TransportError::NotYetImplemented(
            "Libp2pTransport::send_chunk needs run_node's generic envelope dispatch (deferred to M8 T1, ADR-0037)",
        ))
    }

    async fn subscribe(&self) -> Result<broadcast::Receiver<TransportEvent>, TransportError> {
        Err(TransportError::NotYetImplemented(
            "Libp2pTransport::subscribe needs run_node's generic envelope dispatch (deferred to M8 T1, ADR-0037)",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn skeleton_reports_not_yet_implemented_rather_than_silently_succeeding() {
        let transport = Libp2pTransport::new(PeerId::random());

        let send_result = transport.send(NodeId::new_v4(), vec![1, 2, 3]).await;
        assert!(matches!(
            send_result,
            Err(TransportError::NotYetImplemented(_))
        ));

        let send_chunk_result = transport.send_chunk(NodeId::new_v4(), vec![1, 2, 3]).await;
        assert!(matches!(
            send_chunk_result,
            Err(TransportError::NotYetImplemented(_))
        ));

        let subscribe_result = transport.subscribe().await;
        assert!(matches!(
            subscribe_result,
            Err(TransportError::NotYetImplemented(_))
        ));
    }
}
