//! Workflows/sagas, business rules, orchestration. Depends only on `core`, `ports`, and
//! `protocol` — never on a concrete adapter (04_architecture.md §3).

mod inbound;
mod ledger_derivation;
mod pending_ledger;
mod service;
mod workflows;

pub use inbound::{handle_inbound, InboundContext, InboundError, InboundOutcome};
pub use ledger_derivation::{
    apply_event, fold_events, DerivedState, LedgerEventEntry, LedgerInvariantViolation,
};
pub use pending_ledger::{drain_pending, submit_or_queue, PendingLedgerError, SubmitOutcome};
pub use service::AppService;
pub use workflows::{
    acknowledge_deletion, grant_access, register_study, revoke_access, run_noop_workflow,
    DeletionAckInput, GrantAccessInput, RegisterStudyInput, RevokeAccessInput, SagaError,
    SagaProgress, TwoStepSaga, WorkflowError,
};
