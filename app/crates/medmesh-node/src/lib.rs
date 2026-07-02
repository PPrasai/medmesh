//! Composition root: DI, startup, supervision, shutdown. No business logic — wires adapter
//! implementations into `medmesh-application` (04_architecture.md §3).

use anyhow::Context;
use medmesh_config::{LogFormat, LogLevel, Observability, RawConfig};
use medmesh_core::NodeMode;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// A fully booted node: the open storage pool and the running admin API server.
pub struct BootedNode {
    pub db: sqlx::SqlitePool,
    pub local_addr: std::net::SocketAddr,
    server_task: JoinHandle<Result<(), std::io::Error>>,
}

impl BootedNode {
    /// Waits for the admin API server to stop. It normally runs until the process exits, so
    /// this only returns on a bind/serve failure or an explicit shutdown in a later milestone.
    pub async fn join(self) -> anyhow::Result<()> {
        self.server_task
            .await
            .context("admin API task panicked")??;
        Ok(())
    }
}

/// Boots a node from an already-resolved, already-validated config: initializes logging,
/// opens storage, determines operating mode, and starts the admin API's `/health` endpoint.
///
/// Milestone 1 has no PACS/ledger/transport adapters wired yet (01_foundation.md: "Out of
/// scope: Networking, ... Orthanc, ledger, transfers"), so mode is always `LOCAL_ONLY` and
/// `orthanc`/`ledger`/`peers` are always down/zero — computed for real once those adapters
/// land in later milestones.
pub async fn bootstrap(config: &RawConfig) -> anyhow::Result<BootedNode> {
    init_logging(&config.observability);

    let db = medmesh_storage::init_db(&config.storage.sqlite_path)
        .await
        .context("failed to open storage")?;

    let health_state = medmesh_api::HealthState {
        mode: NodeMode::LocalOnly,
        orthanc_up: false,
        ledger_up: false,
        peers: 0,
    };
    let router = medmesh_api::router(health_state);

    let listener = TcpListener::bind(&config.admin_api.bind_addr)
        .await
        .with_context(|| format!("failed to bind admin API on {}", config.admin_api.bind_addr))?;
    let local_addr = listener
        .local_addr()
        .context("admin API listener has no local address")?;

    tracing::info!(%local_addr, mode = %health_state.mode, "medmesh-node admin API listening");

    let server_task = tokio::spawn(async move { axum::serve(listener, router).await });

    Ok(BootedNode {
        db,
        local_addr,
        server_task,
    })
}

fn init_logging(observability: &Observability) {
    let level = match observability.log_level {
        LogLevel::Debug => tracing::Level::DEBUG,
        LogLevel::Info => tracing::Level::INFO,
        LogLevel::Warn => tracing::Level::WARN,
        LogLevel::Error => tracing::Level::ERROR,
    };
    let subscriber = tracing_subscriber::fmt().with_max_level(level);
    // A second boot in the same process (e.g. repeated test runs) would otherwise panic on
    // installing a second global subscriber; a failed `try_init` just means logging is
    // already configured, which is fine.
    let _ = match observability.log_format {
        LogFormat::Json => subscriber.json().try_init(),
        LogFormat::Pretty => subscriber.pretty().try_init(),
    };
}
