//! M4 T3 acceptance (partial): "access_lifecycle.vectors.json ... every accept/reject and
//! transition matches" — the pure state-machine half. `medmesh-application`'s own tests drive
//! these transitions in the context of real workflows.

use std::path::PathBuf;
use std::str::FromStr;

use medmesh_core::{
    consumer_transition, custodian_transition, ConsumerAccessState, ConsumerEvent,
    CustodianAccessState, CustodianEvent,
};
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
    let path = repo_root().join(".claude/contracts/test_vectors/access_lifecycle.vectors.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&text).expect("invalid JSON in access_lifecycle.vectors.json")
}

fn custodian_event(name: &str) -> CustodianEvent {
    match name {
        "GrantAccess" => CustodianEvent::GrantAccess,
        "TransferCompleted" => CustodianEvent::TransferCompleted,
        "RevokeAccess" => CustodianEvent::RevokeAccess,
        "DeletionAcknowledged" => CustodianEvent::DeletionAcknowledged,
        other => panic!("unrecognized custodian event in vectors: {other}"),
    }
}

fn consumer_event(name: &str) -> ConsumerEvent {
    match name {
        "AccessGranted" => ConsumerEvent::AccessGranted,
        "TransferVerifiedAndImported" => ConsumerEvent::TransferVerifiedAndImported,
        "IntegrityFailed" => ConsumerEvent::IntegrityFailed,
        "AccessRevoked" => ConsumerEvent::AccessRevoked,
        "ManagedStudyRemoved" => ConsumerEvent::ManagedStudyRemoved,
        other => panic!("unrecognized consumer event in vectors: {other}"),
    }
}

#[test]
fn custodian_cases_match_the_state_machine() {
    let vectors = load_vectors();
    for case in vectors["custodian_cases"]
        .as_array()
        .expect("custodian_cases")
    {
        let name = case["name"].as_str().unwrap();
        let from = CustodianAccessState::from_str(case["from"].as_str().unwrap())
            .unwrap_or_else(|_| panic!("case `{name}`: unknown `from` state"));
        let event = custodian_event(case["on"].as_str().unwrap());
        let result = custodian_transition(from, event);
        let expect = &case["expect"];

        if expect.get("rejected").and_then(Value::as_bool) == Some(true) {
            let reason = expect["reason"].as_str().unwrap();
            assert_eq!(
                result.unwrap_err().to_string(),
                reason,
                "case `{name}`: rejection reason mismatch"
            );
        } else {
            let to = CustodianAccessState::from_str(expect["to"].as_str().unwrap()).unwrap();
            assert_eq!(result.unwrap(), to, "case `{name}`: transition mismatch");
        }
    }
}

#[test]
fn consumer_cases_match_the_state_machine() {
    let vectors = load_vectors();
    for case in vectors["consumer_cases"]
        .as_array()
        .expect("consumer_cases")
    {
        let name = case["name"].as_str().unwrap();
        let from = ConsumerAccessState::from_str(case["from"].as_str().unwrap())
            .unwrap_or_else(|_| panic!("case `{name}`: unknown `from` state"));
        let event = consumer_event(case["on"].as_str().unwrap());
        let result = consumer_transition(from, event);
        let to = ConsumerAccessState::from_str(case["expect"]["to"].as_str().unwrap()).unwrap();
        assert_eq!(result.unwrap(), to, "case `{name}`: transition mismatch");
    }
}
