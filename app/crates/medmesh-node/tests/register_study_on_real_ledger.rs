//! UC-1 acceptance (`01_use_cases.md`): "ledger holds exactly one `StudyRegistered` for that
//! id" -- proven here through the REAL admin API -> `medmesh-application` workflow ->
//! `SubstrateLedger` path (not just the adapter-level round trip
//! `medmesh-ledger/tests/substrate_integration.rs` already covers), against a real running
//! `pallet-medmesh-ledger` node. Gated on `MEDMESH_TEST_LEDGER_WS_URL`, matching that file's
//! convention.

use ed25519_dalek::SigningKey;
use serde_json::{json, Value};
use subxt::dynamic::Value as ScaleValue;
use subxt::{OnlineClient, SubstrateConfig};
use subxt_signer::sr25519::dev;

fn ledger_url() -> Option<String> {
    std::env::var("MEDMESH_TEST_LEDGER_WS_URL").ok()
}

fn id16(u: uuid::Uuid) -> [u8; 16] {
    *u.as_bytes()
}

/// Duplicated from `medmesh-ledger/tests/substrate_integration.rs` (test binaries can't share
/// code without a new test-utils crate, which isn't worth adding for one helper): registers
/// `org_id`'s Ed25519 public key as an Active member via the Root-only `set_member` call.
async fn seed_member(
    client: &OnlineClient<SubstrateConfig>,
    org_id: uuid::Uuid,
    public_key: [u8; 32],
) {
    let alice = dev::alice();
    let inner_call = ScaleValue::unnamed_variant(
        "MedMeshLedger",
        [ScaleValue::unnamed_variant(
            "set_member",
            [
                ScaleValue::from_bytes(id16(org_id)),
                ScaleValue::from_bytes(public_key),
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

fn test_config(sqlite_path: &str, node_id: &str, org_id: &str, ws_url: &str) -> Value {
    json!({
        "node_identity": {
            "node_id": node_id,
            "organization_id": org_id,
            "node_private_key_source": { "env_var": "MEDMESH_NODE_TEST_KEY_UC1" }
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
            "token_source": { "env_var": "MEDMESH_NODE_TEST_ADMIN_TOKEN_UC1" }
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
async fn post_studies_commits_a_real_study_registered_event() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    let seed_hex = "84".repeat(32);
    std::env::set_var("MEDMESH_NODE_TEST_KEY_UC1", &seed_hex);
    std::env::set_var("MEDMESH_NODE_TEST_ADMIN_TOKEN_UC1", "test-admin-token-uc1");

    let mut seed = [0u8; 32];
    for i in 0..32 {
        seed[i] = u8::from_str_radix(&seed_hex[i * 2..i * 2 + 2], 16).unwrap();
    }
    let signing_key = SigningKey::from_bytes(&seed);
    let custodian_org = uuid::Uuid::new_v4();

    let client = OnlineClient::<SubstrateConfig>::from_url(&url)
        .await
        .expect("connect to real ledger node");
    seed_member(
        &client,
        custodian_org,
        signing_key.verifying_key().to_bytes(),
    )
    .await;

    let sqlite_path = temp_sqlite_path("uc1_real_ledger");
    let config = medmesh_config::validate_config(&test_config(
        &sqlite_path,
        "00000000-0000-0000-0000-0000000ac001",
        &custodian_org.to_string(),
        &url,
    ))
    .expect("test config must validate");
    let node = medmesh_node::bootstrap(&config)
        .await
        .expect("node bootstraps against a real ledger");

    let admin_client = reqwest::Client::new();
    let base = format!("http://{}", node.local_addr);
    let register_response = admin_client
        .post(format!("{base}/studies"))
        .bearer_auth("test-admin-token-uc1")
        .json(&json!({ "local_pacs_reference": "orthanc-id-uc1", "source_pacs": "orthanc-a" }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(register_response.status(), 201);
    let study: Value = register_response.json().await.expect("JSON body");
    let federation_study_id: uuid::Uuid = study["federation_study_id"]
        .as_str()
        .expect("federation_study_id present")
        .parse()
        .expect("valid uuid");

    // Poll the real chain's `Studies` storage -- the ledger reconciler drains
    // `pending_operations` on a `LEDGER_POLL_INTERVAL`, so the write may not have landed the
    // instant the HTTP response returned. `federation_study_id` is a freshly minted UUID this
    // test alone knows about, so a record existing at that exact key is proof this request's
    // `StudyRegistered` reached the real chain -- decoding the record's fields isn't needed to
    // establish that (and dynamic scale-value byte-array decoding isn't spike-proven here).
    let addr = subxt::dynamic::storage(
        "MedMeshLedger",
        "Studies",
        vec![ScaleValue::from_bytes(id16(federation_study_id))],
    );
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let storage = client.storage().at_latest().await.expect("storage client");
        if matches!(storage.fetch(&addr).await, Ok(Some(_))) {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            let pending: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
                "SELECT operation_id, operation_type, status, last_error FROM pending_operations",
            )
            .fetch_all(&node.db)
            .await
            .expect("query pending_operations");
            panic!("timed out waiting for StudyRegistered to land on the real ledger; pending_operations = {pending:?}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }

    node.db.close().await;
    let _ = std::fs::remove_file(&sqlite_path);
}
