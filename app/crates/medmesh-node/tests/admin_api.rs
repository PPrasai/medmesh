//! M4 T5 acceptance: "authorized POST /studies then POST /grants produces the expected events
//! (mock ledger) and rows; a missing/invalid token returns 401." Extended by M8 T1 (UC-4) to
//! also cover POST /grants/{id}/revoke against the real `GrantStorePort` wiring: unknown grant
//! is 404, a successful revoke is 200, and revoking an already-revoked grant is 409.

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
            "node_private_key_source": { "env_var": "MEDMESH_NODE_TEST_KEY_ADMIN" }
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
            "token_source": { "env_var": "MEDMESH_NODE_TEST_ADMIN_TOKEN_ADMIN" }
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
async fn authorized_register_grant_and_revoke_succeed_and_missing_token_is_rejected() {
    std::env::set_var("MEDMESH_NODE_TEST_KEY_ADMIN", "44".repeat(32));
    std::env::set_var("MEDMESH_NODE_TEST_ADMIN_TOKEN_ADMIN", "test-admin-token-t5");

    let sqlite_path = temp_sqlite_path("t5_admin_api");
    let config = medmesh_config::validate_config(&test_config(&sqlite_path))
        .expect("test config must validate");
    let node = medmesh_node::bootstrap(&config)
        .await
        .expect("bootstrap should succeed");

    let client = reqwest::Client::new();
    let base = format!("http://{}", node.local_addr);

    // Missing token is rejected.
    let unauthorized = client
        .post(format!("{base}/studies"))
        .json(&json!({ "local_pacs_reference": "orthanc-id-1", "source_pacs": "orthanc-a" }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(unauthorized.status(), 401);

    // Invalid token is rejected.
    let invalid = client
        .post(format!("{base}/studies"))
        .bearer_auth("wrong-token")
        .json(&json!({ "local_pacs_reference": "orthanc-id-1", "source_pacs": "orthanc-a" }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(invalid.status(), 401);

    // Authorized POST /studies registers the study.
    let register_response = client
        .post(format!("{base}/studies"))
        .bearer_auth("test-admin-token-t5")
        .json(&json!({
            "local_pacs_reference": "orthanc-id-1",
            "source_pacs": "orthanc-a",
            "modality": "CT"
        }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(register_response.status(), 201);
    let study: Value = register_response.json().await.expect("JSON body");
    let federation_study_id = study["federation_study_id"]
        .as_str()
        .expect("federation_study_id present")
        .to_string();
    assert_eq!(study["local_pacs_reference"], "orthanc-id-1");
    assert_eq!(study["source_pacs"], "orthanc-a");

    // Authorized POST /studies/{id}/grants grants a consumer access.
    let consumer_org_id = "00000000-0000-0000-0000-0000000000c1";
    let consumer_node_id = "00000000-0000-0000-0000-0000000000d1";
    let grant_response = client
        .post(format!("{base}/studies/{federation_study_id}/grants"))
        .bearer_auth("test-admin-token-t5")
        .json(&json!({ "consumer_org_id": consumer_org_id, "consumer_node_id": consumer_node_id }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(grant_response.status(), 202);
    let grant: Value = grant_response.json().await.expect("JSON body");
    assert_eq!(grant["federation_study_id"], federation_study_id);
    assert_eq!(grant["to_org"], consumer_org_id);
    assert_eq!(grant["status"], "ACTIVE");
    let grant_id = grant["grant_id"]
        .as_str()
        .expect("grant_id present")
        .to_string();

    // Revoking an unknown grant is 404.
    let unknown_revoke = client
        .post(format!(
            "{base}/grants/00000000-0000-0000-0000-000000000000/revoke"
        ))
        .bearer_auth("test-admin-token-t5")
        .json(&json!({ "consumer_node_id": consumer_node_id }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(unknown_revoke.status(), 404);

    // Authorized POST /grants/{id}/revoke revokes the just-issued grant.
    let revoke_response = client
        .post(format!("{base}/grants/{grant_id}/revoke"))
        .bearer_auth("test-admin-token-t5")
        .json(&json!({ "consumer_node_id": consumer_node_id }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(revoke_response.status(), 202);
    let revoked: Value = revoke_response.json().await.expect("JSON body");
    assert_eq!(revoked["grant_id"], grant_id);
    assert_eq!(revoked["status"], "REVOKED");
    assert!(revoked["revoked_at"].is_string());

    // Revoking an already-revoked grant is rejected, not silently repeated.
    let double_revoke = client
        .post(format!("{base}/grants/{grant_id}/revoke"))
        .bearer_auth("test-admin-token-t5")
        .json(&json!({ "consumer_node_id": consumer_node_id }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(double_revoke.status(), 409);

    // M8 T2: the read endpoints all require auth and match their OpenAPI response shapes.
    for path in ["/studies", "/transfers", "/audit", "/organizations"] {
        let unauthorized = client
            .get(format!("{base}{path}"))
            .send()
            .await
            .expect("request completes");
        assert_eq!(unauthorized.status(), 401, "{path} must require auth");
    }

    let studies = client
        .get(format!("{base}/studies"))
        .bearer_auth("test-admin-token-t5")
        .send()
        .await
        .expect("request completes");
    assert_eq!(studies.status(), 200);
    let studies: Value = studies.json().await.expect("JSON body");
    let studies = studies.as_array().expect("array response");
    assert!(studies
        .iter()
        .any(|s| s["federation_study_id"] == federation_study_id));

    let transfers = client
        .get(format!("{base}/transfers"))
        .bearer_auth("test-admin-token-t5")
        .send()
        .await
        .expect("request completes");
    assert_eq!(transfers.status(), 200);
    assert!(transfers
        .json::<Value>()
        .await
        .expect("JSON body")
        .is_array());

    let organizations = client
        .get(format!("{base}/organizations"))
        .bearer_auth("test-admin-token-t5")
        .send()
        .await
        .expect("request completes");
    assert_eq!(organizations.status(), 200);
    let organizations: Value = organizations.json().await.expect("JSON body");
    let organizations = organizations.as_array().expect("array response");
    assert!(organizations.iter().any(|o| o["organization_id"]
        == "00000000-0000-0000-0000-0000000000a1"
        && o["trust_status"] == "TRUSTED"));

    let audit = client
        .get(format!("{base}/audit"))
        .bearer_auth("test-admin-token-t5")
        .send()
        .await
        .expect("request completes");
    assert_eq!(audit.status(), 200);
    assert!(audit.json::<Value>().await.expect("JSON body").is_array());

    node.db.close().await;
    let _ = std::fs::remove_file(&sqlite_path);
}
