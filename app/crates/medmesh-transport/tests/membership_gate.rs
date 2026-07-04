//! UC-5 acceptance (`01_use_cases.md`): "an unknown/suspended org ... is rejected and never
//! reaches READY," alongside a trusted peer in the same scenario. The membership *query* itself
//! (real chain, Active/Suspended distinction) is proven at the ledger adapter level
//! (`medmesh-ledger/tests/substrate_integration.rs::membership_reflects_real_chain_state_including_suspension`);
//! this test proves the transport-layer *enforcement* of that check during a handshake, which is
//! `node_loop`'s own concern and doesn't need a real chain to prove -- a `MembershipPort` that
//! is selective about which org is active exercises exactly the same code path
//! (`handle_inbound_request`/`handle_outbound_handshake_response`) a real ledger-backed one
//! would.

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

/// Only `trusted_org` is an Active member -- everyone else is treated as an unknown/suspended
/// org, mirroring what a real chain reports for an org that was never (or no longer) registered.
struct SelectiveMembership {
    trusted_org: OrganizationId,
}

#[async_trait]
impl MembershipPort for SelectiveMembership {
    async fn is_active_member(&self, org: OrganizationId) -> bool {
        org == self.trusted_org
    }
}

fn identity(organization_id: OrganizationId) -> LocalIdentity {
    LocalIdentity {
        node_id: NodeId::new_v4(),
        organization_id,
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
async fn untrusted_org_never_reaches_ready_while_a_trusted_peer_does() {
    tokio::time::timeout(Duration::from_secs(10), run_test())
        .await
        .expect("test did not complete within its timeout");
}

async fn run_test() {
    let unbound: Multiaddr = "/ip4/127.0.0.1/tcp/0".parse().unwrap();
    let trusted_org = OrganizationId::new_v4();
    let untrusted_org = OrganizationId::new_v4();

    // A is the hub: an untrusted peer (B) and a trusted peer (C) each bootstrap from it.
    let identity_a = identity(trusted_org);
    let identity_b = identity(untrusted_org);
    let identity_c = identity(trusted_org);
    let peer_id_a = PeerId::from(identity_a.keypair.public());
    let node_id_b = identity_b.node_id;
    let node_id_c = identity_c.node_id;

    let mut swarm_a = build_swarm(identity_a.keypair.clone(), std::slice::from_ref(&unbound))
        .expect("swarm a builds");
    let mut swarm_b = build_swarm(identity_b.keypair.clone(), std::slice::from_ref(&unbound))
        .expect("swarm b builds");
    let mut swarm_c = build_swarm(identity_c.keypair.clone(), &[unbound]).expect("swarm c builds");

    let addr_a = loop {
        if let SwarmEvent::NewListenAddr { address, .. } = swarm_a.select_next_some().await {
            break address;
        }
    };

    let membership_a = SelectiveMembership { trusted_org };
    let membership_b = SelectiveMembership { trusted_org };
    let membership_c = SelectiveMembership { trusted_org };
    let cache_a = SqlitePeerCache::new(
        init_db(temp_db_path("gate_a").to_str().unwrap())
            .await
            .unwrap(),
    );
    let cache_b = SqlitePeerCache::new(
        init_db(temp_db_path("gate_b").to_str().unwrap())
            .await
            .unwrap(),
    );
    let cache_c = SqlitePeerCache::new(
        init_db(temp_db_path("gate_c").to_str().unwrap())
            .await
            .unwrap(),
    );
    let (events_a, mut events_a_rx) = broadcast::channel(16);
    let (events_b, mut events_b_rx) = broadcast::channel(16);
    let (events_c, mut events_c_rx) = broadcast::channel(16);
    let kill_a = Notify::new();
    let kill_b = Notify::new();
    let kill_c = Notify::new();

    let ctx_a = LifecycleContext {
        identity: &identity_a,
        membership: &membership_a,
        peer_cache: &cache_a,
        events: &events_a,
        force_disconnect: &kill_a,
    };
    let ctx_b = LifecycleContext {
        identity: &identity_b,
        membership: &membership_b,
        peer_cache: &cache_b,
        events: &events_b,
        force_disconnect: &kill_b,
    };
    let ctx_c = LifecycleContext {
        identity: &identity_c,
        membership: &membership_c,
        peer_cache: &cache_c,
        events: &events_c,
        force_disconnect: &kill_c,
    };

    let (_outbound_a, outbound_rx_a) = mpsc::unbounded_channel();
    let (_outbound_b, outbound_rx_b) = mpsc::unbounded_channel();
    let (_outbound_c, outbound_rx_c) = mpsc::unbounded_channel();

    let node_a = run_node(&mut swarm_a, Vec::new(), &ctx_a, outbound_rx_a);
    let node_b = run_node(
        &mut swarm_b,
        vec![(peer_id_a, addr_a.clone())],
        &ctx_b,
        outbound_rx_b,
    );
    let node_c = run_node(
        &mut swarm_c,
        vec![(peer_id_a, addr_a)],
        &ctx_c,
        outbound_rx_c,
    );
    tokio::pin!(node_a);
    tokio::pin!(node_b);
    tokio::pin!(node_c);

    // The trusted peer (C) must reach READY on both ends; the untrusted peer (B) must not --
    // proven by racing both outcomes against a bounded window instead of a fixed sleep, so the
    // test fails fast if C's handshake also breaks instead of masking it behind a timeout.
    let mut a_ready_for_c = false;
    let mut c_ready = false;
    let mut saw_b_connected_anywhere = false;
    let deadline = tokio::time::sleep(Duration::from_secs(3));
    tokio::pin!(deadline);
    while !(a_ready_for_c && c_ready) {
        tokio::select! {
            _ = &mut node_a => unreachable!("node_a loop never returns"),
            _ = &mut node_b => unreachable!("node_b loop never returns"),
            _ = &mut node_c => unreachable!("node_c loop never returns"),
            () = &mut deadline => break,
            event = events_a_rx.recv() => {
                match event {
                    Ok(TransportEvent::PeerConnected(id)) if id == node_id_c => a_ready_for_c = true,
                    Ok(TransportEvent::PeerConnected(id)) if id == node_id_b => saw_b_connected_anywhere = true,
                    _ => {}
                }
            }
            event = events_b_rx.recv() => {
                if matches!(event, Ok(TransportEvent::PeerConnected(_))) {
                    saw_b_connected_anywhere = true;
                }
            }
            event = events_c_rx.recv() => {
                if matches!(event, Ok(TransportEvent::PeerConnected(_))) {
                    c_ready = true;
                }
            }
        }
    }

    assert!(a_ready_for_c, "the trusted peer (C) must reach READY");
    assert!(
        c_ready,
        "the trusted peer (C) must reach READY on its own side too"
    );
    assert!(
        !saw_b_connected_anywhere,
        "the untrusted-org peer (B) must never reach READY"
    );
    assert_eq!(
        cache_a
            .connection_state(&PeerId::from(identity_b.keypair.public()).to_string())
            .await
            .unwrap(),
        None,
        "the untrusted peer must never be upserted as Ready in the peer cache"
    );
}
