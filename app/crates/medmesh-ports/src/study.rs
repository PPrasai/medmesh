//! `StudyStorePort` (part of the `StoragePort` surface, `04_architecture.md` §4): local
//! `studies` rows -- the Custodian's own record of what it registered. Needed to resolve a
//! `federation_study_id` back to its local PACS reference when auto-pushing a grant (M8 T1
//! UC-2/UC-3 task f) -- the ledger event never carries `local_pacs_reference` (PHI-adjacent,
//! stays local per the PHI-routing invariant, `05_protocol_and_ledger.md`).

use async_trait::async_trait;
use medmesh_core::{FederationPatientId, FederationStudyId, OrganizationId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StudyRow {
    pub federation_study_id: FederationStudyId,
    pub local_pacs_reference: String,
    pub custodian_org_id: OrganizationId,
    pub modality: Option<String>,
    pub source_pacs: String,
    pub federation_patient_id: Option<FederationPatientId>,
    /// Logical delete (`db_schema.sql`) on managed-copy removal (UC-4, M8 T1 task i) -- always
    /// `false` for a freshly created row.
    pub tombstoned: bool,
    /// RFC3339 timestamp, set by the caller at creation time (M8 T2, `GET /studies`) -- same
    /// convention `GrantRow::granted_at` already uses; the storage layer never generates its
    /// own timestamp.
    pub created_at: String,
}

#[derive(Debug, thiserror::Error)]
pub enum StudyStoreError {
    #[error("study store failure: {0}")]
    Storage(String),
    #[error("study {0} not found")]
    NotFound(FederationStudyId),
}

#[async_trait]
pub trait StudyStorePort: Send + Sync {
    /// Records a freshly registered study. Errors if `federation_study_id` already exists --
    /// registration mints a fresh id every time (`medmesh-api::admin::post_studies`), so a
    /// collision would indicate a bug upstream, not a legitimate re-registration.
    async fn create(&self, row: StudyRow) -> Result<(), StudyStoreError>;

    async fn get(
        &self,
        federation_study_id: FederationStudyId,
    ) -> Result<Option<StudyRow>, StudyStoreError>;

    /// Updates a Consumer's placeholder `local_pacs_reference` (seeded by `seed_placeholder_
    /// study` before the real bytes arrive, M8 T1 UC-2/UC-3 task e) to the real reference
    /// `PacsPort::import` returns once the transfer completes (task h). An `UPDATE`, not
    /// `create` -- the placeholder row already exists, so `create`'s already-exists guard would
    /// reject it. Errors `NotFound` if no row exists for `federation_study_id`.
    async fn set_local_pacs_reference(
        &self,
        federation_study_id: FederationStudyId,
        local_pacs_reference: String,
    ) -> Result<(), StudyStoreError>;

    /// Marks a study's local managed copy removed (UC-4, M8 T1 task i): the Consumer calls this
    /// after `PacsPort::delete` succeeds, following a revoke notification. Errors `NotFound` if
    /// no row exists for `federation_study_id`.
    async fn tombstone(
        &self,
        federation_study_id: FederationStudyId,
    ) -> Result<(), StudyStoreError>;

    /// Every study this node has a local record of, custodied or a Consumer's managed copy
    /// (M8 T2, `GET /studies`).
    async fn list_all(&self) -> Result<Vec<StudyRow>, StudyStoreError>;
}
