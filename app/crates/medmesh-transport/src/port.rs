//! `TransportPort` skeleton (`04_architecture.md` §4). The swarm's event loop — the actor
//! that actually drives sends/receives and turns connection lifecycle transitions into
//! `TransportEvent`s — is wired up starting M2 T2 (handshake) and T3 (lifecycle state
//! machine). Until then this adapter exists and is constructible, but its port methods are
//! honest about not yet doing anything (`04_architecture.md` §4, plan `02_peer-networking.md`
//! T1: "Expose a `TransportPort` impl skeleton").

use async_trait::async_trait;
use libp2p::PeerId;
use medmesh_core::NodeId;
use medmesh_ports::{TransportError, TransportEvent, TransportPort};
use tokio::sync::broadcast;

/// A libp2p-backed `TransportPort`. Holds the local peer identity; sending and subscribing
/// are filled in once the swarm event loop exists (M2 T2+).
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
            "Libp2pTransport::send lands in 02_peer-networking.md T2",
        ))
    }

    async fn subscribe(&self) -> Result<broadcast::Receiver<TransportEvent>, TransportError> {
        Err(TransportError::NotYetImplemented(
            "Libp2pTransport::subscribe lands in 02_peer-networking.md T2",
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

        let subscribe_result = transport.subscribe().await;
        assert!(matches!(
            subscribe_result,
            Err(TransportError::NotYetImplemented(_))
        ));
    }
}
