//! M8 T1 UC-16 acceptance ("follow the chain"): a Consumer holding an FPID discovers every
//! custodian that registered a study under it (`GET /patients/{fpid}/studies`, ADR-0026/
//! ADR-0057) and sends an **independent** pull to each -- a flat fan-out, never a relay. Each
//! custodian authorizes independently; partial fulfillment (one grants, one never acts) is the
//! normal, expected outcome, not an error. Three real nodes (one Consumer, two independent
//! Custodians), mock PACS, real dispatch coordinator, real Substrate ledger -- gated on
//! `MEDMESH_TEST_LEDGER_WS_URL`, since chain discovery and membership are both ledger-derived.

use ed25519_dalek::SigningKey;
use serde_json::{json, Value};
use subxt::dynamic::Value as DynValue;
use subxt::{OnlineClient, SubstrateConfig};
use subxt_signer::sr25519::dev;

fn ledger_url() -> Option<String> {
    std::env::var("MEDMESH_TEST_LEDGER_WS_URL").ok()
}

fn id16(u: uuid::Uuid) -> [u8; 16] {
    *u.as_bytes()
}

fn signing_key_from_repeated_byte(byte_hex: &str) -> SigningKey {
    let hex = byte_hex.repeat(32);
    let mut bytes = [0u8; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
    }
    SigningKey::from_bytes(&bytes)
}

async fn seed_member(
    client: &OnlineClient<SubstrateConfig>,
    org_id: uuid::Uuid,
    public_key: [u8; 32],
) {
    let alice = dev::alice();
    let inner_call = DynValue::unnamed_variant(
        "MedMeshLedger",
        [DynValue::unnamed_variant(
            "set_member",
            [
                DynValue::from_bytes(id16(org_id)),
                DynValue::from_bytes(public_key),
            ],
        )],
    );
    let tx = subxt::dynamic::tx("Sudo", "sudo", vec![inner_call]);
    let progress = client
        .tx()
        .sign_and_submit_then_watch_default(&tx, &alice)
        .await
        .expect("submit sudo(set_member)");
    progress
        .wait_for_finalized_success()
        .await
        .expect("sudo(set_member) finalized");
}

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

fn base_config(
    sqlite_path: &str,
    node_id: &str,
    org_id: &str,
    key_env: &str,
    admin_token_env: &str,
    ws_url: &str,
) -> Value {
    json!({
        "node_identity": {
            "node_id": node_id,
            "organization_id": org_id,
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
            "rpc_url": "http://127.0.0.1:1",
            "ws_url": ws_url,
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

async fn wait_for_peers(local_addr: std::net::SocketAddr, want_at_least: u64) -> Value {
    let url = format!("http://{local_addr}/health");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let response = reqwest::get(&url).await.expect("GET /health");
        let body: Value = response.json().await.expect("Health body should be JSON");
        if body["peers"].as_u64().unwrap_or(0) >= want_at_least {
            return body;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for peers >= {want_at_least}, last body: {body}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// Polls the Consumer's `GET /patients/{fpid}/studies` until both custodians' studies appear
/// (chain discovery lags ledger finality slightly).
async fn wait_for_discovered_studies(
    base: &str,
    token: &str,
    federation_patient_id: &str,
    want_at_least: usize,
) -> Vec<Value> {
    let client = reqwest::Client::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let response = client
            .get(format!("{base}/patients/{federation_patient_id}/studies"))
            .bearer_auth(token)
            .send()
            .await
            .expect("GET /patients/{fpid}/studies");
        let list: Value = response.json().await.expect("JSON body");
        let rows = list.as_array().cloned().unwrap_or_default();
        if rows.len() >= want_at_least {
            return rows;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for {want_at_least} discovered studies, last list: {list}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

async fn wait_for_inbound_access_request(
    base: &str,
    token: &str,
    federation_study_id: &str,
) -> Value {
    let client = reqwest::Client::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let response = client
            .get(format!("{base}/access-requests"))
            .bearer_auth(token)
            .send()
            .await
            .expect("GET /access-requests");
        let list: Value = response.json().await.expect("JSON body");
        if let Some(found) = list.as_array().and_then(|rows| {
            rows.iter()
                .find(|row| row["federation_study_id"] == federation_study_id)
        }) {
            return found.clone();
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for an inbound access_request for {federation_study_id}, last list: {list}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

async fn wait_for_transfer_completed(
    pool: &sqlx::SqlitePool,
    federation_study_id: &str,
) -> (i64, i64) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let row: Option<(String, i64, Option<i64>)> = sqlx::query_as(
            "SELECT status, bytes_transferred, total_bytes FROM transfer_sessions
             WHERE federation_study_id = ?",
        )
        .bind(federation_study_id)
        .fetch_optional(pool)
        .await
        .expect("query transfer_sessions");

        if let Some((status, bytes_transferred, total_bytes)) = &row {
            if status == "COMPLETED" {
                return (
                    *bytes_transferred,
                    total_bytes.expect("total_bytes set once known"),
                );
            }
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for transfer_sessions to complete, last row: {row:?}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn independent_fan_out_with_partial_fulfillment() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    std::env::set_var("MEDMESH_NODE_TEST_KEY_UC16_A", "e1".repeat(32));
    std::env::set_var("MEDMESH_NODE_TEST_ADMIN_TOKEN_UC16_A", "test-admin-token-a");
    std::env::set_var("MEDMESH_NODE_TEST_KEY_UC16_B", "e2".repeat(32));
    std::env::set_var("MEDMESH_NODE_TEST_ADMIN_TOKEN_UC16_B", "test-admin-token-b");
    std::env::set_var("MEDMESH_NODE_TEST_KEY_UC16_CONS", "e3".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC16_CONS",
        "test-admin-token-cons",
    );

    let org_a = uuid::Uuid::new_v4();
    let org_b = uuid::Uuid::new_v4();
    let consumer_org = uuid::Uuid::new_v4();
    let key_a = signing_key_from_repeated_byte("e1");
    let key_b = signing_key_from_repeated_byte("e2");
    let key_cons = signing_key_from_repeated_byte("e3");

    let client = OnlineClient::<SubstrateConfig>::from_url(&url)
        .await
        .expect("connect to real ledger node");
    seed_member(&client, org_a, key_a.verifying_key().to_bytes()).await;
    seed_member(&client, org_b, key_b.verifying_key().to_bytes()).await;
    seed_member(&client, consumer_org, key_cons.verifying_key().to_bytes()).await;

    // Two independent custodians -- neither knows about the other.
    let sqlite_a = temp_sqlite_path("uc16_a");
    let config_a = medmesh_config::validate_config(&base_config(
        &sqlite_a,
        "00000000-0000-0000-0000-000000100001",
        &org_a.to_string(),
        "MEDMESH_NODE_TEST_KEY_UC16_A",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC16_A",
        &url,
    ))
    .expect("custodian A config must validate");
    let node_a = medmesh_node::bootstrap(&config_a)
        .await
        .expect("custodian A bootstraps");

    let sqlite_b = temp_sqlite_path("uc16_b");
    let config_b = medmesh_config::validate_config(&base_config(
        &sqlite_b,
        "00000000-0000-0000-0000-000000100002",
        &org_b.to_string(),
        "MEDMESH_NODE_TEST_KEY_UC16_B",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC16_B",
        &url,
    ))
    .expect("custodian B config must validate");
    let node_b = medmesh_node::bootstrap(&config_b)
        .await
        .expect("custodian B bootstraps");

    // Consumer directly dials BOTH custodians (flat fan-out, ADR-0026 -- no relay through
    // either custodian, and neither custodian needs to know about the other).
    let addr_a = format!("{}/p2p/{}", node_a.swarm_listen_addrs[0], node_a.peer_id);
    let addr_b = format!("{}/p2p/{}", node_b.swarm_listen_addrs[0], node_b.peer_id);
    let sqlite_cons = temp_sqlite_path("uc16_cons");
    let mut config_cons_json = base_config(
        &sqlite_cons,
        "00000000-0000-0000-0000-000000100003",
        &consumer_org.to_string(),
        "MEDMESH_NODE_TEST_KEY_UC16_CONS",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC16_CONS",
        &url,
    );
    config_cons_json["networking"]["bootstrap_peers"] = json!([addr_a, addr_b]);
    let config_cons =
        medmesh_config::validate_config(&config_cons_json).expect("consumer config must validate");
    let node_cons = medmesh_node::bootstrap(&config_cons)
        .await
        .expect("consumer node bootstraps");

    wait_for_peers(node_a.local_addr, 1).await;
    wait_for_peers(node_b.local_addr, 1).await;
    wait_for_peers(node_cons.local_addr, 2).await;

    let fixture_path = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/study_instance_a.dcm"
    ));
    let mock_pacs_a = node_a
        .pacs
        .as_any()
        .downcast_ref::<medmesh_pacs::MockPacs>()
        .expect("custodian A is configured with the mock PACS backend");
    mock_pacs_a.register_study(
        "study-ref-uc16-a",
        vec![fixture_path.clone()],
        Some("CT".to_string()),
    );
    let mock_pacs_b = node_b
        .pacs
        .as_any()
        .downcast_ref::<medmesh_pacs::MockPacs>()
        .expect("custodian B is configured with the mock PACS backend");
    mock_pacs_b.register_study(
        "study-ref-uc16-b",
        vec![fixture_path],
        Some("MR".to_string()),
    );

    let http = reqwest::Client::new();
    let base_a = format!("http://{}", node_a.local_addr);
    let base_b = format!("http://{}", node_b.local_addr);
    let base_cons = format!("http://{}", node_cons.local_addr);
    let token_a = "test-admin-token-a";
    let token_b = "test-admin-token-b";
    let token_cons = "test-admin-token-cons";

    // Both orgs independently register a study under the SAME FPID -- "the same patient,"
    // federated by two custodians who've never coordinated with each other.
    let shared_patient_id = uuid::Uuid::new_v4();

    let reg_a = http
        .post(format!("{base_a}/studies"))
        .bearer_auth(token_a)
        .json(&json!({
            "local_pacs_reference": "study-ref-uc16-a",
            "source_pacs": "orthanc-a",
            "modality": "CT",
            "federation_patient_id": shared_patient_id
        }))
        .send()
        .await
        .expect("POST /studies (A)");
    assert_eq!(reg_a.status(), 201);
    let study_a: Value = reg_a.json().await.expect("JSON body");
    let federation_study_id_a = study_a["federation_study_id"].as_str().unwrap().to_string();

    let reg_b = http
        .post(format!("{base_b}/studies"))
        .bearer_auth(token_b)
        .json(&json!({
            "local_pacs_reference": "study-ref-uc16-b",
            "source_pacs": "orthanc-b",
            "modality": "MR",
            "federation_patient_id": shared_patient_id
        }))
        .send()
        .await
        .expect("POST /studies (B)");
    assert_eq!(reg_b.status(), 201);
    let study_b: Value = reg_b.json().await.expect("JSON body");
    let federation_study_id_b = study_b["federation_study_id"].as_str().unwrap().to_string();

    // The Consumer "follows the chain": discovers BOTH custodians for the shared FPID.
    let discovered =
        wait_for_discovered_studies(&base_cons, token_cons, &shared_patient_id.to_string(), 2)
            .await;
    let study_ids: Vec<String> = discovered
        .iter()
        .map(|row| row["federation_study_id"].as_str().unwrap().to_string())
        .collect();
    assert!(study_ids.contains(&federation_study_id_a));
    assert!(study_ids.contains(&federation_study_id_b));

    // Independent pulls to each -- a flat fan-out, not a relay through either custodian.
    let request_a = http
        .post(format!("{base_cons}/transfers"))
        .bearer_auth(token_cons)
        .json(&json!({
            "federation_study_id": federation_study_id_a,
            "custodian_org_id": org_a,
            "custodian_node_id": "00000000-0000-0000-0000-000000100001"
        }))
        .send()
        .await
        .expect("POST /transfers (to A)");
    assert_eq!(request_a.status(), 201);
    let request_a: Value = request_a.json().await.expect("JSON body");
    let request_a_id = request_a["request_id"].as_str().unwrap().to_string();

    let request_b = http
        .post(format!("{base_cons}/transfers"))
        .bearer_auth(token_cons)
        .json(&json!({
            "federation_study_id": federation_study_id_b,
            "custodian_org_id": org_b,
            "custodian_node_id": "00000000-0000-0000-0000-000000100002"
        }))
        .send()
        .await
        .expect("POST /transfers (to B)");
    assert_eq!(request_b.status(), 201);

    // Custodian A grants independently -- its decision is entirely its own.
    wait_for_inbound_access_request(&base_a, token_a, &federation_study_id_a).await;
    let grant_a = http
        .post(format!("{base_a}/studies/{federation_study_id_a}/grants"))
        .bearer_auth(token_a)
        .json(&json!({
            "consumer_org_id": consumer_org,
            "consumer_node_id": "00000000-0000-0000-0000-000000100003",
            "in_response_to": request_a_id
        }))
        .send()
        .await
        .expect("POST /grants (A)");
    assert_eq!(grant_a.status(), 202);

    // Custodian B never acts -- partial fulfillment, the normal outcome per ADR-0026, not an
    // error. Its access_request stays PENDING and no bytes ever move for it.
    let inbound_b = wait_for_inbound_access_request(&base_b, token_b, &federation_study_id_b).await;
    assert_eq!(inbound_b["status"], "PENDING");

    // A's transfer completes end-to-end; B's never even starts -- neither is contingent on the
    // other (ADR-0026: no custodian's grant is contingent on another's).
    let (bytes_a, total_a) = wait_for_transfer_completed(&node_a.db, &federation_study_id_a).await;
    assert_eq!(bytes_a, total_a);
    let (cons_bytes_a, cons_total_a) =
        wait_for_transfer_completed(&node_cons.db, &federation_study_id_a).await;
    assert_eq!(cons_bytes_a, cons_total_a);

    let no_session_b: Option<(String,)> =
        sqlx::query_as("SELECT status FROM transfer_sessions WHERE federation_study_id = ?")
            .bind(&federation_study_id_b)
            .fetch_optional(&node_cons.db)
            .await
            .expect("query transfer_sessions (B, consumer side)");
    assert!(
        no_session_b.is_none(),
        "B's study must never have started transferring: {no_session_b:?}"
    );

    node_a.db.close().await;
    node_b.db.close().await;
    node_cons.db.close().await;
    let _ = std::fs::remove_file(&sqlite_a);
    let _ = std::fs::remove_file(&sqlite_b);
    let _ = std::fs::remove_file(&sqlite_cons);
}
