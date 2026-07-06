//! T5 (`04_application-workflows.md`): the mutating admin endpoints — `POST /studies`,
//! `POST /studies/{id}/grants`, `POST /grants/{id}/revoke` — each guarded by the bearer
//! operator token (ADR-0012) and driving `medmesh-application`'s workflows. No business logic
//! here: this constructs workflow inputs and HTTP responses, nothing else.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use medmesh_application::{
    grant_access, notify_accept_merge, notify_accept_transfer, notify_access_granted,
    notify_access_revoked, notify_reject_merge, notify_reject_transfer, notify_request_merge,
    notify_request_transfer, register_study, request_transfer, revoke_access, GrantAccessInput,
    RegisterStudyInput, RequestTransferInput, RevokeAccessInput, WorkflowError,
};
use medmesh_core::{
    CustodianAccessState, FederationPatientId, FederationStudyId, GrantStatus, InboundShareStatus,
    MatchType, NodeId, OperationId, OrganizationId, PatientMatchingPayload, TransferDirection,
};
use medmesh_ports::{
    AccessRequestRow, AccessRequestStoreError, AccessRequestStorePort, AuditLogPort, GrantPushPort,
    GrantRow, GrantStoreError, GrantStorePort, InboundShareRow, InboundShareStoreError,
    InboundShareStorePort, LedgerPort, OrganizationsPort, OutboxPort, PatientAliasStorePort,
    PatientRepositoryPort, PatientRow, PatientStoreError, PendingInboundMerges,
    PendingOutboundMerge, PendingOutboundMerges, StudyRow, StudyStorePort,
    TransferSessionStorePort, TransportPort,
};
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
    /// This node's own libp2p-layer identity — the `sender_node_id` on any P2P envelope this
    /// node originates (M8 T1 UC-2/UC-3).
    pub own_node_id: NodeId,
    pub admin_token: Arc<str>,
    /// Push accept-gate state (M6 T5, ADR-0025).
    pub inbound_shares: Arc<dyn InboundShareStorePort>,
    /// Durable, queryable record of request-first transfers (UC-2, M8 T1), both directions.
    pub access_requests: Arc<dyn AccessRequestStorePort>,
    /// Sends the best-effort P2P `RequestTransfer` notification alongside the ledger-
    /// authoritative `TransferRequested` event (M8 T1 UC-2).
    pub transport: Arc<dyn TransportPort>,
    /// This node's raw Ed25519 seed, used to sign P2P envelopes (ADR-0016) -- distinct from
    /// the libp2p `Keypair` derived from the same seed for swarm/noise transport identity.
    pub node_secret_key: Arc<[u8; 32]>,
    /// This node's own record of what it registered (M8 T1 UC-2/UC-3 task f) -- resolves a
    /// `federation_study_id` back to its local PACS reference for the grant auto-push.
    pub studies: Arc<dyn StudyStorePort>,
    /// Exports + proposes + sends a transfer session to the consumer's node the instant a grant
    /// commits (confirmed design decision, M8 T1 task f). Best-effort: failure is logged, never
    /// surfaced as a failed grant -- the just-committed `AccessGranted` event is authoritative.
    pub grant_push: Arc<dyn GrantPushPort>,
    /// This node's own record of grants it issued (M8 T1 UC-2/UC-3) -- `transfer_sessions` has
    /// a real FK to `access_grants(grant_id)`, and `post_revoke` needs to resolve a bare
    /// `grant_id` back to its `federation_study_id`/`consumer_org_id`.
    pub grants: Arc<dyn GrantStorePort>,
    /// `sharing.push_accept_ttl_ms` (ADR-0025, UC-14, task j): the accept-gate TTL a grant-first
    /// push's `inbound_shares` row gets, computed into an absolute `expires_at` at grant time.
    pub push_accept_ttl_ms: u64,
    /// This node's raw Ed25519 org-key seed (ADR-0011) -- signs a merge accept's
    /// `counterparty_signature` (UC-17), distinct from `node_secret_key` which signs the P2P
    /// envelope itself.
    pub org_secret_key: Arc<[u8; 32]>,
    /// Local mirror of on-ledger `PatientMerged` (UC-17) -- written on a successful merge
    /// (read-time resolution, ADR-0045 item 1).
    pub patient_aliases: Arc<dyn PatientAliasStorePort>,
    /// Local FPID <-> local-patient mapping (UC-15, ADR-0023) -- used by
    /// `POST /access-requests/{id}/match` to link/mint an FPID for a non-deterministic match.
    pub patients: Arc<dyn PatientRepositoryPort>,
    /// Shared with `medmesh-node`'s dispatch coordinator (UC-17): `RequestMerge`s this node
    /// received as counterparty and hasn't yet accepted/rejected.
    pub pending_inbound_merges: PendingInboundMerges,
    /// Shared with `medmesh-node`'s dispatch coordinator (UC-17): `RequestMerge`s this node sent
    /// as initiator and is awaiting `AcceptMerge`/`RejectMerge` for.
    pub pending_outbound_merges: PendingOutboundMerges,
    /// This node's own record of transfer sessions (M8 T2, `GET /transfers`).
    pub sessions: Arc<dyn TransferSessionStorePort>,
    /// Append-only local audit trail (M8 T2, `GET /audit`) -- never carries PHI.
    pub audit_log: Arc<dyn AuditLogPort>,
    /// Ledger-derived membership cache (M8 T2, `GET /organizations`).
    pub organizations: Arc<dyn OrganizationsPort>,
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
        WorkflowError::MergeLedger(_) => StatusCode::BAD_GATEWAY,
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
    /// Null for a Consumer's placeholder managed-copy row seeded before its transfer completes.
    federation_patient_id: Option<Uuid>,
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

    let created_at = now_rfc3339();

    // Local-only record of what this node just registered -- needed later to resolve
    // federation_study_id back to local_pacs_reference when auto-pushing a grant (M8 T1 task
    // f). Unlike the ledger event, this write has no outage-tolerance story: it's always a
    // local SQLite write, so a failure here is a real error, not a queueable one.
    state
        .studies
        .create(StudyRow {
            federation_study_id,
            local_pacs_reference: input.local_pacs_reference.clone(),
            custodian_org_id: state.own_org_id,
            modality: input.modality.clone(),
            source_pacs: input.source_pacs.clone(),
            federation_patient_id: Some(federation_patient_id),
            tombstoned: false,
            created_at: created_at.clone(),
        })
        .await
        .map_err(|e| {
            (
                StatusCode::BAD_GATEWAY,
                Json(ErrorDto {
                    error: e.to_string(),
                }),
            )
        })?;
    metrics::counter!("studies_registered_total").increment(1);

    Ok((
        StatusCode::CREATED,
        Json(StudyDto {
            federation_study_id: federation_study_id.as_uuid(),
            federation_patient_id: Some(federation_patient_id.as_uuid()),
            local_pacs_reference: input.local_pacs_reference,
            custodian_org_id: state.own_org_id.as_uuid(),
            modality: input.modality,
            source_pacs: input.source_pacs,
            created_at,
        }),
    ))
}

#[derive(Debug, Deserialize)]
struct GrantAccessInputDto {
    consumer_org_id: Uuid,
    /// Operator-supplied; no peer directory service exists yet (M8 T1 design decision). For a
    /// pull (`in_response_to` set), the custodian auto-pushes a transfer session proposal here
    /// the instant the grant commits. For a push (`in_response_to` omitted), ADR-0025's
    /// accept-gate applies instead: this only addresses the `AccessGranted` notification, and
    /// is re-used later to re-address the Consumer if it accepts (task j/k).
    consumer_node_id: Uuid,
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
    /// ADR-0048 [SAFETY]: flags a grant released via a non-deterministic patient match, so an
    /// auditor can find every one without cross-referencing `access_requests`.
    non_deterministic_match: bool,
}

async fn post_grants(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(federation_study_id): Path<Uuid>,
    Json(input): Json<GrantAccessInputDto>,
) -> Result<(StatusCode, Json<GrantDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    // ADR-0048 [SAFETY]: a non-deterministic (no-national-ID) patient match is the worst-
    // failure-mode path -- a wrong match releases the wrong patient's imaging. Require a second,
    // distinct acting-user identity from the one that confirmed the match before this grant is
    // allowed to proceed. Deterministic matches (or no identified-pull match at all) are
    // unaffected.
    let mut non_deterministic_match = false;
    if let Some(in_response_to) = input.in_response_to {
        if let Some(request) = state
            .access_requests
            .get(OperationId::from(in_response_to))
            .await
            .map_err(access_request_store_err)?
        {
            if request.match_type == Some(MatchType::NonDeterministic) {
                non_deterministic_match = true;
                let granting_user = acting_user(&headers);
                if granting_user.is_none() || granting_user == request.matched_by_user {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        Json(ErrorDto {
                            error: "ADR-0048: a non-deterministic patient match requires a \
                                    second, distinct acting-user identity to issue the grant"
                                .to_string(),
                        }),
                    ));
                }
            }
        }
    }

    let operation_id = OperationId::new_v4();
    // `GrantStorePort` is keyed by `grant_id` (a fresh id minted per grant, schema comment:
    // "= the AccessGranted operation_id"), so it can't answer "what was this (study, consumer)
    // pair's prior lifecycle state" -- every grant is still assumed to start from NOT_SHARED.
    // Querying grant history by (study, consumer) is a separate, not-yet-built lookup.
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

    let granted_at = now_rfc3339();
    // Local-only record of this grant -- needed for the FK `transfer_sessions.grant_id`
    // references and for `post_revoke` to resolve a bare `grant_id` back to its
    // `federation_study_id`/`consumer_org_id`. Same rationale as `post_studies`'s
    // `state.studies.create` call: always a local SQLite write, so a failure here is a real
    // error, not a queueable one, even though the ledger event above already committed.
    state
        .grants
        .create(GrantRow {
            grant_id: operation_id,
            federation_study_id: FederationStudyId::from(federation_study_id),
            from_org: state.own_org_id,
            to_org: OrganizationId::from(input.consumer_org_id),
            in_response_to: input.in_response_to.map(OperationId::from),
            status: GrantStatus::Active,
            granted_at: granted_at.clone(),
            emergency: input.emergency,
            non_deterministic_match,
            consumer_node_id: Some(NodeId::from(input.consumer_node_id)),
        })
        .await
        .map_err(|e| {
            (
                StatusCode::BAD_GATEWAY,
                Json(ErrorDto {
                    error: e.to_string(),
                }),
            )
        })?;
    metrics::gauge!("grants_active").increment(1.0);

    if input.in_response_to.is_some() {
        // Pull (request-first, UC-2): unchanged, best-effort auto-push (confirmed design
        // decision, M8 T1 task f) -- a request is its own acceptance (ADR-0025), so this streams
        // immediately. The AccessGranted event just committed above is authoritative regardless
        // of whether this export+propose+send succeeds (UC-9) -- a failure here never fails the
        // grant itself.
        if let Err(e) = state
            .grant_push
            .push_transfer(
                FederationStudyId::from(federation_study_id),
                operation_id,
                NodeId::from(input.consumer_node_id),
            )
            .await
        {
            tracing::error!(
                error = %e,
                %federation_study_id,
                consumer_node_id = %input.consumer_node_id,
                "failed to auto-push the transfer session proposal after granting access"
            );
        }
    } else {
        // Push (grant-first, UC-3/UC-14): ADR-0025's accept-gate -- AccessGranted only
        // authorizes, so notify the Consumer to record a pending inbound share instead of
        // streaming. Best-effort for the same reason as the pull path above.
        let expires_at =
            chrono::Utc::now() + chrono::Duration::milliseconds(state.push_accept_ttl_ms as i64);
        if let Err(e) = notify_access_granted(
            state.transport.as_ref(),
            state.node_secret_key.as_ref().as_slice(),
            state.own_node_id,
            NodeId::from(input.consumer_node_id),
            OperationId::new_v4(),
            FederationStudyId::from(federation_study_id),
            operation_id,
            state.own_org_id,
            Some(expires_at.to_rfc3339()),
        )
        .await
        {
            tracing::error!(
                error = %e,
                %federation_study_id,
                consumer_node_id = %input.consumer_node_id,
                "failed to notify the consumer of the grant-first push offer"
            );
        }
    }

    Ok((
        StatusCode::ACCEPTED,
        Json(GrantDto {
            grant_id: operation_id.as_uuid(),
            federation_study_id,
            to_org: input.consumer_org_id,
            status: "ACTIVE",
            granted_at,
            revoked_at: None,
            emergency: input.emergency,
            non_deterministic_match,
        }),
    ))
}

fn grant_store_err(e: GrantStoreError) -> (StatusCode, Json<ErrorDto>) {
    let status = match &e {
        GrantStoreError::NotFound(_) => StatusCode::NOT_FOUND,
        GrantStoreError::NotActive(_) => StatusCode::CONFLICT,
        GrantStoreError::Storage(_) => StatusCode::BAD_GATEWAY,
    };
    (
        status,
        Json(ErrorDto {
            error: e.to_string(),
        }),
    )
}

#[derive(Debug, Deserialize)]
struct RevokeInputDto {
    /// Operator-supplied; no peer directory service exists yet (M8 T1 task i, same design
    /// decision as `GrantAccessInputDto`). Best-effort P2P heads-up so the Consumer deletes its
    /// managed copy promptly instead of waiting on ledger sync (not built yet).
    consumer_node_id: Uuid,
}

async fn post_revoke(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(grant_id): Path<Uuid>,
    Json(input): Json<RevokeInputDto>,
) -> Result<(StatusCode, Json<GrantDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    let grant_id = OperationId::from(grant_id);
    let grant = state
        .grants
        .get(grant_id)
        .await
        .map_err(grant_store_err)?
        .ok_or(GrantStoreError::NotFound(grant_id))
        .map_err(grant_store_err)?;

    if grant.status != GrantStatus::Active {
        return Err(grant_store_err(GrantStoreError::NotActive(grant_id)));
    }

    let operation_id = OperationId::new_v4();
    // The custodian lifecycle FSM only allows RevokeAccess from ACTIVE (`access_lifecycle.rs`);
    // `access_grants.status` doesn't distinguish GRANTED (pre-transfer) from ACTIVE
    // (post-transfer) the way `CustodianAccessState` does, so this assumes ACTIVE -- same
    // "assumed" pattern `handle_transfer_receipt`'s dispatch handler already uses for GRANTED,
    // now at least gated by the real persisted `GrantStatus` check above instead of no check.
    revoke_access(
        state.ledger.as_ref(),
        state.outbox.as_ref(),
        CustodianAccessState::Active,
        RevokeAccessInput {
            operation_id,
            federation_study_id: grant.federation_study_id,
            custodian_org_id: state.own_org_id,
            consumer_org_id: grant.to_org,
            grant_operation_id: grant_id,
        },
    )
    .await
    .map_err(workflow_err)?;

    let revoked_at = now_rfc3339();
    state
        .grants
        .revoke(grant_id)
        .await
        .map_err(grant_store_err)?;
    metrics::gauge!("grants_active").decrement(1.0);

    // Best-effort auto-notify (UC-4, task i, same "ledger event is authoritative, push is
    // best-effort" pattern as task (f)'s grant auto-push): the AccessRevoked event just
    // committed above is authoritative regardless of whether this notify succeeds.
    if let Err(e) = notify_access_revoked(
        state.transport.as_ref(),
        state.node_secret_key.as_ref().as_slice(),
        state.own_node_id,
        NodeId::from(input.consumer_node_id),
        operation_id,
        grant.federation_study_id,
        grant_id,
    )
    .await
    {
        tracing::error!(
            error = %e,
            %grant_id,
            consumer_node_id = %input.consumer_node_id,
            "failed to notify the consumer of the revoked grant"
        );
    }

    Ok((
        StatusCode::ACCEPTED,
        Json(GrantDto {
            grant_id: grant_id.as_uuid(),
            federation_study_id: grant.federation_study_id.as_uuid(),
            to_org: grant.to_org.as_uuid(),
            status: "REVOKED",
            granted_at: grant.granted_at,
            revoked_at: Some(revoked_at),
            emergency: grant.emergency,
            non_deterministic_match: grant.non_deterministic_match,
        }),
    ))
}

#[derive(Debug, Deserialize)]
struct RequestTransferInputDto {
    federation_study_id: Uuid,
    custodian_org_id: Uuid,
    /// Operator-supplied; no peer directory service exists yet (M8 T1 UC-2 design decision).
    custodian_node_id: Uuid,
    #[serde(default)]
    reason_for_access: Option<String>,
    /// Emergency/break-glass pull (UC-18); requires `reason_for_access` (a mandatory structured
    /// justification per the use case, enforced below).
    #[serde(default)]
    emergency: bool,
    /// Identified pull (UC-15, ADR-0023): demographics carried peer-to-peer only (ADR-0024),
    /// never on-ledger, so the Custodian can match this request to a local patient record.
    #[serde(default)]
    patient_matching_payload: Option<PatientMatchingPayload>,
}

#[derive(Debug, Serialize)]
struct AccessRequestDto {
    request_id: Uuid,
    direction: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    federation_study_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    federation_patient_id: Option<Uuid>,
    counterparty_org_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason_for_access: Option<String>,
    emergency: bool,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    requested_by_user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    patient_matching_payload: Option<PatientMatchingPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    match_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    matched_by_user: Option<String>,
}

impl From<AccessRequestRow> for AccessRequestDto {
    fn from(row: AccessRequestRow) -> Self {
        Self {
            request_id: row.request_id.as_uuid(),
            direction: row.direction.as_str(),
            federation_study_id: row.federation_study_id.map(|id| id.as_uuid()),
            federation_patient_id: row.federation_patient_id.map(|id| id.as_uuid()),
            counterparty_org_id: row.counterparty_org_id.as_uuid(),
            reason_for_access: row.reason_for_access,
            emergency: row.emergency,
            status: row.status.as_str().to_string(),
            requested_by_user: row.requested_by_user,
            patient_matching_payload: row.patient_matching_payload,
            match_type: row.match_type.map(|m| m.as_str().to_string()),
            matched_by_user: row.matched_by_user,
        }
    }
}

fn access_request_store_err(e: AccessRequestStoreError) -> (StatusCode, Json<ErrorDto>) {
    let status = match &e {
        AccessRequestStoreError::NotPending(_) => StatusCode::CONFLICT,
        AccessRequestStoreError::NotFound(_) => StatusCode::NOT_FOUND,
        AccessRequestStoreError::Storage(_) => StatusCode::BAD_GATEWAY,
    };
    (
        status,
        Json(ErrorDto {
            error: e.to_string(),
        }),
    )
}

/// The Consumer's request-first entry point (UC-2): commits `TransferRequested` to the
/// ledger (authoritative), records a local OUTBOUND `access_requests` row, then best-effort
/// notifies the custodian's node over P2P so its operator sees the request immediately in
/// `GET /access-requests` instead of waiting on ledger sync.
async fn post_transfers(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Json(input): Json<RequestTransferInputDto>,
) -> Result<(StatusCode, Json<AccessRequestDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;
    if input.emergency && input.reason_for_access.is_none() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorDto {
                error: "reason_for_access is mandatory for an emergency request".to_string(),
            }),
        ));
    }
    if let Some(payload) = &input.patient_matching_payload {
        if let Err(e) = payload.validate() {
            return Err((StatusCode::BAD_REQUEST, Json(ErrorDto { error: e })));
        }
    }

    let operation_id = OperationId::new_v4();
    let federation_study_id = FederationStudyId::from(input.federation_study_id);
    let custodian_node_id = NodeId::from(input.custodian_node_id);

    request_transfer(
        state.ledger.as_ref(),
        state.outbox.as_ref(),
        RequestTransferInput {
            operation_id,
            federation_study_id,
            consumer_org_id: state.own_org_id,
        },
    )
    .await
    .map_err(workflow_err)?;

    let row = AccessRequestRow {
        request_id: operation_id,
        direction: TransferDirection::Outbound,
        federation_patient_id: None,
        federation_study_id: Some(federation_study_id),
        counterparty_org_id: OrganizationId::from(input.custodian_org_id),
        reason_for_access: input.reason_for_access.clone(),
        emergency: input.emergency,
        status: medmesh_core::AccessRequestStatus::Pending,
        requested_by_user: acting_user(&headers),
        patient_matching_payload: input.patient_matching_payload.clone(),
        match_type: None,
        matched_by_user: None,
    };
    state
        .access_requests
        .create(row.clone())
        .await
        .map_err(access_request_store_err)?;

    if let Err(e) = notify_request_transfer(
        state.transport.as_ref(),
        state.node_secret_key.as_ref().as_slice(),
        state.own_node_id,
        custodian_node_id,
        operation_id,
        federation_study_id,
        state.own_org_id,
        input.emergency,
        input.reason_for_access,
        input.patient_matching_payload,
    )
    .await
    {
        tracing::error!(
            error = %e,
            %custodian_node_id,
            "failed to send RequestTransfer P2P notification (TransferRequested is already \
             committed and remains authoritative)"
        );
    }

    Ok((StatusCode::CREATED, Json(row.into())))
}

#[derive(Debug, Serialize)]
struct DiscoveredStudyDto {
    federation_study_id: Uuid,
    custodian_org_id: Uuid,
}

/// UC-16 (ADR-0026/ADR-0057): a Consumer holding an FPID "follows the chain" -- every custodian
/// that has registered a study under it, via a client-side scan of the ledger's `Studies` map
/// (no peer directory service exists yet, so this returns `custodian_org_id` only; the operator
/// supplies each `custodian_node_id` separately when issuing the independent pulls this drives
/// via the existing `POST /transfers`). Each custodian returned authorizes independently -- a
/// flat fan-out, never a relay (ADR-0026); partial fulfillment across the results is normal.
async fn get_patient_studies(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(federation_patient_id): Path<Uuid>,
) -> Result<(StatusCode, Json<Vec<DiscoveredStudyDto>>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    let found = state
        .ledger
        .find_studies_by_patient(FederationPatientId::from(federation_patient_id))
        .await
        .map_err(|e| {
            (
                StatusCode::BAD_GATEWAY,
                Json(ErrorDto {
                    error: e.to_string(),
                }),
            )
        })?;

    Ok((
        StatusCode::OK,
        Json(
            found
                .into_iter()
                .map(|(study_id, custodian_org_id)| DiscoveredStudyDto {
                    federation_study_id: study_id.as_uuid(),
                    custodian_org_id: custodian_org_id.as_uuid(),
                })
                .collect(),
        ),
    ))
}

/// The Custodian's queue of pending inbound transfer requests (UC-2): populated either by this
/// node's own inbound envelope dispatch (M8 T1 task e) when a `RequestTransfer` notification
/// arrives, or reconciled from ledger sync if the P2P notification never did.
async fn get_access_requests(
    State(state): State<AdminState>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Vec<AccessRequestDto>>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    let rows = state
        .access_requests
        .list_pending(TransferDirection::Inbound)
        .await
        .map_err(access_request_store_err)?;

    Ok((
        StatusCode::OK,
        Json(rows.into_iter().map(AccessRequestDto::from).collect()),
    ))
}

fn patient_store_err(e: PatientStoreError) -> (StatusCode, Json<ErrorDto>) {
    (
        StatusCode::BAD_GATEWAY,
        Json(ErrorDto {
            error: e.to_string(),
        }),
    )
}

#[derive(Debug, Deserialize)]
struct MatchAccessRequestInputDto {
    /// Links to an existing local `patients` row. Mutually exclusive with `mint_new`.
    #[serde(default)]
    federation_patient_id: Option<Uuid>,
    /// Mints a fresh FPID-only `patients` row (`local_patient_id: None`, UC-15) -- first-ever
    /// contact for this patient at this org, pending a later operator link. Mutually exclusive
    /// with `federation_patient_id`.
    #[serde(default)]
    mint_new: bool,
}

/// UC-15, counterparty (Custodian) side: the operator reviews an INBOUND identified pull's
/// `patient_matching_payload` and confirms the match -- either linking an existing local
/// `patients` row or minting a fresh FPID-only one. `match_type` is always `NonDeterministic`
/// here: a `Deterministic` (national-ID-present) match is resolved automatically by the
/// dispatch coordinator on receipt, before an operator ever sees it in `GET /access-requests`.
async fn post_access_request_match(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(request_id): Path<Uuid>,
    Json(input): Json<MatchAccessRequestInputDto>,
) -> Result<(StatusCode, Json<AccessRequestDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;
    let request_id = OperationId::from(request_id);

    let request = state
        .access_requests
        .get(request_id)
        .await
        .map_err(access_request_store_err)?
        .ok_or(AccessRequestStoreError::NotFound(request_id))
        .map_err(access_request_store_err)?;
    if request.match_type.is_some() {
        return Err((
            StatusCode::CONFLICT,
            Json(ErrorDto {
                error: format!("access request {request_id} already matched"),
            }),
        ));
    }

    let federation_patient_id = match (input.federation_patient_id, input.mint_new) {
        (Some(fpid), false) => {
            let fpid = FederationPatientId::from(fpid);
            state
                .patients
                .find_by_fpid(fpid)
                .await
                .map_err(patient_store_err)?
                .ok_or_else(|| {
                    (
                        StatusCode::NOT_FOUND,
                        Json(ErrorDto {
                            error: format!("no local patients row for {fpid}"),
                        }),
                    )
                })?;
            fpid
        }
        (None, true) => {
            let fpid = FederationPatientId::new_v4();
            state
                .patients
                .create(PatientRow {
                    federation_patient_id: fpid,
                    local_patient_id: None,
                    national_id_assigning_authority: None,
                    national_id_value: None,
                })
                .await
                .map_err(patient_store_err)?;
            fpid
        }
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(ErrorDto {
                    error: "exactly one of federation_patient_id or mint_new must be set"
                        .to_string(),
                }),
            ));
        }
    };

    let matched_by_user = acting_user(&headers);
    state
        .access_requests
        .record_match(
            request_id,
            federation_patient_id,
            MatchType::NonDeterministic,
            matched_by_user,
        )
        .await
        .map_err(access_request_store_err)?;

    let updated = state
        .access_requests
        .get(request_id)
        .await
        .map_err(access_request_store_err)?
        .ok_or(AccessRequestStoreError::NotFound(request_id))
        .map_err(access_request_store_err)?;
    Ok((StatusCode::OK, Json(AccessRequestDto::from(updated))))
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

/// Shared by accept/reject: transition the row, then return its new state (including
/// `custodian_node_id`, needed by the caller to send the `AcceptTransfer`/`RejectTransfer` P2P
/// notification -- ADR-0025, UC-14, task k).
async fn decide_inbound_share(
    state: &AdminState,
    grant_operation_id: Uuid,
    status: InboundShareStatus,
    decided_by_user: Option<String>,
) -> Result<InboundShareRow, (StatusCode, Json<ErrorDto>)> {
    let grant_operation_id = OperationId::from(grant_operation_id);
    state
        .inbound_shares
        .decide(grant_operation_id, status, decided_by_user)
        .await
        .map_err(inbound_share_store_err)?;

    state
        .inbound_shares
        .get(grant_operation_id)
        .await
        .map_err(inbound_share_store_err)?
        .ok_or_else(|| {
            inbound_share_store_err(InboundShareStoreError::NotFound(grant_operation_id))
        })
}

fn inbound_share_dto(row: &InboundShareRow) -> InboundShareDto {
    InboundShareDto {
        grant_operation_id: row.grant_operation_id.as_uuid(),
        federation_study_id: row.federation_study_id.as_uuid(),
        from_org: row.from_org.as_uuid(),
        status: row.status.as_str().to_string(),
        decided_by_user: row.decided_by_user.clone(),
    }
}

async fn post_inbound_share_accept(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(grant_operation_id): Path<Uuid>,
) -> Result<(StatusCode, Json<InboundShareDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;
    let row = decide_inbound_share(
        &state,
        grant_operation_id,
        InboundShareStatus::Accepted,
        acting_user(&headers),
    )
    .await?;

    // Best-effort: the ACCEPTED status just committed locally is authoritative regardless of
    // whether the Custodian receives this notification promptly (mirrors UC-9's outbox
    // tolerance for the ledger-facing notifications).
    if let Err(err) = notify_accept_transfer(
        state.transport.as_ref(),
        state.node_secret_key.as_ref().as_slice(),
        state.own_node_id,
        row.custodian_node_id,
        OperationId::new_v4(),
        row.grant_operation_id,
    )
    .await
    {
        tracing::error!(
            grant_operation_id = %row.grant_operation_id.as_uuid(),
            error = %err,
            "failed to notify custodian of transfer acceptance"
        );
    }

    Ok((StatusCode::OK, Json(inbound_share_dto(&row))))
}

async fn post_inbound_share_reject(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(grant_operation_id): Path<Uuid>,
) -> Result<(StatusCode, Json<InboundShareDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;
    let row = decide_inbound_share(
        &state,
        grant_operation_id,
        InboundShareStatus::Rejected,
        acting_user(&headers),
    )
    .await?;

    if let Err(err) = notify_reject_transfer(
        state.transport.as_ref(),
        state.node_secret_key.as_ref().as_slice(),
        state.own_node_id,
        row.custodian_node_id,
        OperationId::new_v4(),
        row.grant_operation_id,
    )
    .await
    {
        tracing::error!(
            grant_operation_id = %row.grant_operation_id.as_uuid(),
            error = %err,
            "failed to notify custodian of transfer rejection"
        );
    }

    Ok((StatusCode::OK, Json(inbound_share_dto(&row))))
}

#[derive(Debug, Deserialize)]
struct RequestMergeInputDto {
    alias_patient_id: Uuid,
    canonical_patient_id_candidate: Uuid,
    counterparty_org_id: Uuid,
    /// Operator-supplied; no peer directory service exists yet (same M8 T1 design decision as
    /// every other cross-node call in this API).
    counterparty_node_id: Uuid,
    justification: String,
}

#[derive(Debug, Serialize)]
struct MergeRequestSentDto {
    operation_id: Uuid,
}

/// UC-17, initiator side: proposes a merge to a counterparty org. `PatientMerged` isn't
/// committed here -- only once the counterparty accepts (`AcceptMerge`, handled in
/// `medmesh-node`'s dispatch coordinator).
async fn post_merge_requests(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Json(input): Json<RequestMergeInputDto>,
) -> Result<(StatusCode, Json<MergeRequestSentDto>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    let operation_id = OperationId::new_v4();
    let alias_patient_id = FederationPatientId::from(input.alias_patient_id);
    let canonical_patient_id_candidate =
        FederationPatientId::from(input.canonical_patient_id_candidate);
    let counterparty_org_id = OrganizationId::from(input.counterparty_org_id);
    let counterparty_node_id = NodeId::from(input.counterparty_node_id);

    state.pending_outbound_merges.lock().unwrap().insert(
        operation_id,
        PendingOutboundMerge {
            counterparty_node_id,
            counterparty_org_id,
            alias_patient_id,
            canonical_patient_id_candidate,
        },
    );

    notify_request_merge(
        state.transport.as_ref(),
        state.node_secret_key.as_ref().as_slice(),
        state.own_node_id,
        counterparty_node_id,
        operation_id,
        alias_patient_id,
        canonical_patient_id_candidate,
        state.own_org_id,
        input.justification,
    )
    .await
    .map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(ErrorDto {
                error: e.to_string(),
            }),
        )
    })?;

    Ok((
        StatusCode::ACCEPTED,
        Json(MergeRequestSentDto {
            operation_id: operation_id.as_uuid(),
        }),
    ))
}

#[derive(Debug, Serialize)]
struct PendingMergeRequestDto {
    operation_id: Uuid,
    alias_patient_id: Uuid,
    canonical_patient_id_candidate: Uuid,
    requesting_org_id: Uuid,
    justification: String,
}

/// UC-17, counterparty side: lists `RequestMerge`s awaiting this operator's accept/reject
/// decision. In-memory only (ADR-0054-style scope decision, no schema table) -- a restart loses
/// a pending request, re-triggerable by the initiator.
async fn get_merge_requests(
    State(state): State<AdminState>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Vec<PendingMergeRequestDto>>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    let rows: Vec<PendingMergeRequestDto> = state
        .pending_inbound_merges
        .lock()
        .unwrap()
        .iter()
        .map(|(operation_id, pending)| PendingMergeRequestDto {
            operation_id: operation_id.as_uuid(),
            alias_patient_id: pending.alias_patient_id.as_uuid(),
            canonical_patient_id_candidate: pending.canonical_patient_id_candidate.as_uuid(),
            requesting_org_id: pending.requesting_org_id.as_uuid(),
            justification: pending.justification.clone(),
        })
        .collect();

    Ok((StatusCode::OK, Json(rows)))
}

/// UC-17, counterparty side: confirms the merge, co-signs it (org key, ADR-0011), and sends
/// `AcceptMerge` back to the initiator, which commits the dual-signed `PatientMerged` event.
/// Also records the local `patient_aliases` row on this side (read-time resolution, ADR-0045
/// item 1) -- the initiator records its own copy independently upon receiving this `AcceptMerge`.
async fn post_merge_request_accept(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(operation_id): Path<Uuid>,
) -> Result<(StatusCode, Json<()>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;
    let operation_id = OperationId::from(operation_id);

    let pending = state
        .pending_inbound_merges
        .lock()
        .unwrap()
        .remove(&operation_id);
    let Some(pending) = pending else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(ErrorDto {
                error: format!("no pending inbound merge request for {operation_id}"),
            }),
        ));
    };

    notify_accept_merge(
        state.transport.as_ref(),
        state.node_secret_key.as_ref().as_slice(),
        state.org_secret_key.as_ref().as_slice(),
        state.own_node_id,
        pending.initiator_node_id,
        operation_id,
        pending.alias_patient_id,
        pending.canonical_patient_id_candidate,
        state.own_org_id,
    )
    .await
    .map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(ErrorDto {
                error: e.to_string(),
            }),
        )
    })?;

    if let Err(e) = state
        .patient_aliases
        .insert(
            pending.alias_patient_id,
            pending.canonical_patient_id_candidate,
            &now_rfc3339(),
        )
        .await
    {
        tracing::error!(error = %e, "failed to record the local patient_aliases row after accepting a merge");
    }

    Ok((StatusCode::OK, Json(())))
}

#[derive(Debug, Deserialize)]
struct RejectMergeInputDto {
    #[serde(default)]
    reason: Option<String>,
}

/// UC-17, counterparty side: declines the proposed merge. No ledger event, both FPIDs remain
/// distinct.
async fn post_merge_request_reject(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Path(operation_id): Path<Uuid>,
    Json(input): Json<RejectMergeInputDto>,
) -> Result<(StatusCode, Json<()>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;
    let operation_id = OperationId::from(operation_id);

    let pending = state
        .pending_inbound_merges
        .lock()
        .unwrap()
        .remove(&operation_id);
    let Some(pending) = pending else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(ErrorDto {
                error: format!("no pending inbound merge request for {operation_id}"),
            }),
        ));
    };

    notify_reject_merge(
        state.transport.as_ref(),
        state.node_secret_key.as_ref().as_slice(),
        state.own_node_id,
        pending.initiator_node_id,
        operation_id,
        pending.alias_patient_id,
        pending.canonical_patient_id_candidate,
        state.own_org_id,
        input.reason,
    )
    .await
    .map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(ErrorDto {
                error: e.to_string(),
            }),
        )
    })?;

    Ok((StatusCode::OK, Json(())))
}

/// Every study this node has a local record of (M8 T2, `GET /studies`) -- metadata only, no PHI
/// (matches `openapi/admin_api.yaml`'s `Study` schema, same DTO `POST /studies` returns).
async fn get_studies(
    State(state): State<AdminState>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Vec<StudyDto>>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    let rows = state.studies.list_all().await.map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(ErrorDto {
                error: e.to_string(),
            }),
        )
    })?;

    Ok((
        StatusCode::OK,
        Json(
            rows.into_iter()
                .map(|row| StudyDto {
                    federation_study_id: row.federation_study_id.as_uuid(),
                    federation_patient_id: row.federation_patient_id.map(|id| id.as_uuid()),
                    local_pacs_reference: row.local_pacs_reference,
                    custodian_org_id: row.custodian_org_id.as_uuid(),
                    modality: row.modality,
                    source_pacs: row.source_pacs,
                    created_at: row.created_at,
                })
                .collect(),
        ),
    ))
}

#[derive(Debug, Serialize)]
struct TransferDto {
    transfer_id: Uuid,
    federation_study_id: Uuid,
    status: medmesh_core::TransferStatus,
    bytes_transferred: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    integrity_hash: Option<String>,
}

/// Transfer session status (M8 T2, `GET /transfers`) -- matches `openapi/admin_api.yaml`'s
/// `Transfer` schema.
async fn get_transfers(
    State(state): State<AdminState>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Vec<TransferDto>>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    let rows = state.sessions.list_all().await.map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(ErrorDto {
                error: e.to_string(),
            }),
        )
    })?;

    Ok((
        StatusCode::OK,
        Json(
            rows.into_iter()
                .map(|row| TransferDto {
                    transfer_id: row.transfer_id.as_uuid(),
                    federation_study_id: row.federation_study_id.as_uuid(),
                    status: row.status,
                    bytes_transferred: row.bytes_transferred,
                    total_bytes: row.total_bytes,
                    integrity_hash: row.integrity_hash,
                })
                .collect(),
        ),
    ))
}

#[derive(Debug, Serialize)]
struct AuditEntryDto {
    event_id: Uuid,
    event_type: String,
    actor: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    federation_study_id: Option<Uuid>,
    timestamp: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    ledger_reference: Option<String>,
}

/// Local audit history (M8 T2, `GET /audit`) -- never carries PHI: matches
/// `openapi/admin_api.yaml`'s `AuditEntry` schema exactly (no `acting_user`/`metadata_hash` in
/// the wire shape, even though the local row carries both).
async fn get_audit(
    State(state): State<AdminState>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Vec<AuditEntryDto>>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    let rows = state.audit_log.list_all().await.map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(ErrorDto {
                error: e.to_string(),
            }),
        )
    })?;

    Ok((
        StatusCode::OK,
        Json(
            rows.into_iter()
                .map(|row| AuditEntryDto {
                    event_id: row.event_id.as_uuid(),
                    event_type: row.event_type,
                    actor: row.actor,
                    federation_study_id: row.federation_study_id.map(|id| id.as_uuid()),
                    timestamp: row.timestamp,
                    ledger_reference: row.ledger_reference,
                })
                .collect(),
        ),
    ))
}

#[derive(Debug, Serialize)]
struct OrganizationDto {
    organization_id: Uuid,
    name: String,
    trust_status: medmesh_core::TrustStatus,
}

/// Trusted organizations, ledger-derived membership cache (M8 T2, `GET /organizations`).
async fn get_organizations(
    State(state): State<AdminState>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Vec<OrganizationDto>>), (StatusCode, Json<ErrorDto>)> {
    check_auth(&headers, &state.admin_token)?;

    let rows = state.organizations.list_all().await.map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(ErrorDto {
                error: e.to_string(),
            }),
        )
    })?;

    Ok((
        StatusCode::OK,
        Json(
            rows.into_iter()
                .map(|row| OrganizationDto {
                    organization_id: row.organization_id.as_uuid(),
                    name: row.name,
                    trust_status: row.trust_status,
                })
                .collect(),
        ),
    ))
}

pub fn router(state: AdminState) -> Router {
    Router::new()
        .route("/studies", post(post_studies).get(get_studies))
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
        .route("/transfers", post(post_transfers).get(get_transfers))
        .route("/access-requests", get(get_access_requests))
        .route(
            "/patients/:federation_patient_id/studies",
            get(get_patient_studies),
        )
        .route(
            "/access-requests/:request_id/match",
            post(post_access_request_match),
        )
        .route(
            "/merge-requests",
            post(post_merge_requests).get(get_merge_requests),
        )
        .route(
            "/merge-requests/:operation_id/accept",
            post(post_merge_request_accept),
        )
        .route(
            "/merge-requests/:operation_id/reject",
            post(post_merge_request_reject),
        )
        .route("/audit", get(get_audit))
        .route("/organizations", get(get_organizations))
        .with_state(state)
}
