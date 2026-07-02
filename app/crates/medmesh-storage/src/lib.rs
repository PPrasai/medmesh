//! SQLite persistence via `sqlx` — schema migrations + init. Repository/port implementations
//! land in a later milestone (01_foundation.md T5 keeps this scoped to schema + init).

mod error;
mod migrate;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;

pub use error::StorageError;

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
