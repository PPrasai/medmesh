//! Domain types, IDs, state enums, and the canonical command/event vocabulary (ADR-0001).
//! The leaf of the dependency graph (04_architecture.md §3): no async, no IO.

mod macros;

mod access_lifecycle;
mod error;
mod event_payloads;
mod ids;
mod patient_matching;
mod state;
mod vocabulary;

pub use access_lifecycle::{
    consumer_transition, custodian_transition, ConsumerAccessState, ConsumerEvent,
    CustodianAccessState, CustodianEvent, TransitionRejection,
};
pub use error::DomainError;
pub use event_payloads::{LedgerEventBase, OnLedgerEventPayload, PatientMergedPayload};
pub use ids::{
    FederationPatientId, FederationStudyId, MessageId, NodeId, OperationId, OrganizationId,
    TransferId, WorkflowId,
};
pub use patient_matching::{NationalId, PatientMatchingPayload};
pub use state::{
    AccessRequestStatus, ConnectionState, GrantStatus, InboundShareStatus, MatchType, NodeMode,
    PendingOperationStatus, TransferDirection, TransferStatus, TrustStatus, WorkflowStatus,
};
pub use vocabulary::{Command, LedgerWriter, LocalAuditEvent, OnLedgerEvent};

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::str::FromStr;

    use super::*;

    fn as_str_set<T: Copy>(all: &[T], as_str: impl Fn(T) -> &'static str) -> BTreeSet<String> {
        all.iter().map(|&v| as_str(v).to_string()).collect()
    }

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    // Pinned against the exact `CHECK (... IN (...))` value lists in
    // `contracts/schemas/db_schema.sql` and the `Health.mode` enum in
    // `contracts/openapi/admin_api.yaml` — a typo here must fail the gate.
    #[test]
    fn state_enums_match_db_schema_check_constraints() {
        assert_eq!(
            as_str_set(TrustStatus::ALL, TrustStatus::as_str),
            set(&["PENDING", "TRUSTED", "SUSPENDED"])
        );
        assert_eq!(
            as_str_set(ConnectionState::ALL, ConnectionState::as_str),
            set(&[
                "DISCONNECTED",
                "CONNECTING",
                "HANDSHAKE",
                "AUTHENTICATED",
                "READY"
            ])
        );
        assert_eq!(
            as_str_set(GrantStatus::ALL, GrantStatus::as_str),
            set(&["ACTIVE", "REVOKED", "EXPIRED"])
        );
        assert_eq!(
            as_str_set(TransferStatus::ALL, TransferStatus::as_str),
            set(&["PENDING", "IN_PROGRESS", "COMPLETED", "FAILED"])
        );
        assert_eq!(
            as_str_set(TransferDirection::ALL, TransferDirection::as_str),
            set(&["OUTBOUND", "INBOUND"])
        );
        assert_eq!(
            as_str_set(PendingOperationStatus::ALL, PendingOperationStatus::as_str),
            set(&["PENDING", "CONFIRMED", "FAILED"])
        );
        assert_eq!(
            as_str_set(WorkflowStatus::ALL, WorkflowStatus::as_str),
            set(&["RUNNING", "COMPLETED", "FAILED"])
        );
        assert_eq!(
            as_str_set(NodeMode::ALL, NodeMode::as_str),
            set(&["STARTING", "LOCAL_ONLY", "READY"])
        );
        assert_eq!(
            as_str_set(InboundShareStatus::ALL, InboundShareStatus::as_str),
            set(&["PENDING_ACCEPT", "ACCEPTED", "REJECTED", "EXPIRED"])
        );
        assert_eq!(
            as_str_set(AccessRequestStatus::ALL, AccessRequestStatus::as_str),
            set(&["PENDING", "APPROVED", "DENIED", "EXPIRED"])
        );
        assert_eq!(
            as_str_set(MatchType::ALL, MatchType::as_str),
            set(&["DETERMINISTIC", "NON_DETERMINISTIC"])
        );
    }

    #[test]
    fn state_enums_round_trip_display_and_from_str() {
        for &v in TransferStatus::ALL {
            assert_eq!(TransferStatus::from_str(&v.to_string()).unwrap(), v);
        }
        assert!(TransferStatus::from_str("NOT_A_STATUS").is_err());
    }

    #[test]
    fn uuid_newtypes_round_trip_json() {
        let id = FederationStudyId::new_v4();
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(
            serde_json::from_str::<FederationStudyId>(&json).unwrap(),
            id
        );
    }
}
