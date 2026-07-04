//! T5 (`04_application-workflows.md`): the mutating admin endpoints — `POST /studies`,
//! `POST /studies/{id}/grants`, `POST /grants/{id}/revoke` — each guarded by the bearer
//! operator token (ADR-0012) and driving `medmesh-application`'s workflows. No business logic
//! here: this constructs workflow inputs and HTTP responses, nothing else.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use medmesh_application::{
    grant_access, register_study, GrantAccessInput, RegisterStudyInput, WorkflowError,
};
use medmesh_core::{
    CustodianAccessState, FederationPatientId, FederationStudyId, InboundShareStatus, OperationId,
    OrganizationId,
};
use medmesh_ports::{InboundShareStoreError, InboundShareStorePort, LedgerPort, OutboxPort};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// State for the mutating admin surface. `ledger` is an owned trait object (not a borrowed
/// `AppService`) because axum's `State` requires `Clone + 'static` (ADR-0021).
#[derive(Clone)]
pub struct AdminState {
    pub ledger: Arc<dyn LedgerPort>,
    /// Queues a ledger write as a `pending_operations` row when `ledger` is unavailable
    /// (UC-9) instead of failing the whole request.
    pub outbox: Arc<dyn OutboxPort>,
    /// This node's own organization id — the Custodian for every study it registers.
    pub own_org_id: OrganizationId,
    pub admin_token: Arc<str>,
    /// Push accept-gate state (M6 T5, ADR-0025).
    pub inbound_shares: Arc<dyn InboundShareStorePort>,
}

/// Acting-user attribution (ADR-0032): the node has no session model of its own, so the caller
/// passes the individual's identity via this header; recorded locally, never on-ledger.
const ACTING_USER_HEADER: &str = "X-MedMesh-Acting-User";

fn acting_user(headers: &HeaderMap) -> Option<String> {
    headers
        .get(ACTING_USER_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

#[derive(Debug, Serialize)]
struct ErrorDto {
    error: String,
}

fn unauthorized() -> (StatusCode, Json<ErrorDto>) {
    (
        StatusCode::UNAUTHORIZED,
        Json(ErrorDto {
            error: "missing or invalid operator token".to_string(),
        }),
    )
}

fn check_auth(
    headers: &HeaderMap,
    expected_token: &str,
) -> Result<(), (StatusCode, Json<ErrorDto>)> {
    let expected = format!("Bearer {expected_token}");
    match headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        Some(actual) if actual == expected => Ok(()),
        _ => Err(unauthorized()),
    }
}

fn workflow_err(e: WorkflowError) -> (StatusCode, Json<ErrorDto>) {
    let status = match &e {
        WorkflowError::InvalidTransition(_) => StatusCode::BAD_REQUEST,
        WorkflowError::Ledger(_) => StatusCode::BAD_GATEWAY,
    };
    (
        status,
        Json(ErrorDto {
            error: e.to_string(),
        }),
    )
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

#[derive(Debug, Deserialize)]
struct RegisterStudyInputDto {
    local_pacs_reference: String,
    source_pacs: String,
    #[serde(default)]
    modality: Option<String>,
    /// Opaque FPID (ADR-0023). Omit to mint a fresh one (first federation of this patient);
    /// supply an existing FPID from the caller's own local `patients` mapping when
    /// re-federating a patient already known to this org. No patient-matching lookup happens
    /// here -- that's the caller's job until a `PatientRepositoryPort` exists.
    #[serde(default)]
    federation_patient_id: Option<Uuid>,
}

#[derive(Debug, Serialize)]
struct StudyDto {
    federation_study_id: Uuid,
    federation_patient_id: Uuid,
    local_pacs_reference: String,
    custodian_org_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    modality: Option<String>,
    source_pacs: String,
    created_at: String,
}

async fn post_studies(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Json(input): Json<RegisterStudyInputDto>,
) -> Result<(StatusCode, Json<StudyDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    let federation_study_id = FederationStudyId::new_v4();
    let federation_patient_id = input
        .federation_patient_id
        .map(FederationPatientId::from)
        .unwrap_or_else(FederationPatientId::new_v4);
    register_study(
        state.ledger.as_ref(),
        state.outbox.as_ref(),
        RegisterStudyInput {
            operation_id: OperationId::new_v4(),
            federation_study_id,
            custodian_org_id: state.own_org_id,
            federation_patient_id,
        },
    )
    .await
    .map_err(workflow_err)?;

    Ok((
        StatusCode::CREATED,
        Json(StudyDto {
            federation_study_id: federation_study_id.as_uuid(),
            federation_patient_id: federation_patient_id.as_uuid(),
            local_pacs_reference: input.local_pacs_reference,
            custodian_org_id: state.own_org_id.as_uuid(),
            modality: input.modality,
            source_pacs: input.source_pacs,
            created_at: now_rfc3339(),
        }),
    ))
}

#[derive(Debug, Deserialize)]
struct GrantAccessInputDto {
    consumer_org_id: Uuid,
    #[serde(default)]
    in_response_to: Option<Uuid>,
    /// Break-glass grant (ADR-0028); `false` for an ordinary operator-issued grant.
    #[serde(default)]
    emergency: bool,
    /// Optional hash of the local reason-for-access record (ADR-0029, default off).
    #[serde(default)]
    reason_for_access_hash: Option<String>,
}

#[derive(Debug, Serialize)]
struct GrantDto {
    grant_id: Uuid,
    federation_study_id: Uuid,
    to_org: Uuid,
    status: &'static str,
    granted_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    revoked_at: Option<String>,
    emergency: bool,
}

async fn post_grants(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(federation_study_id): Path<Uuid>,
    Json(input): Json<GrantAccessInputDto>,
) -> Result<(StatusCode, Json<GrantDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    let operation_id = OperationId::new_v4();
    // No GrantStorePort exists yet (M4 has no local access_grants persistence) — every grant
    // is assumed to start from NOT_SHARED. A later milestone that adds real grant storage must
    // look this up instead of assuming it.
    grant_access(
        state.ledger.as_ref(),
        state.outbox.as_ref(),
        CustodianAccessState::NotShared,
        GrantAccessInput {
            operation_id,
            federation_study_id: FederationStudyId::from(federation_study_id),
            custodian_org_id: state.own_org_id,
            consumer_org_id: OrganizationId::from(input.consumer_org_id),
            in_response_to: input.in_response_to.map(OperationId::from),
            emergency: input.emergency,
            reason_for_access_hash: input.reason_for_access_hash.clone(),
        },
    )
    .await
    .map_err(workflow_err)?;

    Ok((
        StatusCode::ACCEPTED,
        Json(GrantDto {
            grant_id: operation_id.as_uuid(),
            federation_study_id,
            to_org: input.consumer_org_id,
            status: "ACTIVE",
            granted_at: now_rfc3339(),
            revoked_at: None,
            emergency: input.emergency,
        }),
    ))
}

async fn post_revoke(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(_grant_id): Path<Uuid>,
) -> Result<(StatusCode, Json<GrantDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    // Revoking needs the grant's federation_study_id and consumer_org_id, which only a
    // GrantStorePort (not yet built — no milestone task has required local access_grants
    // persistence up to M4 T5) can supply from just `grant_id`. Documented gap, not a guess.
    Err((
        StatusCode::NOT_IMPLEMENTED,
        Json(ErrorDto {
            error: "revoke requires grant storage not yet implemented".to_string(),
        }),
    ))
}

#[derive(Debug, Serialize)]
struct InboundShareDto {
    grant_operation_id: Uuid,
    federation_study_id: Uuid,
    from_org: Uuid,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    decided_by_user: Option<String>,
}

fn inbound_share_store_err(e: InboundShareStoreError) -> (StatusCode, Json<ErrorDto>) {
    let status = match &e {
        InboundShareStoreError::NotPending(_) => StatusCode::CONFLICT,
        InboundShareStoreError::NotFound(_) => StatusCode::NOT_FOUND,
        InboundShareStoreError::Storage(_) => StatusCode::BAD_GATEWAY,
    };
    (
        status,
        Json(ErrorDto {
            error: e.to_string(),
        }),
    )
}

/// Shared by accept/reject: transition the row, then return its new state. Streaming (T1-T4's
/// flow) on accept isn't triggered here -- that needs a live peer connection, which the admin
/// API's request/response lifecycle doesn't have; wiring "accept -> stream" is M8 T1's job once
/// the node's full event loop exists (ADR-0037).
async fn decide_inbound_share(
    state: &AdminState,
    grant_operation_id: Uuid,
    status: InboundShareStatus,
    decided_by_user: Option<String>,
) -> Result<InboundShareDto, (StatusCode, Json<ErrorDto>)> {
    let grant_operation_id = OperationId::from(grant_operation_id);
    state
        .inbound_shares
        .decide(grant_operation_id, status, decided_by_user)
        .await
        .map_err(inbound_share_store_err)?;

    let row = state
        .inbound_shares
        .get(grant_operation_id)
        .await
        .map_err(inbound_share_store_err)?
        .ok_or_else(|| {
            inbound_share_store_err(InboundShareStoreError::NotFound(grant_operation_id))
        })?;

    Ok(InboundShareDto {
        grant_operation_id: row.grant_operation_id.as_uuid(),
        federation_study_id: row.federation_study_id.as_uuid(),
        from_org: row.from_org.as_uuid(),
        status: row.status.as_str().to_string(),
        decided_by_user: row.decided_by_user,
    })
}

async fn post_inbound_share_accept(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(grant_operation_id): Path<Uuid>,
) -> Result<(StatusCode, Json<InboundShareDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;
    let dto = decide_inbound_share(
        &state,
        grant_operation_id,
        InboundShareStatus::Accepted,
        acting_user(&headers),
    )
    .await?;
    Ok((StatusCode::OK, Json(dto)))
}

async fn post_inbound_share_reject(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(grant_operation_id): Path<Uuid>,
) -> Result<(StatusCode, Json<InboundShareDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;
    let dto = decide_inbound_share(
        &state,
        grant_operation_id,
        InboundShareStatus::Rejected,
        acting_user(&headers),
    )
    .await?;
    Ok((StatusCode::OK, Json(dto)))
}

pub fn router(state: AdminState) -> Router {
    Router::new()
        .route("/studies", post(post_studies))
        .route("/studies/:federation_study_id/grants", post(post_grants))
        .route("/grants/:grant_id/revoke", post(post_revoke))
        .route(
            "/inbound-shares/:grant_operation_id/accept",
            post(post_inbound_share_accept),
        )
        .route(
            "/inbound-shares/:grant_operation_id/reject",
            post(post_inbound_share_reject),
        )
        .with_state(state)
}
