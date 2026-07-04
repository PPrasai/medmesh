//! Access lifecycle state machine (`05_protocol_and_ledger.md` §7,
//! `access_lifecycle.vectors.json`). Custodian and Consumer each maintain their own view;
//! `medmesh-application` drives these pure transitions as workflows commit ledger events.

use crate::macros::string_enum;

string_enum!(
    /// The Custodian's view of one (study, consumer) access relationship.
    CustodianAccessState {
        NotShared => "NOT_SHARED",
        Granted => "GRANTED",
        Active => "ACTIVE",
        Revoked => "REVOKED",
        Deleted => "DELETED",
    }
);

string_enum!(
    /// The Consumer's view of one (study, consumer) access relationship.
    ConsumerAccessState {
        NoAccess => "NO_ACCESS",
        PendingTransfer => "PENDING_TRANSFER",
        Available => "AVAILABLE",
        DeletePending => "DELETE_PENDING",
        Deleted => "DELETED",
    }
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustodianEvent {
    GrantAccess,
    TransferCompleted,
    RevokeAccess,
    DeletionAcknowledged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsumerEvent {
    AccessGranted,
    TransferVerifiedAndImported,
    IntegrityFailed,
    AccessRevoked,
    ManagedStudyRemoved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TransitionRejection {
    #[error("no_active_grant")]
    NoActiveGrant,
    #[error("terminal_state")]
    TerminalState,
    #[error("invalid_transition")]
    InvalidTransition,
}

/// The 7 custodian cases in `access_lifecycle.vectors.json`.
pub fn custodian_transition(
    state: CustodianAccessState,
    event: CustodianEvent,
) -> Result<CustodianAccessState, TransitionRejection> {
    use CustodianAccessState::*;
    use CustodianEvent::*;

    match (state, event) {
        (NotShared, GrantAccess) => Ok(Granted),
        (Granted, TransferCompleted) => Ok(Active),
        (Active, RevokeAccess) => Ok(Revoked),
        (Revoked, DeletionAcknowledged) => Ok(Deleted),
        // Re-grant loop (CONSOLE_design.md §10.3): DELETED is terminal only for a repeated
        // DeletionAcknowledged, not for the custodian sharing again later -- a fresh grant must
        // still go through GRANTED -> ACTIVE via its own TransferCompleted, same as any grant.
        (Deleted, GrantAccess) => Ok(Granted),
        (Deleted, DeletionAcknowledged) => Err(TransitionRejection::TerminalState),
        (NotShared, RevokeAccess) | (NotShared, TransferCompleted) => {
            Err(TransitionRejection::NoActiveGrant)
        }
        _ => Err(TransitionRejection::InvalidTransition),
    }
}

/// The 5 consumer cases in `access_lifecycle.vectors.json` (all accepted transitions; no
/// consumer-side rejection case exists in the contract).
pub fn consumer_transition(
    state: ConsumerAccessState,
    event: ConsumerEvent,
) -> Result<ConsumerAccessState, TransitionRejection> {
    use ConsumerAccessState::*;
    use ConsumerEvent::*;

    match (state, event) {
        (NoAccess, AccessGranted) => Ok(PendingTransfer),
        (PendingTransfer, TransferVerifiedAndImported) => Ok(Available),
        (PendingTransfer, IntegrityFailed) => Ok(PendingTransfer),
        (Available, AccessRevoked) => Ok(DeletePending),
        (DeletePending, ManagedStudyRemoved) => Ok(Deleted),
        _ => Err(TransitionRejection::InvalidTransition),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custodian_happy_path() {
        let mut state = CustodianAccessState::NotShared;
        state = custodian_transition(state, CustodianEvent::GrantAccess).unwrap();
        assert_eq!(state, CustodianAccessState::Granted);
        state = custodian_transition(state, CustodianEvent::TransferCompleted).unwrap();
        assert_eq!(state, CustodianAccessState::Active);
        state = custodian_transition(state, CustodianEvent::RevokeAccess).unwrap();
        assert_eq!(state, CustodianAccessState::Revoked);
        state = custodian_transition(state, CustodianEvent::DeletionAcknowledged).unwrap();
        assert_eq!(state, CustodianAccessState::Deleted);
    }

    #[test]
    fn custodian_rejects_revoke_and_completion_before_any_grant() {
        assert_eq!(
            custodian_transition(
                CustodianAccessState::NotShared,
                CustodianEvent::RevokeAccess
            )
            .unwrap_err(),
            TransitionRejection::NoActiveGrant
        );
        assert_eq!(
            custodian_transition(
                CustodianAccessState::NotShared,
                CustodianEvent::TransferCompleted
            )
            .unwrap_err(),
            TransitionRejection::NoActiveGrant
        );
    }

    #[test]
    fn custodian_deleted_is_terminal() {
        assert_eq!(
            custodian_transition(
                CustodianAccessState::Deleted,
                CustodianEvent::DeletionAcknowledged
            )
            .unwrap_err(),
            TransitionRejection::TerminalState
        );
    }

    #[test]
    fn consumer_happy_path_with_a_retry_after_integrity_failure() {
        let mut state = ConsumerAccessState::NoAccess;
        state = consumer_transition(state, ConsumerEvent::AccessGranted).unwrap();
        assert_eq!(state, ConsumerAccessState::PendingTransfer);
        state = consumer_transition(state, ConsumerEvent::IntegrityFailed).unwrap();
        assert_eq!(state, ConsumerAccessState::PendingTransfer);
        state = consumer_transition(state, ConsumerEvent::TransferVerifiedAndImported).unwrap();
        assert_eq!(state, ConsumerAccessState::Available);
        state = consumer_transition(state, ConsumerEvent::AccessRevoked).unwrap();
        assert_eq!(state, ConsumerAccessState::DeletePending);
        state = consumer_transition(state, ConsumerEvent::ManagedStudyRemoved).unwrap();
        assert_eq!(state, ConsumerAccessState::Deleted);
    }
}
