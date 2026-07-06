//! `SqliteStudyStore`: `StudyStorePort` over the `studies` table (`db_schema.sql`).

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::{FederationPatientId, FederationStudyId, OrganizationId};
use medmesh_ports::{StudyRow, StudyStoreError, StudyStorePort};
use sqlx::{Row, SqlitePool};

pub struct SqliteStudyStore {
    pool: SqlitePool,
}

impl SqliteStudyStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn storage_err(e: sqlx::Error) -> StudyStoreError {
    StudyStoreError::Storage(e.to_string())
}

fn parse_uuid(s: &str) -> Result<uuid::Uuid, StudyStoreError> {
    uuid::Uuid::from_str(s).map_err(|e| StudyStoreError::Storage(e.to_string()))
}

fn row_to_study(row: sqlx::sqlite::SqliteRow) -> Result<StudyRow, StudyStoreError> {
    let federation_study_id: String = row.try_get("federation_study_id").map_err(storage_err)?;
    let custodian_org_id: String = row.try_get("custodian_org_id").map_err(storage_err)?;
    let federation_patient_id: Option<String> =
        row.try_get("federation_patient_id").map_err(storage_err)?;
    let tombstoned: i64 = row.try_get("tombstoned").map_err(storage_err)?;

    Ok(StudyRow {
        federation_study_id: FederationStudyId::from(parse_uuid(&federation_study_id)?),
        local_pacs_reference: row.try_get("local_pacs_reference").map_err(storage_err)?,
        custodian_org_id: OrganizationId::from(parse_uuid(&custodian_org_id)?),
        modality: row.try_get("modality").map_err(storage_err)?,
        source_pacs: row.try_get("source_pacs").map_err(storage_err)?,
        federation_patient_id: federation_patient_id
            .map(|s| parse_uuid(&s).map(FederationPatientId::from))
            .transpose()?,
        tombstoned: tombstoned != 0,
        created_at: row.try_get("created_at").map_err(storage_err)?,
    })
}

const SELECT_COLUMNS: &str = "federation_study_id, local_pacs_reference, custodian_org_id,
     modality, source_pacs, federation_patient_id, tombstoned, created_at";

#[async_trait]
impl StudyStorePort for SqliteStudyStore {
    async fn create(&self, row: StudyRow) -> Result<(), StudyStoreError> {
        sqlx::query(
            "INSERT INTO studies
                (federation_study_id, local_pacs_reference, custodian_org_id, modality,
                 source_pacs, federation_patient_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(row.federation_study_id.as_uuid().to_string())
        .bind(&row.local_pacs_reference)
        .bind(row.custodian_org_id.as_uuid().to_string())
        .bind(&row.modality)
        .bind(&row.source_pacs)
        .bind(row.federation_patient_id.map(|id| id.as_uuid().to_string()))
        .bind(&row.created_at)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn get(
        &self,
        federation_study_id: FederationStudyId,
    ) -> Result<Option<StudyRow>, StudyStoreError> {
        let row = sqlx::query(&format!(
            "SELECT {SELECT_COLUMNS} FROM studies WHERE federation_study_id = ?"
        ))
        .bind(federation_study_id.as_uuid().to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        row.map(row_to_study).transpose()
    }

    async fn set_local_pacs_reference(
        &self,
        federation_study_id: FederationStudyId,
        local_pacs_reference: String,
    ) -> Result<(), StudyStoreError> {
        let result = sqlx::query(
            "UPDATE studies SET local_pacs_reference = ? WHERE federation_study_id = ?",
        )
        .bind(&local_pacs_reference)
        .bind(federation_study_id.as_uuid().to_string())
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;

        if result.rows_affected() == 0 {
            return Err(StudyStoreError::NotFound(federation_study_id));
        }
        Ok(())
    }

    async fn tombstone(
        &self,
        federation_study_id: FederationStudyId,
    ) -> Result<(), StudyStoreError> {
        let result = sqlx::query("UPDATE studies SET tombstoned = 1 WHERE federation_study_id = ?")
            .bind(federation_study_id.as_uuid().to_string())
            .execute(&self.pool)
            .await
            .map_err(storage_err)?;

        if result.rows_affected() == 0 {
            return Err(StudyStoreError::NotFound(federation_study_id));
        }
        Ok(())
    }

    async fn list_all(&self) -> Result<Vec<StudyRow>, StudyStoreError> {
        let rows = sqlx::query(&format!("SELECT {SELECT_COLUMNS} FROM studies"))
            .fetch_all(&self.pool)
            .await
            .map_err(storage_err)?;

        rows.into_iter().map(row_to_study).collect()
    }
}
