//! Sagas orchestrated over `WorkflowStorePort`/`OutboxPort` (M4). `noop` is T1's plumbing
//! proof; the real custodian/consumer workflows (Register/Grant/Revoke/DeletionAck) land in
//! T3.

mod noop;

pub use noop::run_noop_workflow;
