//! Struct tree mirroring `contracts/schemas/config.schema.json` exactly. `deny_unknown_fields`
//! everywhere matches the schema's `additionalProperties: false`. Cross-field rules that the
//! type system can't express (chunk bounds, TLS/bind, key materialization) live in
//! `crate::validate`, not here.

use medmesh_core::{NodeId, OrganizationId};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawConfig {
    pub node_identity: NodeIdentity,
    pub networking: Networking,
    pub transport_limits: TransportLimits,
    pub pacs: Pacs,
    pub ledger: Ledger,
    pub storage: Storage,
    pub observability: Observability,
    pub admin_api: AdminApi,
    pub security: Security,
    pub workflow: Workflow,
    pub feature_flags: FeatureFlags,
    pub sharing: Sharing,
}

/// The top-level keys `RawConfig` accepts — used to reject unknown fields with the exact
/// `additional_properties_forbidden` reason the contract vectors expect (config_validation
/// case "unknown/extra field rejected").
pub const TOP_LEVEL_FIELDS: &[&str] = &[
    "node_identity",
    "networking",
    "transport_limits",
    "pacs",
    "ledger",
    "storage",
    "observability",
    "admin_api",
    "security",
    "workflow",
    "feature_flags",
    "sharing",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeIdentity {
    pub node_id: NodeId,
    pub organization_id: OrganizationId,
    pub node_private_key_source: KeySource,
    pub organization_key_source: Option<KeySource>,
}

/// Ed25519 key source (ADR-0011): either a file path or an environment variable name. Never
/// the key material itself — that is materialized in memory at validation/startup time.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum KeySource {
    FilePath { file_path: String },
    EnvVar { env_var: String },
}

/// Externalized secret reference shared by `pacs.auth_token_source` and
/// `admin_api.token_source`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvVarSource {
    pub env_var: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Networking {
    /// Per-deployment consortium/network identifier, exchanged in the handshake payload and
    /// checked for an exact match before any membership check (ADR-0019).
    pub network_id: String,
    pub listen_addresses: Vec<String>,
    #[serde(default)]
    pub bootstrap_peers: Vec<String>,
    pub connection_timeout_ms: u32,
    pub heartbeat_interval_ms: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransportLimits {
    pub max_concurrent_transfers: u32,
    #[serde(default)]
    pub max_transfer_bandwidth_bytes_per_sec: Option<u64>,
    pub chunk_size_min_bytes: u32,
    pub chunk_size_max_bytes: u32,
    pub spool_directory_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PacsBackendType {
    Orthanc,
    /// QIDO-RS/WADO-RS/STOW-RS (ADR-0033); same `PacsPort`, different wire client.
    Dicomweb,
    Mock,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pacs {
    pub backend_type: PacsBackendType,
    pub base_url: String,
    #[serde(default)]
    pub auth_token_source: Option<EnvVarSource>,
    pub timeout_ms: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ledger {
    pub rpc_url: String,
    pub ws_url: String,
    pub poll_interval_ms: u32,
    pub max_retries: u32,
    pub retry_backoff_ms: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    pub sqlite_path: String,
    pub migration_directory: String,
    pub enable_wal_mode: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    Json,
    Pretty,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observability {
    pub log_level: LogLevel,
    pub log_format: LogFormat,
    pub metrics_enabled: bool,
    #[serde(default)]
    pub metrics_bind_addr: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminApi {
    pub bind_addr: String,
    pub token_source: EnvVarSource,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Security {
    pub tls_enabled: bool,
    #[serde(default)]
    pub certificate_path: Option<String>,
    #[serde(default)]
    pub private_key_path: Option<String>,
    #[serde(default)]
    pub trusted_root_certs_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub retry_limit: u32,
    pub timeout_ms: u64,
    pub pending_operation_retry_interval_ms: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureFlags {
    pub enable_transfer_engine: bool,
    pub enable_ledger_sync: bool,
    pub enable_audit_streaming: bool,
}

/// Protocol-v2 sharing policy (ADR-0025, ADR-0028, ADR-0029): push accept-gate TTL, optional
/// grant expiry, emergency/break-glass opt-in, reason-for-access ledger-hash toggle.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sharing {
    pub push_accept_ttl_ms: u64,
    #[serde(default)]
    pub grant_ttl_ms: Option<u64>,
    pub emergency_auto_release: bool,
    #[serde(default)]
    pub emergency_access_ttl_ms: Option<u64>,
    pub reason_for_access_ledger_hash: bool,
}
