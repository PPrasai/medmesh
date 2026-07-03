//! T2 acceptance (`02_peer-networking.md`): "Handshake-rejection cases from
//! envelope_validation.vectors.json pass against the pure checks." Iterates only the
//! `message_type == "Handshake"` cases; the generic replay/idempotency cases belong to M3.

use std::path::PathBuf;

use medmesh_protocol::{validate_handshake, HandshakeCheck};
use serde_json::Value;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent() // crates/
        .expect("crates dir")
        .parent() // app/
        .expect("app dir")
        .parent() // repo root
        .expect("repo root")
        .to_path_buf()
}

fn load_vectors() -> Value {
    let path = repo_root().join(".claude/contracts/test_vectors/envelope_validation.vectors.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&text).expect("invalid JSON in envelope_validation.vectors.json")
}

#[test]
fn handshake_cases_match_the_pure_checks() {
    let vectors = load_vectors();
    let cases = vectors["cases"].as_array().expect("cases array");
    let handshake_cases: Vec<&Value> = cases
        .iter()
        .filter(|c| c["message"]["message_type"] == "Handshake")
        .collect();
    assert!(!handshake_cases.is_empty(), "no Handshake cases found");

    for case in handshake_cases {
        let name = case["name"].as_str().expect("case name");
        let message = &case["message"];

        let local_protocol_version = case
            .get("local_version")
            .and_then(Value::as_str)
            .unwrap_or("1.0.0");
        let local_network_id = case
            .get("local_network_id")
            .and_then(Value::as_str)
            .unwrap_or("medmesh-test-network");
        let remote_network_id = message
            .get("network_id")
            .and_then(Value::as_str)
            .unwrap_or(local_network_id);
        let org_membership_active = message
            .get("org_membership")
            .and_then(Value::as_str)
            .map(|status| status == "TRUSTED")
            .unwrap_or(true);

        let check = HandshakeCheck {
            signature_valid: message["signature_valid"]
                .as_bool()
                .expect("signature_valid"),
            remote_protocol_version: message["protocol_version"]
                .as_str()
                .expect("protocol_version"),
            local_protocol_version,
            remote_network_id,
            local_network_id,
            org_membership_active,
        };

        let result = validate_handshake(check);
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
