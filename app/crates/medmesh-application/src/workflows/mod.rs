//! Sagas orchestrated over `WorkflowStorePort`/`OutboxPort` (M4). `noop` is T1's plumbing
//! proof; `two_step` is T2's saga/outbox pattern proof; the real custodian/consumer workflows
//! (Register/Grant/Revoke/DeletionAck) land in T3.

mod noop;
mod two_step;

pub use noop::run_noop_workflow;
pub use two_step::{SagaError, SagaProgress, TwoStepSaga};
