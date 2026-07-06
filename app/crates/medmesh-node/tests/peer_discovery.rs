//! T4 acceptance (`02_peer-networking.md`): "node A with B as bootstrap discovers B and lists
//! it as a connected peer via GET /health (peers >= 1); a node with empty bootstrap starts in
//! LOCAL_ONLY." (The empty-bootstrap half is already covered by
//! `health_endpoint_returns_200_with_valid_body` in `health_endpoint.rs`.)
//!
//! Membership is now ledger-derived (M8 T1, real `SubstrateLedger`-backed `MembershipPort`):
//! a peer's org must be an Active member on the real chain before its handshake is accepted
//! (ADR-0007, UC-5). So, like `register_study_on_real_ledger.rs`, this is gated on
//! `MEDMESH_TEST_LEDGER_WS_URL` and seeds the shared org as an Active member first.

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

/// Duplicated from `register_study_on_real_ledger.rs`/`substrate_integration.rs` (test binaries
/// can't share code without a new test-utils crate, which isn't worth adding for one helper):
/// registers `org_id`'s Ed25519 public key as an Active member via the Root-only `set_member`
/// call.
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
            "migration_directory": "unused-in-milestone-2",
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

#[tokio::test]
async fn node_with_bootstrap_peer_reports_it_connected_via_health() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    let seed_b = "22".repeat(32);
    let seed_a = "33".repeat(32);
    std::env::set_var("MEDMESH_NODE_TEST_KEY_B", &seed_b);
    std::env::set_var("MEDMESH_NODE_TEST_ADMIN_TOKEN_B", "test-admin-token-b");
    std::env::set_var("MEDMESH_NODE_TEST_KEY_A", &seed_a);
    std::env::set_var("MEDMESH_NODE_TEST_ADMIN_TOKEN_A", "test-admin-token-a");

    // A and B share one org: seeding that org as an Active member once (with either node's
    // signing key -- membership only checks the org, not which key signed what) is enough to
    // let both nodes' handshakes clear the membership gate.
    let shared_org = uuid::Uuid::new_v4();
    let mut seed_bytes = [0u8; 32];
    for (i, byte) in seed_bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&seed_b[i * 2..i * 2 + 2], 16).unwrap();
    }
    let signing_key = SigningKey::from_bytes(&seed_bytes);

    let client = OnlineClient::<SubstrateConfig>::from_url(&url)
        .await
        .expect("connect to real ledger node");
    seed_member(&client, shared_org, signing_key.verifying_key().to_bytes()).await;

    // Boot B first (no bootstrap peers of its own) so its real listen address is known.
    let sqlite_b = temp_sqlite_path("t4_b");
    let config_b = medmesh_config::validate_config(&base_config(
        &sqlite_b,
        "00000000-0000-0000-0000-000000000b01",
        &shared_org.to_string(),
        "MEDMESH_NODE_TEST_KEY_B",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_B",
        &url,
    ))
    .expect("config b must validate");
    let node_b = medmesh_node::bootstrap(&config_b)
        .await
        .expect("node b bootstraps");

    let bootstrap_addr = format!("{}/p2p/{}", node_b.swarm_listen_addrs[0], node_b.peer_id);

    // A bootstraps from B.
    let sqlite_a = temp_sqlite_path("t4_a");
    let mut config_a_json = base_config(
        &sqlite_a,
        "00000000-0000-0000-0000-000000000a02",
        &shared_org.to_string(),
        "MEDMESH_NODE_TEST_KEY_A",
        "MEDMESH_NODE_TEST_ADMIN_TOKEN_A",
        &url,
    );
    config_a_json["networking"]["bootstrap_peers"] = json!([bootstrap_addr]);
    let config_a = medmesh_config::validate_config(&config_a_json).expect("config a must validate");
    let node_a = medmesh_node::bootstrap(&config_a)
        .await
        .expect("node a bootstraps");

    let health_a = wait_for_peers(node_a.local_addr, 1).await;
    assert_eq!(health_a["mode"], "READY");
    assert_eq!(health_a["peers"], 1);

    let health_b = wait_for_peers(node_b.local_addr, 1).await;
    assert_eq!(health_b["mode"], "READY");
    assert_eq!(health_b["peers"], 1);

    // M8 T2: the ConnectionEstablished local audit event lands independently on each side of
    // the connection (ADR-0010's fixed local-event vocabulary).
    let audit_a: Value = reqwest::Client::new()
        .get(format!("http://{}/audit", node_a.local_addr))
        .bearer_auth("test-admin-token-a")
        .send()
        .await
        .expect("GET /audit")
        .json()
        .await
        .expect("JSON body");
    assert!(
        audit_a
            .as_array()
            .expect("array response")
            .iter()
            .any(|e| e["event_type"] == "ConnectionEstablished"),
        "expected a ConnectionEstablished audit entry on node a, got: {audit_a:?}"
    );

    node_a.db.close().await;
    node_b.db.close().await;
    let _ = std::fs::remove_file(&sqlite_a);
    let _ = std::fs::remove_file(&sqlite_b);
}
