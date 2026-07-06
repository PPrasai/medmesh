//! `SqlitePatientAliasStore`: `PatientAliasStorePort` over the `patient_aliases` table
//! (`db_schema.sql`, UC-17).

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::FederationPatientId;
use medmesh_ports::{PatientAliasStoreError, PatientAliasStorePort};
use sqlx::{Row, SqlitePool};

pub struct SqlitePatientAliasStore {
    pool: SqlitePool,
}

impl SqlitePatientAliasStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn storage_err(e: sqlx::Error) -> PatientAliasStoreError {
    PatientAliasStoreError::Storage(e.to_string())
}

#[async_trait]
impl PatientAliasStorePort for SqlitePatientAliasStore {
    async fn insert(
        &self,
        alias_patient_id: FederationPatientId,
        canonical_patient_id: FederationPatientId,
        merged_at: &str,
    ) -> Result<(), PatientAliasStoreError> {
        sqlx::query(
            "INSERT INTO patient_aliases (alias_patient_id, canonical_patient_id, merged_at)
             VALUES (?, ?, ?)
             ON CONFLICT(alias_patient_id) DO NOTHING",
        )
        .bind(alias_patient_id.as_uuid().to_string())
        .bind(canonical_patient_id.as_uuid().to_string())
        .bind(merged_at)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn resolve(
        &self,
        federation_patient_id: FederationPatientId,
    ) -> Result<FederationPatientId, PatientAliasStoreError> {
        let row = sqlx::query(
            "SELECT canonical_patient_id FROM patient_aliases WHERE alias_patient_id = ?",
        )
        .bind(federation_patient_id.as_uuid().to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        let Some(row) = row else {
            return Ok(federation_patient_id);
        };
        let canonical: String = row.try_get("canonical_patient_id").map_err(storage_err)?;
        let uuid = uuid::Uuid::from_str(&canonical)
            .map_err(|e| PatientAliasStoreError::Storage(e.to_string()))?;
        Ok(FederationPatientId::from(uuid))
    }
}
