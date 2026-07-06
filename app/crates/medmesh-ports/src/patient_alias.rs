//! `PatientAliasStorePort` (UC-17, ADR-0027): local mirror of on-ledger `PatientMerged` --
//! `db_schema.sql`'s `patient_aliases` table (alias FPID -> canonical FPID). Read-time
//! resolution only (ADR-0045 item 1, accepted): no historical row referencing the alias FPID is
//! ever rewritten; a caller resolves the alias to canonical at lookup time instead.

use async_trait::async_trait;
use medmesh_core::FederationPatientId;

#[derive(Debug, thiserror::Error)]
pub enum PatientAliasStoreError {
    #[error("patient alias store failure: {0}")]
    Storage(String),
}

#[async_trait]
pub trait PatientAliasStorePort: Send + Sync {
    /// Records that `alias_patient_id` merged into `canonical_patient_id` (mirrors a just-
    /// committed `PatientMerged`). `merged_at` is an RFC3339 timestamp.
    async fn insert(
        &self,
        alias_patient_id: FederationPatientId,
        canonical_patient_id: FederationPatientId,
        merged_at: &str,
    ) -> Result<(), PatientAliasStoreError>;

    /// Resolves `federation_patient_id` to its canonical FPID if it's a known alias, otherwise
    /// returns it unchanged (read-time resolution, ADR-0045 item 1).
    async fn resolve(
        &self,
        federation_patient_id: FederationPatientId,
    ) -> Result<FederationPatientId, PatientAliasStoreError>;
}
