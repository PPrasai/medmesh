//! `SqliteAccessRequestStore`: `AccessRequestStorePort` over the `access_requests` table
//! (`db_schema.sql`, M8 T1 UC-2).

use std::str::FromStr;

use async_trait::async_trait;
use medmesh_core::{
    AccessRequestStatus, FederationPatientId, FederationStudyId, MatchType, OperationId,
    OrganizationId, PatientMatchingPayload, TransferDirection,
};
use medmesh_ports::{AccessRequestRow, AccessRequestStoreError, AccessRequestStorePort};
use sqlx::{Row, SqlitePool};

pub struct SqliteAccessRequestStore {
    pool: SqlitePool,
}

impl SqliteAccessRequestStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn storage_err(e: sqlx::Error) -> AccessRequestStoreError {
    AccessRequestStoreError::Storage(e.to_string())
}

fn row_to_request(
    row: sqlx::sqlite::SqliteRow,
) -> Result<AccessRequestRow, AccessRequestStoreError> {
    let request_id: String = row.try_get("request_id").map_err(storage_err)?;
    let direction: String = row.try_get("direction").map_err(storage_err)?;
    let federation_patient_id: Option<String> =
        row.try_get("federation_patient_id").map_err(storage_err)?;
    let federation_study_id: Option<String> =
        row.try_get("federation_study_id").map_err(storage_err)?;
    let counterparty_org_id: String = row.try_get("counterparty_org_id").map_err(storage_err)?;
    let emergency: i64 = row.try_get("emergency").map_err(storage_err)?;
    let status: String = row.try_get("status").map_err(storage_err)?;
    let patient_matching_payload: Option<String> = row
        .try_get("patient_matching_payload")
        .map_err(storage_err)?;
    let match_type: Option<String> = row.try_get("match_type").map_err(storage_err)?;

    let parse_uuid = |s: &str| {
        uuid::Uuid::from_str(s).map_err(|e| AccessRequestStoreError::Storage(e.to_string()))
    };

    Ok(AccessRequestRow {
        request_id: OperationId::from(parse_uuid(&request_id)?),
        direction: TransferDirection::from_str(&direction)
            .map_err(|e| AccessRequestStoreError::Storage(e.to_string()))?,
        federation_patient_id: federation_patient_id
            .map(|s| parse_uuid(&s).map(FederationPatientId::from))
            .transpose()?,
        federation_study_id: federation_study_id
            .map(|s| parse_uuid(&s).map(FederationStudyId::from))
            .transpose()?,
        counterparty_org_id: OrganizationId::from(parse_uuid(&counterparty_org_id)?),
        reason_for_access: row.try_get("reason_for_access").map_err(storage_err)?,
        emergency: emergency != 0,
        status: AccessRequestStatus::from_str(&status)
            .map_err(|e| AccessRequestStoreError::Storage(e.to_string()))?,
        requested_by_user: row.try_get("requested_by_user").map_err(storage_err)?,
        patient_matching_payload: patient_matching_payload
            .map(|s| {
                serde_json::from_str::<PatientMatchingPayload>(&s)
                    .map_err(|e| AccessRequestStoreError::Storage(e.to_string()))
            })
            .transpose()?,
        match_type: match_type
            .map(|s| {
                MatchType::from_str(&s).map_err(|e| AccessRequestStoreError::Storage(e.to_string()))
            })
            .transpose()?,
        matched_by_user: row.try_get("matched_by_user").map_err(storage_err)?,
    })
}

const SELECT_COLUMNS: &str = "request_id, direction, federation_patient_id, federation_study_id,
     counterparty_org_id, reason_for_access, emergency, status, requested_by_user,
     patient_matching_payload, match_type, matched_by_user";

#[async_trait]
impl AccessRequestStorePort for SqliteAccessRequestStore {
    async fn create(&self, row: AccessRequestRow) -> Result<(), AccessRequestStoreError> {
        let now = chrono::Utc::now().to_rfc3339();
        let patient_matching_payload = row
            .patient_matching_payload
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| AccessRequestStoreError::Storage(e.to_string()))?;
        sqlx::query(
            "INSERT INTO access_requests
                (request_id, direction, federation_patient_id, federation_study_id,
                 counterparty_org_id, reason_for_access, emergency, status,
                 requested_by_user, patient_matching_payload, match_type, matched_by_user,
                 created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(row.request_id.as_uuid().to_string())
        .bind(row.direction.as_str())
        .bind(row.federation_patient_id.map(|id| id.as_uuid().to_string()))
        .bind(row.federation_study_id.map(|id| id.as_uuid().to_string()))
        .bind(row.counterparty_org_id.as_uuid().to_string())
        .bind(&row.reason_for_access)
        .bind(row.emergency)
        .bind(row.status.as_str())
        .bind(&row.requested_by_user)
        .bind(&patient_matching_payload)
        .bind(row.match_type.map(|m| m.as_str()))
        .bind(&row.matched_by_user)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }

    async fn get(
        &self,
        request_id: OperationId,
    ) -> Result<Option<AccessRequestRow>, AccessRequestStoreError> {
        let row = sqlx::query(&format!(
            "SELECT {SELECT_COLUMNS} FROM access_requests WHERE request_id = ?"
        ))
        .bind(request_id.as_uuid().to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        row.map(row_to_request).transpose()
    }

    async fn decide(
        &self,
        request_id: OperationId,
        status: AccessRequestStatus,
    ) -> Result<(), AccessRequestStoreError> {
        // Distinguish "doesn't exist" from "exists but already decided" -- a single UPDATE ...
        // WHERE status = 'PENDING' can't tell them apart from rows_affected() alone.
        if self.get(request_id).await?.is_none() {
            return Err(AccessRequestStoreError::NotFound(request_id));
        }

        let result = sqlx::query(
            "UPDATE access_requests SET status = ? WHERE request_id = ? AND status = 'PENDING'",
        )
        .bind(status.as_str())
        .bind(request_id.as_uuid().to_string())
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;

        if result.rows_affected() == 0 {
            return Err(AccessRequestStoreError::NotPending(request_id));
        }
        Ok(())
    }

    async fn list_pending(
        &self,
        direction: TransferDirection,
    ) -> Result<Vec<AccessRequestRow>, AccessRequestStoreError> {
        let rows = sqlx::query(&format!(
            "SELECT {SELECT_COLUMNS} FROM access_requests WHERE status = 'PENDING' AND direction = ?"
        ))
        .bind(direction.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(storage_err)?;

        rows.into_iter().map(row_to_request).collect()
    }

    async fn record_match(
        &self,
        request_id: OperationId,
        federation_patient_id: FederationPatientId,
        match_type: MatchType,
        matched_by_user: Option<String>,
    ) -> Result<(), AccessRequestStoreError> {
        if self.get(request_id).await?.is_none() {
            return Err(AccessRequestStoreError::NotFound(request_id));
        }
        sqlx::query(
            "UPDATE access_requests
             SET federation_patient_id = ?, match_type = ?, matched_by_user = ?
             WHERE request_id = ?",
        )
        .bind(federation_patient_id.as_uuid().to_string())
        .bind(match_type.as_str())
        .bind(&matched_by_user)
        .bind(request_id.as_uuid().to_string())
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;
        Ok(())
    }
}
