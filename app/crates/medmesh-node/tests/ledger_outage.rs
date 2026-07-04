//! UC-9 acceptance (`01_use_cases.md`): "Local operations never blocked by federation outage;
//! queued ops commit exactly once after recovery." This proves the queuing half against a real
//! booted node with an unreachable ledger URL (`ws://127.0.0.1:1`, nothing ever listens there):
//! `POST /studies` must still succeed and the event must land in `pending_operations`, not be
//! lost or hard-fail the request. The recovery-drains-the-queue half is proven at the adapter
//! level (`medmesh-ledger/tests/resilience.rs`, `medmesh-application/tests/pending_ledger.rs`)
//! and against a real chain (`medmesh-ledger/tests/substrate_integration.rs`); reproducing a
//! live chain going up mid-test here would need docker-container orchestration this test
//! deliberately keeps out of scope.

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

fn test_config(sqlite_path: &str) -> Value {
    json!({
        "node_identity": {
            "node_id": "00000000-0000-0000-0000-0000000ae001",
            "organization_id": "00000000-0000-0000-0000-0000000000a1",
            "node_private_key_source": { "env_var": "MEDMESH_NODE_TEST_KEY_OUTAGE" }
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
            // Port 1 is reserved/never listened on -- a fast, deterministic "unreachable".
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
            "token_source": { "env_var": "MEDMESH_NODE_TEST_ADMIN_TOKEN_OUTAGE" }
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
async fn register_study_queues_instead_of_failing_when_the_ledger_is_unreachable() {
    std::env::set_var("MEDMESH_NODE_TEST_KEY_OUTAGE", "77".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_OUTAGE",
        "test-admin-token-outage",
    );

    let sqlite_path = temp_sqlite_path("uc9_outage");
    let config = medmesh_config::validate_config(&test_config(&sqlite_path))
        .expect("test config must validate");
    let node = medmesh_node::bootstrap(&config)
        .await
        .expect("bootstrap should succeed even though the ledger is unreachable");

    let client = reqwest::Client::new();
    let base = format!("http://{}", node.local_addr);

    // /health must report the ledger down (never reachable) without that blocking startup.
    let health = client
        .get(format!("{base}/health"))
        .send()
        .await
        .expect("GET /health")
        .json::<Value>()
        .await
        .expect("health body is JSON");
    assert_eq!(health["ledger"], "down");

    // The write is still accepted -- local operations are never blocked by a federation outage.
    let register_response = client
        .post(format!("{base}/studies"))
        .bearer_auth("test-admin-token-outage")
        .json(&json!({ "local_pacs_reference": "orthanc-id-outage", "source_pacs": "orthanc-a" }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(register_response.status(), 201);

    // The event was queued as a `pending_operations` row rather than silently dropped or
    // blocking the request on an unreachable chain.
    let pending: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM pending_operations WHERE operation_type = 'StudyRegistered' AND status = 'PENDING'")
            .fetch_one(&node.db)
            .await
            .expect("query pending_operations");
    assert_eq!(
        pending.0, 1,
        "exactly one StudyRegistered row must be queued while the ledger is unreachable"
    );

    node.db.close().await;
    let _ = std::fs::remove_file(&sqlite_path);
}
