//! M8 T1 UC-15 acceptance (identified pull with patient matching): a deterministic match
//! (national ID present) resolves automatically, no operator action, then the pull proceeds
//! exactly like an ordinary request-first transfer. A non-deterministic match (no national ID)
//! is queued for the operator (`POST /access-requests/{id}/match`) and ADR-0048's two-person-
//! review gate rejects a grant issued by the same acting-user who confirmed the match. Gated on
//! `MEDMESH_TEST_LEDGER_WS_URL`, since membership is ledger-derived.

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

/// Polls until the Custodian's INBOUND access_request for `federation_study_id` shows a
/// `match_type` (i.e. the dispatch coordinator's deterministic auto-match has run).
async fn wait_for_matched(base: &str, token: &str, federation_study_id: &str) -> Value {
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
            rows.iter().find(|row| {
                row["federation_study_id"] == federation_study_id && !row["match_type"].is_null()
            })
        }) {
            return found.clone();
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for a matched access_request for {federation_study_id}, last list: {list}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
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

struct TwoNodes {
    node_cust: medmesh_node::BootedNode,
    node_cons: medmesh_node::BootedNode,
    custodian_org: uuid::Uuid,
    base_cust: String,
    base_cons: String,
    cust_token: &'static str,
    cons_token: &'static str,
    sqlite_cust: String,
    sqlite_cons: String,
}

async fn setup_two_nodes(test_name: &str, fixture_ref: &str) -> TwoNodes {
    let url = ledger_url().expect("ledger_url checked by caller");

    let key_env_cust = format!("MEDMESH_NODE_TEST_KEY_{test_name}_CUST");
    let admin_env_cust = format!("MEDMESH_NODE_TEST_ADMIN_TOKEN_{test_name}_CUST");
    let key_env_cons = format!("MEDMESH_NODE_TEST_KEY_{test_name}_CONS");
    let admin_env_cons = format!("MEDMESH_NODE_TEST_ADMIN_TOKEN_{test_name}_CONS");
    std::env::set_var(&key_env_cust, "cc".repeat(32));
    std::env::set_var(&admin_env_cust, "test-admin-token-cust");
    std::env::set_var(&key_env_cons, "dd".repeat(32));
    std::env::set_var(&admin_env_cons, "test-admin-token-cons");

    let custodian_org = uuid::Uuid::new_v4();
    let consumer_org = uuid::Uuid::new_v4();
    let custodian_key = signing_key_from_repeated_byte("cc");
    let consumer_key = signing_key_from_repeated_byte("dd");

    let client = OnlineClient::<SubstrateConfig>::from_url(&url)
        .await
        .expect("connect to real ledger node");
    seed_member(
        &client,
        custodian_org,
        custodian_key.verifying_key().to_bytes(),
    )
    .await;
    seed_member(
        &client,
        consumer_org,
        consumer_key.verifying_key().to_bytes(),
    )
    .await;

    let sqlite_cust = temp_sqlite_path(&format!("{test_name}_cust"));
    let config_cust = medmesh_config::validate_config(&base_config(
        &sqlite_cust,
        "00000000-0000-0000-0000-0000000f0001",
        &custodian_org.to_string(),
        &key_env_cust,
        &admin_env_cust,
        &url,
    ))
    .expect("custodian config must validate");
    let node_cust = medmesh_node::bootstrap(&config_cust)
        .await
        .expect("custodian node bootstraps");

    let bootstrap_addr = format!(
        "{}/p2p/{}",
        node_cust.swarm_listen_addrs[0], node_cust.peer_id
    );

    let sqlite_cons = temp_sqlite_path(&format!("{test_name}_cons"));
    let mut config_cons_json = base_config(
        &sqlite_cons,
        "00000000-0000-0000-0000-0000000f0002",
        &consumer_org.to_string(),
        &key_env_cons,
        &admin_env_cons,
        &url,
    );
    config_cons_json["networking"]["bootstrap_peers"] = json!([bootstrap_addr]);
    let config_cons =
        medmesh_config::validate_config(&config_cons_json).expect("consumer config must validate");
    let node_cons = medmesh_node::bootstrap(&config_cons)
        .await
        .expect("consumer node bootstraps");

    wait_for_peers(node_cust.local_addr, 1).await;
    wait_for_peers(node_cons.local_addr, 1).await;

    let mock_pacs = node_cust
        .pacs
        .as_any()
        .downcast_ref::<medmesh_pacs::MockPacs>()
        .expect("custodian is configured with the mock PACS backend");
    let fixture_path = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/study_instance_a.dcm"
    ));
    mock_pacs.register_study(fixture_ref, vec![fixture_path], Some("CT".to_string()));

    let base_cust = format!("http://{}", node_cust.local_addr);
    let base_cons = format!("http://{}", node_cons.local_addr);

    TwoNodes {
        node_cust,
        node_cons,
        custodian_org,
        base_cust,
        base_cons,
        cust_token: "test-admin-token-cust",
        cons_token: "test-admin-token-cons",
        sqlite_cust,
        sqlite_cons,
    }
}

#[tokio::test]
async fn deterministic_match_resolves_automatically_and_transfer_completes() {
    let Some(_url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    let n = setup_two_nodes("uc15det", "study-ref-uc15det").await;
    let http = reqwest::Client::new();

    let register_response = http
        .post(format!("{}/studies", n.base_cust))
        .bearer_auth(n.cust_token)
        .json(&json!({
            "local_pacs_reference": "study-ref-uc15det",
            "source_pacs": "orthanc-custodian",
            "modality": "CT"
        }))
        .send()
        .await
        .expect("POST /studies");
    assert_eq!(register_response.status(), 201);
    let study: Value = register_response.json().await.expect("JSON body");
    let federation_study_id = study["federation_study_id"]
        .as_str()
        .expect("federation_study_id present")
        .to_string();

    // Identified pull WITH a national_id -- must resolve deterministically, no operator action.
    let request_response = http
        .post(format!("{}/transfers", n.base_cons))
        .bearer_auth(n.cons_token)
        .json(&json!({
            "federation_study_id": federation_study_id,
            "custodian_org_id": n.custodian_org,
            "custodian_node_id": "00000000-0000-0000-0000-0000000f0001",
            "patient_matching_payload": {
                "name": "Jane Doe",
                "date_of_birth": "1980-01-01",
                "sex": "F",
                "national_id": { "assigning_authority": "US-SSN", "value": "123-45-6789" }
            }
        }))
        .send()
        .await
        .expect("POST /transfers");
    assert_eq!(request_response.status(), 201);
    let request: Value = request_response.json().await.expect("JSON body");
    let request_id = request["request_id"].as_str().unwrap().to_string();

    let matched = wait_for_matched(&n.base_cust, n.cust_token, &federation_study_id).await;
    assert_eq!(matched["match_type"], "DETERMINISTIC");
    assert!(
        matched["matched_by_user"].is_null(),
        "no human involved in a deterministic match"
    );
    assert!(!matched["federation_patient_id"].is_null());

    // Custodian grants normally -- no ADR-0048 restriction for a deterministic match.
    let grant_response = http
        .post(format!(
            "{}/studies/{federation_study_id}/grants",
            n.base_cust
        ))
        .bearer_auth(n.cust_token)
        .json(&json!({
            "consumer_org_id": request["counterparty_org_id"],
            "consumer_node_id": "00000000-0000-0000-0000-0000000f0002",
            "in_response_to": request_id
        }))
        .send()
        .await
        .expect("POST /grants");
    assert_eq!(grant_response.status(), 202);

    let (cust_bytes, cust_total) =
        wait_for_transfer_completed(&n.node_cust.db, &federation_study_id).await;
    assert_eq!(cust_bytes, cust_total);
    let (cons_bytes, cons_total) =
        wait_for_transfer_completed(&n.node_cons.db, &federation_study_id).await;
    assert_eq!(cons_bytes, cons_total);

    n.node_cust.db.close().await;
    n.node_cons.db.close().await;
    let _ = std::fs::remove_file(&n.sqlite_cust);
    let _ = std::fs::remove_file(&n.sqlite_cons);
}

#[tokio::test]
async fn non_deterministic_match_requires_a_second_distinct_acting_user() {
    let Some(_url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    let n = setup_two_nodes("uc15nondet", "study-ref-uc15nondet").await;
    let http = reqwest::Client::new();

    let register_response = http
        .post(format!("{}/studies", n.base_cust))
        .bearer_auth(n.cust_token)
        .json(&json!({
            "local_pacs_reference": "study-ref-uc15nondet",
            "source_pacs": "orthanc-custodian",
            "modality": "CT"
        }))
        .send()
        .await
        .expect("POST /studies");
    assert_eq!(register_response.status(), 201);
    let study: Value = register_response.json().await.expect("JSON body");
    let federation_study_id = study["federation_study_id"]
        .as_str()
        .expect("federation_study_id present")
        .to_string();

    // Identified pull with NO national_id -- must NOT auto-match.
    let request_response = http
        .post(format!("{}/transfers", n.base_cons))
        .bearer_auth(n.cons_token)
        .json(&json!({
            "federation_study_id": federation_study_id,
            "custodian_org_id": n.custodian_org,
            "custodian_node_id": "00000000-0000-0000-0000-0000000f0001",
            "patient_matching_payload": {
                "name": "John Smith",
                "date_of_birth": "1975-06-15",
                "sex": "M"
            }
        }))
        .send()
        .await
        .expect("POST /transfers");
    assert_eq!(request_response.status(), 201);
    let request: Value = request_response.json().await.expect("JSON body");
    let request_id = request["request_id"].as_str().unwrap().to_string();

    let inbound =
        wait_for_inbound_access_request(&n.base_cust, n.cust_token, &federation_study_id).await;
    assert!(
        inbound["match_type"].is_null(),
        "no national_id must never auto-match"
    );

    // Operator A confirms the match (mints a new FPID -- first-ever contact).
    let http_client = reqwest::Client::new();
    let match_response = http_client
        .post(format!(
            "{}/access-requests/{request_id}/match",
            n.base_cust
        ))
        .bearer_auth(n.cust_token)
        .header("X-MedMesh-Acting-User", "operator-a")
        .json(&json!({ "mint_new": true }))
        .send()
        .await
        .expect("POST /access-requests/{id}/match");
    assert_eq!(match_response.status(), 200);
    let matched: Value = match_response.json().await.expect("JSON body");
    assert_eq!(matched["match_type"], "NON_DETERMINISTIC");
    assert_eq!(matched["matched_by_user"], "operator-a");

    // ADR-0048: the SAME acting-user issuing the grant must be rejected.
    let same_user_grant = http_client
        .post(format!(
            "{}/studies/{federation_study_id}/grants",
            n.base_cust
        ))
        .bearer_auth(n.cust_token)
        .header("X-MedMesh-Acting-User", "operator-a")
        .json(&json!({
            "consumer_org_id": request["counterparty_org_id"],
            "consumer_node_id": "00000000-0000-0000-0000-0000000f0002",
            "in_response_to": request_id
        }))
        .send()
        .await
        .expect("POST /grants (same user)");
    assert_eq!(
        same_user_grant.status(),
        400,
        "the same acting-user must not be able to grant a non-deterministic match"
    );

    // A distinct acting-user succeeds.
    let distinct_user_grant = http_client
        .post(format!(
            "{}/studies/{federation_study_id}/grants",
            n.base_cust
        ))
        .bearer_auth(n.cust_token)
        .header("X-MedMesh-Acting-User", "operator-b")
        .json(&json!({
            "consumer_org_id": request["counterparty_org_id"],
            "consumer_node_id": "00000000-0000-0000-0000-0000000f0002",
            "in_response_to": request_id
        }))
        .send()
        .await
        .expect("POST /grants (distinct user)");
    assert_eq!(distinct_user_grant.status(), 202);
    let grant: Value = distinct_user_grant.json().await.expect("JSON body");
    assert_eq!(grant["non_deterministic_match"], true);

    let (cust_bytes, cust_total) =
        wait_for_transfer_completed(&n.node_cust.db, &federation_study_id).await;
    assert_eq!(cust_bytes, cust_total);
    let (cons_bytes, cons_total) =
        wait_for_transfer_completed(&n.node_cons.db, &federation_study_id).await;
    assert_eq!(cons_bytes, cons_total);

    n.node_cust.db.close().await;
    n.node_cons.db.close().await;
    let _ = std::fs::remove_file(&n.sqlite_cust);
    let _ = std::fs::remove_file(&n.sqlite_cons);
}
