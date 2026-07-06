//! T6 acceptance: boot the node with a temp config + DB, `GET /health` returns 200 with a
//! valid `Health` body. Proves the real config -> storage -> admin API seam (CLAUDE.md §3a),
//! not just units — an actual HTTP request over a real TCP socket, not an in-process call.
//! `orthanc` reports "up" here because M8 T2's Health Monitor really polls `PacsPort::discover`
//! (mock backend, always reachable) rather than a hardcoded `false`.

use serde_json::{json, Value};

fn temp_sqlite_path() -> String {
    let mut path = std::env::temp_dir();
    let unique = format!(
        "medmesh_node_test_{}_{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock before epoch")
            .as_nanos()
    );
    path.push(unique);
    path.to_str().expect("temp path is valid UTF-8").to_string()
}

fn test_config(sqlite_path: &str) -> Value {
    json!({
        "node_identity": {
            "node_id": "00000000-0000-0000-0000-000000000001",
            "organization_id": "00000000-0000-0000-0000-0000000000a1",
            "node_private_key_source": { "env_var": "MEDMESH_NODE_TEST_KEY" }
        },
        "networking": {
            "network_id": "medmesh-test-network",
            "listen_addresses": ["/ip4/0.0.0.0/tcp/4001"],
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
            "migration_directory": "unused-in-milestone-1",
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
            "token_source": { "env_var": "MEDMESH_NODE_TEST_ADMIN_TOKEN" }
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
async fn health_endpoint_returns_200_with_valid_body() {
    std::env::set_var("MEDMESH_NODE_TEST_KEY", "11".repeat(32));
    std::env::set_var("MEDMESH_NODE_TEST_ADMIN_TOKEN", "test-admin-token");

    let sqlite_path = temp_sqlite_path();
    let config_json = test_config(&sqlite_path);
    let config = medmesh_config::validate_config(&config_json).expect("test config must validate");

    let node = medmesh_node::bootstrap(&config)
        .await
        .expect("bootstrap should succeed with a temp config + DB");

    let url = format!("http://{}/health", node.local_addr);
    let response = reqwest::get(&url).await.expect("GET /health");
    assert_eq!(response.status(), 200);

    let body: Value = response.json().await.expect("Health body should be JSON");
    assert_eq!(body["mode"], "LOCAL_ONLY");
    assert_eq!(body["orthanc"], "up");
    assert_eq!(body["ledger"], "down");
    assert_eq!(body["peers"], 0);

    node.db.close().await;
    let _ = std::fs::remove_file(&sqlite_path);
}
