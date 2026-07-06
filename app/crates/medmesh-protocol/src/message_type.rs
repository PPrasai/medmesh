//! Known `message_type` values (M3 T5, `05_protocol_and_ledger.md` §11): "unknown optional
//! message types are ignored" — an envelope naming a type outside this list is accepted at
//! the envelope layer (subject to signature/replay/version, same as any message) but its
//! payload is never dispatched to a handler; the connection is never dropped for it.

/// Every `message_type` this implementation understands (`message_envelope.schema.json`'s
/// enum): the 10 commands (ADR-0001), the 6 on-ledger events (ADR-0010), the 3
/// transfer-session control types (M6, `transfer_session.schema.json`), and the 3 merge control
/// types (UC-17, `merge_session.schema.json`, ADR-0027/ADR-0034).
pub const KNOWN_MESSAGE_TYPES: &[&str] = &[
    "Handshake",
    "Heartbeat",
    "Disconnect",
    "RegisterStudy",
    "RequestTransfer",
    "GrantAccess",
    "AcceptTransfer",
    "RejectTransfer",
    "RevokeAccess",
    "RequestDeletion",
    "StudyRegistered",
    "TransferRequested",
    "AccessGranted",
    "TransferCompleted",
    "AccessRevoked",
    "DeletionAcknowledged",
    "TransferReceipt",
    "TransferSessionProposal",
    "TransferSessionAccept",
    "RequestMerge",
    "AcceptMerge",
    "RejectMerge",
];

pub fn is_known_message_type(message_type: &str) -> bool {
    KNOWN_MESSAGE_TYPES.contains(&message_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_a_known_type_and_rejects_an_unknown_one() {
        assert!(is_known_message_type("RegisterStudy"));
        assert!(!is_known_message_type("FutureOptionalPing"));
    }
}
