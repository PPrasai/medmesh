//! CLI+env+TOML resolution, validation, key-source materialization (ADR-0013). Immutable
//! after load; never written to the DB. Sync, no IO ports — reads the filesystem/environment
//! directly, which is this crate's documented job (04_architecture.md §2).

mod error;
mod model;
mod resolve;
mod validate;

pub use error::ConfigError;
pub use model::{
    AdminApi, EnvVarSource, FeatureFlags, KeySource, Ledger, LogFormat, LogLevel, Networking,
    NodeIdentity, Observability, Pacs, PacsBackendType, RawConfig, Security, Storage,
    TransportLimits, Workflow,
};
pub use resolve::resolve;
pub use validate::validate_config;
