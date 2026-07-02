//! Pins the `Command`/`OnLedgerEvent`/`LocalAuditEvent`/`LedgerWriter` vocabulary against the
//! `$defs` enum arrays in `contracts/schemas/events.schema.json` — the single source of truth
//! (ADR-0001). A drift here breaks interop and must fail the gate (T3 acceptance).

use std::collections::BTreeSet;
use std::path::PathBuf;

use medmesh_core::{Command, LedgerWriter, LocalAuditEvent, OnLedgerEvent};
use serde_json::Value;

fn load_events_schema() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent() // crates/
        .expect("crates dir")
        .parent() // app/
        .expect("app dir")
        .parent() // repo root
        .expect("repo root")
        .join(".claude/contracts/schemas/events.schema.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&text).expect("invalid JSON in events.schema.json")
}

fn schema_enum(schema: &Value, def_name: &str) -> BTreeSet<String> {
    schema["$defs"][def_name]["enum"]
        .as_array()
        .unwrap_or_else(|| panic!("$defs.{def_name}.enum missing or not an array"))
        .iter()
        .map(|v| v.as_str().expect("enum value must be a string").to_string())
        .collect()
}

fn rust_enum_set<T: Copy>(all: &[T], as_str: impl Fn(T) -> &'static str) -> BTreeSet<String> {
    all.iter().map(|&v| as_str(v).to_string()).collect()
}

#[test]
fn command_matches_schema() {
    let schema = load_events_schema();
    assert_eq!(
        rust_enum_set(Command::ALL, Command::as_str),
        schema_enum(&schema, "Command")
    );
}

#[test]
fn on_ledger_event_matches_schema() {
    let schema = load_events_schema();
    assert_eq!(
        rust_enum_set(OnLedgerEvent::ALL, OnLedgerEvent::as_str),
        schema_enum(&schema, "OnLedgerEvent")
    );
}

#[test]
fn local_audit_event_matches_schema() {
    let schema = load_events_schema();
    assert_eq!(
        rust_enum_set(LocalAuditEvent::ALL, LocalAuditEvent::as_str),
        schema_enum(&schema, "LocalAuditEvent")
    );
}

#[test]
fn ledger_writer_matches_schema() {
    let schema = load_events_schema();
    assert_eq!(
        rust_enum_set(LedgerWriter::ALL, LedgerWriter::as_str),
        schema_enum(&schema, "LedgerWriter")
    );
}
