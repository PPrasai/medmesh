//! `PatientRepositoryPort` (UC-15, ADR-0023): local FPID <-> local-patient mapping
//! (`db_schema.sql`'s `patients` table). Deterministic identified-pull matching looks up
//! `national_id` here; an unmatched national ID or a non-deterministic (demographics-only)
//! match mints a fresh FPID-only row (`local_patient_id: None`) pending a later operator link.

use async_trait::async_trait;
use medmesh_core::FederationPatientId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientRow {
    pub federation_patient_id: FederationPatientId,
    /// `None` for an FPID-only row minted with no prior local record (UC-15) -- pending a later
    /// operator link.
    pub local_patient_id: Option<String>,
    pub national_id_assigning_authority: Option<String>,
    pub national_id_value: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PatientStoreError {
    #[error("patient store failure: {0}")]
    Storage(String),
}

#[async_trait]
pub trait PatientRepositoryPort: Send + Sync {
    /// Mints a new FPID row -- either FPID-only (`local_patient_id: None`, first-ever contact
    /// for this patient at this org) or fully linked, depending on the caller.
    async fn create(&self, row: PatientRow) -> Result<(), PatientStoreError>;

    /// Deterministic match key (ADR-0041): `Some` iff a `patients` row already carries this
    /// exact `(assigning_authority, value)` pair.
    async fn find_by_national_id(
        &self,
        assigning_authority: &str,
        value: &str,
    ) -> Result<Option<PatientRow>, PatientStoreError>;

    async fn find_by_fpid(
        &self,
        federation_patient_id: FederationPatientId,
    ) -> Result<Option<PatientRow>, PatientStoreError>;
}
