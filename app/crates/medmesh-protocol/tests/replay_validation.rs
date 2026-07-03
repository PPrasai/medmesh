//! M3 T3 acceptance: "pure replay/stale cases in the vectors pass in medmesh-protocol."
//! Filters `envelope_validation.vectors.json` to the cases whose outcome `check_replay` alone
//! determines — signature/version/network/membership are other tasks' dimensions (T2, T5, and
//! the Handshake-specific checks already covered by `medmesh-transport`'s own tests).

use std::path::PathBuf;

use medmesh_protocol::{check_replay, ReplayCheck};
use serde_json::Value;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("app dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn load_vectors() -> Value {
    let path = repo_root().join(".claude/contracts/test_vectors/envelope_validation.vectors.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&text).expect("invalid JSON in envelope_validation.vectors.json")
}

const REPLAY_REASONS: &[&str] = &["duplicate_message_id", "stale_sequence"];

#[test]
fn replay_relevant_cases_match_check_replay() {
    let vectors = load_vectors();
    let cases = vectors["cases"].as_array().expect("cases array");

    let relevant: Vec<&Value> = cases
        .iter()
        .filter(|c| {
            let reason = c["expect"].get("reason").and_then(Value::as_str);
            reason.is_none() || REPLAY_REASONS.contains(&reason.unwrap())
        })
        .collect();
    assert!(!relevant.is_empty(), "no replay-relevant cases found");

    for case in relevant {
        let name = case["name"].as_str().expect("case name");
        let message = &case["message"];
        let prior_state = &case["prior_state"];

        let message_id = message
            .get("message_id")
            .and_then(Value::as_str)
            .unwrap_or("fresh-message-id");
        let seen_message_ids: Vec<&str> = prior_state["seen_message_ids"]
            .as_array()
            .expect("seen_message_ids array")
            .iter()
            .map(|v| v.as_str().expect("seen_message_ids entries are strings"))
            .collect();

        let check = ReplayCheck {
            message_id_already_seen: seen_message_ids.contains(&message_id),
            sequence_number: message["sequence_number"]
                .as_u64()
                .expect("sequence_number"),
            last_sequence: prior_state["last_sequence"].as_u64(),
        };

        let result = check_replay(check);
        let expect = &case["expect"];
        let expected_accept = expect["accept"].as_bool().expect("expect.accept");

        match (&result, expected_accept) {
            (Ok(()), true) => {}
            (Ok(()), false) => panic!("case `{name}`: expected reject, got accept"),
            (Err(e), true) => panic!("case `{name}`: expected accept, got reject: {e}"),
            (Err(reason), false) => {
                if let Some(expected_reason) = expect.get("reason").and_then(Value::as_str) {
                    assert_eq!(
                        reason.as_str(),
                        expected_reason,
                        "case `{name}`: reason mismatch"
                    );
                }
            }
        }
    }
}
