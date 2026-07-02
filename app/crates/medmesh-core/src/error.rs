//! Domain-level errors. No async, no IO (04_architecture.md §3).

/// Errors raised by pure domain-type operations (e.g. parsing a state enum from a stored
/// string). Adapters map their own IO errors separately; this crate never does IO.
#[derive(Debug, thiserror::Error)]
pub enum DomainError {
    #[error("invalid {type_name} value: {value:?}")]
    InvalidEnumValue {
        type_name: &'static str,
        value: String,
    },
}
