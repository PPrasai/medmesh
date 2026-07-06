//! M8 T1 UC-18 acceptance (part B, app-layer auto-release): an emergency `POST /transfers`
//! against a Custodian with `sharing.emergency_auto_release: true` auto-grants and auto-pushes
//! immediately -- no operator ever calls `POST /studies/{id}/grants`. Two real nodes, mock PACS,
//! real dispatch coordinator, real Substrate ledger -- gated on `MEDMESH_TEST_LEDGER_WS_URL` like
//! `transfer_request_first.rs`, since membership is ledger-derived and `AccessGranted.emergency`
//! must actually land on-chain (ADR-0053).

use std::sync::{Arc, Mutex};

use ed25519_dalek::SigningKey;
use medmesh_ledger::SubstrateLedger;
use medmesh_ports::LedgerPort;
use serde_json::{json, Value};
use subxt::dynamic::Value as DynValue;
use subxt::ext::scale_value::{Composite, Primitive, ValueDef};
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

/// Duplicated across every real-ledger test binary (no shared test-utils crate, not worth
/// adding for one helper): registers `org_id`'s Ed25519 public key as an Active member via the
/// Root-only `set_member` call.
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

/// Same shape as `transfer_request_first.rs`'s `base_config`, except `sharing` carries the two
/// UC-18-relevant flags as caller-supplied parameters.
#[allow(clippy::too_many_arguments)]
fn base_config(
    sqlite_path: &str,
    node_id: &str,
    org_id: &str,
    key_env: &str,
    admin_token_env: &str,
    ws_url: &str,
    emergency_auto_release: bool,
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
            "emergency_auto_release": emergency_auto_release,
            "emergency_access_ttl_ms": if emergency_auto_release { json!(3600000) } else { Value::Null },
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

/// Polls the Custodian's own `access_grants` table until a row for `federation_study_id`
/// appears -- proves the auto-release path created a local grant record with no operator ever
/// calling `POST /studies/{id}/grants`.
async fn wait_for_auto_grant(pool: &sqlx::SqlitePool, federation_study_id: &str) -> (String, i64) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let row: Option<(String, i64)> = sqlx::query_as(
            "SELECT grant_id, emergency FROM access_grants WHERE federation_study_id = ?",
        )
        .bind(federation_study_id)
        .fetch_optional(pool)
        .await
        .expect("query access_grants");
        if let Some(row) = row {
            return row;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for an auto-released grant for {federation_study_id}");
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

/// Waits for a finalized `AccessGranted` event whose `federation_study_id` field matches, then
/// returns its `emergency` field's decoded bool -- proves ADR-0053's fix (the flag actually
/// reaching the chain) on real two-node wiring, not just the direct-submit test in
/// `medmesh-ledger`.
async fn wait_for_access_granted_emergency_flag(
    events: &CollectedEvents,
    study_id_bytes: [u8; 16],
) -> bool {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        {
            let collected = events.lock().unwrap();
            for (name, fields) in collected.iter() {
                if name != "AccessGranted" {
                    continue;
                }
                let Composite::Named(pairs) = fields else {
                    continue;
                };
                let Some((_, study_value)) = pairs.iter().find(|(n, _)| n == "federation_study_id")
                else {
                    continue;
                };
                let ValueDef::Composite(Composite::Unnamed(items)) = &study_value.value else {
                    continue;
                };
                if items.len() != 16 {
                    continue;
                }
                let mut got = [0u8; 16];
                let mut ok = true;
                for (i, item) in items.iter().enumerate() {
                    if let ValueDef::Primitive(Primitive::U128(b)) = &item.value {
                        got[i] = *b as u8;
                    } else {
                        ok = false;
                        break;
                    }
                }
                if !ok || got != study_id_bytes {
                    continue;
                }
                let Some((_, emergency_value)) = pairs.iter().find(|(n, _)| n == "emergency")
                else {
                    continue;
                };
                if let ValueDef::Primitive(Primitive::Bool(b)) = emergency_value.value {
                    return b;
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for a finalized AccessGranted event for this study");
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

#[tokio::test]
async fn emergency_request_auto_releases_with_no_operator_grant_call() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    std::env::set_var("MEDMESH_NODE_TEST_KEY_UC18_CUST", "88".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC18_CUST",
        "test-admin-token-uc18-cust",
    );
    std::env::set_var("MEDMESH_NODE_TEST_KEY_UC18_CONS", "99".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC18_CONS",
        "test-admin-token-uc18-cons",
    );

    let custodian_org = uuid::Uuid::new_v4();
    let consumer_org = uuid::Uuid::new_v4();
    let custodian_key = signing_key_from_repeated_byte("88");
    let consumer_key = signing_key_from_repeated_byte("99");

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

    let probe_ledger = Arc::new(
        SubstrateLedger::connect(&url, custodian_key.clone())
            .await
            .expect("probe ledger connects"),
    );
    let (collector_handle, collected_events) =
        spawn_event_collector(client.clone(), probe_ledger.clone());

    let sqlite_cust = temp_sqlite_path("uc18_cust");
    let config_cust = medmesh_config::validate_config(&base_config(
        &sqlite_cust,
        "00000000-0000-0000-0000-0000000d0001",
        &custodian_org.to_string(),
        "MEDMESH_NODE_TEST_KEY_UC18_CUST",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC18_CUST",
        &url,
        true, // emergency_auto_release opted in on the Custodian
    ))
    .expect("custodian config must validate");
    let node_cust = medmesh_node::bootstrap(&config_cust)
        .await
        .expect("custodian node bootstraps");

    let bootstrap_addr = format!(
        "{}/p2p/{}",
        node_cust.swarm_listen_addrs[0], node_cust.peer_id
    );

    let sqlite_cons = temp_sqlite_path("uc18_cons");
    let mut config_cons_json = base_config(
        &sqlite_cons,
        "00000000-0000-0000-0000-0000000d0002",
        &consumer_org.to_string(),
        "MEDMESH_NODE_TEST_KEY_UC18_CONS",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC18_CONS",
        &url,
        false,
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
    mock_pacs.register_study("study-ref-uc18", vec![fixture_path], Some("CT".to_string()));

    let http = reqwest::Client::new();
    let base_cust = format!("http://{}", node_cust.local_addr);
    let base_cons = format!("http://{}", node_cons.local_addr);
    let cust_token = "test-admin-token-uc18-cust";
    let cons_token = "test-admin-token-uc18-cons";

    // 1. Custodian registers the study.
    let register_response = http
        .post(format!("{base_cust}/studies"))
        .bearer_auth(cust_token)
        .json(&json!({
            "local_pacs_reference": "study-ref-uc18",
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
    let study_id_bytes = *uuid::Uuid::parse_str(&federation_study_id)
        .unwrap()
        .as_bytes();

    // 2. Consumer sends an EMERGENCY pull with a mandatory justification. No POST /grants call
    // ever happens in this test -- the Custodian's dispatch coordinator must auto-release on
    // its own upon receiving the RequestTransfer notification.
    let request_response = http
        .post(format!("{base_cons}/transfers"))
        .bearer_auth(cons_token)
        .json(&json!({
            "federation_study_id": federation_study_id,
            "custodian_org_id": custodian_org,
            "custodian_node_id": "00000000-0000-0000-0000-0000000d0001",
            "emergency": true,
            "reason_for_access": "trauma, unresponsive patient"
        }))
        .send()
        .await
        .expect("POST /transfers");
    assert_eq!(request_response.status(), 201);
    let request: Value = request_response.json().await.expect("JSON body");
    assert_eq!(request["emergency"], true);

    // 3. The Custodian auto-grants -- a local access_grants row appears with no operator action.
    let (grant_id, emergency_flag) = wait_for_auto_grant(&node_cust.db, &federation_study_id).await;
    assert_eq!(
        emergency_flag, 1,
        "the auto-released grant must be flagged emergency"
    );

    // 3b. M8 T2/ADR-0054: the mandatory post-hoc review record lands in the Custodian's local
    // audit trail, attributed to the automated trigger (ADR-0042 `system:` convention) rather
    // than a fabricated operator identity.
    let cust_audit: Value = http
        .get(format!("{base_cust}/audit"))
        .bearer_auth(cust_token)
        .send()
        .await
        .expect("GET /audit")
        .json()
        .await
        .expect("JSON body");
    let cust_audit = cust_audit.as_array().expect("array response");
    assert!(
        cust_audit.iter().any(|e| e["event_type"] == "AccessGranted"
            && e["federation_study_id"] == federation_study_id),
        "expected an AccessGranted post-hoc review audit entry, got: {cust_audit:?}"
    );

    // 4. The transfer completes end-to-end, exactly as a normal pull would.
    let (cust_bytes, cust_total) =
        wait_for_transfer_completed(&node_cust.db, &federation_study_id).await;
    assert_eq!(cust_bytes, cust_total);
    let (cons_bytes, cons_total) =
        wait_for_transfer_completed(&node_cons.db, &federation_study_id).await;
    assert_eq!(cons_bytes, cons_total);

    // 5. The finalized AccessGranted event actually carries emergency=true on-chain (ADR-0053).
    let onchain_emergency =
        wait_for_access_granted_emergency_flag(&collected_events, study_id_bytes).await;
    assert!(
        onchain_emergency,
        "AccessGranted.emergency must be true on the real chain for an auto-released grant"
    );

    let grant_op_bytes = *uuid::Uuid::parse_str(&grant_id).unwrap().as_bytes();
    assert!(
        probe_ledger
            .is_submitted(medmesh_core::OperationId::from(uuid::Uuid::from_bytes(
                grant_op_bytes
            )))
            .await
    );

    collector_handle.abort();
    node_cust.db.close().await;
    node_cons.db.close().await;
    let _ = std::fs::remove_file(&sqlite_cust);
    let _ = std::fs::remove_file(&sqlite_cons);
}
