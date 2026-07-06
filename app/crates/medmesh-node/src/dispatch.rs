//! Inbound P2P envelope dispatch coordinator (M8 T1 UC-2/UC-3 task e, ADR-0037). Subscribes to
//! the transport's control-plane events, decodes each `Inbound` payload as a signed `Envelope`,
//! runs it through `medmesh-application`'s verify -> replay -> idempotency seam, then dispatches
//! by `message_type`. `RequestTransfer`/`TransferReceipt` delegate to
//! `medmesh_application::transfer_workflows` (ports + protocol only); `TransferSessionProposal`/
//! `TransferSessionAccept` are handled here directly since they need a live
//! `StreamingTransfer<Libp2pTransport>`, which `medmesh-application` must never construct
//! (`04_architecture.md` §3: `application -> transfer` is a forbidden dependency edge).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use medmesh_core::{
    CustodianAccessState, FederationStudyId, GrantStatus, NodeId, OperationId, OrganizationId,
    PatientMergedPayload,
};
use medmesh_ports::{
    AccessRequestRow, AccessRequestStorePort, AuditLogPort, AuditLogRow, GrantPushPort, GrantRow,
    GrantStorePort, IdempotencyStorePort, InboundShareStorePort, LedgerPort, OutboxPort, PacsPort,
    PatientAliasStorePort, PatientRepositoryPort, PatientRow, PeerCachePort, PendingInboundMerge,
    PendingInboundMerges, PendingOutboundMerges, ReplayGuardPort, StudyStorePort, TransferPort,
    TransferSessionStorePort, TransportEvent, TransportPort,
};
use medmesh_protocol::{
    decode_hex, AcceptMergePayload, Envelope, RejectMergePayload, RequestMergePayload,
    TransferReceipt, TransferSessionAccept, TransferSessionProposal,
};
use medmesh_transfer::{accept_proposal, create_outbound_session, StreamingTransfer};
use medmesh_transport::Libp2pTransport;
use parity_scale_codec::{Decode, Encode};

/// A proposal this node (as Custodian) has sent and is awaiting the matching
/// `TransferSessionAccept` for -- kept in memory only, keyed by `grant_operation_id`. A restart
/// between sending a proposal and receiving its accept loses this specific in-flight
/// negotiation (the study export is re-triggerable by the operator); full crash-recovery of an
/// in-flight *negotiation* -- as opposed to an in-flight *transfer*, which `transfer_sessions`
/// already survives via M6 T3 -- is a known limitation tracked for UC-8, out of scope for M8 T1.
pub struct PendingProposal {
    pub proposal: TransferSessionProposal,
    pub spool_path: String,
}

/// Shared with `GrantPusher` (`grant_push.rs`): constructed once by `bootstrap` so both the
/// dispatch coordinator and the grant-push auto-push path record into the same map, without
/// `GrantPusher` needing a full `DispatchContext` (which would need `GrantPusher` itself to
/// build its own `grant_push` field -- a real circular dependency, since UC-18's emergency
/// auto-release now needs `grant_push` on `DispatchContext`).
pub type PendingProposals = Arc<Mutex<HashMap<OperationId, PendingProposal>>>;

/// Everything the coordinator needs, gathered by `medmesh_node::bootstrap`. Cheap to `Clone`
/// (every field is an `Arc`), so the coordinator's spawned task owns an independent copy.
#[derive(Clone)]
pub struct DispatchContext {
    /// Raw pool handle for the placeholder-seed helpers (`medmesh_storage::
    /// seed_placeholder_study`/`seed_placeholder_grant`) -- the same "no chain-discovery sync
    /// yet, so bridge the FK gap with a reconcilable placeholder" pattern `bootstrap`'s own
    /// `seed_own_organization` call already uses for `organizations`.
    pub db: sqlx::SqlitePool,
    pub transport: Arc<Libp2pTransport>,
    pub peer_cache: Arc<dyn PeerCachePort>,
    pub replay_guard: Arc<dyn ReplayGuardPort>,
    pub idempotency_store: Arc<dyn IdempotencyStorePort>,
    pub access_requests: Arc<dyn AccessRequestStorePort>,
    pub sessions: Arc<dyn TransferSessionStorePort>,
    pub ledger: Arc<dyn LedgerPort>,
    pub outbox: Arc<dyn OutboxPort>,
    /// The Consumer's own record of studies it holds (M8 T1 task h) -- resolves the placeholder
    /// row `seed_placeholder_study` created back to a real row once `PacsPort::import` returns
    /// the actual local reference.
    pub studies: Arc<dyn StudyStorePort>,
    /// Used by the Consumer side to import a received transfer into local PACS after a
    /// verified receive (task h) -- the same `Arc` `GrantPusher` uses for the Custodian's
    /// export, not a second instance.
    pub pacs: Arc<dyn PacsPort>,
    /// The Custodian's own record of grants it issued (M8 T1 UC-14, task k) -- resolves an
    /// inbound `AcceptTransfer`/`RejectTransfer`'s `grant_operation_id` back to the study and
    /// consumer node to re-address, since a push accept-gate decision can arrive long after the
    /// synchronous grant call that minted it.
    pub grants: Arc<dyn GrantStorePort>,
    /// The Consumer's own queue of pending inbound pushes (M8 T1 UC-14, task j) -- a
    /// grant-first `AccessGranted` notification creates a `PENDING_ACCEPT` row here instead of
    /// streaming immediately (ADR-0025).
    pub inbound_shares: Arc<dyn InboundShareStorePort>,
    /// Used only for UC-18's emergency auto-release: the same auto-push a manual `POST
    /// /studies/{id}/grants` pull uses (task f), triggered here instead by an inbound emergency
    /// `RequestTransfer` when `emergency_auto_release` is opted in.
    pub grant_push: Arc<dyn GrantPushPort>,
    /// `sharing.emergency_auto_release` (ADR-0028/UC-18): an inbound emergency request
    /// auto-grants + auto-pushes immediately instead of waiting for an operator's manual grant.
    pub emergency_auto_release: bool,
    /// `sharing.reason_for_access_ledger_hash` (ADR-0029): whether an emergency auto-release
    /// hashes the local `reason_for_access` onto `AccessGranted.reason_for_access_hash`.
    pub reason_for_access_ledger_hash: bool,
    /// Local mirror of on-ledger `PatientMerged` (UC-17) -- written by both sides of a
    /// successful merge (read-time resolution, ADR-0045 item 1).
    pub patient_aliases: Arc<dyn PatientAliasStorePort>,
    /// Local FPID <-> local-patient mapping (UC-15, ADR-0023) -- used to attempt a
    /// deterministic match (national ID present) automatically upon receiving an identified
    /// pull's `RequestTransfer`.
    pub patients: Arc<dyn PatientRepositoryPort>,
    /// Shared with `medmesh-api`'s admin endpoints (UC-17): `RequestMerge`s this node received
    /// as counterparty and hasn't yet accepted/rejected.
    pub pending_inbound_merges: PendingInboundMerges,
    /// Shared with `medmesh-api`'s admin endpoints (UC-17): `RequestMerge`s this node sent as
    /// initiator and is awaiting `AcceptMerge`/`RejectMerge` for.
    pub pending_outbound_merges: PendingOutboundMerges,
    pub own_org_id: OrganizationId,
    pub own_node_id: NodeId,
    pub node_secret_key: Arc<[u8; 32]>,
    /// This node's raw Ed25519 org-key seed (ADR-0011) -- distinct from `node_secret_key`.
    /// Signs the Consumer's `TransferReceipt` (dual-signature non-repudiation, M8 T1 UC-2/UC-3);
    /// the envelope carrying it is still signed with the node key, like every other envelope.
    pub org_secret_key: Arc<[u8; 32]>,
    pub chunk_min: u32,
    pub chunk_max: u32,
    pub spool_dir: String,
    pending_proposals: PendingProposals,
    /// Append-only local audit trail (M8 T2) -- records the fixed `LocalAuditEvent` vocabulary
    /// (`TransferStarted`/`TransferFailed` here; `ConnectionEstablished`/`ConnectionLost` are
    /// recorded by `bootstrap`'s own transport-event subscriber, not the dispatch coordinator)
    /// plus the UC-18 emergency auto-release post-hoc review record ADR-0054 deferred to this
    /// task.
    pub audit_log: Arc<dyn AuditLogPort>,
}

impl DispatchContext {
    /// `pending_proposals` is constructed by `bootstrap` (before this call, so it can also be
    /// handed to `GrantPusher` -- see `PendingProposals`'s doc comment for why) and passed in
    /// rather than created fresh here; every other field the caller supplies is already wired by
    /// `bootstrap`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        db: sqlx::SqlitePool,
        transport: Arc<Libp2pTransport>,
        peer_cache: Arc<dyn PeerCachePort>,
        replay_guard: Arc<dyn ReplayGuardPort>,
        idempotency_store: Arc<dyn IdempotencyStorePort>,
        access_requests: Arc<dyn AccessRequestStorePort>,
        sessions: Arc<dyn TransferSessionStorePort>,
        ledger: Arc<dyn LedgerPort>,
        outbox: Arc<dyn OutboxPort>,
        studies: Arc<dyn StudyStorePort>,
        pacs: Arc<dyn PacsPort>,
        grants: Arc<dyn GrantStorePort>,
        inbound_shares: Arc<dyn InboundShareStorePort>,
        grant_push: Arc<dyn GrantPushPort>,
        emergency_auto_release: bool,
        reason_for_access_ledger_hash: bool,
        patient_aliases: Arc<dyn PatientAliasStorePort>,
        patients: Arc<dyn PatientRepositoryPort>,
        pending_inbound_merges: PendingInboundMerges,
        pending_outbound_merges: PendingOutboundMerges,
        own_org_id: OrganizationId,
        own_node_id: NodeId,
        node_secret_key: Arc<[u8; 32]>,
        org_secret_key: Arc<[u8; 32]>,
        chunk_min: u32,
        chunk_max: u32,
        spool_dir: String,
        pending_proposals: PendingProposals,
        audit_log: Arc<dyn AuditLogPort>,
    ) -> Self {
        Self {
            db,
            transport,
            peer_cache,
            replay_guard,
            idempotency_store,
            access_requests,
            sessions,
            ledger,
            outbox,
            studies,
            pacs,
            grants,
            inbound_shares,
            grant_push,
            emergency_auto_release,
            reason_for_access_ledger_hash,
            patient_aliases,
            patients,
            pending_inbound_merges,
            pending_outbound_merges,
            own_org_id,
            own_node_id,
            node_secret_key,
            org_secret_key,
            chunk_min,
            chunk_max,
            spool_dir,
            pending_proposals,
            audit_log,
        }
    }
}

/// Spawns the coordinator as a background task. Never returns except on an unrecoverable
/// transport failure (subscribe error, or the event stream closing) -- both are logged, since a
/// silently-dead dispatcher would look identical to "no inbound traffic" from the outside.
pub fn spawn_dispatch_coordinator(ctx: DispatchContext) {
    tokio::spawn(async move {
        let mut events = match ctx.transport.subscribe().await {
            Ok(events) => events,
            Err(e) => {
                tracing::error!(
                    error = %e,
                    "dispatch coordinator failed to subscribe to transport events; inbound P2P \
                     messages will never be processed"
                );
                return;
            }
        };
        loop {
            match events.recv().await {
                Ok(TransportEvent::Inbound { from, payload }) => {
                    if let Err(e) = handle_envelope(&ctx, from, payload).await {
                        tracing::error!(error = %e, %from, "failed to process inbound envelope");
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::error!(
                        skipped,
                        "dispatch coordinator lagged behind the transport event stream"
                    );
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    tracing::error!("transport event stream closed; dispatch coordinator exiting");
                    return;
                }
            }
        }
    });
}

async fn handle_envelope(
    ctx: &DispatchContext,
    from: NodeId,
    payload: Vec<u8>,
) -> anyhow::Result<()> {
    let envelope = Envelope::decode(&mut &payload[..])
        .map_err(|e| anyhow::anyhow!("failed to decode envelope: {e}"))?;

    anyhow::ensure!(
        envelope.sender_node_id == from,
        "envelope claims sender {} but transport authenticated {from}",
        envelope.sender_node_id
    );

    let Some(public_key_hex) = ctx
        .peer_cache
        .public_key_for_node(from)
        .await
        .map_err(|e| anyhow::anyhow!("peer cache lookup failed: {e}"))?
    else {
        anyhow::bail!("no known public key for sender {from} -- cannot verify envelope signature");
    };
    let public_key = decode_hex(&public_key_hex)
        .map_err(|e| anyhow::anyhow!("stored public key is not valid hex: {e}"))?;

    let inbound_ctx = medmesh_application::InboundContext {
        replay_guard: ctx.replay_guard.as_ref(),
        idempotency_store: ctx.idempotency_store.as_ref(),
    };
    let outcome = medmesh_application::handle_inbound(&envelope, &public_key, &inbound_ctx, || {
        "processed".to_string()
    })
    .await?;

    // A replayed/duplicate delivery already ran its side effect on the original delivery --
    // dispatching again would double-process (a second access_requests row, a second
    // TransferCompleted commit, ...).
    if matches!(
        outcome,
        medmesh_application::InboundOutcome::ReplayedCachedResult { .. }
    ) {
        return Ok(());
    }

    match envelope.message_type.as_str() {
        "RequestTransfer" => {
            let request = medmesh_application::handle_request_transfer_notification(
                ctx.access_requests.as_ref(),
                envelope.operation_id,
                &envelope.payload,
            )
            .await?;
            if let Some(matching_payload) = &request.patient_matching_payload {
                if let Some(national_id) = &matching_payload.national_id {
                    auto_match_deterministic(ctx, request.request_id, national_id).await;
                }
                // No national_id: non-deterministic path, left for the operator's
                // POST /access-requests/{id}/match (ADR-0023/ADR-0048) -- never automatic.
            }
            if request.emergency && ctx.emergency_auto_release {
                auto_release_emergency_grant(ctx, from, &request).await;
            }
        }
        "TransferSessionProposal" => {
            handle_transfer_session_proposal(ctx, from, &envelope.payload).await?;
        }
        "TransferSessionAccept" => {
            handle_transfer_session_accept(ctx, from, &envelope.payload).await?;
        }
        "TransferReceipt" => {
            handle_transfer_receipt(ctx, from, &envelope.payload).await?;
        }
        "AccessRevoked" => {
            handle_access_revoked(ctx, from, envelope.operation_id, &envelope.payload).await?;
        }
        "AccessGranted" => {
            handle_access_granted_notification(ctx, from, &envelope.payload).await?;
        }
        "AcceptTransfer" => {
            handle_accept_transfer(ctx, from, &envelope.payload).await?;
        }
        "RejectTransfer" => {
            handle_reject_transfer(ctx, from, &envelope.payload).await?;
        }
        "RequestMerge" => {
            handle_request_merge(ctx, from, &envelope.payload).await?;
        }
        "AcceptMerge" => {
            handle_accept_merge(ctx, from, &envelope.payload).await?;
        }
        "RejectMerge" => {
            handle_reject_merge(ctx, &envelope.payload).await?;
        }
        other => {
            tracing::debug!(
                message_type = %other,
                "no dispatch handler for this message_type (accepted at the envelope layer, \
                 ignored at dispatch)"
            );
        }
    }
    Ok(())
}

/// UC-15: an identified pull carrying a `national_id` is resolved automatically -- no operator
/// involved, matching ADR-0023's "deterministic if a national/regional ID is present." Looks up
/// the existing `patients` row by `(assigning_authority, value)`; if none exists, this is the
/// first-ever contact with this exact national ID at this org, so mints a fresh FPID-only row
/// (`local_patient_id: None`, pending a later operator link) -- still deterministic, since an
/// unmatched national ID unambiguously means "not seen before," not "ambiguous." Best-effort:
/// logs and returns rather than propagating, matching every other auto-action in this module.
async fn auto_match_deterministic(
    ctx: &DispatchContext,
    request_id: OperationId,
    national_id: &medmesh_core::NationalId,
) {
    let existing = match ctx
        .patients
        .find_by_national_id(&national_id.assigning_authority, &national_id.value)
        .await
    {
        Ok(existing) => existing,
        Err(e) => {
            tracing::error!(error = %e, %request_id, "deterministic match: patients lookup failed");
            return;
        }
    };

    let federation_patient_id = match existing {
        Some(patient) => patient.federation_patient_id,
        None => {
            let fpid = medmesh_core::FederationPatientId::new_v4();
            if let Err(e) = ctx
                .patients
                .create(PatientRow {
                    federation_patient_id: fpid,
                    local_patient_id: None,
                    national_id_assigning_authority: Some(national_id.assigning_authority.clone()),
                    national_id_value: Some(national_id.value.clone()),
                })
                .await
            {
                tracing::error!(error = %e, %request_id, "deterministic match: failed to mint a new patients row");
                return;
            }
            fpid
        }
    };

    if let Err(e) = ctx
        .access_requests
        .record_match(
            request_id,
            federation_patient_id,
            medmesh_core::MatchType::Deterministic,
            None,
        )
        .await
    {
        tracing::error!(error = %e, %request_id, "deterministic match: failed to record the match");
        return;
    }
    tracing::info!(%request_id, %federation_patient_id, "identified pull matched deterministically (national ID)");
}

/// UC-18: an inbound emergency `RequestTransfer` with `sharing.emergency_auto_release` opted in
/// auto-grants and auto-pushes immediately, bypassing the normal wait for an operator's manual
/// `POST /studies/{id}/grants`. Best-effort like the manual pull's own auto-push (task f) -- logs
/// and returns rather than propagating, so a failure here never takes down the dispatch
/// coordinator's event loop. The mandatory post-hoc review record UC-18 also calls for is
/// deferred (no `AuditPort`/audit_log exists yet, T2's job); the `tracing::warn!` below is the
/// only record of this release until that lands.
async fn auto_release_emergency_grant(
    ctx: &DispatchContext,
    consumer_node_id: NodeId,
    request: &AccessRequestRow,
) {
    let Some(federation_study_id) = request.federation_study_id else {
        tracing::error!(
            request_id = %request.request_id.as_uuid(),
            "emergency auto-release: request has no federation_study_id, cannot grant"
        );
        return;
    };

    let grant_operation_id = OperationId::new_v4();
    let reason_for_access_hash = if ctx.reason_for_access_ledger_hash {
        request.reason_for_access.as_deref().map(sha256_hex)
    } else {
        None
    };

    if let Err(e) = medmesh_application::grant_access(
        ctx.ledger.as_ref(),
        ctx.outbox.as_ref(),
        CustodianAccessState::NotShared,
        medmesh_application::GrantAccessInput {
            operation_id: grant_operation_id,
            federation_study_id,
            custodian_org_id: ctx.own_org_id,
            consumer_org_id: request.counterparty_org_id,
            in_response_to: Some(request.request_id),
            emergency: true,
            reason_for_access_hash,
        },
    )
    .await
    {
        tracing::error!(
            error = %e,
            request_id = %request.request_id.as_uuid(),
            "emergency auto-release: grant_access failed"
        );
        return;
    }

    if let Err(e) = ctx
        .grants
        .create(GrantRow {
            grant_id: grant_operation_id,
            federation_study_id,
            from_org: ctx.own_org_id,
            to_org: request.counterparty_org_id,
            in_response_to: Some(request.request_id),
            status: GrantStatus::Active,
            granted_at: chrono::Utc::now().to_rfc3339(),
            emergency: true,
            non_deterministic_match: false,
            consumer_node_id: Some(consumer_node_id),
        })
        .await
    {
        tracing::error!(error = %e, "emergency auto-release: failed to persist local grant record");
        return;
    }
    metrics::gauge!("grants_active").increment(1.0);

    tracing::warn!(
        federation_study_id = %federation_study_id.as_uuid(),
        grant_operation_id = %grant_operation_id.as_uuid(),
        %consumer_node_id,
        "emergency access auto-released (break-glass, ADR-0028/UC-18) -- pending post-hoc review"
    );

    // The mandatory post-hoc review record ADR-0054 deferred until `AuditPort` existed (M8 T2,
    // now landed): mirrors the just-committed `AccessGranted` with the ADR-0042 `system:`
    // attribution convention, so an auditor can find every break-glass release in `GET /audit`
    // without depending solely on the `tracing::warn!` above.
    record_audit(
        ctx.audit_log.as_ref(),
        medmesh_core::OnLedgerEvent::AccessGranted.as_str(),
        format!("remote:{}", request.counterparty_org_id),
        Some(federation_study_id),
        Some("system:emergency-auto-release".to_string()),
    )
    .await;

    if let Err(e) = ctx
        .grant_push
        .push_transfer(federation_study_id, grant_operation_id, consumer_node_id)
        .await
    {
        tracing::error!(
            error = %e,
            "emergency auto-release: failed to auto-push the transfer session proposal"
        );
    }
}

fn sha256_hex(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(s.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Best-effort local audit write (M8 T2): logs and swallows a storage failure rather than
/// failing the transfer/connection event it's attached to -- the audit trail is a record of
/// what happened, not a gate on whether it's allowed to happen.
async fn record_audit(
    audit_log: &dyn AuditLogPort,
    event_type: &str,
    actor: String,
    federation_study_id: Option<FederationStudyId>,
    acting_user: Option<String>,
) {
    if let Err(e) = audit_log
        .record(AuditLogRow {
            event_id: OperationId::new_v4(),
            event_type: event_type.to_string(),
            actor,
            federation_study_id,
            timestamp: chrono::Utc::now().to_rfc3339(),
            metadata_hash: None,
            ledger_reference: None,
            acting_user,
        })
        .await
    {
        tracing::error!(error = %e, event_type, "failed to record local audit entry");
    }
}

/// Consumer side: a Custodian just proposed a transfer. Negotiate it, persist the inbound
/// session row, start receiving in the background, and reply with the negotiated accept.
async fn handle_transfer_session_proposal(
    ctx: &DispatchContext,
    custodian: NodeId,
    payload: &[u8],
) -> anyhow::Result<()> {
    let proposal = TransferSessionProposal::decode(&mut &payload[..])
        .map_err(|e| anyhow::anyhow!("failed to decode TransferSessionProposal: {e}"))?;

    // `transfer_sessions` FK-references `studies` and `access_grants`, but this Consumer never
    // registered the Custodian's study and has no local ledger-sync-derived record of the grant
    // (chain discovery of remote studies/grants, ADR-0026, doesn't exist yet) -- seed
    // reconcilable placeholders, same pattern `peer_cache.rs`'s own `organizations` seed uses.
    let custodian_org = ctx
        .peer_cache
        .organization_for_node(custodian)
        .await
        .map_err(|e| anyhow::anyhow!("peer cache lookup failed: {e}"))?
        .ok_or_else(|| anyhow::anyhow!("no known organization for sender {custodian}"))?;
    medmesh_storage::seed_placeholder_study(&ctx.db, proposal.federation_study_id, custodian_org)
        .await
        .map_err(|e| anyhow::anyhow!("failed to seed placeholder study: {e}"))?;
    medmesh_storage::seed_placeholder_grant(
        &ctx.db,
        proposal.grant_operation_id,
        proposal.federation_study_id,
        custodian_org,
        ctx.own_org_id,
    )
    .await
    .map_err(|e| anyhow::anyhow!("failed to seed placeholder grant: {e}"))?;

    let spool_path = format!(
        "{}/{}.spool",
        ctx.spool_dir.trim_end_matches('/'),
        proposal.grant_operation_id.as_uuid()
    );
    let (transfer_id, accept) = accept_proposal(
        ctx.sessions.as_ref(),
        &proposal,
        custodian,
        ctx.own_node_id,
        ctx.chunk_min,
        ctx.chunk_max,
        spool_path.clone(),
    )
    .await
    .map_err(|e| anyhow::anyhow!("accept_proposal failed: {e}"))?;

    record_audit(
        ctx.audit_log.as_ref(),
        medmesh_core::LocalAuditEvent::TransferStarted.as_str(),
        format!("remote:{custodian_org}"),
        Some(proposal.federation_study_id),
        Some("system:transfer-engine".to_string()),
    )
    .await;
    metrics::counter!("transfers_total", "status" => "started").increment(1);

    let ctx_owned = ctx.clone();
    let proposal_owned = proposal.clone();
    tokio::spawn(async move {
        let engine =
            StreamingTransfer::new(ctx_owned.transport.clone(), ctx_owned.sessions.clone());
        match engine.receive(transfer_id).await {
            Ok(()) => {
                // Import into local PACS before attesting to it (task h) -- a failed import
                // must not send a receipt the Custodian will trust as "the Consumer has this
                // study now" (UC-2/UC-3's own acceptance: "Recipient Orthanc contains the
                // study").
                match ctx_owned
                    .pacs
                    .import(std::path::Path::new(&spool_path))
                    .await
                {
                    Ok(new_reference) => {
                        if let Err(e) = ctx_owned
                            .studies
                            .set_local_pacs_reference(
                                proposal_owned.federation_study_id,
                                new_reference,
                            )
                            .await
                        {
                            tracing::error!(error = %e, %transfer_id, "failed to record the imported local PACS reference");
                            return;
                        }
                        if let Err(e) =
                            send_transfer_receipt(&ctx_owned, custodian, &proposal_owned).await
                        {
                            tracing::error!(error = %e, %transfer_id, "failed to send TransferReceipt");
                        } else {
                            metrics::counter!("transfers_total", "status" => "completed")
                                .increment(1);
                        }
                    }
                    Err(e) => {
                        tracing::error!(error = %e, %transfer_id, "failed to import the received study into local PACS (UC-6)");
                        record_audit(
                            ctx_owned.audit_log.as_ref(),
                            medmesh_core::LocalAuditEvent::TransferFailed.as_str(),
                            format!("remote:{custodian_org}"),
                            Some(proposal_owned.federation_study_id),
                            Some("system:transfer-engine".to_string()),
                        )
                        .await;
                        metrics::counter!("transfers_total", "status" => "failed").increment(1);
                    }
                }
            }
            Err(e) => {
                tracing::error!(error = %e, %transfer_id, "inbound transfer failed (UC-6)");
                record_audit(
                    ctx_owned.audit_log.as_ref(),
                    medmesh_core::LocalAuditEvent::TransferFailed.as_str(),
                    format!("remote:{custodian_org}"),
                    Some(proposal_owned.federation_study_id),
                    Some("system:transfer-engine".to_string()),
                )
                .await;
                metrics::counter!("transfers_total", "status" => "failed").increment(1);
            }
        }
    });

    let reply = medmesh_application::build_signed_envelope(
        ctx.node_secret_key.as_ref(),
        ctx.own_node_id,
        "TransferSessionAccept",
        OperationId::new_v4(),
        accept.encode(),
    )
    .map_err(|e| anyhow::anyhow!("failed to sign TransferSessionAccept: {e}"))?;
    ctx.transport
        .send(custodian, reply.encode())
        .await
        .map_err(|e| anyhow::anyhow!("failed to send TransferSessionAccept: {e}"))?;
    Ok(())
}

/// Consumer side: a successful `engine.receive` already verified the reassembled bytes' hash
/// against `expected_integrity_hash` (M6 T4, UC-6) -- signing and sending a `TransferReceipt`
/// here is purely attesting to that already-verified fact with the Consumer's org key
/// (dual-signature non-repudiation, ADR-0011), not re-checking it.
async fn send_transfer_receipt(
    ctx: &DispatchContext,
    custodian: NodeId,
    proposal: &TransferSessionProposal,
) -> anyhow::Result<()> {
    // Minted here, reused verbatim as both the receipt's own `operation_id` (so
    // `signable_bytes()` covers the exact tuple the pallet's `complete_transfer` verifies,
    // ADR-0050) and the envelope's `operation_id` -- never regenerated downstream, so the
    // Custodian commits `TransferCompleted` under the exact id the Consumer's signature covers.
    let operation_id = OperationId::new_v4();
    let mut receipt = TransferReceipt {
        operation_id,
        federation_study_id: proposal.federation_study_id,
        grant_operation_id: proposal.grant_operation_id,
        verified_integrity_hash: proposal.expected_integrity_hash.clone(),
        consumer_org_id: ctx.own_org_id,
        consumer_receipt_signature: String::new(),
    };
    let signature = medmesh_protocol::sign_ed25519(
        ctx.org_secret_key.as_ref(),
        &receipt.signable_bytes().map_err(|e| {
            anyhow::anyhow!("failed to compute TransferReceipt signable bytes: {e}")
        })?,
    )
    .map_err(|e| anyhow::anyhow!("failed to sign TransferReceipt: {e}"))?;
    receipt.consumer_receipt_signature = signature.iter().map(|b| format!("{b:02x}")).collect();

    let envelope = medmesh_application::build_signed_envelope(
        ctx.node_secret_key.as_ref(),
        ctx.own_node_id,
        "TransferReceipt",
        operation_id,
        receipt.encode(),
    )
    .map_err(|e| anyhow::anyhow!("failed to sign envelope: {e}"))?;
    ctx.transport
        .send(custodian, envelope.encode())
        .await
        .map_err(|e| anyhow::anyhow!("failed to send TransferReceipt: {e}"))?;
    Ok(())
}

/// Custodian side: the Consumer accepted a proposal this node sent earlier (task f's
/// `grant_access` auto-push). Persist the outbound session row and start sending in the
/// background.
async fn handle_transfer_session_accept(
    ctx: &DispatchContext,
    consumer: NodeId,
    payload: &[u8],
) -> anyhow::Result<()> {
    let accept = TransferSessionAccept::decode(&mut &payload[..])
        .map_err(|e| anyhow::anyhow!("failed to decode TransferSessionAccept: {e}"))?;

    if !accept.accepted {
        tracing::warn!(
            reason = ?accept.reject_reason,
            grant_operation_id = %accept.grant_operation_id,
            "consumer rejected the transfer session proposal"
        );
        ctx.pending_proposals
            .lock()
            .unwrap()
            .remove(&accept.grant_operation_id);
        return Ok(());
    }

    let pending = ctx
        .pending_proposals
        .lock()
        .unwrap()
        .remove(&accept.grant_operation_id);
    let Some(pending) = pending else {
        anyhow::bail!(
            "no pending proposal found for grant_operation_id {}",
            accept.grant_operation_id
        );
    };

    let transfer_id = create_outbound_session(
        ctx.sessions.as_ref(),
        &pending.proposal,
        &accept,
        ctx.own_node_id,
        consumer,
        pending.spool_path,
    )
    .await
    .map_err(|e| anyhow::anyhow!("create_outbound_session failed: {e}"))?;

    let transport = ctx.transport.clone();
    let sessions = ctx.sessions.clone();
    tokio::spawn(async move {
        let engine = StreamingTransfer::new(transport, sessions);
        if let Err(e) = engine.send(transfer_id).await {
            tracing::error!(error = %e, %transfer_id, "outbound transfer failed");
        }
    });
    Ok(())
}

/// Custodian side: the Consumer's signed receipt for a completed transfer. Verify it against
/// the Consumer's ledger-registered org public key, then commit `TransferCompleted`.
async fn handle_transfer_receipt(
    ctx: &DispatchContext,
    from: NodeId,
    payload: &[u8],
) -> anyhow::Result<()> {
    let receipt = TransferReceipt::decode(&mut &payload[..])
        .map_err(|e| anyhow::anyhow!("failed to decode TransferReceipt: {e}"))?;

    let consumer_public_key = ctx
        .ledger
        .organization_public_key(receipt.consumer_org_id)
        .await
        .map_err(|e| anyhow::anyhow!("organization_public_key lookup failed: {e}"))?
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no registered public key for org {} -- cannot verify receipt",
                receipt.consumer_org_id
            )
        })?;

    // `GrantStorePort` is keyed by grant_id (a fresh id per grant), not queryable by
    // (study, consumer) lifecycle position -- every grant is still assumed to have reached
    // GRANTED before its receipt can arrive, same simplification `medmesh-api::admin::
    // post_grants` documents for the symmetric NOT_SHARED assumption.
    let (_next_state, _outcome) = medmesh_application::handle_transfer_receipt(
        ctx.ledger.as_ref(),
        ctx.outbox.as_ref(),
        CustodianAccessState::Granted,
        ctx.own_org_id,
        &consumer_public_key,
        &receipt,
    )
    .await
    .map_err(|e| anyhow::anyhow!("handle_transfer_receipt failed: {e}"))?;

    tracing::info!(
        %from,
        grant_operation_id = %receipt.grant_operation_id,
        "transfer completed and verified"
    );
    Ok(())
}

/// Consumer side: the Custodian revoked access (UC-4, task i) -- a best-effort P2P heads-up so
/// the Consumer deletes its managed copy and commits `DeletionAcknowledged` promptly instead of
/// waiting on ledger sync (not built yet). Deletes the local managed copy, tombstones the
/// `studies` row, then commits a signed `DeletionAcknowledged` referencing the revocation.
async fn handle_access_revoked(
    ctx: &DispatchContext,
    from: NodeId,
    operation_id: OperationId,
    payload: &[u8],
) -> anyhow::Result<()> {
    let (federation_study_id, grant_operation_id): (FederationStudyId, OperationId) =
        Decode::decode(&mut &payload[..])
            .map_err(|e| anyhow::anyhow!("failed to decode AccessRevoked payload: {e}"))?;

    let study = ctx
        .studies
        .get(federation_study_id)
        .await
        .map_err(|e| anyhow::anyhow!("studies lookup failed: {e}"))?
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no local studies row for {federation_study_id} -- cannot revoke a study never imported"
            )
        })?;

    ctx.pacs
        .delete(&study.local_pacs_reference)
        .await
        .map_err(|e| anyhow::anyhow!("failed to delete the managed study from local PACS: {e}"))?;

    ctx.studies
        .tombstone(federation_study_id)
        .await
        .map_err(|e| anyhow::anyhow!("failed to tombstone the studies row: {e}"))?;

    // Same "assumed" pattern as `handle_transfer_receipt`'s `CustodianAccessState::Granted` --
    // no ledger-sync-derived lifecycle query exists yet, so this handler assumes the
    // AccessRevoked event that just arrived is exactly the transition it's responding to.
    let (_next_state, _outcome) = medmesh_application::acknowledge_deletion(
        ctx.ledger.as_ref(),
        ctx.outbox.as_ref(),
        CustodianAccessState::Revoked,
        medmesh_application::DeletionAckInput {
            operation_id: OperationId::new_v4(),
            federation_study_id,
            consumer_org_id: ctx.own_org_id,
            revocation_operation_id: operation_id,
        },
    )
    .await
    .map_err(|e| anyhow::anyhow!("acknowledge_deletion failed: {e}"))?;

    tracing::info!(
        %from,
        %grant_operation_id,
        "managed study deleted and deletion acknowledged"
    );
    Ok(())
}

/// Consumer side: a grant-first `AccessGranted` push offer arrived (ADR-0025, UC-14, task j).
/// Records a `PENDING_ACCEPT` `inbound_shares` row instead of streaming immediately -- the
/// operator must separately `AcceptTransfer`/`RejectTransfer` (or let the TTL expire, task l)
/// before any bytes move.
async fn handle_access_granted_notification(
    ctx: &DispatchContext,
    from: NodeId,
    payload: &[u8],
) -> anyhow::Result<()> {
    let (federation_study_id, grant_operation_id, from_org, expires_at): (
        FederationStudyId,
        OperationId,
        OrganizationId,
        Option<String>,
    ) = Decode::decode(&mut &payload[..])
        .map_err(|e| anyhow::anyhow!("failed to decode AccessGranted payload: {e}"))?;

    // `inbound_shares.federation_study_id` FK-references `studies`, but this Consumer never
    // registered the Custodian's study -- seed a reconcilable placeholder, same pattern
    // `handle_transfer_session_proposal` already uses for the same structural reason.
    medmesh_storage::seed_placeholder_study(&ctx.db, federation_study_id, from_org)
        .await
        .map_err(|e| anyhow::anyhow!("failed to seed placeholder study: {e}"))?;

    ctx.inbound_shares
        .create(medmesh_ports::InboundShareRow {
            grant_operation_id,
            federation_study_id,
            from_org,
            custodian_node_id: from,
            status: medmesh_core::InboundShareStatus::PendingAccept,
            expires_at,
            decided_by_user: None,
        })
        .await
        .map_err(|e| anyhow::anyhow!("failed to create inbound_shares row: {e}"))?;

    tracing::info!(
        %from,
        %grant_operation_id,
        "recorded a pending inbound push awaiting accept/reject"
    );
    Ok(())
}

/// Custodian side: the Consumer accepted a push offer (ADR-0025, UC-14, task k). Triggers the
/// same export -> propose -> send flow `GrantPusher::push_transfer` runs synchronously for a
/// pull (task f) -- reused here, not duplicated, since a push's acceptance can arrive long after
/// the original grant call returned.
async fn handle_accept_transfer(
    ctx: &DispatchContext,
    from: NodeId,
    payload: &[u8],
) -> anyhow::Result<()> {
    let grant_operation_id: OperationId = Decode::decode(&mut &payload[..])
        .map_err(|e| anyhow::anyhow!("failed to decode AcceptTransfer payload: {e}"))?;

    let grant = ctx
        .grants
        .get(grant_operation_id)
        .await
        .map_err(|e| anyhow::anyhow!("grants lookup failed: {e}"))?
        .ok_or_else(|| anyhow::anyhow!("no local grant for {grant_operation_id}"))?;
    let consumer_node_id = grant.consumer_node_id.ok_or_else(|| {
        anyhow::anyhow!("grant {grant_operation_id} has no recorded consumer_node_id")
    })?;

    ctx.grant_push
        .push_transfer(
            grant.federation_study_id,
            grant_operation_id,
            consumer_node_id,
        )
        .await
        .map_err(|e| anyhow::anyhow!("push_transfer failed after accept: {e}"))?;

    tracing::info!(%from, %grant_operation_id, "accepted push -- transfer session proposed");
    Ok(())
}

/// Custodian side: the Consumer rejected a push offer, or its accept-gate TTL expired and the
/// Consumer is treating that as a reject (task l) -- either way, ADR-0025's "auto-revokes" means
/// committing the same on-ledger `AccessRevoked` UC-4 already provides (`RevokeAccessInput`,
/// task i), not a new off-ledger mechanism.
async fn handle_reject_transfer(
    ctx: &DispatchContext,
    from: NodeId,
    payload: &[u8],
) -> anyhow::Result<()> {
    let grant_operation_id: OperationId = Decode::decode(&mut &payload[..])
        .map_err(|e| anyhow::anyhow!("failed to decode RejectTransfer payload: {e}"))?;

    let grant = ctx
        .grants
        .get(grant_operation_id)
        .await
        .map_err(|e| anyhow::anyhow!("grants lookup failed: {e}"))?
        .ok_or_else(|| anyhow::anyhow!("no local grant for {grant_operation_id}"))?;

    // Same "assumed ACTIVE" pattern `medmesh-api::admin::post_revoke` uses, now gated by the
    // real persisted `GrantStatus` check the same way.
    if grant.status != medmesh_core::GrantStatus::Active {
        tracing::warn!(%grant_operation_id, "reject/expiry arrived for a grant that is already not ACTIVE -- ignoring");
        return Ok(());
    }

    medmesh_application::revoke_access(
        ctx.ledger.as_ref(),
        ctx.outbox.as_ref(),
        CustodianAccessState::Active,
        medmesh_application::RevokeAccessInput {
            operation_id: OperationId::new_v4(),
            federation_study_id: grant.federation_study_id,
            custodian_org_id: ctx.own_org_id,
            consumer_org_id: grant.to_org,
            grant_operation_id,
        },
    )
    .await
    .map_err(|e| anyhow::anyhow!("revoke_access failed: {e}"))?;

    ctx.grants
        .revoke(grant_operation_id)
        .await
        .map_err(|e| anyhow::anyhow!("failed to persist the grant revocation: {e}"))?;

    tracing::info!(%from, %grant_operation_id, "push rejected/expired -- grant revoked");
    Ok(())
}

/// Counterparty side (UC-17): an inbound `RequestMerge` is recorded in-memory, awaiting the
/// operator's accept/reject decision via the admin API (`GET`/`POST /merge-requests`) -- no
/// automatic response, matching the access-lifecycle pattern of every other operator-decision
/// flow in this milestone (`access_requests`, `inbound_shares`).
async fn handle_request_merge(
    ctx: &DispatchContext,
    from: NodeId,
    payload: &[u8],
) -> anyhow::Result<()> {
    let request = RequestMergePayload::decode(&mut &payload[..])
        .map_err(|e| anyhow::anyhow!("failed to decode RequestMerge: {e}"))?;
    let operation_id = request.operation_id;
    ctx.pending_inbound_merges.lock().unwrap().insert(
        operation_id,
        PendingInboundMerge {
            initiator_node_id: from,
            alias_patient_id: request.alias_patient_id,
            canonical_patient_id_candidate: request.canonical_patient_id_candidate,
            requesting_org_id: request.requesting_org_id,
            justification: request.justification,
        },
    );
    tracing::info!(%from, %operation_id, "recorded a pending inbound merge request awaiting accept/reject");
    Ok(())
}

/// Initiator side (UC-17): an inbound `AcceptMerge` only proceeds if it matches a merge this
/// node's own operator actually proposed (`pending_outbound_merges`) -- otherwise this node
/// would submit `PatientMerged` as writer/initiator for a merge nobody here ever decided to
/// start, just because some peer claimed to have accepted it. On a match, commits the
/// dual-signed `PatientMerged` event and mirrors the alias into this node's own
/// `patient_aliases` (read-time resolution, ADR-0045 item 1).
async fn handle_accept_merge(
    ctx: &DispatchContext,
    from: NodeId,
    payload: &[u8],
) -> anyhow::Result<()> {
    let accept = AcceptMergePayload::decode(&mut &payload[..])
        .map_err(|e| anyhow::anyhow!("failed to decode AcceptMerge: {e}"))?;
    let operation_id = accept.operation_id;

    let pending = ctx
        .pending_outbound_merges
        .lock()
        .unwrap()
        .remove(&operation_id);
    let Some(pending) = pending else {
        tracing::error!(%from, %operation_id, "AcceptMerge does not match any merge this node initiated -- ignoring");
        return Ok(());
    };
    if pending.counterparty_org_id != accept.counterparty_org_id
        || pending.alias_patient_id != accept.alias_patient_id
        || pending.canonical_patient_id_candidate != accept.canonical_patient_id
    {
        tracing::error!(
            %from, %operation_id,
            "AcceptMerge fields don't match the pending RequestMerge this node sent -- ignoring"
        );
        return Ok(());
    }

    let event = PatientMergedPayload {
        operation_id,
        writer_org_id: ctx.own_org_id,
        counterparty_org_id: accept.counterparty_org_id,
        timestamp: chrono::Utc::now().to_rfc3339(),
        protocol_version: "1.0.0".to_string(),
        alias_patient_id: accept.alias_patient_id,
        canonical_patient_id: accept.canonical_patient_id,
        writer_signature: String::new(), // recomputed by SubstrateLedger, never trusted here
        counterparty_signature: accept.counterparty_signature,
    };
    if let Err(e) = medmesh_application::merge_patients(ctx.ledger.as_ref(), event).await {
        tracing::error!(error = %e, %operation_id, "PatientMerged submission failed");
        return Ok(());
    }

    if let Err(e) = ctx
        .patient_aliases
        .insert(
            accept.alias_patient_id,
            accept.canonical_patient_id,
            &chrono::Utc::now().to_rfc3339(),
        )
        .await
    {
        tracing::error!(error = %e, "failed to record the local patient_aliases row after a successful merge");
    }

    tracing::info!(%from, %operation_id, "patient merge committed (initiator side)");
    Ok(())
}

/// Initiator side (UC-17): the counterparty declined -- just discard the pending outbound
/// request. No ledger event, both FPIDs remain distinct.
async fn handle_reject_merge(ctx: &DispatchContext, payload: &[u8]) -> anyhow::Result<()> {
    let reject = RejectMergePayload::decode(&mut &payload[..])
        .map_err(|e| anyhow::anyhow!("failed to decode RejectMerge: {e}"))?;
    ctx.pending_outbound_merges
        .lock()
        .unwrap()
        .remove(&reject.operation_id);
    tracing::info!(operation_id = %reject.operation_id, "merge request rejected by counterparty");
    Ok(())
}
