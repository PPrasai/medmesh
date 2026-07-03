//! T3 acceptance (`02_peer-networking.md`): "kill a connection mid-session and assert
//! automatic reconnection returns both peers to READY; `peers.connection_state` reflects
//! transitions (state-transition assertion, exact values)."

use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use libp2p::identity::Keypair;
use libp2p::swarm::SwarmEvent;
use libp2p::{Multiaddr, PeerId};
use medmesh_core::{ConnectionState, NodeId, OrganizationId};
use medmesh_ports::{MembershipPort, PeerCachePort, TransportEvent};
use medmesh_storage::{init_db, SqlitePeerCache};
use medmesh_transport::{
    build_swarm, run_as_dialer, run_as_listener, LifecycleContext, LocalIdentity,
};
use tokio::sync::{broadcast, Notify};

struct AlwaysActiveMembership;

#[async_trait]
impl MembershipPort for AlwaysActiveMembership {
    async fn is_active_member(&self, _org: OrganizationId) -> bool {
        true
    }
}

fn identity() -> LocalIdentity {
    LocalIdentity {
        node_id: NodeId::new_v4(),
        organization_id: OrganizationId::new_v4(),
        network_id: "medmesh-test-network".to_string(),
        keypair: Keypair::generate_ed25519(),
    }
}

fn temp_db_path(name: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    let unique = format!(
        "medmesh_test_{name}_{}_{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock before epoch")
            .as_nanos()
    );
    path.push(unique);
    path
}

/// The next event on `rx`, skipping over any `Lagged` gaps (this test's channels are large
/// enough relative to event volume that a lag would indicate a real bug, not expected loss).
async fn next_event(rx: &mut broadcast::Receiver<TransportEvent>) -> TransportEvent {
    loop {
        match rx.recv().await {
            Ok(event) => return event,
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => {
                panic!("event channel closed unexpectedly")
            }
        }
    }
}

#[tokio::test]
async fn killed_connection_automatically_reconnects_both_peers_to_ready() {
    tokio::time::timeout(Duration::from_secs(10), run_test())
        .await
        .expect("test did not complete within its timeout");
}

async fn run_test() {
    let unbound: Multiaddr = "/ip4/127.0.0.1/tcp/0".parse().unwrap();
    let identity_a = identity();
    let identity_b = identity();
    let peer_id_a = PeerId::from(identity_a.keypair.public());
    let peer_id_b = PeerId::from(identity_b.keypair.public());
    let peer_id_a_str = peer_id_a.to_string();
    let peer_id_b_str = peer_id_b.to_string();

    let mut swarm_a = build_swarm(identity_a.keypair.clone(), std::slice::from_ref(&unbound))
        .expect("swarm a builds");
    let mut swarm_b = build_swarm(identity_b.keypair.clone(), &[unbound]).expect("swarm b builds");

    let addr_a = loop {
        if let SwarmEvent::NewListenAddr { address, .. } = swarm_a.select_next_some().await {
            break address;
        }
    };

    let cache_a = SqlitePeerCache::new(
        init_db(temp_db_path("t3_reconnect_a").to_str().unwrap())
            .await
            .expect("init_db a"),
    );
    let cache_b = SqlitePeerCache::new(
        init_db(temp_db_path("t3_reconnect_b").to_str().unwrap())
            .await
            .expect("init_db b"),
    );

    let membership = AlwaysActiveMembership;
    let (events_a, mut events_a_rx) = broadcast::channel(16);
    let (events_b, mut events_b_rx) = broadcast::channel(16);
    let kill_a = Notify::new();
    let kill_b = Notify::new(); // never triggered; run_as_dialer requires the context field

    let ctx_a = LifecycleContext {
        identity: &identity_a,
        membership: &membership,
        peer_cache: &cache_a,
        events: &events_a,
        force_disconnect: &kill_a,
    };
    let ctx_b = LifecycleContext {
        identity: &identity_b,
        membership: &membership,
        peer_cache: &cache_b,
        events: &events_b,
        force_disconnect: &kill_b,
    };

    let listener = run_as_listener(&mut swarm_a, &ctx_a);
    let dialer = run_as_dialer(&mut swarm_b, peer_id_a, addr_a, &ctx_b);
    tokio::pin!(listener);
    tokio::pin!(dialer);

    // Phase 1: initial handshake brings both sides to READY.
    let mut a_saw_connected = false;
    let mut b_saw_connected = false;
    while !(a_saw_connected && b_saw_connected) {
        tokio::select! {
            _ = &mut listener => unreachable!("listener loop never returns"),
            _ = &mut dialer => unreachable!("dialer loop never returns"),
            event = next_event(&mut events_a_rx) => {
                if matches!(event, TransportEvent::PeerConnected(_)) {
                    a_saw_connected = true;
                }
            }
            event = next_event(&mut events_b_rx) => {
                if matches!(event, TransportEvent::PeerConnected(_)) {
                    b_saw_connected = true;
                }
            }
        }
    }
    assert_eq!(
        cache_a.connection_state(&peer_id_b_str).await.unwrap(),
        Some(ConnectionState::Ready),
        "listener's cache must show the dialer READY after the first handshake"
    );
    assert_eq!(
        cache_b.connection_state(&peer_id_a_str).await.unwrap(),
        Some(ConnectionState::Ready),
        "dialer's cache must show the listener READY after the first handshake"
    );

    // Phase 2: kill the connection from the listener's side, then wait for both sides to
    // observe the disconnect and automatically reconnect to READY.
    kill_a.notify_one();

    let mut a_saw_disconnected = false;
    let mut b_saw_disconnected = false;
    let mut a_reconnected = false;
    let mut b_reconnected = false;
    while !(a_reconnected && b_reconnected) {
        tokio::select! {
            _ = &mut listener => unreachable!("listener loop never returns"),
            _ = &mut dialer => unreachable!("dialer loop never returns"),
            event = next_event(&mut events_a_rx) => {
                match event {
                    TransportEvent::PeerDisconnected(_) => a_saw_disconnected = true,
                    TransportEvent::PeerConnected(_) if a_saw_disconnected => a_reconnected = true,
                    _ => {}
                }
            }
            event = next_event(&mut events_b_rx) => {
                match event {
                    TransportEvent::PeerDisconnected(_) => b_saw_disconnected = true,
                    TransportEvent::PeerConnected(_) if b_saw_disconnected => b_reconnected = true,
                    _ => {}
                }
            }
        }
    }

    assert!(
        a_saw_disconnected && b_saw_disconnected,
        "both sides must observe the kill"
    );
    assert_eq!(
        cache_a.connection_state(&peer_id_b_str).await.unwrap(),
        Some(ConnectionState::Ready),
        "listener's cache must show the dialer back at READY after reconnection"
    );
    assert_eq!(
        cache_b.connection_state(&peer_id_a_str).await.unwrap(),
        Some(ConnectionState::Ready),
        "dialer's cache must show the listener back at READY after reconnection"
    );
}
