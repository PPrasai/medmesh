//! Workflows/sagas, business rules, orchestration. Depends only on `core`, `ports`, and
//! `protocol` — never on a concrete adapter (04_architecture.md §3).

mod inbound;
mod ledger_derivation;
mod pending_ledger;
mod service;
mod transfer_notify;
mod transfer_workflows;
mod workflows;

pub use inbound::{handle_inbound, InboundContext, InboundError, InboundOutcome};
pub use ledger_derivation::{
    apply_event, fold_events, DerivedState, LedgerEventEntry, LedgerInvariantViolation,
};
pub use pending_ledger::{drain_pending, submit_or_queue, PendingLedgerError, SubmitOutcome};
pub use service::AppService;
pub use transfer_notify::{
    build_signed_envelope, notify_accept_merge, notify_accept_transfer, notify_access_granted,
    notify_access_revoked, notify_reject_merge, notify_reject_transfer, notify_request_merge,
    notify_request_transfer, NotifyError,
};
pub use transfer_workflows::{
    handle_request_transfer_notification, handle_transfer_receipt, TransferWorkflowError,
};
pub use workflows::{
    acknowledge_deletion, commit_transfer_completed, grant_access, merge_patients, register_study,
    request_transfer, revoke_access, run_noop_workflow, DeletionAckInput, GrantAccessInput,
    RegisterStudyInput, RequestTransferInput, RevokeAccessInput, SagaError, SagaProgress,
    TransferCompletedInput, TwoStepSaga, WorkflowError,
};
