//! The inbound envelope-processing seam (M3 T4, ADR-0004): verify → replay-check →
//! idempotency-check → (stub) execute → record. Real workflow handlers land in M4+; `execute`
//! here is a caller-supplied stub standing in for "the intended effect."

use medmesh_core::NodeId;
use medmesh_ports::{IdempotencyStorePort, ReplayGuardPort};
use medmesh_protocol::{check_replay, Envelope, ReplayCheck, ReplayRejection};

pub struct InboundContext<'a> {
    pub replay_guard: &'a dyn ReplayGuardPort,
    pub idempotency_store: &'a dyn IdempotencyStorePort,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboundOutcome {
    /// The operation hadn't been seen before; `execute` ran and its result was recorded.
    Executed { result: String },
    /// `operation_id` was already recorded; the original result is returned and `execute`
    /// never ran (ADR-0004: no new side effect).
    ReplayedCachedResult { result: String },
}

#[derive(Debug, thiserror::Error)]
pub enum InboundError {
    #[error("invalid_signature")]
    InvalidSignature,
    #[error("{0}")]
    Replay(#[from] ReplayRejection),
    #[error("storage failure: {0}")]
    Storage(String),
}

/// Processes one inbound envelope. `sender_node_id`/`public_key` are supplied by the caller
/// (membership-derived key lookup is M7's job; this seam only needs *a* key to check against).
/// `execute` runs at most once per distinct `operation_id`.
pub async fn handle_inbound<F>(
    envelope: &Envelope,
    public_key: &[u8],
    ctx: &InboundContext<'_>,
    execute: F,
) -> Result<InboundOutcome, InboundError>
where
    F: FnOnce() -> String,
{
    let sender: NodeId = envelope.sender_node_id;

    let signature_valid = envelope.verify_signature(public_key).unwrap_or(false); // malformed key/signature bytes ⇒ invalid, never a panic

    if !signature_valid {
        return Err(InboundError::InvalidSignature);
    }

    let last_sequence = ctx
        .replay_guard
        .last_sequence(sender)
        .await
        .map_err(|e| InboundError::Storage(e.to_string()))?;
    let message_id_already_seen = ctx
        .replay_guard
        .is_message_seen(envelope.message_id)
        .await
        .map_err(|e| InboundError::Storage(e.to_string()))?;

    check_replay(ReplayCheck {
        message_id_already_seen,
        sequence_number: envelope.sequence_number,
        last_sequence,
    })?;

    let outcome = match ctx
        .idempotency_store
        .get_result(envelope.operation_id)
        .await
        .map_err(|e| InboundError::Storage(e.to_string()))?
    {
        Some(cached) => InboundOutcome::ReplayedCachedResult { result: cached },
        None => {
            let result = execute();
            ctx.idempotency_store
                .record_result(envelope.operation_id, result.clone())
                .await
                .map_err(|e| InboundError::Storage(e.to_string()))?;
            InboundOutcome::Executed { result }
        }
    };

    // Advance replay state for *this* message regardless of the idempotency outcome — a
    // legitimate retry still carries a fresh message_id/sequence that must itself never be
    // replayable.
    ctx.replay_guard
        .advance(sender, envelope.sequence_number, envelope.message_id)
        .await
        .map_err(|e| InboundError::Storage(e.to_string()))?;

    Ok(outcome)
}
