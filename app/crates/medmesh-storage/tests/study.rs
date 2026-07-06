//! `SqliteStudyStore` round-trips a `studies` row (M8 T1 UC-2/UC-3 task f): the Custodian's own
//! record of what it registered, needed to resolve a `federation_study_id` back to its local
//! PACS reference when auto-pushing a grant.

use medmesh_core::{FederationPatientId, FederationStudyId, OrganizationId};
use medmesh_ports::{StudyRow, StudyStorePort};
use medmesh_storage::{init_db, SqliteStudyStore};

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

#[tokio::test]
async fn created_study_round_trips_and_an_unknown_study_is_none() {
    let path = temp_db_path("study_roundtrip");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteStudyStore::new(pool.clone());

    let custodian = OrganizationId::new_v4();
    seed_org(&pool, custodian).await;
    let study_id = FederationStudyId::new_v4();
    let patient_id = FederationPatientId::new_v4();

    store
        .create(StudyRow {
            federation_study_id: study_id,
            local_pacs_reference: "orthanc-id-1".to_string(),
            custodian_org_id: custodian,
            modality: Some("CT".to_string()),
            source_pacs: "orthanc-a".to_string(),
            federation_patient_id: Some(patient_id),
            tombstoned: false,
            created_at: "2026-07-01T00:00:00Z".to_string(),
        })
        .await
        .expect("create succeeds");

    let fetched = store
        .get(study_id)
        .await
        .unwrap()
        .expect("study was created");
    assert_eq!(fetched.local_pacs_reference, "orthanc-id-1");
    assert_eq!(fetched.custodian_org_id, custodian);
    assert_eq!(fetched.modality.as_deref(), Some("CT"));
    assert_eq!(fetched.source_pacs, "orthanc-a");
    assert_eq!(fetched.federation_patient_id, Some(patient_id));
    assert!(!fetched.tombstoned);

    let unknown = store.get(FederationStudyId::new_v4()).await.unwrap();
    assert!(unknown.is_none());

    // list_all (M8 T2, GET /studies) surfaces the same row with its real created_at, not a
    // fabricated one.
    let all = store.list_all().await.expect("list_all succeeds");
    let listed = all
        .iter()
        .find(|s| s.federation_study_id == study_id)
        .expect("study present in list_all");
    assert_eq!(listed.created_at, "2026-07-01T00:00:00Z");
    assert_eq!(listed.federation_patient_id, Some(patient_id));

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn tombstone_marks_the_managed_copy_removed_and_errors_on_unknown_study() {
    let path = temp_db_path("study_tombstone");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteStudyStore::new(pool.clone());

    let custodian = OrganizationId::new_v4();
    seed_org(&pool, custodian).await;
    let study_id = FederationStudyId::new_v4();

    store
        .create(StudyRow {
            federation_study_id: study_id,
            local_pacs_reference: "imported-real-reference".to_string(),
            custodian_org_id: custodian,
            modality: None,
            source_pacs: "orthanc-a".to_string(),
            federation_patient_id: None,
            tombstoned: false,
            created_at: "2026-07-01T00:00:00Z".to_string(),
        })
        .await
        .expect("create succeeds");

    store.tombstone(study_id).await.expect("tombstone succeeds");

    let fetched = store.get(study_id).await.unwrap().expect("study exists");
    assert!(fetched.tombstoned);

    let unknown = FederationStudyId::new_v4();
    let result = store.tombstone(unknown).await;
    assert!(matches!(
        result,
        Err(medmesh_ports::StudyStoreError::NotFound(id)) if id == unknown
    ));

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn set_local_pacs_reference_updates_exactly_one_row_and_errors_on_unknown_study() {
    let path = temp_db_path("study_set_local_ref");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteStudyStore::new(pool.clone());

    let custodian = OrganizationId::new_v4();
    seed_org(&pool, custodian).await;
    let study_id = FederationStudyId::new_v4();

    store
        .create(StudyRow {
            federation_study_id: study_id,
            local_pacs_reference: "remote-placeholder".to_string(),
            custodian_org_id: custodian,
            modality: None,
            source_pacs: "unknown-remote-pacs".to_string(),
            federation_patient_id: None,
            tombstoned: false,
            created_at: "2026-07-01T00:00:00Z".to_string(),
        })
        .await
        .expect("create succeeds");

    store
        .set_local_pacs_reference(study_id, "imported-real-reference".to_string())
        .await
        .expect("update succeeds");

    let fetched = store.get(study_id).await.unwrap().expect("study exists");
    assert_eq!(fetched.local_pacs_reference, "imported-real-reference");

    let unknown = FederationStudyId::new_v4();
    let result = store
        .set_local_pacs_reference(unknown, "whatever".to_string())
        .await;
    assert!(matches!(
        result,
        Err(medmesh_ports::StudyStoreError::NotFound(id)) if id == unknown
    ));

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}
