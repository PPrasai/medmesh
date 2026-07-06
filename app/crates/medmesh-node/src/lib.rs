//! Composition root: DI, startup, supervision, shutdown. No business logic — wires adapter
//! implementations into `medmesh-application` (04_architecture.md §3).

mod dispatch;
mod grant_push;
mod identity;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use futures::StreamExt;
use libp2p::multiaddr::Protocol;
use libp2p::swarm::SwarmEvent;
use libp2p::{Multiaddr, PeerId};
use medmesh_config::{LogFormat, LogLevel, Networking, Observability, PacsBackendType, RawConfig};
use medmesh_core::{InboundShareStatus, NodeId, OperationId, TransferStatus};
use medmesh_ledger::SubstrateLedger;
use medmesh_ports::{
    InboundShareStorePort, LedgerPort, MembershipPort, PacsPort, TransferSessionStorePort,
    TransportEvent,
};
use medmesh_transport::{
    run_node, Libp2pTransport, LifecycleContext, LocalIdentity, OutboundCommand,
};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc, Notify};
use tokio::task::JoinHandle;

pub use dispatch::DispatchContext;
pub use grant_push::GrantPusher;

/// How often the UC-9 background task polls the ledger's reachability and, once reachable,
/// drains anything `pending_operations` queued while it was down.
const LEDGER_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// How often the Consumer sweeps `inbound_shares` for a grant-first push whose accept-gate TTL
/// (`sharing.push_accept_ttl_ms`) elapsed with no operator decision (ADR-0025, UC-14 task l).
const TTL_SWEEP_INTERVAL: Duration = Duration::from_secs(30);

/// How often the Health Monitor (M8 T2) polls Orthanc's reachability and publishes the result
/// to `/health`.
const ORTHANC_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// A fully booted node: the open storage pool, the node's libp2p identity + actual bound
/// listen addresses (so another node's config can bootstrap from this one), and the running
/// admin API server.
pub struct BootedNode {
    pub db: sqlx::SqlitePool,
    pub peer_id: PeerId,
    pub swarm_listen_addrs: Vec<Multiaddr>,
    pub local_addr: std::net::SocketAddr,
    /// The `TransportPort` for this node's running libp2p event loop (M8 T1a) — lets a test or
    /// a later-wired `medmesh-application` service send/receive arbitrary protocol messages
    /// with a `READY` peer, not just the handshake.
    pub transport: Arc<Libp2pTransport>,
    /// Everything the inbound P2P dispatch coordinator (M8 T1 UC-2/UC-3, ADR-0037) runs on --
    /// also reused by the grant-auto-push watcher (task f) to correlate a sent proposal with
    /// its eventual accept.
    pub dispatch: DispatchContext,
    /// The configured `PacsPort` backend -- lets an integration test that knows it's running
    /// against `pacs.backend_type: "mock"` downcast via `PacsPort::as_any` to seed a study.
    pub pacs: Arc<dyn PacsPort>,
    /// The real bound address of `/metrics` (M8 T2) -- `None` when `observability.
    /// metrics_enabled` is off, or when this process already installed a Prometheus recorder
    /// for an earlier `bootstrap()` call (every in-process multi-node test).
    pub metrics_local_addr: Option<std::net::SocketAddr>,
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

/// Boots a node from an already-resolved, already-validated config: initializes logging, opens
/// storage, materializes the node identity key, starts the libp2p swarm (listening + bootstrap
/// dialing, M2 T4), and starts the admin API's `/health` endpoint reporting the live peer
/// count. `PACS`/`ledger` adapters aren't wired yet (later milestones), so `orthanc`/`ledger`
/// stay reported down.
pub async fn bootstrap(config: &RawConfig) -> anyhow::Result<BootedNode> {
    init_logging(&config.observability);

    // M8 T2: installs the process-global Prometheus recorder so every `metrics::counter!`/
    // `gauge!` call site below actually records (a no-op otherwise). Only ever attempted once
    // per process -- a second `bootstrap()` call in the same process (every in-process
    // multi-node test) would get `AlreadySetRecorder`; logged and treated as "no metrics for
    // this node" rather than failing the whole boot, since metrics are observability, not a
    // correctness dependency.
    let metrics_handle = if config.observability.metrics_enabled {
        match metrics_exporter_prometheus::PrometheusBuilder::new().install_recorder() {
            Ok(handle) => Some(handle),
            Err(e) => {
                tracing::warn!(error = %e, "failed to install the Prometheus recorder (already installed by another node in this process?) -- /metrics will not be served for this node");
                None
            }
        }
    } else {
        None
    };

    let db = medmesh_storage::init_db(&config.storage.sqlite_path)
        .await
        .context("failed to open storage")?;

    let keypair = identity::load_node_keypair(&config.node_identity.node_private_key_source)
        .context("failed to materialize node identity key")?;
    let local_identity = LocalIdentity {
        node_id: config.node_identity.node_id,
        organization_id: config.node_identity.organization_id,
        network_id: config.networking.network_id.clone(),
        keypair: keypair.clone(),
    };

    let listen_addrs = parse_listen_addresses(&config.networking)?;
    let bootstrap_peers = parse_bootstrap_peers(&config.networking)?;

    let mut swarm = medmesh_transport::build_swarm(keypair, &listen_addrs)
        .context("failed to build the libp2p swarm")?;
    let peer_id = *swarm.local_peer_id();

    // Drain the `NewListenAddr` events `build_swarm`'s `listen_on` calls will have queued, so
    // `BootedNode` can report the real bound addresses (e.g. a `/tcp/0` resolves to the actual
    // OS-assigned port) before handing the swarm off to the background `run_node` task.
    let mut swarm_listen_addrs = Vec::with_capacity(listen_addrs.len());
    let drain_listen_addrs = async {
        while swarm_listen_addrs.len() < listen_addrs.len() {
            if let SwarmEvent::NewListenAddr { address, .. } = swarm.select_next_some().await {
                swarm_listen_addrs.push(address);
            }
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), drain_listen_addrs)
        .await
        .context("timed out waiting for the libp2p swarm to start listening")?;

    let org_signing_key = identity::load_org_signing_key(&config.node_identity)
        .context("failed to materialize org signing key")?;
    let org_secret_key = Arc::new(org_signing_key.to_bytes());
    let own_org_public_key_hex: String = org_signing_key
        .verifying_key()
        .to_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    medmesh_storage::seed_own_organization(
        &db,
        config.node_identity.organization_id,
        &own_org_public_key_hex,
    )
    .await
    .context("failed to seed this node's own organization row")?;
    // Never blocks on the consortium chain being reachable right now (UC-9): a node must
    // finish booting and keep serving local reads/writes even during a ledger outage. Writes
    // route through `submit_or_queue`, which checks `is_available()` itself; membership checks
    // (UC-5, ADR-0007) degrade to "not a member" rather than hang or panic.
    let substrate_ledger =
        SubstrateLedger::connect_in_background(config.ledger.ws_url.clone(), org_signing_key);
    let ledger: Arc<dyn LedgerPort> = substrate_ledger.clone();
    let membership: Arc<dyn MembershipPort> = substrate_ledger;

    let peer_cache: Arc<dyn medmesh_ports::PeerCachePort> =
        Arc::new(medmesh_storage::SqlitePeerCache::new(db.clone()));
    let dispatch_peer_cache = peer_cache.clone();
    let audit_log: Arc<dyn medmesh_ports::AuditLogPort> =
        Arc::new(medmesh_storage::SqliteAuditLogStore::new(db.clone()));
    let organizations: Arc<dyn medmesh_ports::OrganizationsPort> =
        Arc::new(medmesh_storage::SqliteOrganizationsStore::new(db.clone()));
    let (events_tx, _) = broadcast::channel::<TransportEvent>(64);
    let force_disconnect = Arc::new(Notify::new());
    let peers = Arc::new(AtomicU32::new(0));
    let (outbound_tx, outbound_rx) = mpsc::unbounded_channel::<OutboundCommand>();
    let transport = Arc::new(Libp2pTransport::new(
        peer_id,
        outbound_tx,
        events_tx.clone(),
    ));

    spawn_peer_counter(events_tx.subscribe(), peers.clone());
    spawn_connection_auditor(events_tx.subscribe(), audit_log.clone());

    {
        let events_tx = events_tx.clone();
        let force_disconnect = force_disconnect.clone();
        tokio::spawn(async move {
            let ctx = LifecycleContext {
                identity: &local_identity,
                membership: membership.as_ref(),
                peer_cache: peer_cache.as_ref(),
                events: &events_tx,
                force_disconnect: &force_disconnect,
            };
            run_node(&mut swarm, bootstrap_peers, &ctx, outbound_rx).await
        });
    }

    let outbox: Arc<dyn medmesh_ports::OutboxPort> =
        Arc::new(medmesh_storage::SqliteOutbox::new(db.clone()));
    let idempotency_store: Arc<dyn medmesh_ports::IdempotencyStorePort> =
        Arc::new(medmesh_storage::SqliteIdempotencyStore::new(db.clone()));
    let ledger_up = Arc::new(AtomicBool::new(false));
    spawn_ledger_reconciler(
        ledger.clone(),
        outbox.clone(),
        idempotency_store.clone(),
        ledger_up.clone(),
    );

    let orthanc_up = Arc::new(AtomicBool::new(false));
    let health_state = medmesh_api::HealthState {
        peers,
        orthanc_up: orthanc_up.clone(),
        ledger_up,
    };

    let admin_token = std::env::var(&config.admin_api.token_source.env_var).with_context(|| {
        format!(
            "admin API token env var {} is not set",
            config.admin_api.token_source.env_var
        )
    })?;
    let node_secret_key = Arc::new(
        identity::load_node_signing_seed(&config.node_identity.node_private_key_source)
            .context("failed to materialize node signing seed")?,
    );
    let access_requests: Arc<dyn medmesh_ports::AccessRequestStorePort> =
        Arc::new(medmesh_storage::SqliteAccessRequestStore::new(db.clone()));
    let sessions: Arc<dyn medmesh_ports::TransferSessionStorePort> =
        Arc::new(medmesh_storage::SqliteTransferSessionStore::new(db.clone()));
    recover_interrupted_sessions(sessions.as_ref())
        .await
        .context("failed to reconcile crash-interrupted transfer sessions")?;
    let replay_guard: Arc<dyn medmesh_ports::ReplayGuardPort> =
        Arc::new(medmesh_storage::SqliteReplayGuard::new(db.clone()));
    let grants: Arc<dyn medmesh_ports::GrantStorePort> =
        Arc::new(medmesh_storage::SqliteGrantStore::new(db.clone()));
    let studies: Arc<dyn medmesh_ports::StudyStorePort> =
        Arc::new(medmesh_storage::SqliteStudyStore::new(db.clone()));
    let inbound_shares: Arc<dyn medmesh_ports::InboundShareStorePort> =
        Arc::new(medmesh_storage::SqliteInboundShareStore::new(db.clone()));
    let patient_aliases: Arc<dyn medmesh_ports::PatientAliasStorePort> =
        Arc::new(medmesh_storage::SqlitePatientAliasStore::new(db.clone()));
    let patients: Arc<dyn medmesh_ports::PatientRepositoryPort> =
        Arc::new(medmesh_storage::SqlitePatientRepository::new(db.clone()));
    let pacs = build_pacs_port(config)?;
    spawn_orthanc_health_monitor(pacs.clone(), orthanc_up);

    // Constructed before `DispatchContext` and shared with `GrantPusher` directly (not via a
    // full `DispatchContext`) to avoid a circular dependency: `DispatchContext` now carries a
    // `grant_push` field (UC-18's emergency auto-release), so `GrantPusher` depending on the
    // whole `DispatchContext` would mean neither could finish building without the other.
    let pending_proposals: dispatch::PendingProposals =
        Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    // Shared with `medmesh-api`'s admin endpoints (UC-17) -- neither crate may depend on the
    // other, so this in-memory pending-merge state is constructed once here and handed to both.
    let pending_inbound_merges: medmesh_ports::PendingInboundMerges =
        Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let pending_outbound_merges: medmesh_ports::PendingOutboundMerges =
        Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let grant_push: Arc<dyn medmesh_ports::GrantPushPort> = Arc::new(GrantPusher {
        pacs: pacs.clone(),
        studies: studies.clone(),
        transport: transport.clone(),
        node_secret_key: node_secret_key.clone(),
        own_node_id: config.node_identity.node_id,
        pending_proposals: pending_proposals.clone(),
        proposed_chunk_size_bytes: config.transport_limits.chunk_size_max_bytes,
    });

    let dispatch_ctx = DispatchContext::new(
        db.clone(),
        transport.clone(),
        dispatch_peer_cache,
        replay_guard,
        idempotency_store,
        access_requests.clone(),
        sessions.clone(),
        ledger.clone(),
        outbox.clone(),
        studies.clone(),
        pacs.clone(),
        grants.clone(),
        inbound_shares.clone(),
        grant_push.clone(),
        config.sharing.emergency_auto_release,
        config.sharing.reason_for_access_ledger_hash,
        patient_aliases.clone(),
        patients.clone(),
        pending_inbound_merges.clone(),
        pending_outbound_merges.clone(),
        config.node_identity.organization_id,
        config.node_identity.node_id,
        node_secret_key.clone(),
        org_secret_key.clone(),
        config.transport_limits.chunk_size_min_bytes,
        config.transport_limits.chunk_size_max_bytes,
        config.transport_limits.spool_directory_path.clone(),
        pending_proposals,
        audit_log.clone(),
    );
    dispatch::spawn_dispatch_coordinator(dispatch_ctx.clone());
    spawn_ttl_sweep(
        inbound_shares.clone(),
        transport.clone(),
        node_secret_key.clone(),
        config.node_identity.node_id,
    );

    let admin_state = medmesh_api::AdminState {
        ledger,
        outbox,
        own_org_id: config.node_identity.organization_id,
        own_node_id: config.node_identity.node_id,
        admin_token: Arc::from(admin_token.as_str()),
        inbound_shares,
        access_requests,
        transport: transport.clone(),
        node_secret_key,
        org_secret_key,
        studies,
        grant_push,
        grants,
        push_accept_ttl_ms: config.sharing.push_accept_ttl_ms,
        patient_aliases,
        patients,
        pending_inbound_merges,
        pending_outbound_merges,
        sessions,
        audit_log,
        organizations,
    };

    let router = medmesh_api::router(health_state, admin_state);

    let listener = TcpListener::bind(&config.admin_api.bind_addr)
        .await
        .with_context(|| format!("failed to bind admin API on {}", config.admin_api.bind_addr))?;
    let local_addr = listener
        .local_addr()
        .context("admin API listener has no local address")?;

    tracing::info!(%local_addr, "medmesh-node admin API listening");

    let server_task = tokio::spawn(async move { axum::serve(listener, router).await });

    // M8 T2: `/metrics` is bound on its own listener, never the admin API's (03_runtime.md:
    // internal-network-only, no operator token). `config.schema.json` already guarantees
    // `metrics_bind_addr` is `Some` whenever `metrics_enabled` is, so `metrics_handle.is_some()`
    // is the only gate needed here.
    let metrics_local_addr = if let Some(handle) = metrics_handle {
        let metrics_bind_addr = config
            .observability
            .metrics_bind_addr
            .as_ref()
            .expect("validated: metrics_enabled requires metrics_bind_addr");
        let metrics_router = medmesh_api::metrics_router(medmesh_api::MetricsState { handle });
        let metrics_listener = TcpListener::bind(metrics_bind_addr)
            .await
            .with_context(|| format!("failed to bind metrics endpoint on {metrics_bind_addr}"))?;
        let metrics_local_addr = metrics_listener
            .local_addr()
            .context("metrics listener has no local address")?;
        tracing::info!(local_addr = %metrics_local_addr, "medmesh-node metrics endpoint listening");
        tokio::spawn(async move { axum::serve(metrics_listener, metrics_router).await });
        Some(metrics_local_addr)
    } else {
        None
    };

    Ok(BootedNode {
        db,
        peer_id,
        swarm_listen_addrs,
        local_addr,
        metrics_local_addr,
        transport,
        dispatch: dispatch_ctx,
        pacs,
        server_task,
    })
}

/// UC-8 (conservative scope, no protocol change): a session still `PENDING`/`IN_PROGRESS` at
/// boot means the previous process died mid-transfer -- there is no peer left to resume the
/// byte stream with, so the only safe move is to terminate it and GC the partial spool file
/// rather than leave it stuck forever or silently resurrect it. Runs before the dispatch
/// coordinator starts, so a legitimately fresh transfer can never race this sweep.
async fn recover_interrupted_sessions(
    sessions: &dyn TransferSessionStorePort,
) -> anyhow::Result<()> {
    let interrupted = sessions
        .list_in_progress()
        .await
        .context("failed to list in-progress transfer sessions")?;
    for row in interrupted {
        tracing::warn!(
            transfer_id = %row.transfer_id.as_uuid(),
            "terminating a transfer session left in-progress by a previous crash"
        );
        sessions
            .update_progress(
                row.transfer_id,
                row.bytes_transferred,
                TransferStatus::Failed,
            )
            .await
            .with_context(|| {
                format!(
                    "failed to mark crash-interrupted transfer session {} as failed",
                    row.transfer_id.as_uuid()
                )
            })?;
        if let Err(e) = tokio::fs::remove_file(&row.spool_path).await {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::error!(
                    transfer_id = %row.transfer_id.as_uuid(),
                    spool_path = %row.spool_path,
                    error = %e,
                    "failed to garbage-collect a crash-interrupted session's spool file"
                );
            }
        }
    }
    Ok(())
}

/// UC-9's recovery half: polls `ledger.is_available()` (which itself drives
/// `SubstrateLedger`'s reconnect loop, `medmesh-ledger`) and publishes the live result to
/// `/health`; whenever the ledger is reachable, drains anything `pending_operations` queued
/// while it was down. `drain_pending` is idempotent (guarded by the idempotency store), so
/// polling on a fixed interval rather than edge-triggering the transition is simple and safe.
fn spawn_ledger_reconciler(
    ledger: Arc<dyn LedgerPort>,
    outbox: Arc<dyn medmesh_ports::OutboxPort>,
    idempotency_store: Arc<dyn medmesh_ports::IdempotencyStorePort>,
    ledger_up: Arc<AtomicBool>,
) {
    tokio::spawn(async move {
        loop {
            let available = ledger.is_available().await;
            ledger_up.store(available, Ordering::Relaxed);
            metrics::gauge!("ledger_up").set(if available { 1.0 } else { 0.0 });
            if available {
                if let Err(e) = medmesh_application::drain_pending(
                    ledger.as_ref(),
                    outbox.as_ref(),
                    idempotency_store.as_ref(),
                )
                .await
                {
                    tracing::error!(error = %e, "failed to drain pending_operations against the consortium ledger");
                }
            }
            tokio::time::sleep(LEDGER_POLL_INTERVAL).await;
        }
    });
}

/// M8 T2's Health Monitor: polls `PacsPort::discover` on a fixed interval as a cheap Orthanc
/// reachability probe (mirrors `spawn_ledger_reconciler`'s pattern for the ledger) and publishes
/// the result to `/health`. `discover` is read-only and non-PHI, matching the port's own
/// contract, so this never touches or logs any Orthanc content -- only whether the call
/// succeeded.
fn spawn_orthanc_health_monitor(pacs: Arc<dyn PacsPort>, orthanc_up: Arc<AtomicBool>) {
    tokio::spawn(async move {
        loop {
            let available = pacs.discover().await.is_ok();
            orthanc_up.store(available, Ordering::Relaxed);
            metrics::gauge!("orthanc_up").set(if available { 1.0 } else { 0.0 });
            tokio::time::sleep(ORTHANC_POLL_INTERVAL).await;
        }
    });
}

/// UC-14 task (l): an unanswered grant-first push auto-expires instead of leaving the
/// Custodian's grant open indefinitely. Sends the same `RejectTransfer` notification
/// `post_inbound_share_reject` does, so the Custodian revokes it exactly as it would for an
/// explicit reject (ADR-0025).
fn spawn_ttl_sweep(
    inbound_shares: Arc<dyn InboundShareStorePort>,
    transport: Arc<Libp2pTransport>,
    node_secret_key: Arc<[u8; 32]>,
    own_node_id: NodeId,
) {
    tokio::spawn(async move {
        loop {
            let now = chrono::Utc::now().to_rfc3339();
            match inbound_shares.list_overdue(&now).await {
                Ok(overdue) => {
                    for row in overdue {
                        if let Err(e) = inbound_shares
                            .decide(row.grant_operation_id, InboundShareStatus::Expired, None)
                            .await
                        {
                            tracing::error!(
                                grant_operation_id = %row.grant_operation_id.as_uuid(),
                                error = %e,
                                "failed to expire an overdue inbound share"
                            );
                            continue;
                        }
                        if let Err(e) = medmesh_application::notify_reject_transfer(
                            transport.as_ref(),
                            node_secret_key.as_ref().as_slice(),
                            own_node_id,
                            row.custodian_node_id,
                            OperationId::new_v4(),
                            row.grant_operation_id,
                        )
                        .await
                        {
                            tracing::error!(
                                grant_operation_id = %row.grant_operation_id.as_uuid(),
                                error = %e,
                                "failed to notify custodian of TTL expiry"
                            );
                        }
                    }
                }
                Err(e) => {
                    tracing::error!(error = %e, "failed to list overdue inbound shares");
                }
            }
            tokio::time::sleep(TTL_SWEEP_INTERVAL).await;
        }
    });
}

/// Maintains the live connected-peer count from the transport's event stream. A `HashSet`
/// (keyed by `NodeId`) avoids double-counting a peer that re-handshakes without an intervening
/// disconnect.
fn spawn_peer_counter(mut events: broadcast::Receiver<TransportEvent>, peers: Arc<AtomicU32>) {
    tokio::spawn(async move {
        let mut connected: HashSet<NodeId> = HashSet::new();
        // Emitted once up front so the gauge reads 0 from boot rather than being entirely
        // absent from `/metrics` until the first peer event ever fires.
        metrics::gauge!("peers_connected").set(0.0);
        loop {
            match events.recv().await {
                Ok(TransportEvent::PeerConnected(id)) => {
                    connected.insert(id);
                }
                Ok(TransportEvent::PeerDisconnected(id)) => {
                    connected.remove(&id);
                }
                Ok(TransportEvent::Inbound { .. }) | Ok(TransportEvent::InboundChunk { .. }) => {}
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
            peers.store(connected.len() as u32, Ordering::Relaxed);
            metrics::gauge!("peers_connected").set(connected.len() as f64);
        }
    });
}

/// M8 T2: mirrors `spawn_peer_counter`'s subscription to record the fixed `ConnectionEstablished`/
/// `ConnectionLost` local audit events (`05_protocol_and_ledger.md` §1, ADR-0010). A second,
/// independent subscriber on the same broadcast channel -- `broadcast::Sender` supports any
/// number of receivers, and this one failing (e.g. a lagged receiver skipping events) must never
/// affect the peer-count tracker or dispatch coordinator's own subscriptions.
fn spawn_connection_auditor(
    mut events: broadcast::Receiver<TransportEvent>,
    audit_log: Arc<dyn medmesh_ports::AuditLogPort>,
) {
    tokio::spawn(async move {
        loop {
            let (event_type, node_id) = match events.recv().await {
                Ok(TransportEvent::PeerConnected(id)) => (
                    medmesh_core::LocalAuditEvent::ConnectionEstablished.as_str(),
                    id,
                ),
                Ok(TransportEvent::PeerDisconnected(id)) => {
                    (medmesh_core::LocalAuditEvent::ConnectionLost.as_str(), id)
                }
                Ok(TransportEvent::Inbound { .. }) | Ok(TransportEvent::InboundChunk { .. }) => {
                    continue;
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            };
            if let Err(e) = audit_log
                .record(medmesh_ports::AuditLogRow {
                    event_id: OperationId::new_v4(),
                    event_type: event_type.to_string(),
                    actor: format!("remote:{node_id}"),
                    federation_study_id: None,
                    timestamp: chrono::Utc::now().to_rfc3339(),
                    metadata_hash: None,
                    ledger_reference: None,
                    acting_user: Some("system:transport".to_string()),
                })
                .await
            {
                tracing::error!(error = %e, event_type, "failed to record local audit entry");
            }
        }
    });
}

/// Constructs the configured `PacsPort` backend (M5; wired for real use by M8 T1 task f's
/// grant-auto-push). `auth_token_source` is optional per `config.schema.json` -- the mock
/// backend never uses one.
fn build_pacs_port(config: &RawConfig) -> anyhow::Result<Arc<dyn PacsPort>> {
    let spool_dir = PathBuf::from(&config.transport_limits.spool_directory_path);
    let auth_token = config
        .pacs
        .auth_token_source
        .as_ref()
        .map(|source| {
            std::env::var(&source.env_var)
                .with_context(|| format!("PACS auth token env var {} is not set", source.env_var))
        })
        .transpose()?;

    Ok(match config.pacs.backend_type {
        PacsBackendType::Mock => Arc::new(medmesh_pacs::MockPacs::new(spool_dir)),
        PacsBackendType::Orthanc => Arc::new(medmesh_pacs::OrthancPacs::new(
            config.pacs.base_url.clone(),
            auth_token,
            spool_dir,
        )),
        PacsBackendType::Dicomweb => Arc::new(medmesh_pacs::DicomWebPacs::new(
            config.pacs.base_url.clone(),
            auth_token,
            spool_dir,
        )),
    })
}

fn parse_listen_addresses(networking: &Networking) -> anyhow::Result<Vec<Multiaddr>> {
    networking
        .listen_addresses
        .iter()
        .map(|a| {
            a.parse()
                .with_context(|| format!("invalid listen address {a}"))
        })
        .collect()
}

/// Each `bootstrap_peers` entry must end with `/p2p/<PeerId>` so the node knows who it expects
/// to reach before dialing (a permissioned consortium doesn't dial blind).
fn parse_bootstrap_peers(networking: &Networking) -> anyhow::Result<Vec<(PeerId, Multiaddr)>> {
    networking
        .bootstrap_peers
        .iter()
        .map(|a| {
            let addr: Multiaddr = a
                .parse()
                .with_context(|| format!("invalid bootstrap multiaddr {a}"))?;
            let mut components: Vec<Protocol> = addr.iter().collect();
            match components.pop() {
                Some(Protocol::P2p(peer_id)) => {
                    let stripped: Multiaddr = components.into_iter().collect();
                    Ok((peer_id, stripped))
                }
                _ => anyhow::bail!("bootstrap peer `{a}` must end with /p2p/<PeerId>"),
            }
        })
        .collect()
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
