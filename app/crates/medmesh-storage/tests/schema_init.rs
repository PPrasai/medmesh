//! T5 acceptance: a fresh DB gets all 13 tables from `db_schema.sql`, the identity-mapping and
//! PHI-absence column shapes hold, and re-running migrations is a no-op.

use std::path::PathBuf;

use medmesh_storage::init_db;
use sqlx::{Row, SqlitePool};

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

const EXPECTED_TABLES: &[&str] = &[
    "organizations",
    "peers",
    "studies",
    "access_grants",
    "transfer_sessions",
    "pending_operations",
    "idempotency_results",
    "replay_state",
    "seen_messages",
    "workflow_instances",
    "audit_log",
    "ledger_sync_state",
    "migrations",
];

async fn table_names(pool: &SqlitePool) -> Vec<String> {
    sqlx::query("SELECT name FROM sqlite_master WHERE type = 'table'")
        .fetch_all(pool)
        .await
        .expect("query sqlite_master")
        .into_iter()
        .map(|row| row.get::<String, _>("name"))
        .collect()
}

async fn column_names(pool: &SqlitePool, table: &str) -> Vec<String> {
    sqlx::query(&format!("PRAGMA table_info({table})"))
        .fetch_all(pool)
        .await
        .unwrap_or_else(|e| panic!("PRAGMA table_info({table}) failed: {e}"))
        .into_iter()
        .map(|row| row.get::<String, _>("name"))
        .collect()
}

#[tokio::test]
async fn fresh_db_creates_all_13_tables() {
    let path = temp_db_path("fresh");
    let pool = init_db(path.to_str().unwrap())
        .await
        .expect("init_db should succeed on a fresh path");

    let tables = table_names(&pool).await;
    for expected in EXPECTED_TABLES {
        assert!(
            tables.iter().any(|t| t == expected),
            "missing table `{expected}`; found: {tables:?}"
        );
    }
    assert_eq!(
        tables.len(),
        EXPECTED_TABLES.len(),
        "unexpected table count; found: {tables:?}"
    );

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn identity_mapping_columns_are_distinct() {
    let path = temp_db_path("identity");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");

    let columns = column_names(&pool, "studies").await;
    assert!(columns.contains(&"federation_study_id".to_string()));
    assert!(columns.contains(&"local_pacs_reference".to_string()));

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn no_phi_columns_in_audit_log_or_studies() {
    let path = temp_db_path("phi");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");

    const FORBIDDEN: &[&str] = &[
        "metadata",
        "patient_name",
        "birth_date",
        "accession_number",
        "report",
    ];

    let audit_columns = column_names(&pool, "audit_log").await;
    assert!(audit_columns.contains(&"metadata_hash".to_string()));
    for forbidden in FORBIDDEN {
        assert!(
            !audit_columns.contains(&(*forbidden).to_string()),
            "audit_log has forbidden column `{forbidden}`"
        );
    }

    let study_columns = column_names(&pool, "studies").await;
    for forbidden in FORBIDDEN {
        assert!(
            !study_columns.contains(&(*forbidden).to_string()),
            "studies has forbidden column `{forbidden}`"
        );
    }

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn rerunning_migrations_is_a_no_op() {
    let path = temp_db_path("rerun");
    let path_str = path.to_str().unwrap();

    let pool = init_db(path_str).await.expect("first init_db");
    let count_after_first: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM migrations")
        .fetch_one(&pool)
        .await
        .expect("count migrations");
    assert_eq!(count_after_first, 1);
    pool.close().await;

    // Re-opening the same DB re-runs the migration runner; already-applied versions must be
    // skipped, not re-executed (re-executing would error: "table already exists").
    let pool2 = init_db(path_str)
        .await
        .expect("second init_db must be a no-op, not an error");
    let count_after_second: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM migrations")
        .fetch_one(&pool2)
        .await
        .expect("count migrations");
    assert_eq!(count_after_second, 1);

    pool2.close().await;
    let _ = std::fs::remove_file(&path);
}
