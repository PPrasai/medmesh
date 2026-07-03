//! On-ledger event payload shapes (M3 T1), matching `events.schema.json`'s `LedgerEventBase`
//! plus per-event extensions exactly. These are the concrete types a ledger-event envelope's
//! `payload` bytes decode to once SCALE-encoded — `medmesh-protocol`'s generic envelope
//! (`envelope.rs`) never interprets them itself.

use medmesh_core::{FederationStudyId, OperationId, OrganizationId};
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
