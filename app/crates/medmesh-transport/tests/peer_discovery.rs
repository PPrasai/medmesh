//! T4 building block (`02_peer-networking.md`): `run_node` discovers a configured bootstrap
//! peer on a *single* shared swarm that also keeps listening — the scenario `run_as_dialer`/
//! `run_as_listener` (T2/T3) cannot express, since each needs exclusive `&mut Swarm` access.

use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use libp2p::identity::Keypair;
use libp2p::swarm::SwarmEvent;
use libp2p::{Multiaddr, PeerId};
use medmesh_core::{NodeId, OrganizationId};
use medmesh_ports::{MembershipPort, PeerCachePort, TransportEvent};
use medmesh_storage::{init_db, SqlitePeerCache};
use medmesh_transport::{build_swarm, run_node, LifecycleContext, LocalIdentity};
use tokio::sync::{broadcast, mpsc, Notify};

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

fn temp_db_path(name: &str) -> std::path::PathBuf {
    let mut path = std::env::temp_dir();
    let unique = format!(
        "medmesh_test_{name}_{}_{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    path.push(unique);
    path
}

#[tokio::test]
async fn node_with_bootstrap_peer_discovers_it() {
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

    let mut swarm_a = build_swarm(identity_a.keypair.clone(), std::slice::from_ref(&unbound))
        .expect("swarm a builds");
    let mut swarm_b = build_swarm(identity_b.keypair.clone(), &[unbound]).expect("swarm b builds");

    let addr_a = loop {
        if let SwarmEvent::NewListenAddr { address, .. } = swarm_a.select_next_some().await {
            break address;
        }
    };

    let membership = AlwaysActiveMembership;
    let cache_a = SqlitePeerCache::new(
        init_db(temp_db_path("t4_discovery_a").to_str().unwrap())
            .await
            .unwrap(),
    );
    let cache_b = SqlitePeerCache::new(
        init_db(temp_db_path("t4_discovery_b").to_str().unwrap())
            .await
            .unwrap(),
    );
    let (events_a, mut events_a_rx) = broadcast::channel(16);
    let (events_b, mut events_b_rx) = broadcast::channel(16);
    let kill_a = Notify::new();
    let kill_b = Notify::new();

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

    let (_outbound_a, outbound_rx_a) = mpsc::unbounded_channel();
    let (_outbound_b, outbound_rx_b) = mpsc::unbounded_channel();

    // A has no bootstrap peers (pure listener role here); B bootstraps from A.
    let node_a = run_node(&mut swarm_a, Vec::new(), &ctx_a, outbound_rx_a);
    let node_b = run_node(
        &mut swarm_b,
        vec![(peer_id_a, addr_a)],
        &ctx_b,
        outbound_rx_b,
    );
    tokio::pin!(node_a);
    tokio::pin!(node_b);

    let mut a_connected = false;
    let mut b_connected = false;
    while !(a_connected && b_connected) {
        tokio::select! {
            _ = &mut node_a => unreachable!("node_a loop never returns"),
            _ = &mut node_b => unreachable!("node_b loop never returns"),
            event = events_a_rx.recv() => {
                if matches!(event, Ok(TransportEvent::PeerConnected(_))) {
                    a_connected = true;
                }
            }
            event = events_b_rx.recv() => {
                if matches!(event, Ok(TransportEvent::PeerConnected(_))) {
                    b_connected = true;
                }
            }
        }
    }

    assert_eq!(
        cache_a
            .connection_state(&peer_id_b.to_string())
            .await
            .unwrap(),
        Some(medmesh_core::ConnectionState::Ready)
    );
    assert_eq!(
        cache_b
            .connection_state(&peer_id_a.to_string())
            .await
            .unwrap(),
        Some(medmesh_core::ConnectionState::Ready)
    );
}
