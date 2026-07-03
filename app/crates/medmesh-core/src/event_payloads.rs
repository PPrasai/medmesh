//! On-ledger event payload shapes, matching `events.schema.json`'s `LedgerEventBase` plus
//! per-event extensions exactly. Lives in `core` (not `protocol`) because both `ports`
//! (`LedgerPort::submit`) and `protocol` (envelope payload encoding) need this shape, and
//! `core` is the only crate both may depend on (`04_architecture.md` §3).

use crate::{FederationStudyId, OperationId, OrganizationId};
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
            Self::StudyRegistered { base }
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
            Self::StudyRegistered { base }
            | Self::TransferRequested { base, .. }
            | Self::AccessGranted { base, .. }
            | Self::TransferCompleted { base, .. }
            | Self::AccessRevoked { base, .. }
            | Self::DeletionAcknowledged { base, .. } => base.federation_study_id,
        }
    }
}
