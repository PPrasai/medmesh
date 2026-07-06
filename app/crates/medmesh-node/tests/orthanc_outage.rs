//! M8 T2 acceptance: "/health reflects real dependency status when a dep is toggled" -- the
//! Orthanc half (the ledger half is already proven by `ledger_outage.rs`; the reachable half is
//! proven by `health_endpoint.rs`'s mock-backend case). Boots a real node configured with the
//! real `OrthancPacs` backend pointed at `http://127.0.0.1:1` (port 1 is reserved/never listened
//! on -- a fast, deterministic "unreachable", same convention `ledger_outage.rs` uses for the
//! ledger). Reproducing a live Orthanc coming up mid-test would need container orchestration
//! this test deliberately keeps out of scope, same reasoning `ledger_outage.rs` documents.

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

fn test_config(sqlite_path: &str, pacs_base_url: &str) -> Value {
    json!({
        "node_identity": {
            "node_id": "00000000-0000-0000-0000-0000000af001",
            "organization_id": "00000000-0000-0000-0000-0000000000a1",
            "node_private_key_source": { "env_var": "MEDMESH_NODE_TEST_KEY_ORTHANC_OUTAGE" }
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
            "backend_type": "orthanc",
            "base_url": pacs_base_url,
            "auth_token_source": null,
            "timeout_ms": 2000
        },
        "ledger": {
            "rpc_url": "http://127.0.0.1:1",
            "ws_url": "ws://127.0.0.1:1",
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
            "token_source": { "env_var": "MEDMESH_NODE_TEST_ADMIN_TOKEN_ORTHANC_OUTAGE" }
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

#[tokio::test]
async fn health_reports_orthanc_down_when_unreachable() {
    std::env::set_var("MEDMESH_NODE_TEST_KEY_ORTHANC_OUTAGE", "88".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_ORTHANC_OUTAGE",
        "test-admin-token-orthanc-outage",
    );

    let sqlite_path = temp_sqlite_path("orthanc_outage");
    let config = medmesh_config::validate_config(&test_config(&sqlite_path, "http://127.0.0.1:1"))
        .expect("test config must validate");
    let node = medmesh_node::bootstrap(&config)
        .await
        .expect("bootstrap should succeed even though Orthanc is unreachable");

    let client = reqwest::Client::new();
    let base = format!("http://{}", node.local_addr);

    // Give the Health Monitor's first poll a moment to land (it fires immediately on spawn, but
    // the connection-refused round trip is not instantaneous).
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    let health: Value = client
        .get(format!("{base}/health"))
        .send()
        .await
        .expect("GET /health")
        .json()
        .await
        .expect("health body is JSON");
    assert_eq!(health["orthanc"], "down");

    node.db.close().await;
    let _ = std::fs::remove_file(&sqlite_path);
}
