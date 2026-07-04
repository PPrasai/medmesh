//! `SqliteLedgerSyncStore` round-trips the single-row `ledger_sync_state` cursor (M7 T3, UC-8:
//! a fresh node reconciles from `None`; a synced node resumes from its persisted cursor).

use std::path::PathBuf;

use medmesh_ports::{LedgerSyncCursor, LedgerSyncPort};
use medmesh_storage::{init_db, SqliteLedgerSyncStore};

fn temp_db_path(name: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    let unique = format!(
        "medmesh_test_{name}_{}_{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock before epoch")
            .as_nanos()
    );
    path.push(unique);
    path
}

#[tokio::test]
async fn fresh_node_has_no_cursor() {
    let path = temp_db_path("ledger_sync_fresh");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteLedgerSyncStore::new(pool.clone());

    let cursor = store.get_cursor().await.expect("get_cursor");
    assert_eq!(cursor, LedgerSyncCursor::default());

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn advancing_the_cursor_persists_and_survives_a_reopen() {
    let path = temp_db_path("ledger_sync_advance");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteLedgerSyncStore::new(pool.clone());

    let first = LedgerSyncCursor {
        last_processed_block_hash: Some("0xabc".to_string()),
        last_processed_event_id: Some("op-1".to_string()),
        last_synced_at: Some("2026-07-04T00:00:00+00:00".to_string()),
    };
    store.advance_cursor(first.clone()).await.expect("advance");
    assert_eq!(store.get_cursor().await.unwrap(), first);

    // A second block's worth of progress overwrites the single row, not appends.
    let second = LedgerSyncCursor {
        last_processed_block_hash: Some("0xdef".to_string()),
        last_processed_event_id: Some("op-2".to_string()),
        last_synced_at: Some("2026-07-04T00:01:00+00:00".to_string()),
    };
    store
        .advance_cursor(second.clone())
        .await
        .expect("advance again");
    assert_eq!(store.get_cursor().await.unwrap(), second);

    // Reopening the same file (simulating a restart) resumes from the persisted cursor.
    pool.close().await;
    let reopened = init_db(path.to_str().unwrap()).await.expect("reopen");
    let reopened_store = SqliteLedgerSyncStore::new(reopened.clone());
    assert_eq!(reopened_store.get_cursor().await.unwrap(), second);

    reopened.close().await;
    let _ = std::fs::remove_file(&path);
}
