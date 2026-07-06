//! `SqliteTransferSessionStore` round-trips a `transfer_sessions` row and pins the exact
//! progress/status transitions a resumed transfer goes through (M6 T1/T3, CLAUDE.md §1a).

use std::path::PathBuf;

use medmesh_core::{
    FederationStudyId, OperationId, OrganizationId, TransferDirection, TransferId, TransferStatus,
};
use medmesh_ports::{TransferSessionRow, TransferSessionStorePort};
use medmesh_storage::{init_db, SqliteTransferSessionStore};
use sqlx::SqlitePool;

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

/// `transfer_sessions` FK-references `studies`/`access_grants`; seed both so inserts succeed.
async fn seed_study_and_grant(
    pool: &SqlitePool,
    federation_study_id: FederationStudyId,
    grant_id: OperationId,
) {
    let now = chrono::Utc::now().to_rfc3339();
    let org = OrganizationId::new_v4().as_uuid().to_string();
    sqlx::query(
        "INSERT INTO organizations (organization_id, name, public_key, trust_status, ledger_height, created_at)
         VALUES (?, 'seed-org', 'aa', 'TRUSTED', 0, ?)",
    )
    .bind(&org)
    .bind(&now)
    .execute(pool)
    .await
    .expect("seed org");
    sqlx::query(
        "INSERT INTO studies (federation_study_id, local_pacs_reference, custodian_org_id, source_pacs, created_at)
         VALUES (?, 'local-ref', ?, 'orthanc-a', ?)",
    )
    .bind(federation_study_id.as_uuid().to_string())
    .bind(&org)
    .bind(&now)
    .execute(pool)
    .await
    .expect("seed study");
    sqlx::query(
        "INSERT INTO access_grants (grant_id, federation_study_id, from_org, to_org, status, granted_at)
         VALUES (?, ?, ?, ?, 'ACTIVE', ?)",
    )
    .bind(grant_id.as_uuid().to_string())
    .bind(federation_study_id.as_uuid().to_string())
    .bind(&org)
    .bind(&org)
    .bind(&now)
    .execute(pool)
    .await
    .expect("seed grant");
}

fn sample_row(
    transfer_id: TransferId,
    federation_study_id: FederationStudyId,
    grant_id: OperationId,
) -> TransferSessionRow {
    TransferSessionRow {
        transfer_id,
        federation_study_id,
        grant_id,
        from_peer: "peer-a".to_string(),
        to_peer: "peer-b".to_string(),
        direction: TransferDirection::Outbound,
        status: TransferStatus::Pending,
        negotiated_chunk_size: 65536,
        bytes_transferred: 0,
        total_bytes: Some(200_000),
        integrity_hash: Some("a".repeat(64)),
        spool_path: "/spool/transfer-1".to_string(),
        retry_count: 0,
    }
}

#[tokio::test]
async fn created_session_round_trips_every_field() {
    let path = temp_db_path("transfer_session_roundtrip");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteTransferSessionStore::new(pool.clone());

    let transfer_id = TransferId::new_v4();
    let federation_study_id = FederationStudyId::new_v4();
    let grant_id = OperationId::new_v4();
    seed_study_and_grant(&pool, federation_study_id, grant_id).await;

    let row = sample_row(transfer_id, federation_study_id, grant_id);
    store.create(row.clone()).await.expect("create succeeds");

    let fetched = store
        .get(transfer_id)
        .await
        .expect("get succeeds")
        .expect("session exists");
    assert_eq!(fetched, row);

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn progress_updates_pin_the_exact_state_transition_sequence() {
    let path = temp_db_path("transfer_session_progress");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteTransferSessionStore::new(pool.clone());

    let transfer_id = TransferId::new_v4();
    let federation_study_id = FederationStudyId::new_v4();
    let grant_id = OperationId::new_v4();
    seed_study_and_grant(&pool, federation_study_id, grant_id).await;
    store
        .create(sample_row(transfer_id, federation_study_id, grant_id))
        .await
        .expect("create succeeds");

    // PENDING -> IN_PROGRESS (first chunk lands).
    store
        .update_progress(transfer_id, 65536, TransferStatus::InProgress)
        .await
        .expect("update succeeds");
    let after_first_chunk = store.get(transfer_id).await.unwrap().unwrap();
    assert_eq!(after_first_chunk.bytes_transferred, 65536);
    assert_eq!(after_first_chunk.status, TransferStatus::InProgress);

    // A session not yet terminal shows up in list_in_progress (crash-recovery resume set, UC-8).
    let in_progress = store.list_in_progress().await.expect("list succeeds");
    assert!(in_progress.iter().any(|s| s.transfer_id == transfer_id));

    // IN_PROGRESS -> COMPLETED (final chunk lands, matches total_bytes).
    store
        .update_progress(transfer_id, 200_000, TransferStatus::Completed)
        .await
        .expect("update succeeds");
    let completed = store.get(transfer_id).await.unwrap().unwrap();
    assert_eq!(completed.bytes_transferred, 200_000);
    assert_eq!(completed.status, TransferStatus::Completed);

    // A terminal session no longer appears in the in-progress set...
    let in_progress_after = store.list_in_progress().await.expect("list succeeds");
    assert!(!in_progress_after
        .iter()
        .any(|s| s.transfer_id == transfer_id));
    // ...but list_all (M8 T2, GET /transfers) still shows it, terminal state and all.
    let all = store.list_all().await.expect("list_all succeeds");
    let listed = all
        .iter()
        .find(|s| s.transfer_id == transfer_id)
        .expect("session present in list_all");
    assert_eq!(listed.status, TransferStatus::Completed);
    assert_eq!(listed.bytes_transferred, 200_000);

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}
