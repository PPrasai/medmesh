//! `SqlitePeerCache` round-trips `peers.connection_state` and pins the exact transition
//! sequence a reconnecting peer goes through (CLAUDE.md §1a: derived values are asserted by
//! state-transition tests, never eyeballed).

use std::path::PathBuf;

use medmesh_core::{ConnectionState, NodeId, OrganizationId};
use medmesh_ports::{PeerCachePort, PeerCacheRow};
use medmesh_storage::{init_db, SqlitePeerCache};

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

fn row(peer_id: &str, org: OrganizationId, state: ConnectionState) -> PeerCacheRow {
    row_with_node(peer_id, None, org, state)
}

fn row_with_node(
    peer_id: &str,
    node_id: Option<NodeId>,
    org: OrganizationId,
    state: ConnectionState,
) -> PeerCacheRow {
    PeerCacheRow {
        peer_id: peer_id.to_string(),
        node_id,
        organization_id: org,
        public_key: "aa".repeat(32),
        multiaddr: "/ip4/127.0.0.1/tcp/4001".to_string(),
        connection_state: state,
    }
}

#[tokio::test]
async fn upserted_peer_round_trips_its_connection_state() {
    let path = temp_db_path("peer_cache_roundtrip");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let cache = SqlitePeerCache::new(pool);
    let org = OrganizationId::new_v4();

    assert_eq!(cache.connection_state("peer-x").await.unwrap(), None);

    cache
        .upsert_peer(row("peer-x", org, ConnectionState::Ready))
        .await
        .expect("upsert succeeds");

    assert_eq!(
        cache.connection_state("peer-x").await.unwrap(),
        Some(ConnectionState::Ready)
    );

    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn public_key_for_node_resolves_once_ready_and_is_none_for_an_unknown_node() {
    let path = temp_db_path("peer_cache_pubkey_lookup");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let cache = SqlitePeerCache::new(pool);
    let org = OrganizationId::new_v4();
    let node_id = NodeId::new_v4();

    assert_eq!(cache.public_key_for_node(node_id).await.unwrap(), None);

    cache
        .upsert_peer(row_with_node(
            "peer-with-node-id",
            Some(node_id),
            org,
            ConnectionState::Ready,
        ))
        .await
        .expect("upsert succeeds");

    assert_eq!(
        cache.public_key_for_node(node_id).await.unwrap(),
        Some("aa".repeat(32))
    );
    assert_eq!(
        cache.public_key_for_node(NodeId::new_v4()).await.unwrap(),
        None,
        "a different node_id must not resolve to this peer's key"
    );

    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn reconnection_pins_the_exact_state_transition_sequence() {
    let path = temp_db_path("peer_cache_transitions");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let cache = SqlitePeerCache::new(pool);
    let org = OrganizationId::new_v4();
    let peer_id = "peer-reconnecting";

    let transitions = [
        ConnectionState::Connecting,
        ConnectionState::Ready,
        ConnectionState::Disconnected,
        ConnectionState::Connecting,
        ConnectionState::Ready,
    ];

    for &state in &transitions {
        cache
            .upsert_peer(row(peer_id, org, state))
            .await
            .expect("upsert succeeds");
        assert_eq!(
            cache.connection_state(peer_id).await.unwrap(),
            Some(state),
            "connection_state must reflect the just-written transition"
        );
    }

    let _ = std::fs::remove_file(&path);
}
