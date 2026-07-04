//! M4 T3 acceptance: "iterates ledger_invariants.vectors.json (derivation side) ... every
//! accept/reject and transition matches. Duplicate-command idempotency keeps
//! active_grant_count = 1."

use std::collections::HashMap;
use std::path::PathBuf;
use std::str::FromStr;

use medmesh_application::{apply_event, fold_events, LedgerEventEntry};
use medmesh_core::{FederationPatientId, LedgerWriter, OnLedgerEvent, OperationId};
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
    let path = repo_root().join(".claude/contracts/test_vectors/ledger_invariants.vectors.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&text).expect("invalid JSON in ledger_invariants.vectors.json")
}

/// Maps the vectors' abbreviated ids ("op-reg", "S1", ...) to real ids, consistently within
/// one case (`04_architecture.md` §5a: "a semi-formal harness").
struct IdMap {
    operation_ids: HashMap<String, OperationId>,
    patient_ids: HashMap<String, FederationPatientId>,
}

impl IdMap {
    fn new() -> Self {
        Self {
            operation_ids: HashMap::new(),
            patient_ids: HashMap::new(),
        }
    }

    fn operation_id(&mut self, label: &str) -> OperationId {
        *self
            .operation_ids
            .entry(label.to_string())
            .or_insert_with(OperationId::new_v4)
    }

    fn patient_id(&mut self, label: &str) -> FederationPatientId {
        *self
            .patient_ids
            .entry(label.to_string())
            .or_insert_with(FederationPatientId::new_v4)
    }
}

fn parse_event(ids: &mut IdMap, raw: &Value) -> LedgerEventEntry {
    LedgerEventEntry {
        event_type: OnLedgerEvent::from_str(raw["event_type"].as_str().unwrap())
            .expect("known event_type"),
        operation_id: ids.operation_id(raw["operation_id"].as_str().unwrap()),
        // PatientMerged has no single required writer (ADR-0027) -- vectors for it omit
        // "writer" entirely; the value is never checked in that case (`required_writer`
        // returns `None`), so any default is fine.
        writer: raw
            .get("writer")
            .and_then(Value::as_str)
            .map(|w| LedgerWriter::from_str(w).expect("known writer"))
            .unwrap_or(LedgerWriter::Custodian),
        in_response_to: raw
            .get("in_response_to")
            .and_then(Value::as_str)
            .map(|s| ids.operation_id(s)),
        grant_operation_id: raw
            .get("grant_operation_id")
            .and_then(Value::as_str)
            .map(|s| ids.operation_id(s)),
        revocation_operation_id: raw
            .get("revocation_operation_id")
            .and_then(Value::as_str)
            .map(|s| ids.operation_id(s)),
        dual_signed: raw.get("dual_signed").and_then(Value::as_bool),
        federation_patient_id: raw
            .get("federation_patient_id")
            .and_then(Value::as_str)
            .map(|s| ids.patient_id(s)),
        alias_patient_id: raw
            .get("alias_patient_id")
            .and_then(Value::as_str)
            .map(|s| ids.patient_id(s)),
        canonical_patient_id: raw
            .get("canonical_patient_id")
            .and_then(Value::as_str)
            .map(|s| ids.patient_id(s)),
    }
}

#[test]
fn ledger_invariant_cases_match_the_derivation_fold() {
    let vectors = load_vectors();
    let cases = vectors["cases"].as_array().expect("cases array");
    assert!(!cases.is_empty());

    for case in cases {
        let name = case["name"].as_str().unwrap();
        let mut ids = IdMap::new();
        let sequence: Vec<LedgerEventEntry> = case["sequence"]
            .as_array()
            .expect("sequence array")
            .iter()
            .map(|raw| parse_event(&mut ids, raw))
            .collect();

        let expect = &case["expect"];
        let expected_valid = expect["valid"].as_bool().expect("expect.valid");

        match fold_events(&sequence) {
            Ok(state) => {
                assert!(expected_valid, "case `{name}`: expected reject, got accept");
                if let Some(derived) = expect.get("derived") {
                    if let Some(v) = derived.get("study_exists").and_then(Value::as_bool) {
                        assert_eq!(state.study_registered, v, "case `{name}`: study_exists");
                    }
                    if let Some(v) = derived.get("consumer_access").and_then(Value::as_str) {
                        assert_eq!(
                            state.consumer_access.map(|s| s.as_str()),
                            Some(v),
                            "case `{name}`: consumer_access"
                        );
                    }
                    if let Some(v) = derived
                        .get("deletion_acknowledged")
                        .and_then(Value::as_bool)
                    {
                        assert_eq!(
                            state.deletion_acknowledged, v,
                            "case `{name}`: deletion_acknowledged"
                        );
                    }
                    if let Some(v) = derived.get("active_grant_count").and_then(Value::as_u64) {
                        assert_eq!(
                            state.active_grant_count as u64, v,
                            "case `{name}`: active_grant_count"
                        );
                    }
                }

                // "replay": re-apply an already-seen event (its label from the ORIGINAL
                // sequence) against the already-folded state; it must be rejected as a
                // duplicate and must not change the derived state (ADR-0004 idempotency).
                if let Some(replay_label) = case.get("replay").and_then(Value::as_str) {
                    let replayed_op_id = ids.operation_id(replay_label);
                    let original = sequence
                        .iter()
                        .find(|e| e.operation_id == replayed_op_id)
                        .unwrap_or_else(|| panic!("case `{name}`: replay label not in sequence"))
                        .clone();

                    let mut state_after_replay = state.clone();
                    let result = apply_event(&mut state_after_replay, &original);
                    assert!(
                        matches!(
                            result,
                            Err(
                                medmesh_application::LedgerInvariantViolation::DuplicateOperationId
                            )
                        ),
                        "case `{name}`: replay must be rejected as duplicate_operation_id"
                    );
                    assert_eq!(
                        state_after_replay.active_grant_count, state.active_grant_count,
                        "case `{name}`: replay must not change active_grant_count"
                    );
                }
            }
            Err((index, violation)) => {
                assert!(
                    !expected_valid,
                    "case `{name}`: expected accept, got reject at index {index}: {violation}"
                );
                if let Some(expected_reason) = expect.get("reason").and_then(Value::as_str) {
                    assert_eq!(
                        violation.to_string(),
                        expected_reason,
                        "case `{name}`: reason mismatch"
                    );
                }
            }
        }
    }
}
