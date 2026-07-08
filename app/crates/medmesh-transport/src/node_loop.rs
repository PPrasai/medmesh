//! Single-swarm, multi-peer connection manager (M2 T4: peer discovery). `run_as_dialer`/
//! `run_as_listener` (T2/T3) each assume *exclusive* ownership of one connection role, but a
//! real node must simultaneously listen for inbound peers and actively dial its configured
//! bootstrap peers on the *same* swarm — `&mut Swarm` can only be driven by one loop, so this
//! merges both roles into a single event-driven state machine keyed by `PeerId`.
//!
//! M8 T1a extends this into the generic envelope bridge behind `Libp2pTransport` (ADR-0037):
//! the control protocol now carries either a `Handshake` or an opaque application `Message`
//! (tagged by `ControlRequest`, since `04_architecture.md` §5 fixes control vs transfer at two
//! planes, not three), and `Libp2pTransport::send`/`send_chunk` hand their payload to this loop
//! over an `OutboundCommand` channel — only this loop may drive `&mut Swarm`.

use std::collections::HashMap;

use futures::StreamExt;
use libp2p::multiaddr::Protocol;
use libp2p::request_response::{self, OutboundRequestId, ResponseChannel};
use libp2p::swarm::SwarmEvent;
use libp2p::{Multiaddr, PeerId, Swarm};
use medmesh_core::{ConnectionState, NodeId, OrganizationId};
use medmesh_ports::{PeerCachePort, PeerCacheRow, TransportError, TransportEvent};
use medmesh_protocol::{validate_handshake, HandshakeResponse, SignedHandshake};
use parity_scale_codec::{Decode, Encode};
use tokio::sync::{mpsc, oneshot};

use crate::handshake::check_against;
use crate::lifecycle::LifecycleContext;
use crate::swarm::{MedMeshBehaviour, MedMeshBehaviourEvent};

/// Control-plane wire framing: tags every request so a listener can tell a handshake attempt
/// from an already-authenticated peer's application message without a second protocol id.
#[derive(Encode, Decode)]
enum ControlRequest {
    Handshake(Vec<u8>),
    Message(Vec<u8>),
}

#[derive(Encode, Decode)]
enum ControlResponse {
    Handshake(Vec<u8>),
    MessageAck,
}

/// A `Libp2pTransport::send`/`send_chunk` call, handed to `run_node` over a channel since only
/// this loop may drive `&mut Swarm`.
pub enum OutboundCommand {
    Send {
        target: NodeId,
        payload: Vec<u8>,
        respond: oneshot::Sender<Result<(), TransportError>>,
    },
    SendChunk {
        target: NodeId,
        payload: Vec<u8>,
        respond: oneshot::Sender<Result<(), TransportError>>,
    },
}

struct KnownPeer {
    node_id: NodeId,
    organization_id: OrganizationId,
    public_key_hex: String,
}

struct PeerEntry {
    known: Option<KnownPeer>,
    /// `Some(addr)` (without a `/p2p/` suffix) if this peer is one of our configured bootstrap
    /// targets — on disconnect or a failed dial, we redial it. Inbound-only peers are not
    /// redialed; the side that dialed in is responsible for reconnecting.
    bootstrap_addr: Option<Multiaddr>,
}

/// Drives one swarm forever: accepts inbound handshakes, actively dials + handshakes with
/// every `(PeerId, Multiaddr)` in `bootstrap`, automatically redials a bootstrap peer after a
/// lost or failed connection, and bridges `OutboundCommand`s from `Libp2pTransport` to real
/// wire sends. An empty `bootstrap` still listens — the "start cleanly in local-only mode with
/// no bootstrap peers" case from the plan is just this with `peers` never becoming non-empty.
pub async fn run_node(
    swarm: &mut Swarm<MedMeshBehaviour>,
    bootstrap: Vec<(PeerId, Multiaddr)>,
    ctx: &LifecycleContext<'_>,
    mut outbound: mpsc::UnboundedReceiver<OutboundCommand>,
) -> ! {
    let mut peers: HashMap<PeerId, PeerEntry> = HashMap::new();
    let mut node_index: HashMap<NodeId, PeerId> = HashMap::new();
    let mut pending_handshakes: HashMap<OutboundRequestId, PeerId> = HashMap::new();
    let mut pending_sends: HashMap<OutboundRequestId, oneshot::Sender<Result<(), TransportError>>> =
        HashMap::new();
    let mut pending_transfer_sends: HashMap<
        OutboundRequestId,
        oneshot::Sender<Result<(), TransportError>>,
    > = HashMap::new();

    for (peer_id, addr) in bootstrap {
        peers.insert(
            peer_id,
            PeerEntry {
                known: None,
                bootstrap_addr: Some(addr.clone()),
            },
        );
        let _ = swarm.dial(addr.with(Protocol::P2p(peer_id)));
    }

    loop {
        tokio::select! {
            event = swarm.select_next_some() => {
                match event {
                    SwarmEvent::ConnectionEstablished { peer_id, .. } => {
                        let is_bootstrap = peers
                            .get(&peer_id)
                            .is_some_and(|p| p.bootstrap_addr.is_some());
                        if is_bootstrap {
                            if let Ok(signed) = ctx.identity.sign() {
                                let request = ControlRequest::Handshake(signed.encode());
                                let request_id = swarm
                                    .behaviour_mut()
                                    .control
                                    .send_request(&peer_id, request.encode());
                                pending_handshakes.insert(request_id, peer_id);
                            }
                        }
                    }
                    SwarmEvent::ConnectionClosed { peer_id, .. } => {
                        redial_or_forget(swarm, &mut peers, &mut node_index, peer_id, ctx).await;
                    }
                    SwarmEvent::OutgoingConnectionError { peer_id: Some(peer_id), .. } => {
                        redial_or_forget(swarm, &mut peers, &mut node_index, peer_id, ctx).await;
                    }
                    SwarmEvent::Behaviour(MedMeshBehaviourEvent::Control(request_response::Event::Message { peer, message, .. })) => {
                        match message {
                            request_response::Message::Request { request, channel, .. } => {
                                handle_inbound_request(swarm, peer, request, channel, &mut peers, &mut node_index, ctx).await;
                            }
                            request_response::Message::Response { request_id, response } => {
                                if let Some(peer_id) = pending_handshakes.remove(&request_id) {
                                    handle_outbound_handshake_response(swarm, peer_id, response, &mut peers, &mut node_index, ctx).await;
                                } else if let Some(respond) = pending_sends.remove(&request_id) {
                                    let _ = respond.send(decode_message_ack(&response));
                                }
                            }
                        }
                    }
                    SwarmEvent::Behaviour(MedMeshBehaviourEvent::Control(request_response::Event::OutboundFailure { request_id, error, .. })) => {
                        if let Some(respond) = pending_sends.remove(&request_id) {
                            let _ = respond.send(Err(TransportError::Failure(error.to_string())));
                        }
                    }
                    SwarmEvent::Behaviour(MedMeshBehaviourEvent::Transfer(request_response::Event::Message { peer, message, .. })) => {
                        match message {
                            request_response::Message::Request { request, channel, .. } => {
                                if let Some(known) = peers.get(&peer).and_then(|p| p.known.as_ref()) {
                                    let _ = ctx.events.send(TransportEvent::InboundChunk { from: known.node_id, payload: request });
                                }
                                let _ = swarm.behaviour_mut().transfer.send_response(channel, Vec::new());
                            }
                            request_response::Message::Response { request_id, .. } => {
                                if let Some(respond) = pending_transfer_sends.remove(&request_id) {
                                    let _ = respond.send(Ok(()));
                                }
                            }
                        }
                    }
                    SwarmEvent::Behaviour(MedMeshBehaviourEvent::Transfer(request_response::Event::OutboundFailure { request_id, error, .. })) => {
                        if let Some(respond) = pending_transfer_sends.remove(&request_id) {
                            let _ = respond.send(Err(TransportError::Failure(error.to_string())));
                        }
                    }
                    _ => {}
                }
            }
            Some(cmd) = outbound.recv() => {
                match cmd {
                    OutboundCommand::Send { target, payload, respond } => {
                        match node_index.get(&target) {
                            Some(&peer_id) => {
                                let request = ControlRequest::Message(payload).encode();
                                let request_id = swarm.behaviour_mut().control.send_request(&peer_id, request);
                                pending_sends.insert(request_id, respond);
                            }
                            None => {
                                let _ = respond.send(Err(TransportError::PeerNotConnected(target)));
                            }
                        }
                    }
                    OutboundCommand::SendChunk { target, payload, respond } => {
                        match node_index.get(&target) {
                            Some(&peer_id) => {
                                let request_id = swarm.behaviour_mut().transfer.send_request(&peer_id, payload);
                                pending_transfer_sends.insert(request_id, respond);
                            }
                            None => {
                                let _ = respond.send(Err(TransportError::PeerNotConnected(target)));
                            }
                        }
                    }
                }
            }
            () = ctx.force_disconnect.notified() => {
                for peer_id in peers.keys().copied().collect::<Vec<_>>() {
                    let _ = swarm.disconnect_peer_id(peer_id);
                }
            }
        }
    }
}

fn decode_message_ack(response: &[u8]) -> Result<(), TransportError> {
    match ControlResponse::decode(&mut &response[..]) {
        Ok(ControlResponse::MessageAck) => Ok(()),
        _ => Err(TransportError::Failure(
            "peer sent an unexpected response to an application message".to_string(),
        )),
    }
}

/// On connection loss (or a failed initial dial), redial a bootstrap target; a peer we merely
/// accepted an inbound connection from is just forgotten (it dials back in on its own).
async fn redial_or_forget(
    swarm: &mut Swarm<MedMeshBehaviour>,
    peers: &mut HashMap<PeerId, PeerEntry>,
    node_index: &mut HashMap<NodeId, PeerId>,
    peer_id: PeerId,
    ctx: &LifecycleContext<'_>,
) {
    let Some(entry) = peers.get_mut(&peer_id) else {
        return;
    };
    if let Some(known) = entry.known.take() {
        node_index.remove(&known.node_id);
        persist(
            ctx.peer_cache,
            &peer_id,
            &known,
            ConnectionState::Disconnected,
        )
        .await;
        let _ = ctx
            .events
            .send(TransportEvent::PeerDisconnected(known.node_id));
    }
    if let Some(addr) = entry.bootstrap_addr.clone() {
        let _ = swarm.dial(addr.with(Protocol::P2p(peer_id)));
    }
}

async fn handle_inbound_request(
    swarm: &mut Swarm<MedMeshBehaviour>,
    peer: PeerId,
    request: Vec<u8>,
    channel: ResponseChannel<Vec<u8>>,
    peers: &mut HashMap<PeerId, PeerEntry>,
    node_index: &mut HashMap<NodeId, PeerId>,
    ctx: &LifecycleContext<'_>,
) {
    let Ok(control_request) = ControlRequest::decode(&mut &request[..]) else {
        return;
    };

    match control_request {
        ControlRequest::Handshake(bytes) => {
            let Ok(signed) = SignedHandshake::decode(&mut &bytes[..]) else {
                return;
            };

            let mut check = check_against(&signed, ctx.identity);
            check.org_membership_active = ctx
                .membership
                .is_active_member(signed.message.payload.organization_id)
                .await;

            match validate_handshake(check) {
                Ok(()) => {
                    let Ok(our_signed) = ctx.identity.sign() else {
                        return;
                    };
                    let response = ControlResponse::Handshake(
                        HandshakeResponse::Accepted(our_signed).encode(),
                    );
                    if swarm
                        .behaviour_mut()
                        .control
                        .send_response(channel, response.encode())
                        .is_err()
                    {
                        return;
                    }
                    mark_ready(peers, node_index, peer, &signed, ctx).await;
                }
                Err(rejection) => {
                    let response = ControlResponse::Handshake(
                        HandshakeResponse::Rejected(rejection.as_str().to_string()).encode(),
                    );
                    let _ = swarm
                        .behaviour_mut()
                        .control
                        .send_response(channel, response.encode());
                    // A rejection alone leaves the underlying connection open with nothing to
                    // ever retry it (found via M8 T3a's real Docker startup-timing race: a
                    // rejection caused by transient state -- e.g. `org_membership_active` not
                    // yet visible because the checking side's own ledger connection hasn't
                    // finished establishing -- would otherwise strand the peer at `peers: 0`
                    // forever). Closing it here reuses the already-tested `ConnectionClosed` ->
                    // `redial_or_forget` path so a transient rejection self-heals.
                    let _ = swarm.disconnect_peer_id(peer);
                }
            }
        }
        ControlRequest::Message(payload) => {
            // A message from a peer we haven't completed a handshake with is a protocol
            // violation; drop it and the connection's own liveness plumbing handles the rest.
            let Some(known) = peers.get(&peer).and_then(|p| p.known.as_ref()) else {
                return;
            };
            let _ = ctx.events.send(TransportEvent::Inbound {
                from: known.node_id,
                payload,
            });
            let _ = swarm
                .behaviour_mut()
                .control
                .send_response(channel, ControlResponse::MessageAck.encode());
        }
    }
}

async fn handle_outbound_handshake_response(
    swarm: &mut Swarm<MedMeshBehaviour>,
    peer_id: PeerId,
    response: Vec<u8>,
    peers: &mut HashMap<PeerId, PeerEntry>,
    node_index: &mut HashMap<NodeId, PeerId>,
    ctx: &LifecycleContext<'_>,
) {
    let Ok(ControlResponse::Handshake(bytes)) = ControlResponse::decode(&mut &response[..]) else {
        let _ = swarm.disconnect_peer_id(peer_id);
        return;
    };
    let Ok(HandshakeResponse::Accepted(signed)) = HandshakeResponse::decode(&mut &bytes[..]) else {
        // Covers both a malformed response and an explicit `Rejected` -- either way the peer
        // considers the handshake failed, so this side must not leave the connection open with
        // no path back to `redial_or_forget` (mirrors the fix in `handle_inbound_request`'s
        // rejection branch).
        let _ = swarm.disconnect_peer_id(peer_id);
        return;
    };

    let mut check = check_against(&signed, ctx.identity);
    check.org_membership_active = ctx
        .membership
        .is_active_member(signed.message.payload.organization_id)
        .await;

    if validate_handshake(check).is_ok() {
        mark_ready(peers, node_index, peer_id, &signed, ctx).await;
    } else {
        let _ = swarm.disconnect_peer_id(peer_id);
    }
}

async fn mark_ready(
    peers: &mut HashMap<PeerId, PeerEntry>,
    node_index: &mut HashMap<NodeId, PeerId>,
    peer_id: PeerId,
    signed: &SignedHandshake,
    ctx: &LifecycleContext<'_>,
) {
    let known = KnownPeer {
        node_id: signed.message.sender_node_id,
        organization_id: signed.message.payload.organization_id,
        public_key_hex: to_hex(&signed.message.payload.public_key),
    };
    persist(ctx.peer_cache, &peer_id, &known, ConnectionState::Ready).await;
    let _ = ctx
        .events
        .send(TransportEvent::PeerConnected(known.node_id));

    node_index.insert(known.node_id, peer_id);
    peers
        .entry(peer_id)
        .or_insert(PeerEntry {
            known: None,
            bootstrap_addr: None,
        })
        .known = Some(known);
}

async fn persist(
    peer_cache: &dyn PeerCachePort,
    peer: &PeerId,
    known: &KnownPeer,
    state: ConnectionState,
) {
    let row = PeerCacheRow {
        peer_id: peer.to_string(),
        node_id: Some(known.node_id),
        organization_id: known.organization_id,
        public_key: known.public_key_hex.clone(),
        multiaddr: String::new(),
        connection_state: state,
    };
    if let Err(e) = peer_cache.upsert_peer(row).await {
        tracing::error!(peer = %peer, error = %e, "failed to persist peer connection_state");
    }
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
