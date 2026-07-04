//! The canonical command/event vocabulary (ADR-0001), matching
//! `contracts/schemas/events.schema.json` exactly — see
//! `medmesh-core/tests/events_vocabulary.rs`. Commands and events are disjoint sets.

use crate::macros::string_enum;

string_enum!(
    #[derive(parity_scale_codec::Encode, parity_scale_codec::Decode)]
    /// Requests an action. Disjoint from the event enums.
    Command {
        Handshake => "Handshake",
        Heartbeat => "Heartbeat",
        Disconnect => "Disconnect",
        RegisterStudy => "RegisterStudy",
        RequestTransfer => "RequestTransfer",
        GrantAccess => "GrantAccess",
        AcceptTransfer => "AcceptTransfer",
        RejectTransfer => "RejectTransfer",
        RevokeAccess => "RevokeAccess",
        RequestDeletion => "RequestDeletion",
        RequestMerge => "RequestMerge",
        AcceptMerge => "AcceptMerge",
        RejectMerge => "RejectMerge",
    }
);

string_enum!(
    #[derive(parity_scale_codec::Encode, parity_scale_codec::Decode)]
    /// Committed to the consortium ledger; signed by its writer; validated per
    /// `ledger_invariants.vectors.json` (ADR-0010).
    OnLedgerEvent {
        StudyRegistered => "StudyRegistered",
        TransferRequested => "TransferRequested",
        AccessGranted => "AccessGranted",
        TransferCompleted => "TransferCompleted",
        AccessRevoked => "AccessRevoked",
        DeletionAcknowledged => "DeletionAcknowledged",
        PatientMerged => "PatientMerged",
    }
);

string_enum!(
    #[derive(parity_scale_codec::Encode, parity_scale_codec::Decode)]
    /// Recorded in the node's local `audit_log` only; never committed to the ledger
    /// (ADR-0010).
    LocalAuditEvent {
        TransferStarted => "TransferStarted",
        TransferProgress => "TransferProgress",
        TransferFailed => "TransferFailed",
        ConnectionEstablished => "ConnectionEstablished",
        ConnectionLost => "ConnectionLost",
    }
);

string_enum!(
    #[derive(parity_scale_codec::Encode, parity_scale_codec::Decode)]
    /// The single organization role that submits a given on-ledger event (spec 05 §8).
    LedgerWriter {
        Custodian => "Custodian",
        Consumer => "Consumer",
    }
);
