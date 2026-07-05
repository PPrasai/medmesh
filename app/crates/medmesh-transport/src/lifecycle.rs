//! Connection lifecycle + automatic reconnection (`02_peer-networking.md` T3). Drives one
//! peer connection through DISCONNECTED→CONNECTING→(HANDSHAKE)→READY→DISCONNECTED and back,
//! persisting each transition via `PeerCachePort` (`peers.connection_state`, `db_schema.sql`)
//! and emitting `TransportEvent`s. `HANDSHAKE`/`AUTHENTICATED` collapse into the
//! CONNECTING→READY boundary for now — `dial_and_handshake`/`accept_handshake` (T2) are atomic
//! and don't yet report that finer-grained progress.

use std::time::Duration;

use futures::StreamExt;
use libp2p::swarm::SwarmEvent;
use libp2p::{Multiaddr, PeerId, Swarm};
use medmesh_core::{ConnectionState, NodeId, OrganizationId};
use medmesh_ports::{MembershipPort, PeerCachePort, PeerCacheRow, TransportEvent};
use tokio::sync::{broadcast, Notify};

use crate::handshake::{accept_handshake, dial_and_handshake, LocalIdentity};
use crate::swarm::MedMeshBehaviour;

/// Delay between automatic reconnection attempts after a lost or failed connection.
pub const RECONNECT_BACKOFF: Duration = Duration::from_millis(200);

/// The collaborators a connection's lifecycle loop needs, bundled so `run_as_dialer`/
/// `run_as_listener` take one reference instead of five.
pub struct LifecycleContext<'a> {
    pub identity: &'a LocalIdentity,
    pub membership: &'a dyn MembershipPort,
    pub peer_cache: &'a dyn PeerCachePort,
    pub events: &'a broadcast::Sender<TransportEvent>,
    /// Lets a caller (an admin action, or a test) request that this side proactively drop the
    /// connection; otherwise never signalled.
    pub force_disconnect: &'a Notify,
}

struct KnownPeer {
    node_id: NodeId,
    organization_id: OrganizationId,
    public_key_hex: String,
}

/// Drives the dialer side of one peer connection forever: dial, handshake, READY, wait for
/// loss, reconnect. Runs until externally cancelled (e.g. the caller drops/aborts the task) —
/// a peer-side rejection or a dropped connection is not fatal, it just triggers a retry.
pub async fn run_as_dialer(
    swarm: &mut Swarm<MedMeshBehaviour>,
    peer: PeerId,
    addr: Multiaddr,
    ctx: &LifecycleContext<'_>,
) -> ! {
    let mut known: Option<KnownPeer> = None;

    loop {
        if let Some(k) = &known {
            persist(ctx.peer_cache, &peer, k, &addr, ConnectionState::Connecting).await;
        }

        match dial_and_handshake(swarm, peer, addr.clone(), ctx.identity, ctx.membership).await {
            Ok(message) => {
                let k = KnownPeer {
                    node_id: message.sender_node_id,
                    organization_id: message.payload.organization_id,
                    public_key_hex: to_hex(&message.payload.public_key),
                };
                persist(ctx.peer_cache, &peer, &k, &addr, ConnectionState::Ready).await;
                let _ = ctx.events.send(TransportEvent::PeerConnected(k.node_id));

                wait_for_disconnect(swarm, peer, ctx.force_disconnect).await;

                persist(
                    ctx.peer_cache,
                    &peer,
                    &k,
                    &addr,
                    ConnectionState::Disconnected,
                )
                .await;
                let _ = ctx.events.send(TransportEvent::PeerDisconnected(k.node_id));
                known = Some(k);
            }
            Err(_) => {
                if let Some(k) = &known {
                    persist(
                        ctx.peer_cache,
                        &peer,
                        k,
                        &addr,
                        ConnectionState::Disconnected,
                    )
                    .await;
                }
                tokio::time::sleep(RECONNECT_BACKOFF).await;
            }
        }
    }
}

/// Drives the listener side forever: accept the next inbound handshake, persist READY, wait
/// for loss, and go back to accepting (the peer that dials back in reconnects on its own via
/// `run_as_dialer`; this side just keeps accepting).
pub async fn run_as_listener(swarm: &mut Swarm<MedMeshBehaviour>, ctx: &LifecycleContext<'_>) -> ! {
    loop {
        match accept_handshake(swarm, ctx.identity, ctx.membership).await {
            Ok((peer, message)) => {
                let k = KnownPeer {
                    node_id: message.sender_node_id,
                    organization_id: message.payload.organization_id,
                    public_key_hex: to_hex(&message.payload.public_key),
                };
                // The dialer's advertised listen address isn't known on the accept side yet
                // (reconciling it with the observed connection address is T4's peer-discovery
                // job); an empty multiaddr is a valid, non-null placeholder here.
                let addr = Multiaddr::empty();
                persist(ctx.peer_cache, &peer, &k, &addr, ConnectionState::Ready).await;
                let _ = ctx.events.send(TransportEvent::PeerConnected(k.node_id));

                wait_for_disconnect(swarm, peer, ctx.force_disconnect).await;

                persist(
                    ctx.peer_cache,
                    &peer,
                    &k,
                    &addr,
                    ConnectionState::Disconnected,
                )
                .await;
                let _ = ctx.events.send(TransportEvent::PeerDisconnected(k.node_id));
            }
            Err(_) => {
                // Rejected inbound handshake; keep accepting the next inbound connection.
            }
        }
    }
}

async fn wait_for_disconnect(swarm: &mut Swarm<MedMeshBehaviour>, peer: PeerId, force: &Notify) {
    loop {
        tokio::select! {
            event = swarm.select_next_some() => {
                if let SwarmEvent::ConnectionClosed { peer_id, .. } = event {
                    if peer_id == peer {
                        return;
                    }
                }
            }
            () = force.notified() => {
                let _ = swarm.disconnect_peer_id(peer);
            }
        }
    }
}

async fn persist(
    peer_cache: &dyn PeerCachePort,
    peer: &PeerId,
    known: &KnownPeer,
    addr: &Multiaddr,
    state: ConnectionState,
) {
    let row = PeerCacheRow {
        peer_id: peer.to_string(),
        node_id: Some(known.node_id),
        organization_id: known.organization_id,
        public_key: known.public_key_hex.clone(),
        multiaddr: addr.to_string(),
        connection_state: state,
    };
    if let Err(e) = peer_cache.upsert_peer(row).await {
        tracing::error!(peer = %peer, error = %e, "failed to persist peer connection_state");
    }
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
