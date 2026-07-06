//! `SqliteAccessRequestStore` round-trips an `access_requests` row and pins its state
//! transitions (M8 T1 UC-2, CLAUDE.md §1a): PENDING -> APPROVED/DENIED exactly once, never
//! re-decided; `list_pending` reflects the derived pending set per direction.

use std::path::PathBuf;

use medmesh_core::{
    AccessRequestStatus, FederationStudyId, OperationId, OrganizationId, TransferDirection,
};
use medmesh_ports::{AccessRequestRow, AccessRequestStoreError, AccessRequestStorePort};
use medmesh_storage::{init_db, SqliteAccessRequestStore};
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

async fn seed_org(pool: &SqlitePool, org: OrganizationId) {
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO organizations (organization_id, name, public_key, trust_status, ledger_height, created_at)
         VALUES (?, 'seed-org', 'aa', 'TRUSTED', 0, ?)
         ON CONFLICT(organization_id) DO NOTHING",
    )
    .bind(org.as_uuid().to_string())
    .bind(&now)
    .execute(pool)
    .await
    .expect("seed org");
}

fn sample_row(
    request_id: OperationId,
    direction: TransferDirection,
    study_id: FederationStudyId,
    counterparty_org_id: OrganizationId,
) -> AccessRequestRow {
    AccessRequestRow {
        request_id,
        direction,
        federation_patient_id: None,
        federation_study_id: Some(study_id),
        counterparty_org_id,
        reason_for_access: None,
        emergency: false,
        status: AccessRequestStatus::Pending,
        requested_by_user: Some("operator-1".to_string()),
        patient_matching_payload: None,
        match_type: None,
        matched_by_user: None,
    }
}

#[tokio::test]
async fn created_request_round_trips_and_a_decision_transitions_it_exactly_once() {
    let path = temp_db_path("access_request_roundtrip");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteAccessRequestStore::new(pool.clone());

    let org = OrganizationId::new_v4();
    seed_org(&pool, org).await;
    let request_id = OperationId::new_v4();
    let study_id = FederationStudyId::new_v4();

    store
        .create(sample_row(
            request_id,
            TransferDirection::Inbound,
            study_id,
            org,
        ))
        .await
        .expect("create succeeds");

    let fetched = store.get(request_id).await.unwrap().unwrap();
    assert_eq!(fetched.status, AccessRequestStatus::Pending);
    assert_eq!(fetched.federation_study_id, Some(study_id));
    assert!(store
        .list_pending(TransferDirection::Inbound)
        .await
        .unwrap()
        .iter()
        .any(|r| r.request_id == request_id));
    assert!(store
        .list_pending(TransferDirection::Outbound)
        .await
        .unwrap()
        .is_empty());

    store
        .decide(request_id, AccessRequestStatus::Approved)
        .await
        .expect("decide succeeds");

    let after = store.get(request_id).await.unwrap().unwrap();
    assert_eq!(after.status, AccessRequestStatus::Approved);
    assert!(!store
        .list_pending(TransferDirection::Inbound)
        .await
        .unwrap()
        .iter()
        .any(|r| r.request_id == request_id));

    // A second decision on an already-decided request is rejected, not silently re-applied.
    let second_decision = store.decide(request_id, AccessRequestStatus::Denied).await;
    assert!(matches!(
        second_decision,
        Err(AccessRequestStoreError::NotPending(id)) if id == request_id
    ));
    assert_eq!(
        store.get(request_id).await.unwrap().unwrap().status,
        AccessRequestStatus::Approved
    );

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn deciding_an_unknown_request_is_not_found() {
    let path = temp_db_path("access_request_not_found");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteAccessRequestStore::new(pool.clone());

    let unknown = OperationId::new_v4();
    let result = store.decide(unknown, AccessRequestStatus::Approved).await;
    assert!(matches!(
        result,
        Err(AccessRequestStoreError::NotFound(id)) if id == unknown
    ));

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}
