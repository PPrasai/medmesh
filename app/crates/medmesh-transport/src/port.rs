//! `TransportPort` (`04_architecture.md` §4) backed by `node_loop::run_node` (M8 T1a, closes
//! ADR-0037). `Libp2pTransport` never touches the swarm directly — only `run_node` may drive
//! `&mut Swarm` — so `send`/`send_chunk` hand their payload to the running node loop over an
//! `OutboundCommand` channel and await its reply on a paired oneshot; `subscribe` just clones
//! the same broadcast sender `run_node` publishes `TransportEvent`s on.

use async_trait::async_trait;
use libp2p::PeerId;
use medmesh_core::NodeId;
use medmesh_ports::{TransportError, TransportEvent, TransportPort};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::node_loop::OutboundCommand;

/// A libp2p-backed `TransportPort`. Holds the local peer identity plus the two channels that
/// bridge to the running `run_node` event loop: outbound commands go out over `outbound`,
/// inbound events/lifecycle transitions come back on `events`.
pub struct Libp2pTransport {
    local_peer_id: PeerId,
    outbound: mpsc::UnboundedSender<OutboundCommand>,
    events: broadcast::Sender<TransportEvent>,
}

impl Libp2pTransport {
    pub fn new(
        local_peer_id: PeerId,
        outbound: mpsc::UnboundedSender<OutboundCommand>,
        events: broadcast::Sender<TransportEvent>,
    ) -> Self {
        Self {
            local_peer_id,
            outbound,
            events,
        }
    }

    pub fn local_peer_id(&self) -> PeerId {
        self.local_peer_id
    }

    async fn dispatch(
        &self,
        make_command: impl FnOnce(oneshot::Sender<Result<(), TransportError>>) -> OutboundCommand,
    ) -> Result<(), TransportError> {
        let (respond, reply) = oneshot::channel();
        self.outbound
            .send(make_command(respond))
            .map_err(|_| TransportError::Failure("node event loop is not running".to_string()))?;
        reply
            .await
            .map_err(|_| TransportError::Failure("node event loop dropped the reply".to_string()))?
    }
}

#[async_trait]
impl TransportPort for Libp2pTransport {
    async fn send(&self, peer: NodeId, payload: Vec<u8>) -> Result<(), TransportError> {
        self.dispatch(|respond| OutboundCommand::Send {
            target: peer,
            payload,
            respond,
        })
        .await
    }

    async fn send_chunk(&self, peer: NodeId, chunk: Vec<u8>) -> Result<(), TransportError> {
        self.dispatch(|respond| OutboundCommand::SendChunk {
            target: peer,
            payload: chunk,
            respond,
        })
        .await
    }

    async fn subscribe(&self) -> Result<broadcast::Receiver<TransportEvent>, TransportError> {
        Ok(self.events.subscribe())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_transport() -> (
        Libp2pTransport,
        mpsc::UnboundedReceiver<OutboundCommand>,
        broadcast::Sender<TransportEvent>,
    ) {
        let (outbound_tx, outbound_rx) = mpsc::unbounded_channel();
        let (events_tx, _) = broadcast::channel(16);
        let transport = Libp2pTransport::new(PeerId::random(), outbound_tx, events_tx.clone());
        (transport, outbound_rx, events_tx)
    }

    #[tokio::test]
    async fn send_reports_peer_not_connected_when_no_loop_answers_the_target() {
        let (transport, mut outbound_rx, _events_tx) = new_transport();
        let target = NodeId::new_v4();

        // Stand in for `run_node`: reply as it would for a target with no known peer mapping.
        let responder = tokio::spawn(async move {
            if let Some(OutboundCommand::Send {
                target, respond, ..
            }) = outbound_rx.recv().await
            {
                let _ = respond.send(Err(TransportError::PeerNotConnected(target)));
            }
        });

        let result = transport.send(target, vec![1, 2, 3]).await;
        assert!(matches!(result, Err(TransportError::PeerNotConnected(t)) if t == target));
        responder.await.expect("responder task completes");
    }

    #[tokio::test]
    async fn send_chunk_round_trips_success_through_the_channel() {
        let (transport, mut outbound_rx, _events_tx) = new_transport();
        let target = NodeId::new_v4();

        let responder = tokio::spawn(async move {
            if let Some(OutboundCommand::SendChunk { respond, .. }) = outbound_rx.recv().await {
                let _ = respond.send(Ok(()));
            }
        });

        let result = transport.send_chunk(target, vec![9, 9, 9]).await;
        assert!(result.is_ok());
        responder.await.expect("responder task completes");
    }

    #[tokio::test]
    async fn subscribe_observes_events_published_on_the_shared_sender() {
        let (transport, _outbound_rx, events_tx) = new_transport();
        let mut receiver = transport.subscribe().await.expect("subscribe succeeds");

        let node_id = NodeId::new_v4();
        events_tx
            .send(TransportEvent::PeerConnected(node_id))
            .expect("send event");

        let event = receiver.recv().await.expect("receive event");
        assert!(matches!(event, TransportEvent::PeerConnected(id) if id == node_id));
    }
}
