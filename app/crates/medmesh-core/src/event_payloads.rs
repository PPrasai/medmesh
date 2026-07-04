//! On-ledger event payload shapes, matching `events.schema.json`'s `LedgerEventBase` plus
//! per-event extensions exactly. Lives in `core` (not `protocol`) because both `ports`
//! (`LedgerPort::submit`) and `protocol` (envelope payload encoding) need this shape, and
//! `core` is the only crate both may depend on (`04_architecture.md` §3).

use crate::{FederationPatientId, FederationStudyId, OperationId, OrganizationId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedgerEventBase {
    pub operation_id: OperationId,
    pub federation_study_id: FederationStudyId,
    pub writer_org_id: OrganizationId,
    pub timestamp: String,
    pub protocol_version: String,
    pub writer_signature: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event_type")]
pub enum OnLedgerEventPayload {
    StudyRegistered {
        #[serde(flatten)]
        base: LedgerEventBase,
        /// Opaque FPID (ADR-0023); enables chain discovery (ADR-0026).
        federation_patient_id: FederationPatientId,
    },
    TransferRequested {
        #[serde(flatten)]
        base: LedgerEventBase,
        consumer_org_id: OrganizationId,
    },
    AccessGranted {
        #[serde(flatten)]
        base: LedgerEventBase,
        consumer_org_id: OrganizationId,
        /// `operation_id` of a `TransferRequested` (request-first) or `None` (grant-first,
        /// ADR-0002).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_response_to: Option<OperationId>,
        /// Break-glass grant (ADR-0028); custodian opt-in auto-release, always visible on-ledger.
        #[serde(default)]
        emergency: bool,
        /// Optional hash of the local reason-for-access record (ADR-0029, default off).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason_for_access_hash: Option<String>,
    },
    TransferCompleted {
        #[serde(flatten)]
        base: LedgerEventBase,
        consumer_org_id: OrganizationId,
        grant_operation_id: OperationId,
        transfer_integrity_hash: String,
        consumer_receipt_signature: String,
    },
    AccessRevoked {
        #[serde(flatten)]
        base: LedgerEventBase,
        consumer_org_id: OrganizationId,
        grant_operation_id: OperationId,
    },
    DeletionAcknowledged {
        #[serde(flatten)]
        base: LedgerEventBase,
        revocation_operation_id: OperationId,
    },
}

impl OnLedgerEventPayload {
    /// The event's `operation_id`, common to every variant via `LedgerEventBase`.
    pub fn operation_id(&self) -> OperationId {
        match self {
            Self::StudyRegistered { base, .. }
            | Self::TransferRequested { base, .. }
            | Self::AccessGranted { base, .. }
            | Self::TransferCompleted { base, .. }
            | Self::AccessRevoked { base, .. }
            | Self::DeletionAcknowledged { base, .. } => base.operation_id,
        }
    }

    /// The event's `federation_study_id`, common to every variant via `LedgerEventBase`.
    pub fn federation_study_id(&self) -> FederationStudyId {
        match self {
            Self::StudyRegistered { base, .. }
            | Self::TransferRequested { base, .. }
            | Self::AccessGranted { base, .. }
            | Self::TransferCompleted { base, .. }
            | Self::AccessRevoked { base, .. }
            | Self::DeletionAcknowledged { base, .. } => base.federation_study_id,
        }
    }
}

/// `PatientMerged` (ADR-0027, protocol v2): patient-level, so it deliberately does NOT extend
/// `LedgerEventBase`/join `OnLedgerEventPayload` — a merge is not scoped to one
/// `federation_study_id`. `writer_org_id` is the merge initiator; `counterparty_org_id`/
/// `counterparty_signature` is the confirming org's half of the dual signature
/// (`events.schema.json#/$defs/PatientMerged`). Submitted via `LedgerPort::submit_patient_merge`
/// (M7 T1/T2), a separate method from `submit` for the same reason it isn't an
/// `OnLedgerEventPayload` variant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatientMergedPayload {
    pub operation_id: OperationId,
    pub writer_org_id: OrganizationId,
    pub counterparty_org_id: OrganizationId,
    pub timestamp: String,
    pub protocol_version: String,
    /// FPID being retired.
    pub alias_patient_id: FederationPatientId,
    /// Surviving FPID.
    pub canonical_patient_id: FederationPatientId,
    pub writer_signature: String,
    pub counterparty_signature: String,
}
