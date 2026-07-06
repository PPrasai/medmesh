//! SQLite persistence via `sqlx` — schema migrations + init, plus port implementations as
//! each milestone needs them (`peer_cache` landed with M2 T3; `replay_guard`/`idempotency`
//! with M3 T3; `workflow_store`/`outbox` with M4 T2).

mod access_request;
mod audit;
mod error;
mod grant;
mod idempotency;
mod inbound_share;
mod ledger_sync;
mod migrate;
mod organization;
mod outbox;
mod patient;
mod patient_alias;
mod peer_cache;
mod replay_guard;
mod study;
mod transfer_session;
mod workflow_store;

use medmesh_core::{FederationStudyId, OperationId, OrganizationId};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;

pub use access_request::SqliteAccessRequestStore;
pub use audit::SqliteAuditLogStore;
pub use error::StorageError;
pub use grant::SqliteGrantStore;
pub use idempotency::SqliteIdempotencyStore;
pub use inbound_share::SqliteInboundShareStore;
pub use ledger_sync::SqliteLedgerSyncStore;
pub use organization::SqliteOrganizationsStore;
pub use outbox::SqliteOutbox;
pub use patient::SqlitePatientRepository;
pub use patient_alias::SqlitePatientAliasStore;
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

/// Seeds a placeholder `studies` row for a remote study this node has learned about via a P2P
/// message (a `TransferSessionProposal`, M8 T1 UC-2/UC-3) but never registered itself --
/// `transfer_sessions.federation_study_id` FK-references `studies`, and full chain-discovery
/// sync of remote studies (ADR-0026) doesn't exist yet. Same placeholder-then-reconcile pattern
/// `peer_cache.rs`'s own `organizations` seed already uses for the identical structural reason:
/// `ON CONFLICT DO NOTHING` never clobbers a real row a later sync might add.
pub async fn seed_placeholder_study(
    pool: &SqlitePool,
    federation_study_id: FederationStudyId,
    custodian_org_id: OrganizationId,
) -> Result<(), StorageError> {
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO studies (federation_study_id, local_pacs_reference, custodian_org_id, source_pacs, created_at)
         VALUES (?, ?, ?, 'unknown-remote-pacs', ?)
         ON CONFLICT(federation_study_id) DO NOTHING",
    )
    .bind(federation_study_id.as_uuid().to_string())
    .bind(format!("remote-{federation_study_id}"))
    .bind(custodian_org_id.as_uuid().to_string())
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

/// Seeds a placeholder `access_grants` row for a grant this node has learned about via a P2P
/// message rather than its own `POST /studies/{id}/grants` call -- same rationale and pattern as
/// `seed_placeholder_study`.
pub async fn seed_placeholder_grant(
    pool: &SqlitePool,
    grant_id: OperationId,
    federation_study_id: FederationStudyId,
    from_org: OrganizationId,
    to_org: OrganizationId,
) -> Result<(), StorageError> {
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO access_grants (grant_id, federation_study_id, from_org, to_org, status, granted_at, emergency)
         VALUES (?, ?, ?, ?, 'ACTIVE', ?, 0)
         ON CONFLICT(grant_id) DO NOTHING",
    )
    .bind(grant_id.as_uuid().to_string())
    .bind(federation_study_id.as_uuid().to_string())
    .bind(from_org.as_uuid().to_string())
    .bind(to_org.as_uuid().to_string())
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}
