//! `SqliteAuditLogStore` round-trips an `audit_log` row (M8 T2, `GET /audit`) -- append-only,
//! never carries PHI (`metadata_hash` is a hash, not the details).

use medmesh_core::{FederationStudyId, OperationId};
use medmesh_ports::{AuditLogPort, AuditLogRow};
use medmesh_storage::{init_db, SqliteAuditLogStore};

fn temp_db_path(name: &str) -> std::path::PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "medmesh_test_{name}_{}_{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    path
}

#[tokio::test]
async fn recorded_entries_round_trip_in_timestamp_order() {
    let path = temp_db_path("audit_roundtrip");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteAuditLogStore::new(pool.clone());

    let study_id = FederationStudyId::new_v4();

    let first = AuditLogRow {
        event_id: OperationId::new_v4(),
        event_type: "TransferStarted".to_string(),
        actor: "node-a".to_string(),
        federation_study_id: Some(study_id),
        timestamp: "2026-07-01T00:00:00Z".to_string(),
        metadata_hash: Some("a".repeat(64)),
        ledger_reference: None,
        acting_user: Some("system:transfer-engine".to_string()),
    };
    let second = AuditLogRow {
        event_id: OperationId::new_v4(),
        event_type: "TransferProgress".to_string(),
        actor: "node-a".to_string(),
        federation_study_id: Some(study_id),
        timestamp: "2026-07-01T00:01:00Z".to_string(),
        metadata_hash: None,
        ledger_reference: None,
        acting_user: Some("system:transfer-engine".to_string()),
    };

    // Recorded out of chronological order -- list_all must still return them sorted by
    // timestamp, not insertion order.
    store.record(second.clone()).await.expect("record second");
    store.record(first.clone()).await.expect("record first");

    let rows = store.list_all().await.expect("list_all succeeds");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], first);
    assert_eq!(rows[1], second);

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}
