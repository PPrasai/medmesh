//! `LedgerPort` (04_architecture.md §4): submit an on-ledger event, await confirmation, check
//! reachability. Real impl (Substrate) is M7's spike-first adapter (ADR-0017); M4's workflows
//! run against an in-memory mock (`04_application-workflows.md` T1).

use async_trait::async_trait;
use medmesh_core::{
    FederationPatientId, FederationStudyId, OnLedgerEventPayload, OperationId, OrganizationId,
    PatientMergedPayload,
};

#[derive(Debug, thiserror::Error)]
pub enum LedgerError {
    #[error("ledger unavailable")]
    Unavailable,
    #[error("ledger rejected the event: {0}")]
    Rejected(String),
}

#[async_trait]
pub trait LedgerPort: Send + Sync {
    /// Submits `event` and blocks until it is confirmed (or rejected). A real adapter's
    /// "confirmation" is a block inclusion; the mock can confirm immediately.
    async fn submit(&self, event: OnLedgerEventPayload) -> Result<(), LedgerError>;

    /// Submits a `PatientMerged` event (M7 T1, ADR-0027). Separate from `submit` because
    /// `PatientMergedPayload` is patient-level, not study-level -- it doesn't extend
    /// `LedgerEventBase`/`OnLedgerEventPayload` (see `event_payloads.rs`'s doc comment).
    async fn submit_patient_merge(&self, event: PatientMergedPayload) -> Result<(), LedgerError>;

    /// Has `operation_id`'s event already been submitted (idempotency at the ledger,
    /// `ledger_invariants.vectors.json` "duplicate_operation_id")?
    async fn is_submitted(&self, operation_id: OperationId) -> bool;

    /// Is the ledger currently reachable? Drives PENDING_LEDGER queueing (T4).
    async fn is_available(&self) -> bool;

    /// `org`'s registered Ed25519 org public key (ADR-0011), read from the same consortium
    /// membership record `MembershipPort::is_active_member` checks (`MemberInfo.public_key`,
    /// M8 T1 UC-2/UC-3). Used to verify a Consumer's `TransferReceipt` signature before
    /// committing `TransferCompleted`. `Ok(None)` for an org with no membership record, not an
    /// error -- an unregistered org just can't have its receipt verified.
    async fn organization_public_key(
        &self,
        org: OrganizationId,
    ) -> Result<Option<Vec<u8>>, LedgerError>;

    /// Every `(federation_study_id, custodian_org_id)` pair whose `StudyRegistered` carried
    /// `federation_patient_id` (UC-16, ADR-0026) -- lets a Consumer "follow the chain" and fan
    /// out an independent pull to each custodian found. Not separately indexed on-chain (a full
    /// scan of every registered study), since the pallet's `Studies` map is keyed by
    /// `federation_study_id`, not patient -- adding a patient-indexed storage map was rejected in
    /// favor of this client-side scan (see the ADR: no pallet change, no Docker rebuild needed).
    async fn find_studies_by_patient(
        &self,
        federation_patient_id: FederationPatientId,
    ) -> Result<Vec<(FederationStudyId, OrganizationId)>, LedgerError>;
}
