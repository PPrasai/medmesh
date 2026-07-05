//! SQLite persistence via `sqlx` — schema migrations + init, plus port implementations as
//! each milestone needs them (`peer_cache` landed with M2 T3; `replay_guard`/`idempotency`
//! with M3 T3; `workflow_store`/`outbox` with M4 T2).

mod access_request;
mod error;
mod idempotency;
mod inbound_share;
mod ledger_sync;
mod migrate;
mod outbox;
mod peer_cache;
mod replay_guard;
mod study;
mod transfer_session;
mod workflow_store;

use medmesh_core::OrganizationId;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;

pub use access_request::SqliteAccessRequestStore;
pub use error::StorageError;
pub use idempotency::SqliteIdempotencyStore;
pub use inbound_share::SqliteInboundShareStore;
pub use ledger_sync::SqliteLedgerSyncStore;
pub use outbox::SqliteOutbox;
pub use peer_cache::SqlitePeerCache;
pub use replay_guard::SqliteReplayGuard;
pub use study::SqliteStudyStore;
pub use transfer_session::SqliteTransferSessionStore;
pub use workflow_store::SqliteWorkflowStore;

/// Opens (creating if missing) the SQLite database at `sqlite_path`, enables WAL mode and
/// foreign-key enforcement on every pooled connection, and runs migrations idempotently.
pub async fn init_db(sqlite_path: &str) -> Result<SqlitePool, StorageError> {
    let options = SqliteConnectOptions::new()
        .filename(sqlite_path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new().connect_with(options).await?;
    migrate::run_migrations(&pool).await?;
    Ok(pool)
}

/// Seeds this node's own organization row (trivially a `TRUSTED` member of itself) if one
/// doesn't already exist. Needed before any local write that FK-references `organizations`
/// (e.g. `studies.custodian_org_id`) -- ledger-derived membership sync (M7) only ever
/// discovers *other* orgs via peer handshakes (`peer_cache.rs`'s own placeholder-seed), never
/// this node's own, since a node never peers with itself.
pub async fn seed_own_organization(
    pool: &SqlitePool,
    organization_id: OrganizationId,
    public_key_hex: &str,
) -> Result<(), StorageError> {
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO organizations (organization_id, name, public_key, trust_status, ledger_height, created_at)
         VALUES (?, ?, ?, 'TRUSTED', 0, ?)
         ON CONFLICT(organization_id) DO NOTHING",
    )
    .bind(organization_id.as_uuid().to_string())
    .bind(format!("self-{organization_id}"))
    .bind(public_key_hex)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}
