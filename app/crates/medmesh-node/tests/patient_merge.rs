//! M8 T1 UC-17 acceptance (federated patient merge): two real nodes each independently
//! register a study under a different FPID for "the same patient," the initiator proposes a
//! merge, the counterparty accepts (or rejects), and on accept the dual-signed `PatientMerged`
//! commits to the real Substrate ledger with both `patient_aliases` mirrors reconciled locally
//! (ADR-0027, ADR-0045 item 1, ADR-0055). Gated on `MEDMESH_TEST_LEDGER_WS_URL`, since
//! `KnownPatients`/membership are ledger-derived.

use std::sync::{Arc, Mutex};

use ed25519_dalek::SigningKey;
use medmesh_ledger::SubstrateLedger;
use medmesh_ports::LedgerPort;
use serde_json::{json, Value};
use subxt::dynamic::Value as DynValue;
use subxt::ext::scale_value::Composite;
use subxt::{OnlineClient, SubstrateConfig};
use subxt_signer::sr25519::dev;

fn ledger_url() -> Option<String> {
    std::env::var("MEDMESH_TEST_LEDGER_WS_URL").ok()
}

fn id16(u: uuid::Uuid) -> [u8; 16] {
    *u.as_bytes()
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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

/// Polls the counterparty's `GET /merge-requests` until a pending row for `operation_id`
/// appears (the initiator's `RequestMerge` P2P notification is best-effort).
async fn wait_for_pending_merge_request(base: &str, token: &str, operation_id: &str) -> Value {
    let client = reqwest::Client::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let response = client
            .get(format!("{base}/merge-requests"))
            .bearer_auth(token)
            .send()
            .await
            .expect("GET /merge-requests");
        let list: Value = response.json().await.expect("JSON body");
        if let Some(found) = list
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["operation_id"] == operation_id))
        {
            return found.clone();
        }
        if tokio::time::Instant::now() >= deadline {
            panic!(
                "timed out waiting for a pending merge request {operation_id}, last list: {list}"
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// Polls a node's own `patient_aliases` table until `alias_patient_id` resolves.
async fn wait_for_patient_alias(pool: &sqlx::SqlitePool, alias_patient_id: &str) -> String {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT canonical_patient_id FROM patient_aliases WHERE alias_patient_id = ?",
        )
        .bind(alias_patient_id)
        .fetch_optional(pool)
        .await
        .expect("query patient_aliases");
        if let Some((canonical,)) = row {
            return canonical;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for a patient_aliases row for {alias_patient_id}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

type CollectedEvents = Arc<Mutex<Vec<(String, Composite<u32>)>>>;

fn spawn_event_collector(
    client: OnlineClient<SubstrateConfig>,
    ledger: Arc<SubstrateLedger>,
) -> (tokio::task::JoinHandle<()>, CollectedEvents) {
    let events: CollectedEvents = Arc::new(Mutex::new(Vec::new()));
    let events_clone = events.clone();
    let handle = tokio::spawn(async move {
        let Ok(mut stream) = client.blocks().subscribe_finalized().await else {
            return;
        };
        while let Some(block) = stream.next().await {
            let Ok(block) = block else { continue };
            let hash_hex = format!("0x{}", hex_encode(block.hash().as_ref()));
            if let Ok(decoded) = ledger.medmesh_events_in_block(&hash_hex).await {
                events_clone
                    .lock()
                    .unwrap()
                    .extend(decoded.into_iter().map(|e| (e.variant_name, e.fields)));
            }
        }
    });
    (handle, events)
}

async fn any_patient_merged_event(events: &CollectedEvents) -> bool {
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    events
        .lock()
        .unwrap()
        .iter()
        .any(|(name, _)| name == "PatientMerged")
}

struct TwoNodes {
    node_a: medmesh_node::BootedNode,
    node_b: medmesh_node::BootedNode,
    org_a: uuid::Uuid,
    org_b: uuid::Uuid,
    base_a: String,
    base_b: String,
    token_a: &'static str,
    token_b: &'static str,
    alias_patient_id: uuid::Uuid,
    canonical_patient_id: uuid::Uuid,
    sqlite_a: String,
    sqlite_b: String,
}

async fn setup_two_nodes_with_known_patients(test_name: &str) -> TwoNodes {
    let url = ledger_url().expect("ledger_url checked by caller");

    let key_env_a = format!("MEDMESH_NODE_TEST_KEY_{test_name}_A");
    let admin_env_a = format!("MEDMESH_NODE_TEST_ADMIN_TOKEN_{test_name}_A");
    let key_env_b = format!("MEDMESH_NODE_TEST_KEY_{test_name}_B");
    let admin_env_b = format!("MEDMESH_NODE_TEST_ADMIN_TOKEN_{test_name}_B");
    std::env::set_var(&key_env_a, "aa".repeat(32));
    std::env::set_var(&admin_env_a, "test-admin-token-a");
    std::env::set_var(&key_env_b, "bb".repeat(32));
    std::env::set_var(&admin_env_b, "test-admin-token-b");

    let org_a = uuid::Uuid::new_v4();
    let org_b = uuid::Uuid::new_v4();
    let key_a = signing_key_from_repeated_byte("aa");
    let key_b = signing_key_from_repeated_byte("bb");

    let client = OnlineClient::<SubstrateConfig>::from_url(&url)
        .await
        .expect("connect to real ledger node");
    seed_member(&client, org_a, key_a.verifying_key().to_bytes()).await;
    seed_member(&client, org_b, key_b.verifying_key().to_bytes()).await;

    let sqlite_a = temp_sqlite_path(&format!("{test_name}_a"));
    let config_a = medmesh_config::validate_config(&base_config(
        &sqlite_a,
        "00000000-0000-0000-0000-0000000e0001",
        &org_a.to_string(),
        &key_env_a,
        &admin_env_a,
        &url,
    ))
    .expect("node A config must validate");
    let node_a = medmesh_node::bootstrap(&config_a)
        .await
        .expect("node A bootstraps");

    let bootstrap_addr = format!("{}/p2p/{}", node_a.swarm_listen_addrs[0], node_a.peer_id);

    let sqlite_b = temp_sqlite_path(&format!("{test_name}_b"));
    let mut config_b_json = base_config(
        &sqlite_b,
        "00000000-0000-0000-0000-0000000e0002",
        &org_b.to_string(),
        &key_env_b,
        &admin_env_b,
        &url,
    );
    config_b_json["networking"]["bootstrap_peers"] = json!([bootstrap_addr]);
    let config_b =
        medmesh_config::validate_config(&config_b_json).expect("node B config must validate");
    let node_b = medmesh_node::bootstrap(&config_b)
        .await
        .expect("node B bootstraps");

    wait_for_peers(node_a.local_addr, 1).await;
    wait_for_peers(node_b.local_addr, 1).await;

    let alias_patient_id = uuid::Uuid::new_v4();
    let canonical_patient_id = uuid::Uuid::new_v4();

    let http = reqwest::Client::new();
    let base_a = format!("http://{}", node_a.local_addr);
    let base_b = format!("http://{}", node_b.local_addr);

    // Each org independently registers a study under "the same patient," minted with a
    // different FPID -- exactly UC-17's actor description.
    let reg_a = http
        .post(format!("{base_a}/studies"))
        .bearer_auth("test-admin-token-a")
        .json(&json!({
            "local_pacs_reference": format!("study-ref-{test_name}-a"),
            "source_pacs": "orthanc-a",
            "modality": "CT",
            "federation_patient_id": alias_patient_id
        }))
        .send()
        .await
        .expect("POST /studies (A)");
    assert_eq!(reg_a.status(), 201);

    let reg_b = http
        .post(format!("{base_b}/studies"))
        .bearer_auth("test-admin-token-b")
        .json(&json!({
            "local_pacs_reference": format!("study-ref-{test_name}-b"),
            "source_pacs": "orthanc-b",
            "modality": "MR",
            "federation_patient_id": canonical_patient_id
        }))
        .send()
        .await
        .expect("POST /studies (B)");
    assert_eq!(reg_b.status(), 201);

    TwoNodes {
        node_a,
        node_b,
        org_a,
        org_b,
        base_a,
        base_b,
        token_a: "test-admin-token-a",
        token_b: "test-admin-token-b",
        alias_patient_id,
        canonical_patient_id,
        sqlite_a,
        sqlite_b,
    }
}

#[tokio::test]
async fn accepted_merge_commits_dual_signed_and_reconciles_both_sides() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    let n = setup_two_nodes_with_known_patients("uc17accept").await;
    let http = reqwest::Client::new();

    let client = OnlineClient::<SubstrateConfig>::from_url(&url)
        .await
        .expect("connect to real ledger node for event collection");
    let probe_ledger = Arc::new(
        SubstrateLedger::connect(&url, signing_key_from_repeated_byte("aa"))
            .await
            .expect("probe ledger connects"),
    );
    let (collector_handle, collected_events) = spawn_event_collector(client, probe_ledger.clone());

    // Node A (initiator) proposes the merge to node B (counterparty).
    let request_response = http
        .post(format!("{}/merge-requests", n.base_a))
        .bearer_auth(n.token_a)
        .json(&json!({
            "alias_patient_id": n.alias_patient_id,
            "canonical_patient_id_candidate": n.canonical_patient_id,
            "counterparty_org_id": n.org_b,
            "counterparty_node_id": "00000000-0000-0000-0000-0000000e0002",
            "justification": "same DOB, same national ID, confirmed by radiology"
        }))
        .send()
        .await
        .expect("POST /merge-requests");
    assert_eq!(request_response.status(), 202);
    let sent: Value = request_response.json().await.expect("JSON body");
    let operation_id = sent["operation_id"].as_str().unwrap().to_string();

    // Node B sees the pending request and accepts it.
    let pending = wait_for_pending_merge_request(&n.base_b, n.token_b, &operation_id).await;
    assert_eq!(pending["requesting_org_id"], n.org_a.to_string());

    let accept_response = http
        .post(format!("{}/merge-requests/{operation_id}/accept", n.base_b))
        .bearer_auth(n.token_b)
        .send()
        .await
        .expect("POST /merge-requests/{id}/accept");
    assert_eq!(accept_response.status(), 200);

    // Both sides reconcile patient_aliases independently.
    let alias_str = n.alias_patient_id.to_string();
    let canonical_on_a = wait_for_patient_alias(&n.node_a.db, &alias_str).await;
    assert_eq!(canonical_on_a, n.canonical_patient_id.to_string());
    let canonical_on_b = wait_for_patient_alias(&n.node_b.db, &alias_str).await;
    assert_eq!(canonical_on_b, n.canonical_patient_id.to_string());

    // The dual-signed PatientMerged event actually landed on the real chain.
    let op_bytes = *uuid::Uuid::parse_str(&operation_id).unwrap().as_bytes();
    assert!(
        probe_ledger
            .is_submitted(medmesh_core::OperationId::from(uuid::Uuid::from_bytes(
                op_bytes
            )))
            .await,
        "PatientMerged must be submitted under the RequestMerge's operation_id"
    );
    assert!(
        any_patient_merged_event(&collected_events).await,
        "expected a finalized PatientMerged event"
    );

    collector_handle.abort();
    n.node_a.db.close().await;
    n.node_b.db.close().await;
    let _ = std::fs::remove_file(&n.sqlite_a);
    let _ = std::fs::remove_file(&n.sqlite_b);
}

#[tokio::test]
async fn rejected_merge_produces_no_ledger_event_and_no_alias() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    let n = setup_two_nodes_with_known_patients("uc17reject").await;
    let http = reqwest::Client::new();

    let client = OnlineClient::<SubstrateConfig>::from_url(&url)
        .await
        .expect("connect to real ledger node for event collection");
    let probe_ledger = Arc::new(
        SubstrateLedger::connect(&url, signing_key_from_repeated_byte("aa"))
            .await
            .expect("probe ledger connects"),
    );
    let (collector_handle, collected_events) = spawn_event_collector(client, probe_ledger.clone());

    let request_response = http
        .post(format!("{}/merge-requests", n.base_a))
        .bearer_auth(n.token_a)
        .json(&json!({
            "alias_patient_id": n.alias_patient_id,
            "canonical_patient_id_candidate": n.canonical_patient_id,
            "counterparty_org_id": n.org_b,
            "counterparty_node_id": "00000000-0000-0000-0000-0000000e0002",
            "justification": "possible duplicate, needs confirmation"
        }))
        .send()
        .await
        .expect("POST /merge-requests");
    assert_eq!(request_response.status(), 202);
    let sent: Value = request_response.json().await.expect("JSON body");
    let operation_id = sent["operation_id"].as_str().unwrap().to_string();

    wait_for_pending_merge_request(&n.base_b, n.token_b, &operation_id).await;

    let reject_response = http
        .post(format!("{}/merge-requests/{operation_id}/reject", n.base_b))
        .bearer_auth(n.token_b)
        .json(&json!({ "reason": "not the same patient" }))
        .send()
        .await
        .expect("POST /merge-requests/{id}/reject");
    assert_eq!(reject_response.status(), 200);

    // No PatientMerged ever lands, on either side's local patient_aliases.
    assert!(
        !any_patient_merged_event(&collected_events).await,
        "a rejected merge must never produce a PatientMerged event"
    );
    let alias_str = n.alias_patient_id.to_string();
    let row_a: Option<(String,)> = sqlx::query_as(
        "SELECT canonical_patient_id FROM patient_aliases WHERE alias_patient_id = ?",
    )
    .bind(&alias_str)
    .fetch_optional(&n.node_a.db)
    .await
    .expect("query patient_aliases (A)");
    assert!(
        row_a.is_none(),
        "no local alias row on the initiator side after a reject"
    );
    let row_b: Option<(String,)> = sqlx::query_as(
        "SELECT canonical_patient_id FROM patient_aliases WHERE alias_patient_id = ?",
    )
    .bind(&alias_str)
    .fetch_optional(&n.node_b.db)
    .await
    .expect("query patient_aliases (B)");
    assert!(
        row_b.is_none(),
        "no local alias row on the counterparty side after a reject"
    );

    collector_handle.abort();
    n.node_a.db.close().await;
    n.node_b.db.close().await;
    let _ = std::fs::remove_file(&n.sqlite_a);
    let _ = std::fs::remove_file(&n.sqlite_b);
}
