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
mod transfer_session;
mod workflow_store;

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
