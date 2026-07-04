//! The derivation fold over on-ledger events (M4 T3, `05_protocol_and_ledger.md` §9): "derived
//! state is a fold over the ordered, validated event history." `medmesh-ledger` (M7) validates
//! against the same 9 invariants when it accepts an event into the chain; this fold is the
//! application-side view a node builds by replaying events it has already seen, and both must
//! agree (`ledger_invariants.vectors.json` drives both).
//!
//! Tracks a single (study, consumer) relationship — every vector case does the same.

use std::collections::{HashMap, HashSet};

use medmesh_core::{FederationPatientId, GrantStatus, LedgerWriter, OnLedgerEvent, OperationId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LedgerInvariantViolation {
    #[error("study_not_registered")]
    StudyNotRegistered,
    #[error("referenced_request_absent")]
    ReferencedRequestAbsent,
    #[error("no_active_grant")]
    NoActiveGrant,
    #[error("grant_not_active")]
    GrantNotActive,
    #[error("missing_dual_signature")]
    MissingDualSignature,
    #[error("revocation_absent")]
    RevocationAbsent,
    #[error("duplicate_operation_id")]
    DuplicateOperationId,
    #[error("wrong_writer_role")]
    WrongWriterRole,
    #[error("patient_not_known")]
    PatientNotKnown,
    #[error("cannot_merge_patient_with_itself")]
    CannotMergePatientWithItself,
}

/// The event fields the fold needs, independent of any particular wire encoding — a case-by-
/// case abstraction of `events.schema.json`'s six on-ledger event shapes, matching the
/// contract vectors' own loose per-event-type field set.
#[derive(Debug, Clone)]
pub struct LedgerEventEntry {
    pub event_type: OnLedgerEvent,
    pub operation_id: OperationId,
    pub writer: LedgerWriter,
    /// `AccessGranted`'s optional citation of a prior `TransferRequested` (`None` = grant-first,
    /// ADR-0002).
    pub in_response_to: Option<OperationId>,
    /// `TransferCompleted`/`AccessRevoked`'s reference to the `AccessGranted` they act on.
    pub grant_operation_id: Option<OperationId>,
    /// `DeletionAcknowledged`'s reference to the `AccessRevoked` it acknowledges.
    pub revocation_operation_id: Option<OperationId>,
    /// `TransferCompleted`/`PatientMerged` only: was the receipt/counterparty dual-signed
    /// (ADR-0008/ADR-0027)?
    pub dual_signed: Option<bool>,
    /// `StudyRegistered` only: the FPID it registers (ADR-0023). Required by the schema, but
    /// optional here since older/non-FPID vector cases omit it.
    pub federation_patient_id: Option<FederationPatientId>,
    /// `PatientMerged` only: the FPID being retired.
    pub alias_patient_id: Option<FederationPatientId>,
    /// `PatientMerged` only: the surviving FPID.
    pub canonical_patient_id: Option<FederationPatientId>,
}

#[derive(Debug, Clone, Default)]
pub struct DerivedState {
    pub study_registered: bool,
    pub consumer_access: Option<GrantStatus>,
    pub deletion_acknowledged: bool,
    pub active_grant_count: usize,
    /// Every FPID resolved through `patient_aliases` to its canonical value (ADR-0027). Basic
    /// mechanics only -- ADR-0045 (proposed, awaiting sign-off) governs read-time resolution
    /// scope, simultaneous-cross-merge tie-break, and evidence retention; not implemented here.
    pub patient_aliases: HashMap<FederationPatientId, FederationPatientId>,

    requested_operation_ids: HashSet<OperationId>,
    active_grants: HashSet<OperationId>,
    revoked_grant_operation_ids: HashSet<OperationId>,
    revocation_event_ids: HashSet<OperationId>,
    seen_operation_ids: HashSet<OperationId>,
    known_patients: HashSet<FederationPatientId>,
}

impl DerivedState {
    pub fn new() -> Self {
        Self::default()
    }
}

/// The writer role every on-ledger event type requires (`05_protocol_and_ledger.md` §8/§20).
/// `None` for `PatientMerged`: it's the one exception with no single required writer (either
/// role may initiate; dual-signature is the check that applies instead, ADR-0027).
fn required_writer(event_type: OnLedgerEvent) -> Option<LedgerWriter> {
    match event_type {
        OnLedgerEvent::StudyRegistered
        | OnLedgerEvent::AccessGranted
        | OnLedgerEvent::TransferCompleted
        | OnLedgerEvent::AccessRevoked => Some(LedgerWriter::Custodian),
        OnLedgerEvent::TransferRequested | OnLedgerEvent::DeletionAcknowledged => {
            Some(LedgerWriter::Consumer)
        }
        OnLedgerEvent::PatientMerged => None,
    }
}

/// Applies one event to `state`, mutating it only on success. On rejection `state` is
/// untouched — callers can keep folding a fresh sequence, or (idempotency, ADR-0004) re-try
/// the same already-seen `operation_id` and confirm nothing changed.
pub fn apply_event(
    state: &mut DerivedState,
    event: &LedgerEventEntry,
) -> Result<(), LedgerInvariantViolation> {
    if state.seen_operation_ids.contains(&event.operation_id) {
        return Err(LedgerInvariantViolation::DuplicateOperationId);
    }
    if let Some(required) = required_writer(event.event_type) {
        if event.writer != required {
            return Err(LedgerInvariantViolation::WrongWriterRole);
        }
    }

    match event.event_type {
        OnLedgerEvent::StudyRegistered => {
            state.study_registered = true;
            if let Some(fpid) = event.federation_patient_id {
                state.known_patients.insert(fpid);
            }
        }
        OnLedgerEvent::TransferRequested => {
            require_study_registered(state)?;
            state.requested_operation_ids.insert(event.operation_id);
        }
        OnLedgerEvent::AccessGranted => {
            require_study_registered(state)?;
            if let Some(requested) = event.in_response_to {
                if !state.requested_operation_ids.contains(&requested) {
                    return Err(LedgerInvariantViolation::ReferencedRequestAbsent);
                }
            }
            state.active_grants.insert(event.operation_id);
            state.consumer_access = Some(GrantStatus::Active);
        }
        OnLedgerEvent::TransferCompleted => {
            require_study_registered(state)?;
            let grant_id = event
                .grant_operation_id
                .ok_or(LedgerInvariantViolation::NoActiveGrant)?;
            if state.revoked_grant_operation_ids.contains(&grant_id) {
                return Err(LedgerInvariantViolation::GrantNotActive);
            }
            if !state.active_grants.contains(&grant_id) {
                return Err(LedgerInvariantViolation::NoActiveGrant);
            }
            if event.dual_signed != Some(true) {
                return Err(LedgerInvariantViolation::MissingDualSignature);
            }
        }
        OnLedgerEvent::AccessRevoked => {
            require_study_registered(state)?;
            let grant_id = event
                .grant_operation_id
                .ok_or(LedgerInvariantViolation::NoActiveGrant)?;
            if !state.active_grants.remove(&grant_id) {
                let already_revoked = state.revoked_grant_operation_ids.contains(&grant_id);
                return Err(if already_revoked {
                    LedgerInvariantViolation::GrantNotActive
                } else {
                    LedgerInvariantViolation::NoActiveGrant
                });
            }
            state.revoked_grant_operation_ids.insert(grant_id);
            state.revocation_event_ids.insert(event.operation_id);
            state.consumer_access = Some(GrantStatus::Revoked);
        }
        OnLedgerEvent::DeletionAcknowledged => {
            require_study_registered(state)?;
            let revocation_id = event
                .revocation_operation_id
                .ok_or(LedgerInvariantViolation::RevocationAbsent)?;
            if !state.revocation_event_ids.contains(&revocation_id) {
                return Err(LedgerInvariantViolation::RevocationAbsent);
            }
            state.deletion_acknowledged = true;
        }
        OnLedgerEvent::PatientMerged => {
            let alias = event
                .alias_patient_id
                .ok_or(LedgerInvariantViolation::PatientNotKnown)?;
            let canonical = event
                .canonical_patient_id
                .ok_or(LedgerInvariantViolation::PatientNotKnown)?;
            if alias == canonical {
                return Err(LedgerInvariantViolation::CannotMergePatientWithItself);
            }
            if !state.known_patients.contains(&alias) || !state.known_patients.contains(&canonical)
            {
                return Err(LedgerInvariantViolation::PatientNotKnown);
            }
            if event.dual_signed != Some(true) {
                return Err(LedgerInvariantViolation::MissingDualSignature);
            }
            state.patient_aliases.insert(alias, canonical);
        }
    }

    state.active_grant_count = state.active_grants.len();
    state.seen_operation_ids.insert(event.operation_id);
    Ok(())
}

fn require_study_registered(state: &DerivedState) -> Result<(), LedgerInvariantViolation> {
    if state.study_registered {
        Ok(())
    } else {
        Err(LedgerInvariantViolation::StudyNotRegistered)
    }
}

/// Folds `events` in order, stopping at the first rejected event. `Err` carries the index of
/// the rejected event and why.
pub fn fold_events(
    events: &[LedgerEventEntry],
) -> Result<DerivedState, (usize, LedgerInvariantViolation)> {
    let mut state = DerivedState::new();
    for (index, event) in events.iter().enumerate() {
        apply_event(&mut state, event).map_err(|violation| (index, violation))?;
    }
    Ok(state)
}
