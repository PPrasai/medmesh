//! `AccessRequestStorePort` (part of the `StoragePort` surface, `04_architecture.md` §4):
//! `access_requests` rows. For UC-2 (request-first), the Consumer's `POST /transfers` creates
//! an OUTBOUND row locally (mirroring the `TransferRequested` it just committed) and the
//! Custodian's inbound envelope dispatch creates an INBOUND row when that `RequestTransfer`
//! message arrives -- giving the Custodian operator a durable, queryable record to act on via
//! `GET /access-requests` before granting, instead of only the ledger event.
//!
//! `federation_patient_id`/`reason_for_access`/`emergency` are protocol-v2 fields
//! (identified pull, UC-15/UC-18) already on the table; UC-2 leaves them `None`/`false`.

use async_trait::async_trait;
use medmesh_core::{
    AccessRequestStatus, FederationPatientId, FederationStudyId, MatchType, OperationId,
    OrganizationId, PatientMatchingPayload, TransferDirection,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessRequestRow {
    /// The `TransferRequested` `operation_id` this request mirrors (request-first, UC-2)
    /// on the OUTBOUND side; the Custodian's INBOUND mirror shares the same id.
    pub request_id: OperationId,
    pub direction: TransferDirection,
    pub federation_patient_id: Option<FederationPatientId>,
    pub federation_study_id: Option<FederationStudyId>,
    pub counterparty_org_id: OrganizationId,
    pub reason_for_access: Option<String>,
    pub emergency: bool,
    pub status: AccessRequestStatus,
    /// Acting user (ADR-0032) who created the request; `None` for a system-triggered one.
    pub requested_by_user: Option<String>,
    /// Demographics carried alongside an identified pull (UC-15, ADR-0023); `None` for an
    /// ordinary (non-identified) pull.
    pub patient_matching_payload: Option<PatientMatchingPayload>,
    /// How `federation_patient_id` was resolved; `None` until matched.
    pub match_type: Option<MatchType>,
    /// Acting user who confirmed a `NonDeterministic` match (ADR-0032/ADR-0048); `None` for a
    /// `Deterministic` match (no human involved) or an unmatched request.
    pub matched_by_user: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum AccessRequestStoreError {
    #[error("access request store failure: {0}")]
    Storage(String),
    #[error("access request {0} not found")]
    NotFound(OperationId),
    #[error("access request {0} is not PENDING (already decided)")]
    NotPending(OperationId),
}

#[async_trait]
pub trait AccessRequestStorePort: Send + Sync {
    /// Records a new request. Errors if a row for this `request_id` already exists
    /// (idempotency: a re-delivered `RequestTransfer` must not reset an already-decided one).
    async fn create(&self, row: AccessRequestRow) -> Result<(), AccessRequestStoreError>;

    async fn get(
        &self,
        request_id: OperationId,
    ) -> Result<Option<AccessRequestRow>, AccessRequestStoreError>;

    /// Transitions a `PENDING` row to a terminal status (`APPROVED`/`DENIED`/`EXPIRED`). Fails
    /// with `NotPending` if the row is missing or already decided -- a decision is made exactly
    /// once.
    async fn decide(
        &self,
        request_id: OperationId,
        status: AccessRequestStatus,
    ) -> Result<(), AccessRequestStoreError>;

    /// Every row still `PENDING` in the given direction (`INBOUND` for the Custodian's queue).
    async fn list_pending(
        &self,
        direction: TransferDirection,
    ) -> Result<Vec<AccessRequestRow>, AccessRequestStoreError>;

    /// Records how an identified pull's FPID was resolved (UC-15) -- either automatically
    /// (`Deterministic`, `matched_by_user: None`) or by an operator's manual confirmation
    /// (`NonDeterministic`, `matched_by_user: Some`). Does not transition `status` -- matching
    /// happens independently of the operator's later approve/deny decision.
    async fn record_match(
        &self,
        request_id: OperationId,
        federation_patient_id: FederationPatientId,
        match_type: MatchType,
        matched_by_user: Option<String>,
    ) -> Result<(), AccessRequestStoreError>;
}
