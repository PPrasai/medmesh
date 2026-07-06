//! M8 T1 UC-6 acceptance: "Received payload's recomputed SHA-256 != expected Transfer Integrity
//! Hash -> import aborted, no study enters Orthanc, transfer_sessions.status = FAILED, no
//! TransferCompleted is committed." Two real nodes, mock PACS, real dispatch coordinator, real
//! transfer engine, real Substrate ledger -- gated on `MEDMESH_TEST_LEDGER_WS_URL` like
//! `transfer_request_first.rs`, since membership is ledger-derived.
//!
//! Corruption technique: the exported study is small enough to stream in a single chunk, so
//! there is no mid-file window to tamper with in flight -- the only real window is between the
//! Custodian hashing the exported spool file (`build_proposal`, at grant time) and the Custodian
//! actually reading it to stream (`engine.send`, triggered only once the Consumer's
//! `TransferSessionAccept` round-trips back). `create_outbound_session` persists the Custodian's
//! own OUTBOUND `transfer_sessions` row *before* `engine.send` is spawned (`dispatch.rs`), so a
//! tight poll of that row's appearance -- followed immediately by overwriting the spool file's
//! bytes on disk (same length, so `total_bytes` stays consistent) -- reliably wins the race in
//! practice without any production-code test hook.

use std::sync::{Arc, Mutex};

use ed25519_dalek::SigningKey;
use medmesh_ledger::SubstrateLedger;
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

/// Duplicated from `transfer_request_first.rs`/`push_reject.rs` (test binaries can't share code
/// without a new test-utils crate, which isn't worth adding for one helper): registers `org_id`'s
/// Ed25519 public key as an Active member via the Root-only `set_member` call.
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

#[allow(clippy::too_many_arguments)]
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

/// Polls the custodian's `GET /access-requests` until a pending INBOUND row for
/// `federation_study_id` appears.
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

/// Polls the Consumer's own INBOUND `transfer_sessions` row until it reaches `FAILED` (UC-6):
/// the hash mismatch is detected entirely on the receiving side (`engine.rs::receive`) -- the
/// Custodian's own OUTBOUND session has no way to know its sent bytes were corrupted and
/// legitimately reaches COMPLETED regardless.
async fn wait_for_transfer_failed(pool: &sqlx::SqlitePool, federation_study_id: &str) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT status FROM transfer_sessions
             WHERE federation_study_id = ? AND direction = 'INBOUND'",
        )
        .bind(federation_study_id)
        .fetch_optional(pool)
        .await
        .expect("query transfer_sessions");

        if let Some((status,)) = &row {
            if status == "FAILED" {
                return;
            }
            assert_ne!(
                status, "COMPLETED",
                "inbound session must never reach COMPLETED after a hash mismatch"
            );
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for the inbound session to FAIL, last row: {row:?}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// Overwrites `path`'s bytes with their bitwise complement, preserving the exact file length --
/// `total_bytes` was already fixed from the original (correct) size at proposal-build time, so
/// keeping the length identical isolates the failure to a pure hash mismatch (UC-6), not an
/// incomplete-transfer timeout.
fn corrupt_file_same_length(path: &std::path::Path) {
    let mut bytes = std::fs::read(path).expect("read spool file to corrupt");
    for b in bytes.iter_mut() {
        *b = !*b;
    }
    std::fs::write(path, bytes).expect("write corrupted spool file");
}

/// Races the Custodian's own dispatch coordinator: polls its local `transfer_sessions` for the
/// OUTBOUND row `create_outbound_session` persists *before* `engine.send` is spawned
/// (`dispatch.rs::handle_transfer_session_accept`), and corrupts the spool file the instant that
/// row appears -- the last possible moment before the (single-chunk) file gets read. Returns
/// whether it won the race within the deadline.
fn spawn_corruption_race(
    pool: sqlx::SqlitePool,
    federation_study_id: String,
    spool_file: std::path::PathBuf,
) -> tokio::task::JoinHandle<bool> {
    tokio::spawn(async move {
        // The grant's ledger commit alone can take tens of seconds (observed ~35s in other UC-2/
        // UC-3 tests against the live dev ledger) before the P2P proposal round-trip that
        // creates this row even starts, so this needs a much longer deadline than the poll
        // interval itself suggests.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(90);
        loop {
            let found: Option<(String,)> = sqlx::query_as(
                "SELECT transfer_id FROM transfer_sessions
                 WHERE federation_study_id = ? AND direction = 'OUTBOUND'",
            )
            .bind(&federation_study_id)
            .fetch_optional(&pool)
            .await
            .expect("query transfer_sessions");

            if found.is_some() {
                corrupt_file_same_length(&spool_file);
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            // A timer-based sleep (even 1ms) has OS-timer-wheel granularity that can lose the
            // race to the newly spawned `engine.send` task; yielding to the scheduler instead
            // re-polls as fast as the runtime allows.
            tokio::task::yield_now().await;
        }
    })
}

/// Extracts a named `MedMeshId` (16-byte) field from a decoded pallet event's fields -- see
/// `medmesh-ledger/src/sync.rs`'s `LedgerBlockEvent`.
fn decode_id_field(fields: &Composite<u32>, field_name: &str) -> Option<[u8; 16]> {
    let Composite::Named(pairs) = fields else {
        return None;
    };
    let (_, value) = pairs.iter().find(|(name, _)| name == field_name)?;
    let subxt::ext::scale_value::ValueDef::Composite(Composite::Unnamed(items)) = &value.value
    else {
        return None;
    };
    if items.len() != 16 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, item) in items.iter().enumerate() {
        let subxt::ext::scale_value::ValueDef::Primitive(subxt::ext::scale_value::Primitive::U128(
            b,
        )) = &item.value
        else {
            return None;
        };
        out[i] = *b as u8;
    }
    Some(out)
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

#[tokio::test]
async fn corrupted_payload_fails_the_session_and_never_completes_on_ledger() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    std::env::set_var("MEDMESH_NODE_TEST_KEY_UC6_CUST", "11".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC6_CUST",
        "test-admin-token-uc6-cust",
    );
    std::env::set_var("MEDMESH_NODE_TEST_KEY_UC6_CONS", "22".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC6_CONS",
        "test-admin-token-uc6-cons",
    );

    let custodian_org = uuid::Uuid::new_v4();
    let consumer_org = uuid::Uuid::new_v4();
    let custodian_key = signing_key_from_repeated_byte("11");
    let consumer_key = signing_key_from_repeated_byte("22");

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

    let sqlite_cust = temp_sqlite_path("uc6_cust");
    let config_cust = medmesh_config::validate_config(&base_config(
        &sqlite_cust,
        "00000000-0000-0000-0000-0000000c000b",
        &custodian_org.to_string(),
        "MEDMESH_NODE_TEST_KEY_UC6_CUST",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC6_CUST",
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

    let sqlite_cons = temp_sqlite_path("uc6_cons");
    let mut config_cons_json = base_config(
        &sqlite_cons,
        "00000000-0000-0000-0000-0000000c000c",
        &consumer_org.to_string(),
        "MEDMESH_NODE_TEST_KEY_UC6_CONS",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC6_CONS",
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
    let local_pacs_reference = "study-ref-uc6";
    mock_pacs.register_study(
        local_pacs_reference,
        vec![fixture_path],
        Some("CT".to_string()),
    );
    // `MockPacs::export` writes to `{spool_dir}/{local_pacs_reference}.tar` (deterministic,
    // `medmesh-pacs/src/mock.rs`) -- the exact file `build_proposal` hashes and `engine.send`
    // later reads.
    let spool_file = std::env::temp_dir().join(format!("{local_pacs_reference}.tar"));

    let http = reqwest::Client::new();
    let base_cust = format!("http://{}", node_cust.local_addr);
    let base_cons = format!("http://{}", node_cons.local_addr);
    let cust_token = "test-admin-token-uc6-cust";
    let cons_token = "test-admin-token-uc6-cons";

    // 1. Custodian registers the study.
    let register_response = http
        .post(format!("{base_cust}/studies"))
        .bearer_auth(cust_token)
        .json(&json!({
            "local_pacs_reference": local_pacs_reference,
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

    // Arm the race before the request/grant round-trip even starts.
    let corruption_task = spawn_corruption_race(
        node_cust.db.clone(),
        federation_study_id.clone(),
        spool_file,
    );

    // 2. Consumer requests transfer (UC-2: request-first -- auto-streams once granted, no manual
    // accept-gate involved, keeping this test focused on UC-6 alone).
    let request_response = http
        .post(format!("{base_cons}/transfers"))
        .bearer_auth(cons_token)
        .json(&json!({
            "federation_study_id": federation_study_id,
            "custodian_org_id": custodian_org,
            "custodian_node_id": "00000000-0000-0000-0000-0000000c000b"
        }))
        .send()
        .await
        .expect("POST /transfers");
    assert_eq!(request_response.status(), 201);
    let request: Value = request_response.json().await.expect("JSON body");
    let request_id = request["request_id"]
        .as_str()
        .expect("request_id present")
        .to_string();

    wait_for_inbound_access_request(&base_cust, cust_token, &federation_study_id).await;

    // 3. Custodian grants access -- auto-pushes the transfer session proposal (task f); the
    // corruption race above tampers with the spool file the instant the Custodian starts
    // actually streaming it.
    let grant_response = http
        .post(format!("{base_cust}/studies/{federation_study_id}/grants"))
        .bearer_auth(cust_token)
        .json(&json!({
            "consumer_org_id": consumer_org,
            "consumer_node_id": "00000000-0000-0000-0000-0000000c000c",
            "in_response_to": request_id
        }))
        .send()
        .await
        .expect("POST /grants");
    assert_eq!(grant_response.status(), 202);
    let grant: Value = grant_response.json().await.expect("JSON body");
    let grant_id = grant["grant_id"]
        .as_str()
        .expect("grant_id present")
        .to_string();

    assert!(
        corruption_task.await.expect("corruption task join"),
        "the corruption race must win before the spool file is fully read (single-chunk file)"
    );

    // 4. The Consumer's inbound session fails its integrity check -- no import, no receipt, no
    // TransferCompleted.
    wait_for_transfer_failed(&node_cons.db, &federation_study_id).await;

    let studies_row: Option<(String,)> =
        sqlx::query_as("SELECT local_pacs_reference FROM studies WHERE federation_study_id = ?")
            .bind(&federation_study_id)
            .fetch_optional(&node_cons.db)
            .await
            .expect("query studies");
    let (local_reference,) = studies_row.expect("consumer seeded a placeholder study row");
    assert!(
        local_reference.starts_with("remote-"),
        "consumer must never replace the placeholder reference -- PacsPort::import was never \
         called, expected 'remote-' prefix, got: {local_reference}"
    );

    // 5. No TransferCompleted ever lands on-ledger for this grant, even after a settle window.
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    let grant_op_bytes = *uuid::Uuid::parse_str(&grant_id).unwrap().as_bytes();
    let never_completed = {
        let collected = collected_events.lock().unwrap();
        !collected.iter().any(|(name, fields)| {
            name == "TransferCompleted"
                && decode_id_field(fields, "grant_operation_id") == Some(grant_op_bytes)
        })
    };
    assert!(
        never_completed,
        "a corrupted transfer must never commit TransferCompleted"
    );

    // M8 T2: the Consumer's local audit trail records both the start and the failure of the
    // corrupted transfer (ADR-0010's fixed local-event vocabulary), independent of what
    // committed on-ledger.
    let audit: Value = http
        .get(format!("{base_cons}/audit"))
        .bearer_auth(cons_token)
        .send()
        .await
        .expect("GET /audit")
        .json()
        .await
        .expect("JSON body");
    let audit = audit.as_array().expect("array response");
    assert!(
        audit.iter().any(|e| e["event_type"] == "TransferStarted"),
        "expected a TransferStarted audit entry, got: {audit:?}"
    );
    assert!(
        audit.iter().any(|e| e["event_type"] == "TransferFailed"),
        "expected a TransferFailed audit entry, got: {audit:?}"
    );

    collector_handle.abort();
    node_cust.db.close().await;
    node_cons.db.close().await;
    let _ = std::fs::remove_file(&sqlite_cust);
    let _ = std::fs::remove_file(&sqlite_cons);
}
