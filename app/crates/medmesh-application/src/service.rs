//! `AppService` (M4 T1): bundles every port the application layer depends on, so a workflow
//! function takes one `&AppService` instead of eight separate trait-object parameters. Built
//! against mocks here; `medmesh-node` wires in real adapters starting M5.

use medmesh_ports::{
    IdempotencyStorePort, LedgerPort, MembershipPort, OutboxPort, PacsPort, ReplayGuardPort,
    TransferPort, WorkflowStorePort,
};

pub struct AppService<'a> {
    pub ledger: &'a dyn LedgerPort,
    pub workflow_store: &'a dyn WorkflowStorePort,
    pub outbox: &'a dyn OutboxPort,
    pub membership: &'a dyn MembershipPort,
    pub pacs: &'a dyn PacsPort,
    pub transfer: &'a dyn TransferPort,
    pub replay_guard: &'a dyn ReplayGuardPort,
    pub idempotency_store: &'a dyn IdempotencyStorePort,
}
