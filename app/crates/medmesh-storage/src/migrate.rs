//! Ordered, idempotent migrations embedding `contracts/schemas/db_schema.sql` directly (no
//! copy — one source of truth, CLAUDE.md §5) as migration version 1. sqlx's own
//! `sqlx::migrate!` isn't used: `db_schema.sql` defines its own `migrations` bookkeeping
//! table (`version`, `applied_at`) as part of the contract, so we track applied versions
//! there instead of sqlx's internal `_sqlx_migrations` table.

use sqlx::SqlitePool;

use crate::error::StorageError;

/// (version, SQL script). Version 1 is the entire current schema, including the `migrations`
/// bookkeeping table itself (its last `CREATE TABLE`) — later schema changes append here as
/// version 2, 3, ...
const MIGRATIONS: &[(i64, &str)] = &[(
    1,
    include_str!("../../../../.claude/contracts/schemas/db_schema.sql"),
)];

pub async fn run_migrations(pool: &SqlitePool) -> Result<(), StorageError> {
    let applied = applied_versions(pool).await?;

    for &(version, sql) in MIGRATIONS {
        if applied.contains(&version) {
            continue;
        }

        let mut tx = pool.begin().await?;
        for statement in split_sql_statements(sql) {
            sqlx::query(&statement).execute(&mut *tx).await?;
        }
        // Migration 1's own script creates `migrations` (see above); it now exists to record
        // into, whether this is the first migration ever or a later one.
        sqlx::query("INSERT INTO migrations (version, applied_at) VALUES (?, ?)")
            .bind(version)
            .bind(chrono::Utc::now().to_rfc3339())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }

    Ok(())
}

async fn applied_versions(pool: &SqlitePool) -> Result<Vec<i64>, sqlx::Error> {
    if !migrations_table_exists(pool).await? {
        return Ok(Vec::new());
    }
    let rows: Vec<(i64,)> = sqlx::query_as("SELECT version FROM migrations ORDER BY version")
        .fetch_all(pool)
        .await?;
    Ok(rows.into_iter().map(|(v,)| v).collect())
}

async fn migrations_table_exists(pool: &SqlitePool) -> Result<bool, sqlx::Error> {
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'migrations'",
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.is_some())
}

/// Splits a multi-statement SQL script into individual statements. `db_schema.sql` uses both
/// full-line and trailing `--` comments, and several of them contain a literal `;` (e.g.
/// "`configuration` table; immutable config...", "-- UUID; ledger + protocol identity") — a
/// naive split on `;` over the raw text mistakes those for statement terminators. No comment
/// or string literal in this file contains `--`, so truncating each line at its first `--`
/// before splitting is safe and correct here.
fn split_sql_statements(sql: &str) -> Vec<String> {
    let without_comments: String = sql
        .lines()
        .map(|line| line.find("--").map_or(line, |idx| &line[..idx]))
        .collect::<Vec<_>>()
        .join("\n");

    without_comments
        .split(';')
        .map(str::trim)
        .filter(|stmt| !stmt.is_empty())
        .map(str::to_string)
        .collect()
}
