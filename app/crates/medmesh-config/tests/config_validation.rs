//! Iterates `contracts/test_vectors/config_validation.vectors.json` against a baseline valid
//! config, applying each case's mutations, and asserts the expected valid/invalid outcome
//! (T4 acceptance, UC-12). Runs as a single test so env-var setup stays sequential and
//! deterministic across cases.

use std::path::PathBuf;

use medmesh_config::validate_config;
use serde_json::{json, Value};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent() // crates/
        .expect("crates dir")
        .parent() // app/
        .expect("app dir")
        .parent() // repo root
        .expect("repo root")
        .to_path_buf()
}

fn load_vectors() -> Value {
    let path = repo_root().join(".claude/contracts/test_vectors/config_validation.vectors.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&text).expect("invalid JSON in config_validation.vectors.json")
}

fn baseline_config() -> Value {
    json!({
        "node_identity": {
            "node_id": "00000000-0000-0000-0000-000000000001",
            "organization_id": "00000000-0000-0000-0000-0000000000a1",
            "node_private_key_source": { "env_var": "MEDMESH_TEST_NODE_KEY" }
        },
        "networking": {
            "network_id": "medmesh-test-network",
            "listen_addresses": ["/ip4/0.0.0.0/tcp/4001"],
            "bootstrap_peers": [],
            "connection_timeout_ms": 5000,
            "heartbeat_interval_ms": 15000
        },
        "transport_limits": {
            "max_concurrent_transfers": 8,
            "max_transfer_bandwidth_bytes_per_sec": null,
            "chunk_size_min_bytes": 65536,
            "chunk_size_max_bytes": 1048576,
            "spool_directory_path": "/tmp/medmesh-spool"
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
            "sqlite_path": "/tmp/medmesh.sqlite",
            "migration_directory": "/tmp/migrations",
            "enable_wal_mode": true
        },
        "observability": {
            "log_level": "INFO",
            "log_format": "json",
            "metrics_enabled": false,
            "metrics_bind_addr": null
        },
        "admin_api": {
            "bind_addr": "127.0.0.1:8080",
            "token_source": { "env_var": "MEDMESH_TEST_ADMIN_TOKEN" }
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

/// Applies one `"a.b.c": value` mutation to `root`. `"__delete__"` removes the leaf key
/// (config_validation.vectors.json's sentinel for "missing required field").
fn apply_mutation(root: &mut Value, dotted_path: &str, new_value: &Value) {
    let segments: Vec<&str> = dotted_path.split('.').collect();
    let (last, parents) = segments.split_last().expect("non-empty path");
    let mut current = root;
    for seg in parents {
        current = current
            .get_mut(*seg)
            .unwrap_or_else(|| panic!("path segment `{seg}` not found in baseline"));
    }
    let obj = current
        .as_object_mut()
        .expect("mutation parent is not an object");
    if new_value.as_str() == Some("__delete__") {
        obj.remove(*last);
    } else {
        obj.insert((*last).to_string(), new_value.clone());
    }
}

#[test]
fn config_validation_vectors() {
    let vectors = load_vectors();
    let cases = vectors["cases"].as_array().expect("cases array");
    assert!(!cases.is_empty(), "vectors file has no cases");

    for case in cases {
        let name = case["name"].as_str().expect("case name");
        let mut config = baseline_config();

        if let Some(mutations) = case.get("mutations").and_then(Value::as_object) {
            for (path, value) in mutations {
                apply_mutation(&mut config, path, value);
            }
        }

        std::env::set_var("MEDMESH_TEST_NODE_KEY", "test-key-material");
        std::env::set_var("MEDMESH_TEST_ADMIN_TOKEN", "test-admin-token");
        if case.get("key_env_present") == Some(&Value::Bool(false)) {
            if let Some(env_var) =
                config["node_identity"]["node_private_key_source"]["env_var"].as_str()
            {
                std::env::remove_var(env_var);
            }
        }

        let result = validate_config(&config);
        let expect = &case["expect"];
        let expected_valid = expect["valid"].as_bool().expect("expect.valid");

        match (&result, expected_valid) {
            (Ok(_), true) => {}
            (Ok(_), false) => panic!("case `{name}`: expected invalid, got valid"),
            (Err(e), true) => panic!("case `{name}`: expected valid, got error: {e}"),
            (Err(e), false) => {
                if let Some(expected_field) = expect.get("errorField").and_then(Value::as_str) {
                    assert_eq!(e.field, expected_field, "case `{name}`: field mismatch");
                }
                if let Some(expected_reason) = expect.get("reason").and_then(Value::as_str) {
                    assert_eq!(
                        e.reason,
                        Some(expected_reason),
                        "case `{name}`: reason mismatch"
                    );
                }
            }
        }
    }
}
