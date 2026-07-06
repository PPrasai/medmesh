//! Async trait definitions — the hexagon's ports (04_architecture.md §4). `core` types in/out
//! only; `medmesh-application` depends on these traits, adapters implement them.

mod access_request;
mod audit;
mod grant;
mod grant_push;
mod idempotency;
mod inbound_share;
mod ledger;
mod ledger_sync;
mod membership;
mod merge_request;
pub mod mocks;
mod organization;
mod outbox;
mod pacs;
mod patient;
mod patient_alias;
mod peer_cache;
mod replay_guard;
mod study;
mod transfer;
mod transfer_session;
mod transport;
mod workflow;

pub use access_request::{AccessRequestRow, AccessRequestStoreError, AccessRequestStorePort};
pub use audit::{AuditLogPort, AuditLogRow, AuditLogStoreError};
pub use grant::{GrantRow, GrantStoreError, GrantStorePort};
pub use grant_push::{GrantPushError, GrantPushPort};
pub use idempotency::{IdempotencyError, IdempotencyStorePort};
pub use inbound_share::{InboundShareRow, InboundShareStoreError, InboundShareStorePort};
pub use ledger::{LedgerError, LedgerPort};
pub use ledger_sync::{LedgerSyncCursor, LedgerSyncPort, LedgerSyncStoreError};
pub use membership::MembershipPort;
pub use merge_request::{
    PendingInboundMerge, PendingInboundMerges, PendingOutboundMerge, PendingOutboundMerges,
};
pub use organization::{OrganizationRow, OrganizationStoreError, OrganizationsPort};
pub use outbox::{OutboxError, OutboxPort, PendingOperation};
pub use pacs::{PacsError, PacsPort, PacsStudyMetadata};
pub use patient::{PatientRepositoryPort, PatientRow, PatientStoreError};
pub use patient_alias::{PatientAliasStoreError, PatientAliasStorePort};
pub use peer_cache::{PeerCacheError, PeerCachePort, PeerCacheRow};
pub use replay_guard::{ReplayGuardError, ReplayGuardPort};
pub use study::{StudyRow, StudyStoreError, StudyStorePort};
pub use transfer::{TransferError, TransferPort};
pub use transfer_session::{
    TransferSessionRow, TransferSessionStoreError, TransferSessionStorePort,
};
pub use transport::{TransportError, TransportEvent, TransportPort};
pub use workflow::{WorkflowInstance, WorkflowStoreError, WorkflowStorePort};
