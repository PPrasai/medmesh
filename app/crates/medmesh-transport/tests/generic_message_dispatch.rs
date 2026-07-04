//! M8 T1a acceptance (closes ADR-0037): once two real, live nodes have handshaked, a
//! `Libp2pTransport::send` on one side is observable as a `TransportEvent::Inbound` on the
//! other's `subscribe()` -- proving the generic envelope bridge end to end (real swarms, real
//! wire bytes), not just the handshake `peer_discovery.rs` already covers.
//!
//! Built directly on `build_swarm`/`run_node` (like `peer_discovery.rs`) rather than
//! `medmesh_node::bootstrap`: membership is a transport-layer precondition for reaching READY,
//! and exercising it against a real consortium chain is `medmesh-node`'s
//! `register_study_on_real_ledger.rs`/UC-5 concern, not this test's. Using
//! `AlwaysActiveMembership` keeps this focused on its own acceptance criterion -- the envelope
//! bridge -- without requiring a live ledger.

use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use libp2p::identity::Keypair;
use libp2p::swarm::SwarmEvent;
use libp2p::Multiaddr;
use medmesh_core::{NodeId, OrganizationId};
use medmesh_ports::{MembershipPort, TransportEvent, TransportPort};
use medmesh_storage::{init_db, SqlitePeerCache};
use medmesh_transport::{build_swarm, run_node, Libp2pTransport, LifecycleContext, LocalIdentity};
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
async fn a_send_on_one_node_arrives_as_an_inbound_event_on_the_other() {
    tokio::time::timeout(Duration::from_secs(10), run_test())
        .await
        .expect("test did not complete within its timeout");
}

async fn run_test() {
    let unbound: Multiaddr = "/ip4/127.0.0.1/tcp/0".parse().unwrap();
    let identity_a = identity();
    let identity_b = identity();
    let node_id_a = identity_a.node_id;
    let node_id_b = identity_b.node_id;
    let peer_id_a = libp2p::PeerId::from(identity_a.keypair.public());
    let peer_id_b = libp2p::PeerId::from(identity_b.keypair.public());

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
        init_db(temp_db_path("gmd_a").to_str().unwrap())
            .await
            .unwrap(),
    );
    let cache_b = SqlitePeerCache::new(
        init_db(temp_db_path("gmd_b").to_str().unwrap())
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

    let (outbound_tx_a, outbound_rx_a) = mpsc::unbounded_channel();
    let (outbound_tx_b, outbound_rx_b) = mpsc::unbounded_channel();
    let transport_a = Libp2pTransport::new(peer_id_a, outbound_tx_a, events_a.clone());
    let transport_b = Libp2pTransport::new(peer_id_b, outbound_tx_b, events_b.clone());

    // A has no bootstrap peers (pure listener role here); B bootstraps from A.
    let node_a = run_node(&mut swarm_a, Vec::new(), &ctx_a, outbound_rx_a);
    let node_b = run_node(
        &mut swarm_b,
        vec![(peer_id_a, addr_a.clone())],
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

    let mut b_transport_events = transport_b
        .subscribe()
        .await
        .expect("node b subscribes to its own transport");

    let payload = b"a real, opaque application envelope".to_vec();

    let send = async {
        transport_a
            .send(node_id_b, payload.clone())
            .await
            .expect("send to a READY peer succeeds")
    };
    tokio::select! {
        _ = &mut node_a => unreachable!("node_a loop never returns"),
        _ = &mut node_b => unreachable!("node_b loop never returns"),
        _ = send => {}
    }

    loop {
        tokio::select! {
            _ = &mut node_a => unreachable!("node_a loop never returns"),
            _ = &mut node_b => unreachable!("node_b loop never returns"),
            event = b_transport_events.recv() => {
                match event.expect("node b's transport event channel closed unexpectedly") {
                    TransportEvent::Inbound { from, payload: got } => {
                        assert_eq!(from, node_id_a);
                        assert_eq!(got, payload);
                        break;
                    }
                    _ => continue,
                }
            }
        }
    }
}
