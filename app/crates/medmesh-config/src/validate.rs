//! Fail-fast validation: structural (via serde + `serde_path_to_error`) plus the cross-field
//! rules that aren't expressible in JSON Schema alone (chunk bounds, public-bind-needs-TLS,
//! key-must-load) — see `01_foundation.md` T4 and `config_validation.vectors.json`.

use serde_json::Value;

use crate::error::ConfigError;
use crate::model::{KeySource, RawConfig, TOP_LEVEL_FIELDS};

/// Parses and validates a fully-resolved config value (CLI > env > TOML, already merged).
/// Returns the first violation found; never partially initializes.
pub fn validate_config(value: &Value) -> Result<RawConfig, ConfigError> {
    reject_unknown_top_level_fields(value)?;

    let config: RawConfig = serde_path_to_error::deserialize(value).map_err(|e| {
        let path = e.path().to_string();
        let message = e.into_inner().to_string();
        // `serde_path_to_error` can only track the path up to the struct being deserialized
        // when a field is entirely absent (it never visits a key that isn't there), so a
        // missing `node_id` under `node_identity` reports the path as just "node_identity".
        // serde's own message names the missing field ("missing field `node_id`"); append it.
        let field = match missing_field_name(&message) {
            Some(missing) if path.is_empty() || path == "." => missing.to_string(),
            Some(missing) => format!("{path}.{missing}"),
            None if path.is_empty() || path == "." => "<root>".to_string(),
            None => path,
        };
        ConfigError::invalid(field, None, message)
    })?;

    validate_cross_field(&config)?;

    Ok(config)
}

fn missing_field_name(serde_message: &str) -> Option<&str> {
    serde_message
        .strip_prefix("missing field `")
        .and_then(|rest| rest.strip_suffix('`'))
}

fn reject_unknown_top_level_fields(value: &Value) -> Result<(), ConfigError> {
    let Value::Object(map) = value else {
        return Ok(()); // let serde produce the "expected object" structural error
    };
    for key in map.keys() {
        if !TOP_LEVEL_FIELDS.contains(&key.as_str()) {
            return Err(ConfigError::invalid(
                key.clone(),
                Some("additional_properties_forbidden"),
                format!("unknown top-level field `{key}`"),
            ));
        }
    }
    Ok(())
}

fn validate_cross_field(config: &RawConfig) -> Result<(), ConfigError> {
    for addr in &config.networking.listen_addresses {
        if !is_valid_multiaddr_prefix(addr) {
            return Err(ConfigError::invalid(
                "networking.listen_addresses",
                None,
                format!("not a libp2p multiaddr (must start with /ip4/, /ip6/, /dns4/, or /dns6/): {addr}"),
            ));
        }
    }

    if config.transport_limits.chunk_size_max_bytes < config.transport_limits.chunk_size_min_bytes {
        return Err(ConfigError::invalid(
            "transport_limits.chunk_size_max_bytes",
            Some("max_less_than_min"),
            "chunk_size_max_bytes must be >= chunk_size_min_bytes",
        ));
    }

    if !is_loopback_bind(&config.admin_api.bind_addr) && !config.security.tls_enabled {
        return Err(ConfigError::invalid(
            "admin_api.bind_addr",
            Some("public_bind_requires_tls"),
            "non-loopback admin_api.bind_addr requires security.tls_enabled (ADR-0012)",
        ));
    }

    // ADR-0038: medmesh-node never terminates TLS in-process -- the admin API is served
    // plain-HTTP and TLS/mTLS is terminated by a fronting reverse proxy (M8). Until that proxy
    // exists, tls_enabled=true would silently downgrade to plaintext-while-claiming-TLS, so it's
    // a hard startup failure rather than a partially-honored setting.
    if config.security.tls_enabled || config.security.certificate_path.is_some() {
        return Err(ConfigError::invalid(
            "security.tls_enabled",
            Some("in_process_tls_not_supported"),
            "medmesh-node does not terminate TLS in-process (ADR-0038): TLS/mTLS for the admin \
             API must be terminated by a fronting reverse proxy, with the node kept on a \
             plain-HTTP loopback/overlay listener behind it. Do not set security.tls_enabled=true \
             or security.certificate_path.",
        ));
    }

    if !key_source_materializes(&config.node_identity.node_private_key_source) {
        return Err(ConfigError::invalid(
            "node_identity.node_private_key_source",
            Some("key_not_loadable"),
            "node private key source could not be materialized",
        ));
    }

    if config.observability.metrics_enabled && config.observability.metrics_bind_addr.is_none() {
        return Err(ConfigError::invalid(
            "observability.metrics_bind_addr",
            None,
            "metrics_enabled requires metrics_bind_addr",
        ));
    }

    if config.sharing.emergency_auto_release && config.sharing.emergency_access_ttl_ms.is_none() {
        return Err(ConfigError::invalid(
            "sharing.emergency_access_ttl_ms",
            Some("emergency_auto_release_requires_ttl"),
            "sharing.emergency_auto_release requires sharing.emergency_access_ttl_ms (ADR-0028)",
        ));
    }

    Ok(())
}

fn is_valid_multiaddr_prefix(addr: &str) -> bool {
    ["/ip4/", "/ip6/", "/dns4/", "/dns6/"]
        .iter()
        .any(|prefix| addr.starts_with(prefix))
}

fn is_loopback_bind(bind_addr: &str) -> bool {
    let host = bind_addr.rsplit_once(':').map_or(bind_addr, |(h, _)| h);
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host == "127.0.0.1" || host == "::1" || host == "localhost"
}

/// Checks that the key source can be materialized: an `env_var` must be set (non-empty) in
/// the process environment, a `file_path` must exist. Does not parse the key material itself
/// — that happens where the key is actually used (ADR-0011).
fn key_source_materializes(source: &KeySource) -> bool {
    match source {
        KeySource::EnvVar { env_var } => std::env::var(env_var).is_ok_and(|v| !v.is_empty()),
        KeySource::FilePath { file_path } => std::path::Path::new(file_path).exists(),
    }
}
