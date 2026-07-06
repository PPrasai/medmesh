//! `SqliteOrganizationsStore` reads the `organizations` table (M8 T2, `GET /organizations`):
//! the ledger-derived membership cache (ADR-0007) seeded by `seed_own_organization`/
//! `peer_cache.rs`'s placeholder-seed.

use medmesh_core::{OrganizationId, TrustStatus};
use medmesh_ports::OrganizationsPort;
use medmesh_storage::{init_db, seed_own_organization, SqliteOrganizationsStore};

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
async fn lists_the_self_seeded_organization_and_any_placeholder_peer() {
    let path = temp_db_path("organizations_list");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteOrganizationsStore::new(pool.clone());

    let own_org = OrganizationId::new_v4();
    seed_own_organization(&pool, own_org, "aa".repeat(32).as_str())
        .await
        .expect("seed own org");

    let peer_org = OrganizationId::new_v4();
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO organizations (organization_id, name, public_key, trust_status, ledger_height, created_at)
         VALUES (?, 'unknown-org', 'pending-ledger-sync', 'PENDING', 0, ?)",
    )
    .bind(peer_org.as_uuid().to_string())
    .bind(&now)
    .execute(&pool)
    .await
    .expect("seed peer org");

    let rows = store.list_all().await.expect("list_all succeeds");

    let self_row = rows
        .iter()
        .find(|r| r.organization_id == own_org)
        .expect("own org present");
    assert_eq!(self_row.trust_status, TrustStatus::Trusted);

    let peer_row = rows
        .iter()
        .find(|r| r.organization_id == peer_org)
        .expect("peer org present");
    assert_eq!(peer_row.trust_status, TrustStatus::Pending);

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}
