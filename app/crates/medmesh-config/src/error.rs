//! Config validation errors. `field` is a dotted path (e.g. `transport_limits.chunk_size_max_bytes`)
//! and `reason` is a stable machine code for rules the contract vectors name explicitly
//! (`config_validation.vectors.json`); most structural errors leave `reason` unset.

#[derive(Debug, thiserror::Error)]
#[error("invalid config at {field}: {message}")]
pub struct ConfigError {
    pub field: String,
    pub reason: Option<&'static str>,
    pub message: String,
}

impl ConfigError {
    pub(crate) fn invalid(
        field: impl Into<String>,
        reason: Option<&'static str>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            field: field.into(),
            reason,
            message: message.into(),
        }
    }
}
