//! Pure replay checks over caller-supplied prior state (M3 T3, ADR-0004). The state itself
//! (last sequence per sender, seen message ids) lives in `medmesh-storage` behind
//! `ReplayGuardPort`; this crate only decides accept/reject once that state is loaded.

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReplayRejection {
    #[error("duplicate_message_id")]
    DuplicateMessageId,
    #[error("stale_sequence")]
    StaleSequence,
}

impl ReplayRejection {
    /// The canonical reason string used by the contract vectors.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DuplicateMessageId => "duplicate_message_id",
            Self::StaleSequence => "stale_sequence",
        }
    }
}

pub struct ReplayCheck {
    pub message_id_already_seen: bool,
    pub sequence_number: u64,
    /// `sender`'s last recorded sequence number (`None` if this is the first message ever
    /// seen from them — any sequence number is then fresh).
    pub last_sequence: Option<u64>,
}

/// Order matches `05_protocol_and_ledger.md` §3: duplicate message id, then stale/non-
/// monotonic sequence.
pub fn check_replay(check: ReplayCheck) -> Result<(), ReplayRejection> {
    if check.message_id_already_seen {
        return Err(ReplayRejection::DuplicateMessageId);
    }
    if let Some(last) = check.last_sequence {
        if check.sequence_number <= last {
            return Err(ReplayRejection::StaleSequence);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_next_sequence_number() {
        let check = ReplayCheck {
            message_id_already_seen: false,
            sequence_number: 42,
            last_sequence: Some(41),
        };
        assert!(check_replay(check).is_ok());
    }

    #[test]
    fn accepts_any_sequence_number_from_a_never_seen_sender() {
        let check = ReplayCheck {
            message_id_already_seen: false,
            sequence_number: 0,
            last_sequence: None,
        };
        assert!(check_replay(check).is_ok());
    }

    #[test]
    fn rejects_a_duplicate_message_id_before_checking_sequence() {
        let check = ReplayCheck {
            message_id_already_seen: true,
            sequence_number: 999,
            last_sequence: Some(1),
        };
        assert_eq!(
            check_replay(check).unwrap_err(),
            ReplayRejection::DuplicateMessageId
        );
    }

    #[test]
    fn rejects_a_stale_or_equal_sequence_number() {
        let check = ReplayCheck {
            message_id_already_seen: false,
            sequence_number: 50,
            last_sequence: Some(50),
        };
        assert_eq!(
            check_replay(check).unwrap_err(),
            ReplayRejection::StaleSequence
        );
    }
}
