//! M8 T2 acceptance: `observability.metrics_enabled` boots a real `/metrics` listener, separate
//! from the admin API port, serving Prometheus text exposition -- and a registered study is
//! actually reflected in `studies_registered_total`, proving the wiring (not just that the
//! route exists).

use serde_json::{json, Value};

fn temp_sqlite_path() -> String {
    let mut path = std::env::temp_dir();
    let unique = format!(
        "medmesh_node_test_metrics_{}_{}.sqlite",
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
            "node_id": "00000000-0000-0000-0000-0000000f0001",
            "organization_id": "00000000-0000-0000-0000-0000000000a1",
            "node_private_key_source": { "env_var": "MEDMESH_NODE_TEST_KEY_METRICS" }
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
            "metrics_enabled": true,
            "metrics_bind_addr": "127.0.0.1:0"
        },
        "admin_api": {
            "bind_addr": "127.0.0.1:0",
            "token_source": { "env_var": "MEDMESH_NODE_TEST_ADMIN_TOKEN_METRICS" }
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
async fn metrics_endpoint_serves_prometheus_text_on_its_own_port() {
    std::env::set_var("MEDMESH_NODE_TEST_KEY_METRICS", "66".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_METRICS",
        "test-admin-token-metrics",
    );

    let sqlite_path = temp_sqlite_path();
    let config = medmesh_config::validate_config(&test_config(&sqlite_path))
        .expect("test config must validate");
    let node = medmesh_node::bootstrap(&config)
        .await
        .expect("bootstrap should succeed");
    let metrics_addr = node
        .metrics_local_addr
        .expect("metrics_enabled: true must produce a bound metrics listener");
    assert_ne!(
        metrics_addr, node.local_addr,
        "/metrics must never share the admin API's port"
    );

    // Register a study through the real admin API -- the counter must reflect a real mutation,
    // not just exist at zero (CLAUDE.md §1a: never assert a derived value by inspection alone).
    let client = reqwest::Client::new();
    let admin_base = format!("http://{}", node.local_addr);
    let register_response = client
        .post(format!("{admin_base}/studies"))
        .bearer_auth("test-admin-token-metrics")
        .json(&json!({ "local_pacs_reference": "orthanc-id-metrics", "source_pacs": "orthanc-a" }))
        .send()
        .await
        .expect("POST /studies");
    assert_eq!(register_response.status(), 201);

    let metrics_url = format!("http://{metrics_addr}/metrics");
    let body = client
        .get(&metrics_url)
        .send()
        .await
        .expect("GET /metrics")
        .text()
        .await
        .expect("metrics body is text");
    assert!(
        body.contains("studies_registered_total 1"),
        "expected studies_registered_total to read 1 after one registration, got: {body}"
    );
    assert!(
        body.contains("peers_connected 0"),
        "expected peers_connected gauge to be present, got: {body}"
    );

    node.db.close().await;
    let _ = std::fs::remove_file(&sqlite_path);
}
