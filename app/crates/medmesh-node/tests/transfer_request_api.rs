//! M8 T1 UC-2/UC-3 (d) acceptance: "POST /transfers commits TransferRequested via
//! submit_or_queue and creates an OUTBOUND access_requests row locally... GET /access-requests
//! lists pending INBOUND rows. Acceptance: OpenAPI-shape + admin_api integration test (401
//! without token, 201/200 happy path)."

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
            "node_private_key_source": { "env_var": "MEDMESH_NODE_TEST_KEY_TRANSFER_REQ" }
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
            "migration_directory": "unused-in-milestone-4",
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
            "token_source": { "env_var": "MEDMESH_NODE_TEST_ADMIN_TOKEN_TRANSFER_REQ" }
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
async fn post_transfers_requires_auth_and_creates_an_outbound_access_request() {
    std::env::set_var("MEDMESH_NODE_TEST_KEY_TRANSFER_REQ", "55".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_TRANSFER_REQ",
        "test-admin-token-transfer-req",
    );

    let sqlite_path = temp_sqlite_path("transfer_req_api");
    let config = medmesh_config::validate_config(&test_config(&sqlite_path))
        .expect("test config must validate");
    let node = medmesh_node::bootstrap(&config)
        .await
        .expect("bootstrap should succeed");

    let client = reqwest::Client::new();
    let base = format!("http://{}", node.local_addr);

    let custodian_org_id = "00000000-0000-0000-0000-0000000000c2";
    // access_requests.counterparty_org_id has a real FK to organizations (db_schema.sql) --
    // in production this is populated by ledger/membership sync; seed it directly here since
    // this test never runs that sync.
    sqlx::query(
        "INSERT INTO organizations (organization_id, name, public_key, trust_status, ledger_height, created_at)
         VALUES (?, 'seed-custodian-org', 'aa', 'TRUSTED', 0, ?)",
    )
    .bind(custodian_org_id)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(&node.db)
    .await
    .expect("seed custodian org");
    let custodian_node_id = "00000000-0000-0000-0000-0000000000d2";
    let federation_study_id = "00000000-0000-0000-0000-0000000000e2";
    let body = json!({
        "federation_study_id": federation_study_id,
        "custodian_org_id": custodian_org_id,
        "custodian_node_id": custodian_node_id,
        "reason_for_access": "continuity of care"
    });

    // Missing token is rejected.
    let unauthorized = client
        .post(format!("{base}/transfers"))
        .json(&body)
        .send()
        .await
        .expect("request completes");
    assert_eq!(unauthorized.status(), 401);

    // GET /access-requests also requires auth.
    let unauthorized_get = client
        .get(format!("{base}/access-requests"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(unauthorized_get.status(), 401);

    // Authorized POST /transfers commits TransferRequested (queued -- no live ledger in this
    // test) and records the OUTBOUND access_requests row.
    let response = client
        .post(format!("{base}/transfers"))
        .bearer_auth("test-admin-token-transfer-req")
        .json(&body)
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status(), 201);
    let created: Value = response.json().await.expect("JSON body");
    assert_eq!(created["direction"], "OUTBOUND");
    assert_eq!(created["status"], "PENDING");
    assert_eq!(created["federation_study_id"], federation_study_id);
    assert_eq!(created["counterparty_org_id"], custodian_org_id);
    assert_eq!(created["reason_for_access"], "continuity of care");
    assert_eq!(created["emergency"], false);
    assert!(created["request_id"].as_str().is_some());

    // GET /access-requests lists pending INBOUND rows only -- the OUTBOUND row just created
    // must not appear here.
    let list_response = client
        .get(format!("{base}/access-requests"))
        .bearer_auth("test-admin-token-transfer-req")
        .send()
        .await
        .expect("request completes");
    assert_eq!(list_response.status(), 200);
    let list: Value = list_response.json().await.expect("JSON body");
    assert_eq!(list.as_array().expect("array response").len(), 0);

    node.db.close().await;
    let _ = std::fs::remove_file(&sqlite_path);
}
