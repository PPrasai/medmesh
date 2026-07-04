//! Single-swarm, multi-peer connection manager (M2 T4: peer discovery). `run_as_dialer`/
//! `run_as_listener` (T2/T3) each assume *exclusive* ownership of one connection role, but a
//! real node must simultaneously listen for inbound peers and actively dial its configured
//! bootstrap peers on the *same* swarm — `&mut Swarm` can only be driven by one loop, so this
//! merges both roles into a single event-driven state machine keyed by `PeerId`.

use std::collections::HashMap;

use futures::StreamExt;
use libp2p::multiaddr::Protocol;
use libp2p::request_response::{self, OutboundRequestId, ResponseChannel};
use libp2p::swarm::SwarmEvent;
use libp2p::{Multiaddr, PeerId, Swarm};
use medmesh_core::{ConnectionState, NodeId, OrganizationId};
use medmesh_ports::{PeerCachePort, PeerCacheRow, TransportEvent};
use medmesh_protocol::{validate_handshake, HandshakeResponse, SignedHandshake};
use parity_scale_codec::{Decode, Encode};

use crate::handshake::check_against;
use crate::lifecycle::LifecycleContext;
use crate::swarm::{MedMeshBehaviour, MedMeshBehaviourEvent};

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
/// every `(PeerId, Multiaddr)` in `bootstrap`, and automatically redials a bootstrap peer after
/// a lost or failed connection. An empty `bootstrap` still listens — the "start cleanly in
/// local-only mode with no bootstrap peers" case from the plan is just this with `peers` never
/// becoming non-empty.
pub async fn run_node(
    swarm: &mut Swarm<MedMeshBehaviour>,
    bootstrap: Vec<(PeerId, Multiaddr)>,
    ctx: &LifecycleContext<'_>,
) -> ! {
    let mut peers: HashMap<PeerId, PeerEntry> = HashMap::new();
    let mut pending_outbound: HashMap<OutboundRequestId, PeerId> = HashMap::new();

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
                                let request_id = swarm
                                    .behaviour_mut()
                                    .control
                                    .send_request(&peer_id, signed.encode());
                                pending_outbound.insert(request_id, peer_id);
                            }
                        }
                    }
                    SwarmEvent::ConnectionClosed { peer_id, .. } => {
                        redial_or_forget(swarm, &mut peers, peer_id, ctx).await;
                    }
                    SwarmEvent::OutgoingConnectionError { peer_id: Some(peer_id), .. } => {
                        redial_or_forget(swarm, &mut peers, peer_id, ctx).await;
                    }
                    SwarmEvent::Behaviour(MedMeshBehaviourEvent::Control(request_response::Event::Message { peer, message, .. })) => {
                        match message {
                            request_response::Message::Request { request, channel, .. } => {
                                handle_inbound_request(swarm, peer, request, channel, &mut peers, ctx).await;
                            }
                            request_response::Message::Response { request_id, response } => {
                                if let Some(peer_id) = pending_outbound.remove(&request_id) {
                                    handle_outbound_response(peer_id, response, &mut peers, ctx).await;
                                }
                            }
                        }
                    }
                    _ => {}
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

/// On connection loss (or a failed initial dial), redial a bootstrap target; a peer we merely
/// accepted an inbound connection from is just forgotten (it dials back in on its own).
async fn redial_or_forget(
    swarm: &mut Swarm<MedMeshBehaviour>,
    peers: &mut HashMap<PeerId, PeerEntry>,
    peer_id: PeerId,
    ctx: &LifecycleContext<'_>,
) {
    let Some(entry) = peers.get_mut(&peer_id) else {
        return;
    };
    if let Some(known) = entry.known.take() {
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
    ctx: &LifecycleContext<'_>,
) {
    let Ok(signed) = SignedHandshake::decode(&mut &request[..]) else {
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
            let response = HandshakeResponse::Accepted(our_signed);
            if swarm
                .behaviour_mut()
                .control
                .send_response(channel, response.encode())
                .is_err()
            {
                return;
            }
            mark_ready(peers, peer, &signed, ctx).await;
        }
        Err(rejection) => {
            let response = HandshakeResponse::Rejected(rejection.as_str().to_string());
            let _ = swarm
                .behaviour_mut()
                .control
                .send_response(channel, response.encode());
        }
    }
}

async fn handle_outbound_response(
    peer_id: PeerId,
    response: Vec<u8>,
    peers: &mut HashMap<PeerId, PeerEntry>,
    ctx: &LifecycleContext<'_>,
) {
    let Ok(HandshakeResponse::Accepted(signed)) = HandshakeResponse::decode(&mut &response[..])
    else {
        return;
    };

    let mut check = check_against(&signed, ctx.identity);
    check.org_membership_active = ctx
        .membership
        .is_active_member(signed.message.payload.organization_id)
        .await;

    if validate_handshake(check).is_ok() {
        mark_ready(peers, peer_id, &signed, ctx).await;
    }
}

async fn mark_ready(
    peers: &mut HashMap<PeerId, PeerEntry>,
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
