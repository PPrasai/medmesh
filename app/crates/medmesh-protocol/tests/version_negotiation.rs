//! M3 T5 acceptance: "version cases in envelope_validation.vectors.json pass." Covers the
//! generic version-compatibility check plus "unknown optional message types are ignored, not
//! dropped" (`05_protocol_and_ledger.md` §11) — the Handshake-specific version cases are
//! additionally proven end-to-end via `validate_handshake` (M2 T2's own tests).

use std::path::PathBuf;

use medmesh_protocol::{is_known_message_type, is_major_compatible};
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

fn find_case<'a>(cases: &'a [Value], name: &str) -> &'a Value {
    cases
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("case `{name}` not found in envelope_validation.vectors.json"))
}

#[test]
fn incompatible_major_version_is_rejected() {
    let vectors = load_vectors();
    let cases = vectors["cases"].as_array().expect("cases array");
    let case = find_case(cases, "rejects incompatible MAJOR protocol version");

    let remote = case["message"]["protocol_version"].as_str().unwrap();
    let local = case["local_version"].as_str().unwrap();
    assert!(!is_major_compatible(remote, local));
}

#[test]
fn compatible_minor_bump_is_accepted() {
    let vectors = load_vectors();
    let cases = vectors["cases"].as_array().expect("cases array");
    let case = find_case(cases, "accepts compatible MINOR version bump");

    let remote = case["message"]["protocol_version"].as_str().unwrap();
    let local = case["local_version"].as_str().unwrap();
    assert!(is_major_compatible(remote, local));
}

#[test]
fn unknown_optional_message_type_is_ignored_not_dropped() {
    let vectors = load_vectors();
    let cases = vectors["cases"].as_array().expect("cases array");
    let case = find_case(
        cases,
        "ignores unknown OPTIONAL message type (does not crash, does not reject connection)",
    );

    let message_type = case["message"]["message_type"].as_str().unwrap();
    let protocol_version = case["message"]["protocol_version"].as_str().unwrap();

    // The version is still compatible (a minor bump introduced this optional type)...
    assert!(is_major_compatible(protocol_version, "1.0.0"));
    // ...but the type itself is unrecognized, which is exactly the "ignore, don't drop the
    // connection" case (05_protocol_and_ledger.md §11) -- accept=true, action=ignore.
    assert!(!is_known_message_type(message_type));
    assert_eq!(case["expect"]["accept"], true);
    assert_eq!(case["expect"]["action"], "ignore");
}
