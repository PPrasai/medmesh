//! `SqliteGrantStore` round-trips an `access_grants` row (M8 T1 UC-2/UC-3 task g):
//! `transfer_sessions` has a real FK to `access_grants(grant_id)`, so a grant must be
//! persisted locally before any transfer session negotiated under it can be.

use medmesh_core::{FederationStudyId, GrantStatus, NodeId, OperationId, OrganizationId};
use medmesh_ports::{GrantRow, GrantStorePort};
use medmesh_storage::{init_db, SqliteGrantStore};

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

async fn seed_org(pool: &sqlx::SqlitePool, org: OrganizationId) {
    sqlx::query(
        "INSERT INTO organizations (organization_id, name, public_key, trust_status, ledger_height, created_at)
         VALUES (?, 'seed-org', 'aa', 'TRUSTED', 0, ?)",
    )
    .bind(org.as_uuid().to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .expect("seed org");
}

async fn seed_study(
    pool: &sqlx::SqlitePool,
    study_id: FederationStudyId,
    custodian: OrganizationId,
) {
    sqlx::query(
        "INSERT INTO studies (federation_study_id, local_pacs_reference, custodian_org_id, source_pacs, created_at)
         VALUES (?, 'ref-1', ?, 'orthanc-a', ?)",
    )
    .bind(study_id.as_uuid().to_string())
    .bind(custodian.as_uuid().to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .expect("seed study");
}

#[tokio::test]
async fn created_grant_round_trips_and_an_unknown_grant_is_none() {
    let path = temp_db_path("grant_roundtrip");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteGrantStore::new(pool.clone());

    let custodian = OrganizationId::new_v4();
    let consumer = OrganizationId::new_v4();
    seed_org(&pool, custodian).await;
    seed_org(&pool, consumer).await;
    let study_id = FederationStudyId::new_v4();
    seed_study(&pool, study_id, custodian).await;
    let grant_id = OperationId::new_v4();
    let consumer_node_id = NodeId::new_v4();

    let granted_at = chrono::Utc::now().to_rfc3339();
    store
        .create(GrantRow {
            grant_id,
            federation_study_id: study_id,
            from_org: custodian,
            to_org: consumer,
            in_response_to: None,
            status: GrantStatus::Active,
            granted_at: granted_at.clone(),
            emergency: false,
            non_deterministic_match: false,
            consumer_node_id: Some(consumer_node_id),
        })
        .await
        .expect("create succeeds");

    let fetched = store.get(grant_id).await.unwrap().expect("grant exists");
    assert_eq!(fetched.federation_study_id, study_id);
    assert_eq!(fetched.from_org, custodian);
    assert_eq!(fetched.to_org, consumer);
    assert_eq!(fetched.status, GrantStatus::Active);
    assert_eq!(fetched.granted_at, granted_at);
    assert!(fetched.in_response_to.is_none());
    assert_eq!(fetched.consumer_node_id, Some(consumer_node_id));

    let unknown = store.get(OperationId::new_v4()).await.unwrap();
    assert!(unknown.is_none());

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn revoke_transitions_active_to_revoked_exactly_once() {
    let path = temp_db_path("grant_revoke");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteGrantStore::new(pool.clone());

    let custodian = OrganizationId::new_v4();
    let consumer = OrganizationId::new_v4();
    seed_org(&pool, custodian).await;
    seed_org(&pool, consumer).await;
    let study_id = FederationStudyId::new_v4();
    seed_study(&pool, study_id, custodian).await;
    let grant_id = OperationId::new_v4();

    // Revoking a grant that was never created is NotFound, not NotActive.
    assert!(matches!(
        store.revoke(grant_id).await.unwrap_err(),
        medmesh_ports::GrantStoreError::NotFound(id) if id == grant_id
    ));

    store
        .create(GrantRow {
            grant_id,
            federation_study_id: study_id,
            from_org: custodian,
            to_org: consumer,
            in_response_to: None,
            status: GrantStatus::Active,
            granted_at: chrono::Utc::now().to_rfc3339(),
            emergency: false,
            non_deterministic_match: false,
            consumer_node_id: None,
        })
        .await
        .expect("create succeeds");

    store.revoke(grant_id).await.expect("first revoke succeeds");
    let fetched = store.get(grant_id).await.unwrap().expect("grant exists");
    assert_eq!(fetched.status, GrantStatus::Revoked);

    // A second revoke of an already-revoked grant is rejected, not silently repeated.
    assert!(matches!(
        store.revoke(grant_id).await.unwrap_err(),
        medmesh_ports::GrantStoreError::NotActive(id) if id == grant_id
    ));

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}
