//! `SqlitePatientRepository`: `PatientRepositoryPort` over the `patients` table
//! (`db_schema.sql`, UC-15).

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::FederationPatientId;
use medmesh_ports::{PatientRepositoryPort, PatientRow, PatientStoreError};
use sqlx::{Row, SqlitePool};

pub struct SqlitePatientRepository {
    pool: SqlitePool,
}

impl SqlitePatientRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn storage_err(e: sqlx::Error) -> PatientStoreError {
    PatientStoreError::Storage(e.to_string())
}

fn row_to_patient(row: sqlx::sqlite::SqliteRow) -> Result<PatientRow, PatientStoreError> {
    let federation_patient_id: String =
        row.try_get("federation_patient_id").map_err(storage_err)?;
    let uuid = uuid::Uuid::from_str(&federation_patient_id)
        .map_err(|e| PatientStoreError::Storage(e.to_string()))?;
    Ok(PatientRow {
        federation_patient_id: FederationPatientId::from(uuid),
        local_patient_id: row.try_get("local_patient_id").map_err(storage_err)?,
        national_id_assigning_authority: row
            .try_get("national_id_assigning_authority")
            .map_err(storage_err)?,
        national_id_value: row.try_get("national_id_value").map_err(storage_err)?,
    })
}

const SELECT_COLUMNS: &str =
    "federation_patient_id, local_patient_id, national_id_assigning_authority, national_id_value";

#[async_trait]
impl PatientRepositoryPort for SqlitePatientRepository {
    async fn create(&self, row: PatientRow) -> Result<(), PatientStoreError> {
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO patients
                (federation_patient_id, local_patient_id, national_id_assigning_authority,
                 national_id_value, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(row.federation_patient_id.as_uuid().to_string())
        .bind(&row.local_patient_id)
        .bind(&row.national_id_assigning_authority)
        .bind(&row.national_id_value)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn find_by_national_id(
        &self,
        assigning_authority: &str,
        value: &str,
    ) -> Result<Option<PatientRow>, PatientStoreError> {
        let row = sqlx::query(&format!(
            "SELECT {SELECT_COLUMNS} FROM patients
             WHERE national_id_assigning_authority = ? AND national_id_value = ?"
        ))
        .bind(assigning_authority)
        .bind(value)
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        row.map(row_to_patient).transpose()
    }

    async fn find_by_fpid(
        &self,
        federation_patient_id: FederationPatientId,
    ) -> Result<Option<PatientRow>, PatientStoreError> {
        let row = sqlx::query(&format!(
            "SELECT {SELECT_COLUMNS} FROM patients WHERE federation_patient_id = ?"
        ))
        .bind(federation_patient_id.as_uuid().to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        row.map(row_to_patient).transpose()
    }
}
