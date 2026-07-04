//! M8 T1a acceptance (closes ADR-0037): once two real, live nodes have handshaked, a
//! `Libp2pTransport::send` on one side is observable as a `TransportEvent::Inbound` on the
//! other's `subscribe()` -- proving the generic envelope bridge end to end (real swarms, real
//! wire bytes), not just the handshake `peer_discovery.rs` already covers.

use std::time::Duration;

use medmesh_core::NodeId;
use medmesh_ports::{TransportEvent, TransportPort};
use serde_json::{json, Value};

fn temp_sqlite_path(name: &str) -> String {
    let mut path = std::env::temp_dir();
    let unique = format!(
        "medmesh_node_test_{name}_{}_{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock before epoch")
            .as_nanos()
    );
    path.push(unique);
    path.to_str().expect("temp path is valid UTF-8").to_string()
}

fn base_config(sqlite_path: &str, node_id: &str, key_env: &str, admin_token_env: &str) -> Value {
    json!({
        "node_identity": {
            "node_id": node_id,
            "organization_id": "00000000-0000-0000-0000-0000000000a1",
            "node_private_key_source": { "env_var": key_env }
        },
        "networking": {
            "network_id": "medmesh-test-network",
            "listen_addresses": ["/ip4/127.0.0.1/tcp/0"],
            "bootstrap_peers": [],
            "connection_timeout_ms": 5000,
            "heartbeat_interval_ms": 15000
        },
        "transport_limits": {
            "max_concurrent_transfers": 8,
            "max_transfer_bandwidth_bytes_per_sec": null,
            "chunk_size_min_bytes": 65536,
            "chunk_size_max_bytes": 1048576,
            "spool_directory_path": std::env::temp_dir().to_str().unwrap()
        },
        "pacs": {
            "backend_type": "mock",
            "base_url": "http://localhost:8042",
            "auth_token_source": null,
            "timeout_ms": 5000
        },
        "ledger": {
            "rpc_url": "http://localhost:9933",
            "ws_url": "ws://localhost:9944",
            "poll_interval_ms": 1000,
            "max_retries": 5,
            "retry_backoff_ms": 500
        },
        "storage": {
            "sqlite_path": sqlite_path,
            "migration_directory": "unused-in-milestone-8",
            "enable_wal_mode": true
        },
        "observability": {
            "log_level": "INFO",
            "log_format": "pretty",
            "metrics_enabled": false,
            "metrics_bind_addr": null
        },
        "admin_api": {
            "bind_addr": "127.0.0.1:0",
            "token_source": { "env_var": admin_token_env }
        },
        "security": {
            "tls_enabled": false,
            "certificate_path": null,
            "private_key_path": null,
            "trusted_root_certs_path": null
        },
        "workflow": {
            "retry_limit": 5,
            "timeout_ms": 30000,
            "pending_operation_retry_interval_ms": 5000
        },
        "feature_flags": {
            "enable_transfer_engine": true,
            "enable_ledger_sync": true,
            "enable_audit_streaming": false
        },
        "sharing": {
            "push_accept_ttl_ms": 3600000,
            "grant_ttl_ms": null,
            "emergency_auto_release": false,
            "reason_for_access_ledger_hash": false
        }
    })
}

async fn wait_for_peers(local_addr: std::net::SocketAddr, want_at_least: u64) {
    let url = format!("http://{local_addr}/health");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let response = reqwest::get(&url).await.expect("GET /health");
        let body: Value = response.json().await.expect("Health body should be JSON");
        if body["peers"].as_u64().unwrap_or(0) >= want_at_least {
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for peers >= {want_at_least}, last body: {body}");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_send_on_one_node_arrives_as_an_inbound_event_on_the_other() {
    std::env::set_var("MEDMESH_NODE_TEST_KEY_GMD_B", "55".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_GMD_B",
        "test-admin-token-gmd-b",
    );
    std::env::set_var("MEDMESH_NODE_TEST_KEY_GMD_A", "66".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_GMD_A",
        "test-admin-token-gmd-a",
    );

    let node_id_a = "00000000-0000-0000-0000-0000000ad001";
    let node_id_b = "00000000-0000-0000-0000-0000000ad002";

    // Boot B first (no bootstrap peers) so its real listen address is known.
    let sqlite_b = temp_sqlite_path("gmd_b");
    let config_b = medmesh_config::validate_config(&base_config(
        &sqlite_b,
        node_id_b,
        "MEDMESH_NODE_TEST_KEY_GMD_B",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_GMD_B",
    ))
    .expect("config b must validate");
    let node_b = medmesh_node::bootstrap(&config_b)
        .await
        .expect("node b bootstraps");

    let bootstrap_addr = format!("{}/p2p/{}", node_b.swarm_listen_addrs[0], node_b.peer_id);

    // A bootstraps from B.
    let sqlite_a = temp_sqlite_path("gmd_a");
    let mut config_a_json = base_config(
        &sqlite_a,
        node_id_a,
        "MEDMESH_NODE_TEST_KEY_GMD_A",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_GMD_A",
    );
    config_a_json["networking"]["bootstrap_peers"] = json!([bootstrap_addr]);
    let config_a = medmesh_config::validate_config(&config_a_json).expect("config a must validate");
    let node_a = medmesh_node::bootstrap(&config_a)
        .await
        .expect("node a bootstraps");

    wait_for_peers(node_a.local_addr, 1).await;
    wait_for_peers(node_b.local_addr, 1).await;

    let mut b_events = node_b
        .transport
        .subscribe()
        .await
        .expect("node b subscribes to its own transport");

    let node_id_a_parsed: NodeId = uuid::Uuid::parse_str(node_id_a)
        .expect("valid node id")
        .into();
    let node_id_b_parsed: NodeId = uuid::Uuid::parse_str(node_id_b)
        .expect("valid node id")
        .into();
    let payload = b"a real, opaque application envelope".to_vec();

    node_a
        .transport
        .send(node_id_b_parsed, payload.clone())
        .await
        .expect("send to a READY peer succeeds");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        match tokio::time::timeout(Duration::from_secs(5), b_events.recv())
            .await
            .expect("did not time out waiting for an inbound event")
        {
            Ok(TransportEvent::Inbound { from, payload: got }) => {
                assert_eq!(from, node_id_a_parsed);
                assert_eq!(got, payload);
                break;
            }
            Ok(_) => {
                if tokio::time::Instant::now() >= deadline {
                    panic!("timed out waiting for the Inbound event");
                }
            }
            Err(_) => panic!("node b's transport event channel closed unexpectedly"),
        }
    }

    node_a.db.close().await;
    node_b.db.close().await;
    let _ = std::fs::remove_file(&sqlite_a);
    let _ = std::fs::remove_file(&sqlite_b);
}
