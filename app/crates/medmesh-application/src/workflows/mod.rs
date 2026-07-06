//! Sagas orchestrated over `WorkflowStorePort`/`OutboxPort` (M4). `noop` is T1's plumbing
//! proof; `two_step` is T2's saga/outbox pattern proof; `ledger_workflows` is T3's real
//! custodian/consumer workflows.

mod ledger_workflows;
mod noop;
mod two_step;

pub use ledger_workflows::{
    acknowledge_deletion, commit_transfer_completed, grant_access, merge_patients, register_study,
    request_transfer, revoke_access, DeletionAckInput, GrantAccessInput, RegisterStudyInput,
    RequestTransferInput, RevokeAccessInput, TransferCompletedInput, WorkflowError,
};
pub use noop::run_noop_workflow;
pub use two_step::{SagaError, SagaProgress, TwoStepSaga};
