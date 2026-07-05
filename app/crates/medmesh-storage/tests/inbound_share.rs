//! `SqliteInboundShareStore` round-trips an `inbound_shares` row and pins the accept-gate's
//! state transitions (M6 T5, ADR-0025, CLAUDE.md §1a): PENDING_ACCEPT -> ACCEPTED/REJECTED/
//! EXPIRED exactly once, never re-decided.

use std::path::PathBuf;

use medmesh_core::{FederationStudyId, InboundShareStatus, NodeId, OperationId, OrganizationId};
use medmesh_ports::{InboundShareRow, InboundShareStoreError, InboundShareStorePort};
use medmesh_storage::{init_db, SqliteInboundShareStore};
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

async fn seed_study(
    pool: &SqlitePool,
    federation_study_id: FederationStudyId,
    org: OrganizationId,
) {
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
    sqlx::query(
        "INSERT INTO studies (federation_study_id, local_pacs_reference, custodian_org_id, source_pacs, created_at)
         VALUES (?, ?, ?, 'orthanc-a', ?)",
    )
    .bind(federation_study_id.as_uuid().to_string())
    .bind(federation_study_id.as_uuid().to_string())
    .bind(org.as_uuid().to_string())
    .bind(&now)
    .execute(pool)
    .await
    .expect("seed study");
}

fn sample_row(
    grant_operation_id: OperationId,
    federation_study_id: FederationStudyId,
    from_org: OrganizationId,
    expires_at: Option<String>,
) -> InboundShareRow {
    InboundShareRow {
        grant_operation_id,
        federation_study_id,
        from_org,
        custodian_node_id: NodeId::new_v4(),
        status: InboundShareStatus::PendingAccept,
        expires_at,
        decided_by_user: None,
    }
}

#[tokio::test]
async fn created_share_round_trips_and_accept_transitions_it_exactly_once() {
    let path = temp_db_path("inbound_share_roundtrip");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteInboundShareStore::new(pool.clone());

    let grant_operation_id = OperationId::new_v4();
    let study_id = FederationStudyId::new_v4();
    let org = OrganizationId::new_v4();
    seed_study(&pool, study_id, org).await;

    store
        .create(sample_row(grant_operation_id, study_id, org, None))
        .await
        .expect("create succeeds");

    let fetched = store.get(grant_operation_id).await.unwrap().unwrap();
    assert_eq!(fetched.status, InboundShareStatus::PendingAccept);
    assert!(store
        .list_pending()
        .await
        .unwrap()
        .iter()
        .any(|s| s.grant_operation_id == grant_operation_id));

    store
        .decide(
            grant_operation_id,
            InboundShareStatus::Accepted,
            Some("operator-1".to_string()),
        )
        .await
        .expect("decide succeeds");

    let after_accept = store.get(grant_operation_id).await.unwrap().unwrap();
    assert_eq!(after_accept.status, InboundShareStatus::Accepted);
    assert_eq!(after_accept.decided_by_user.as_deref(), Some("operator-1"));
    assert!(!store
        .list_pending()
        .await
        .unwrap()
        .iter()
        .any(|s| s.grant_operation_id == grant_operation_id));

    // A second decision on an already-decided share is rejected, not silently re-applied.
    let second_decision = store
        .decide(grant_operation_id, InboundShareStatus::Rejected, None)
        .await;
    assert!(matches!(
        second_decision,
        Err(InboundShareStoreError::NotPending(id)) if id == grant_operation_id
    ));
    // Status is unchanged by the rejected re-decision attempt.
    assert_eq!(
        store.get(grant_operation_id).await.unwrap().unwrap().status,
        InboundShareStatus::Accepted
    );

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn overdue_pending_shares_are_listed_for_ttl_expiry() {
    let path = temp_db_path("inbound_share_overdue");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteInboundShareStore::new(pool.clone());

    let org = OrganizationId::new_v4();
    let expired_id = OperationId::new_v4();
    let expired_study = FederationStudyId::new_v4();
    seed_study(&pool, expired_study, org).await;
    store
        .create(sample_row(
            expired_id,
            expired_study,
            org,
            Some("2020-01-01T00:00:00+00:00".to_string()),
        ))
        .await
        .unwrap();

    let not_yet_id = OperationId::new_v4();
    let not_yet_study = FederationStudyId::new_v4();
    seed_study(&pool, not_yet_study, org).await;
    store
        .create(sample_row(
            not_yet_id,
            not_yet_study,
            org,
            Some("2099-01-01T00:00:00+00:00".to_string()),
        ))
        .await
        .unwrap();

    let no_ttl_id = OperationId::new_v4();
    let no_ttl_study = FederationStudyId::new_v4();
    seed_study(&pool, no_ttl_study, org).await;
    store
        .create(sample_row(no_ttl_id, no_ttl_study, org, None))
        .await
        .unwrap();

    let overdue = store
        .list_overdue("2026-07-04T00:00:00+00:00")
        .await
        .expect("list_overdue succeeds");
    let overdue_ids: Vec<_> = overdue.iter().map(|s| s.grant_operation_id).collect();

    assert!(overdue_ids.contains(&expired_id));
    assert!(!overdue_ids.contains(&not_yet_id));
    assert!(!overdue_ids.contains(&no_ttl_id));

    // Expiring it transitions PENDING_ACCEPT -> EXPIRED, same one-shot decide() path.
    store
        .decide(expired_id, InboundShareStatus::Expired, None)
        .await
        .expect("expire succeeds");
    assert_eq!(
        store.get(expired_id).await.unwrap().unwrap().status,
        InboundShareStatus::Expired
    );
    assert!(store
        .list_overdue("2026-07-04T00:00:00+00:00")
        .await
        .unwrap()
        .is_empty());

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}
