//! M8 T1 UC-14 acceptance (task l, TTL auto-revoke, ADR-0025): a grant-first push the Consumer
//! never decides must auto-expire once `sharing.push_accept_ttl_ms` elapses, sending the same
//! `RejectTransfer` notification an explicit reject would -- the Custodian's grant ends up
//! `REVOKED` on-ledger with no operator action. Two real nodes, mock PACS, real dispatch
//! coordinator, real Substrate ledger -- gated on `MEDMESH_TEST_LEDGER_WS_URL` like
//! `push_reject.rs`, since membership is ledger-derived. Uses a near-zero
//! `sharing.push_accept_ttl_ms` so the row is already overdue the instant it's created, and
//! relies on `medmesh-node`'s background TTL sweep (`spawn_ttl_sweep`, `TTL_SWEEP_INTERVAL`) to
//! pick it up on its own, with no `POST /inbound-shares/{id}/reject` call at all.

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

/// Duplicated from `push_reject.rs`/`transfer_grant_first.rs` (test binaries can't share code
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

/// Same as `push_reject.rs`'s `base_config`, except `sharing.push_accept_ttl_ms` is a caller-
/// supplied parameter -- this test needs the Consumer's `expires_at` to already be in the past
/// the instant the `AccessGranted` notification arrives, so the background TTL sweep
/// (`spawn_ttl_sweep`) picks it up on its very first tick instead of waiting out a real-world TTL.
#[allow(clippy::too_many_arguments)]
fn base_config(
    sqlite_path: &str,
    node_id: &str,
    org_id: &str,
    key_env: &str,
    admin_token_env: &str,
    ws_url: &str,
    push_accept_ttl_ms: u64,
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
            "push_accept_ttl_ms": push_accept_ttl_ms,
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

/// Polls the Consumer's own `inbound_shares` row until it reaches `want_status`.
async fn wait_for_inbound_share_status(
    pool: &sqlx::SqlitePool,
    grant_operation_id: &str,
    want_status: &str,
) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT status FROM inbound_shares WHERE grant_operation_id = ?")
                .bind(grant_operation_id)
                .fetch_optional(pool)
                .await
                .expect("query inbound_shares");

        if let Some((status,)) = &row {
            if status == want_status {
                return;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for inbound_shares status={want_status}, last row: {row:?}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

/// Confirms the Consumer's `transfer_sessions` has no row at all for `federation_study_id` --
/// used to prove a TTL-expired push never started streaming (ADR-0025's accept-gate).
async fn assert_no_transfer_session(pool: &sqlx::SqlitePool, federation_study_id: &str) {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT status FROM transfer_sessions WHERE federation_study_id = ?")
            .bind(federation_study_id)
            .fetch_optional(pool)
            .await
            .expect("query transfer_sessions");
    assert!(
        row.is_none(),
        "expected no transfer_sessions row after TTL expiry, found: {row:?}"
    );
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

/// Subscribes to finalized blocks for the duration of the test and collects every
/// `MedMeshLedger` pallet event, in chain order, into a shared `Vec`.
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

/// Waits until the collected events contain a `variant_name` event whose `field_name` decodes
/// to `expected_id`, returning its index (arrival order) in the collected sequence.
async fn wait_for_ledger_event_index(
    events: &CollectedEvents,
    variant_name: &str,
    field_name: &str,
    expected_id: [u8; 16],
) -> usize {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(90);
    loop {
        {
            let collected = events.lock().unwrap();
            if let Some(idx) = collected.iter().position(|(name, fields)| {
                name == variant_name && decode_id_field(fields, field_name) == Some(expected_id)
            }) {
                return idx;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            let collected = events.lock().unwrap();
            let names: Vec<&str> = collected.iter().map(|(n, _)| n.as_str()).collect();
            panic!(
                "timed out waiting for a finalized {variant_name} event matching {field_name}, \
                 collected variants so far: {names:?}"
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

#[tokio::test]
async fn unanswered_push_auto_expires_and_revokes_the_grant_on_ledger() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    std::env::set_var("MEDMESH_NODE_TEST_KEY_UC14T_CUST", "ee".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC14T_CUST",
        "test-admin-token-uc14t-cust",
    );
    std::env::set_var("MEDMESH_NODE_TEST_KEY_UC14T_CONS", "ff".repeat(32));
    std::env::set_var(
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC14T_CONS",
        "test-admin-token-uc14t-cons",
    );

    let custodian_org = uuid::Uuid::new_v4();
    let consumer_org = uuid::Uuid::new_v4();
    let custodian_key = signing_key_from_repeated_byte("ee");
    let consumer_key = signing_key_from_repeated_byte("ff");
    let consumer_node_id = "00000000-0000-0000-0000-0000000c000a";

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

    // `expires_at` is computed by whichever node processes `POST /grants` -- the Custodian
    // (`post_grants`'s `state.push_accept_ttl_ms`, admin.rs) -- and sent to the Consumer inside
    // the `AccessGranted` envelope; the Consumer's own `sharing.push_accept_ttl_ms` plays no
    // part here (it only matters when the Consumer itself grants access to some other study).
    // A 1ms TTL means `expires_at` is already in the past the instant the notification arrives,
    // so the Consumer's TTL sweep (`spawn_ttl_sweep`, `TTL_SWEEP_INTERVAL`) picks it up on its
    // very first tick instead of this test waiting out a realistic TTL window.
    let sqlite_cust = temp_sqlite_path("uc14t_cust");
    let config_cust = medmesh_config::validate_config(&base_config(
        &sqlite_cust,
        "00000000-0000-0000-0000-0000000c0009",
        &custodian_org.to_string(),
        "MEDMESH_NODE_TEST_KEY_UC14T_CUST",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC14T_CUST",
        &url,
        1,
    ))
    .expect("custodian config must validate");
    let node_cust = medmesh_node::bootstrap(&config_cust)
        .await
        .expect("custodian node bootstraps");

    let bootstrap_addr = format!(
        "{}/p2p/{}",
        node_cust.swarm_listen_addrs[0], node_cust.peer_id
    );

    let sqlite_cons = temp_sqlite_path("uc14t_cons");
    let mut config_cons_json = base_config(
        &sqlite_cons,
        consumer_node_id,
        &consumer_org.to_string(),
        "MEDMESH_NODE_TEST_KEY_UC14T_CONS",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC14T_CONS",
        &url,
        3_600_000,
    );
    config_cons_json["networking"]["bootstrap_peers"] = json!([bootstrap_addr]);
    let config_cons =
        medmesh_config::validate_config(&config_cons_json).expect("consumer config must validate");
    let node_cons = medmesh_node::bootstrap(&config_cons)
        .await
        .expect("consumer node bootstraps");

    wait_for_peers(node_cust.local_addr, 1).await;
    wait_for_peers(node_cons.local_addr, 1).await;

    let mock_pacs_cust = node_cust
        .pacs
        .as_any()
        .downcast_ref::<medmesh_pacs::MockPacs>()
        .expect("custodian is configured with the mock PACS backend");
    let fixture_path = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/study_instance_a.dcm"
    ));
    mock_pacs_cust.register_study(
        "study-ref-uc14t",
        vec![fixture_path],
        Some("CT".to_string()),
    );

    let http = reqwest::Client::new();
    let base_cust = format!("http://{}", node_cust.local_addr);
    let cust_token = "test-admin-token-uc14t-cust";

    // 1. Custodian registers the study.
    let register_response = http
        .post(format!("{base_cust}/studies"))
        .bearer_auth(cust_token)
        .json(&json!({
            "local_pacs_reference": "study-ref-uc14t",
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

    // 2. Custodian grants access (grant-first) -- the Consumer's copy of `expires_at` is
    // computed from its own near-zero `sharing.push_accept_ttl_ms`.
    let grant_response = http
        .post(format!("{base_cust}/studies/{federation_study_id}/grants"))
        .bearer_auth(cust_token)
        .json(&json!({
            "consumer_org_id": consumer_org,
            "consumer_node_id": consumer_node_id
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

    // 3. No operator decision is ever made -- the background TTL sweep (task l) expires the row
    // and notifies the Custodian on its own.
    wait_for_inbound_share_status(&node_cons.db, &grant_id, "EXPIRED").await;

    // 4. The Custodian commits AccessRevoked on-ledger -- no transfer ever streams.
    let grant_op_bytes = *uuid::Uuid::parse_str(&grant_id).unwrap().as_bytes();
    wait_for_ledger_event_index(
        &collected_events,
        "AccessRevoked",
        "grant_operation_id",
        grant_op_bytes,
    )
    .await;
    assert_no_transfer_session(&node_cust.db, &federation_study_id).await;
    assert_no_transfer_session(&node_cons.db, &federation_study_id).await;

    collector_handle.abort();
    node_cust.db.close().await;
    node_cons.db.close().await;
    let _ = std::fs::remove_file(&sqlite_cust);
    let _ = std::fs::remove_file(&sqlite_cons);
}
