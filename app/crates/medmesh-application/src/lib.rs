//! Workflows/sagas, business rules, orchestration. Depends only on `core`, `ports`, and
//! `protocol` — never on a concrete adapter (04_architecture.md §3).

mod inbound;
mod service;
mod workflows;

pub use inbound::{handle_inbound, InboundContext, InboundError, InboundOutcome};
pub use service::AppService;
pub use workflows::{run_noop_workflow, SagaError, SagaProgress, TwoStepSaga};
