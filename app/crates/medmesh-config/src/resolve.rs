//! CLI > env > TOML resolution (ADR-0013). Loads an optional TOML file as the base, overlays
//! the `MEDMESH_*` environment variables from `03_runtime.md` onto their mapped config paths
//! (04_architecture.md §5a), then validates. No CLI framework is wired into the workspace yet
//! (nothing in Milestone 1 needs it), so CLI overrides are not implemented here.
//!
//! `MEDMESH_NODE_PRIVATE_KEY`, `MEDMESH_ADMIN_API_TOKEN`, and `MEDMESH_PACS_AUTH_TOKEN` are
//! deliberately absent from the mapping below: they are not resolution inputs. They are the
//! *materialization targets* that a config's `env_var` key/token source points at (e.g.
//! `token_source: { "env_var": "MEDMESH_ADMIN_API_TOKEN" }`), read later by
//! `validate::key_source_materializes` / the caller that needs the secret — never merged into
//! the config tree itself.

use std::path::Path;

use serde_json::Value;

use crate::error::ConfigError;
use crate::model::RawConfig;
use crate::validate::validate_config;

/// Resolves config from an optional TOML file plus environment variable overrides, then
/// validates it. Fails fast: no partial `RawConfig` is ever returned.
pub fn resolve(toml_path: Option<&Path>) -> Result<RawConfig, ConfigError> {
    let mut value = match toml_path {
        Some(path) => load_toml(path)?,
        None => Value::Object(serde_json::Map::new()),
    };
    apply_env_overrides(&mut value);
    validate_config(&value)
}

fn load_toml(path: &Path) -> Result<Value, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        ConfigError::invalid(
            "<config file>",
            None,
            format!("failed to read {}: {e}", path.display()),
        )
    })?;
    let toml_value: toml::Value = toml::from_str(&text).map_err(|e| {
        ConfigError::invalid(
            "<config file>",
            None,
            format!("failed to parse {}: {e}", path.display()),
        )
    })?;
    Ok(toml_to_json(toml_value))
}

fn toml_to_json(value: toml::Value) -> Value {
    match value {
        toml::Value::String(s) => Value::String(s),
        toml::Value::Integer(i) => Value::Number(i.into()),
        toml::Value::Float(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        toml::Value::Boolean(b) => Value::Bool(b),
        toml::Value::Datetime(dt) => Value::String(dt.to_string()),
        toml::Value::Array(arr) => Value::Array(arr.into_iter().map(toml_to_json).collect()),
        toml::Value::Table(table) => Value::Object(
            table
                .into_iter()
                .map(|(k, v)| (k, toml_to_json(v)))
                .collect(),
        ),
    }
}

/// `MEDMESH_*` env var -> dotted config path, for the fields with an unambiguous 1:1 scalar
/// mapping (03_runtime.md's env table).
const SCALAR_ENV_MAPPINGS: &[(&str, &str)] = &[
    ("MEDMESH_NODE_ID", "node_identity.node_id"),
    ("MEDMESH_ORGANIZATION_ID", "node_identity.organization_id"),
    ("MEDMESH_ADMIN_BIND_ADDR", "admin_api.bind_addr"),
    ("MEDMESH_PACS_BASE_URL", "pacs.base_url"),
    ("MEDMESH_LEDGER_RPC_URL", "ledger.rpc_url"),
    ("MEDMESH_LEDGER_WS_URL", "ledger.ws_url"),
    ("MEDMESH_SQLITE_PATH", "storage.sqlite_path"),
    ("MEDMESH_SPOOL_DIR", "transport_limits.spool_directory_path"),
    ("MEDMESH_LOG_LEVEL", "observability.log_level"),
    ("MEDMESH_TLS_CERT_PATH", "security.certificate_path"),
];

/// `MEDMESH_*` env var -> dotted config path, for fields typed as a multiaddr array. Each
/// holds a single multiaddr (the documented dummy values are single addresses).
const LIST_ENV_MAPPINGS: &[(&str, &str)] = &[
    ("MEDMESH_LISTEN_ADDRS", "networking.listen_addresses"),
    ("MEDMESH_BOOTSTRAP_PEERS", "networking.bootstrap_peers"),
];

fn apply_env_overrides(value: &mut Value) {
    for (env_name, json_path) in SCALAR_ENV_MAPPINGS {
        if let Ok(v) = std::env::var(env_name) {
            set_by_path(value, json_path, Value::String(v));
        }
    }
    for (env_name, json_path) in LIST_ENV_MAPPINGS {
        if let Ok(v) = std::env::var(env_name) {
            set_by_path(value, json_path, Value::Array(vec![Value::String(v)]));
        }
    }
}

fn set_by_path(root: &mut Value, dotted_path: &str, leaf: Value) {
    let segments: Vec<&str> = dotted_path.split('.').collect();
    let mut current = root;
    for segment in &segments[..segments.len() - 1] {
        if !current.is_object() {
            *current = Value::Object(serde_json::Map::new());
        }
        current = current
            .as_object_mut()
            .expect("just ensured object")
            .entry((*segment).to_string())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
    }
    if !current.is_object() {
        *current = Value::Object(serde_json::Map::new());
    }
    let last = segments
        .last()
        .expect("dotted_path has at least one segment");
    current
        .as_object_mut()
        .expect("just ensured object")
        .insert((*last).to_string(), leaf);
}
