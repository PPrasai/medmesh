//! M8 T1 UC-8 (conservative scope, ADR: no protocol change): a `transfer_sessions` row left
//! `IN_PROGRESS` by a process that died mid-transfer must not haunt the node forever. On the
//! next boot against the same sqlite file, `medmesh_node::bootstrap()` must terminate it
//! (`FAILED`) and garbage-collect its partial spool file, proving the real
//! `recover_interrupted_sessions` seam runs on real wiring, not just as a unit.
//!
//! Simulates a crash by never gracefully shutting down the first `BootedNode` -- its
//! background tasks are simply abandoned (as they would be on a `SIGKILL`) -- then boots a
//! second, fresh node against the identical `sqlite_path`.

use serde_json::{json, Value};
use std::io::Write;

fn temp_sqlite_path() -> String {
    let mut path = std::env::temp_dir();
    let unique = format!(
        "medmesh_crash_recovery_test_{}_{}.sqlite",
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
            "node_private_key_source": { "env_var": "MEDMESH_CRASH_TEST_KEY" }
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
            "migration_directory": "unused-in-milestone-1",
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
            "token_source": { "env_var": "MEDMESH_CRASH_TEST_ADMIN_TOKEN" }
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
async fn a_session_left_in_progress_by_a_crash_is_failed_and_its_spool_is_gcd_on_restart() {
    std::env::set_var("MEDMESH_CRASH_TEST_KEY", "22".repeat(32));
    std::env::set_var("MEDMESH_CRASH_TEST_ADMIN_TOKEN", "test-admin-token");

    let sqlite_path = temp_sqlite_path();
    let config_json = test_config(&sqlite_path);
    let config = medmesh_config::validate_config(&config_json).expect("test config must validate");

    // First "life": boot once so the node seeds its own organization row, then plant a
    // transfer_sessions row exactly as a crash would leave it -- IN_PROGRESS, with a partial
    // spool file still on disk -- and abandon this node without a graceful shutdown.
    let first_boot = medmesh_node::bootstrap(&config)
        .await
        .expect("first bootstrap should succeed");

    let org_id = "00000000-0000-0000-0000-0000000000a1";
    let federation_study_id = "10000000-0000-0000-0000-000000000001";
    let grant_id = "20000000-0000-0000-0000-000000000001";
    let transfer_id = "30000000-0000-0000-0000-000000000001";

    let mut spool_file = std::env::temp_dir();
    spool_file.push(format!("crash_recovery_spool_{transfer_id}.tar"));
    {
        let mut f = std::fs::File::create(&spool_file).expect("create partial spool file");
        f.write_all(b"partial-bytes-from-a-transfer-that-never-finished")
            .expect("write partial spool bytes");
    }

    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO studies (federation_study_id, local_pacs_reference, custodian_org_id, source_pacs, created_at)
         VALUES (?, 'crash-test-ref', ?, 'mock', ?)",
    )
    .bind(federation_study_id)
    .bind(org_id)
    .bind(&now)
    .execute(&first_boot.db)
    .await
    .expect("insert studies row");

    sqlx::query(
        "INSERT INTO access_grants (grant_id, federation_study_id, from_org, to_org, status, granted_at)
         VALUES (?, ?, ?, ?, 'ACTIVE', ?)",
    )
    .bind(grant_id)
    .bind(federation_study_id)
    .bind(org_id)
    .bind(org_id)
    .bind(&now)
    .execute(&first_boot.db)
    .await
    .expect("insert access_grants row");

    sqlx::query(
        "INSERT INTO transfer_sessions
            (transfer_id, federation_study_id, grant_id, from_peer, to_peer, direction, status,
             negotiated_chunk_size, bytes_transferred, total_bytes, integrity_hash, spool_path,
             retry_count, started_at)
         VALUES (?, ?, ?, 'peer-a', 'peer-b', 'INBOUND', 'IN_PROGRESS', 65536, 12, 50, NULL, ?, 0, ?)",
    )
    .bind(transfer_id)
    .bind(federation_study_id)
    .bind(grant_id)
    .bind(spool_file.to_str().unwrap())
    .bind(&now)
    .execute(&first_boot.db)
    .await
    .expect("insert crash-interrupted transfer_sessions row");

    // Simulate a crash: never call `.join()`, never close the pool gracefully, just abandon
    // every background task the first boot spawned.
    drop(first_boot);

    // Second "life": a fresh bootstrap against the identical sqlite file must reconcile the
    // interrupted session before serving anything new.
    let second_boot = medmesh_node::bootstrap(&config)
        .await
        .expect("second bootstrap should succeed against the same sqlite file");

    let (status, bytes_transferred): (String, i64) = sqlx::query_as(
        "SELECT status, bytes_transferred FROM transfer_sessions WHERE transfer_id = ?",
    )
    .bind(transfer_id)
    .fetch_one(&second_boot.db)
    .await
    .expect("crash-interrupted session row must still exist");

    assert_eq!(
        status, "FAILED",
        "a crash-interrupted session must be terminated on restart, not left IN_PROGRESS"
    );
    assert_eq!(
        bytes_transferred, 12,
        "recovery must not fabricate transfer progress"
    );
    assert!(
        !spool_file.exists(),
        "the partial spool file must be garbage-collected on restart, never left orphaned"
    );

    second_boot.db.close().await;
    let _ = std::fs::remove_file(&sqlite_path);
}
