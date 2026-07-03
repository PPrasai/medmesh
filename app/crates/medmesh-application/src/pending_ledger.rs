//! T4 acceptance (`04_application-workflows.md`, UC-9): when the ledger is unavailable, queue
//! the event as a `pending_operations` row (`PENDING`, colloquially "PENDING_LEDGER" — no
//! separate DB status exists; `db_schema.sql`'s enum is `PENDING`/`CONFIRMED`/`FAILED`, and
//! "why it's pending" is `operation_type`, not a new status value) and drain it on recovery,
//! exactly once. Local reads are unaffected either way — this only gates the ledger *write*.

use medmesh_core::{OnLedgerEventPayload, PendingOperationStatus};
use medmesh_ports::{IdempotencyStorePort, LedgerPort, OutboxPort, PendingOperation};

#[derive(Debug, thiserror::Error)]
pub enum PendingLedgerError {
    #[error("outbox failure: {0}")]
    Outbox(#[from] medmesh_ports::OutboxError),
    #[error("idempotency store failure: {0}")]
    Idempotency(#[from] medmesh_ports::IdempotencyError),
    #[error("ledger submission failed: {0}")]
    Ledger(#[from] medmesh_ports::LedgerError),
    #[error("failed to (de)serialize a queued event: {0}")]
    Serde(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitOutcome {
    Submitted,
    QueuedPendingLedger,
}

/// Submits `event` immediately if the ledger is reachable; otherwise queues it for later
/// draining. `operation_id`/`operation_type` are stored alongside the event so `drain_pending`
/// doesn't need to re-derive them.
pub async fn submit_or_queue(
    ledger: &dyn LedgerPort,
    outbox: &dyn OutboxPort,
    operation_type: &str,
    event: OnLedgerEventPayload,
) -> Result<SubmitOutcome, PendingLedgerError> {
    if ledger.is_available().await {
        ledger.submit(event).await?;
        return Ok(SubmitOutcome::Submitted);
    }

    let operation_id = event.operation_id();
    let payload =
        serde_json::to_string(&event).map_err(|e| PendingLedgerError::Serde(e.to_string()))?;
    outbox
        .enqueue(PendingOperation {
            operation_id,
            operation_type: operation_type.to_string(),
            payload,
            status: PendingOperationStatus::Pending,
        })
        .await?;
    Ok(SubmitOutcome::QueuedPendingLedger)
}

/// Drains every still-`PENDING` outbox entry once the ledger is reachable again, submitting
/// each exactly once. The M3 idempotency store is the authoritative "already drained" gate —
/// independent of whatever dedup a particular `LedgerPort` adapter does internally — so a
/// second, possibly-overlapping drain (e.g. a duplicate recovery signal) never double-submits.
/// Returns the number of entries newly drained on this call.
pub async fn drain_pending(
    ledger: &dyn LedgerPort,
    outbox: &dyn OutboxPort,
    idempotency_store: &dyn IdempotencyStorePort,
) -> Result<usize, PendingLedgerError> {
    let mut drained = 0;
    for op in outbox.pending().await? {
        if idempotency_store
            .get_result(op.operation_id)
            .await?
            .is_some()
        {
            outbox.mark_confirmed(op.operation_id).await?;
            continue;
        }

        let event: OnLedgerEventPayload = serde_json::from_str(&op.payload)
            .map_err(|e| PendingLedgerError::Serde(e.to_string()))?;

        match ledger.submit(event).await {
            Ok(()) => {
                idempotency_store
                    .record_result(op.operation_id, "confirmed".to_string())
                    .await?;
                outbox.mark_confirmed(op.operation_id).await?;
                drained += 1;
            }
            Err(e) => {
                outbox.mark_failed(op.operation_id, &e.to_string()).await?;
                return Err(PendingLedgerError::Ledger(e));
            }
        }
    }
    Ok(drained)
}
