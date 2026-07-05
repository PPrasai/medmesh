//! M6 T5 acceptance: "a state-transition test on inbound_shares.status" through the real admin
//! API + real SQLite -- accept/reject transition PENDING_ACCEPT exactly once, a second decision
//! is rejected (409), an unknown share is 404, and a missing token is 401.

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
            "node_id": "00000000-0000-0000-0000-000000000001",
            "organization_id": "00000000-0000-0000-0000-0000000000a1",
            "node_private_key_source": { "env_var": "MEDMESH_NODE_TEST_KEY_SHARES" }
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
            "migration_directory": "unused",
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
            "token_source": { "env_var": "MEDMESH_NODE_TEST_ADMIN_TOKEN_SHARES" }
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

/// Seeds an org + study + PENDING_ACCEPT `inbound_shares` row directly (no automatic creation
/// trigger exists yet -- that needs ledger sync, M7/M8, per `06_study-transfer.md` T5's notes).
async fn seed_pending_share(pool: &sqlx::SqlitePool, grant_operation_id: &str) -> (String, String) {
    let now = chrono::Utc::now().to_rfc3339();
    let org = uuid::Uuid::new_v4().to_string();
    let study = uuid::Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO organizations (organization_id, name, public_key, trust_status, ledger_height, created_at)
         VALUES (?, 'seed-org', 'aa', 'TRUSTED', 0, ?)",
    )
    .bind(&org)
    .bind(&now)
    .execute(pool)
    .await
    .expect("seed org");
    sqlx::query(
        "INSERT INTO studies (federation_study_id, local_pacs_reference, custodian_org_id, source_pacs, created_at)
         VALUES (?, ?, ?, 'orthanc-a', ?)",
    )
    .bind(&study)
    .bind(&study)
    .bind(&org)
    .bind(&now)
    .execute(pool)
    .await
    .expect("seed study");
    sqlx::query(
        "INSERT INTO inbound_shares (grant_operation_id, federation_study_id, from_org, custodian_node_id, status, created_at)
         VALUES (?, ?, ?, ?, 'PENDING_ACCEPT', ?)",
    )
    .bind(grant_operation_id)
    .bind(&study)
    .bind(&org)
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(&now)
    .execute(pool)
    .await
    .expect("seed inbound_shares");
    (org, study)
}

#[tokio::test]
async fn accept_reject_and_edge_cases_through_the_real_admin_api() {
    std::env::set_var("MEDMESH_NODE_TEST_KEY_SHARES", "55".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_SHARES",
        "test-admin-token-shares",
    );

    let sqlite_path = temp_sqlite_path("t5_inbound_shares");
    let config = medmesh_config::validate_config(&test_config(&sqlite_path))
        .expect("test config must validate");
    let node = medmesh_node::bootstrap(&config)
        .await
        .expect("bootstrap should succeed");

    let client = reqwest::Client::new();
    let base = format!("http://{}", node.local_addr);

    let grant_id = uuid::Uuid::new_v4().to_string();
    seed_pending_share(&node.db, &grant_id).await;

    // Missing token is rejected.
    let unauthorized = client
        .post(format!("{base}/inbound-shares/{grant_id}/accept"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(unauthorized.status(), 401);

    // Unknown share is 404.
    let unknown_id = uuid::Uuid::new_v4().to_string();
    let not_found = client
        .post(format!("{base}/inbound-shares/{unknown_id}/accept"))
        .bearer_auth("test-admin-token-shares")
        .send()
        .await
        .expect("request completes");
    assert_eq!(not_found.status(), 404);

    // Authorized accept transitions PENDING_ACCEPT -> ACCEPTED, recording the acting user.
    let accept_response = client
        .post(format!("{base}/inbound-shares/{grant_id}/accept"))
        .bearer_auth("test-admin-token-shares")
        .header("X-MedMesh-Acting-User", "dr.smith")
        .send()
        .await
        .expect("request completes");
    assert_eq!(accept_response.status(), 200);
    let accepted: Value = accept_response.json().await.expect("JSON body");
    assert_eq!(accepted["status"], "ACCEPTED");
    assert_eq!(accepted["decided_by_user"], "dr.smith");

    // A second decision on an already-decided share is a conflict, not silently re-applied.
    let second_decision = client
        .post(format!("{base}/inbound-shares/{grant_id}/reject"))
        .bearer_auth("test-admin-token-shares")
        .send()
        .await
        .expect("request completes");
    assert_eq!(second_decision.status(), 409);

    // A fresh pending share can be rejected instead.
    let reject_grant_id = uuid::Uuid::new_v4().to_string();
    seed_pending_share(&node.db, &reject_grant_id).await;
    let reject_response = client
        .post(format!("{base}/inbound-shares/{reject_grant_id}/reject"))
        .bearer_auth("test-admin-token-shares")
        .send()
        .await
        .expect("request completes");
    assert_eq!(reject_response.status(), 200);
    let rejected: Value = reject_response.json().await.expect("JSON body");
    assert_eq!(rejected["status"], "REJECTED");

    node.db.close().await;
    let _ = std::fs::remove_file(&sqlite_path);
}
