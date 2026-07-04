//! Composition root: DI, startup, supervision, shutdown. No business logic — wires adapter
//! implementations into `medmesh-application` (04_architecture.md §3).

mod identity;
mod membership;

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use anyhow::Context;
use futures::StreamExt;
use libp2p::multiaddr::Protocol;
use libp2p::swarm::SwarmEvent;
use libp2p::{Multiaddr, PeerId};
use medmesh_config::{LogFormat, LogLevel, Networking, Observability, RawConfig};
use medmesh_core::NodeId;
use medmesh_ports::TransportEvent;
use medmesh_transport::{
    run_node, Libp2pTransport, LifecycleContext, LocalIdentity, OutboundCommand,
};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc, Notify};
use tokio::task::JoinHandle;

use membership::ProvisionalMembership;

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

    let peer_cache: Arc<dyn medmesh_ports::PeerCachePort> =
        Arc::new(medmesh_storage::SqlitePeerCache::new(db.clone()));
    let membership: Arc<dyn medmesh_ports::MembershipPort> = Arc::new(ProvisionalMembership);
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

    let health_state = medmesh_api::HealthState {
        peers,
        orthanc_up: false,
        ledger_up: false,
    };

    let admin_token = std::env::var(&config.admin_api.token_source.env_var).with_context(|| {
        format!(
            "admin API token env var {} is not set",
            config.admin_api.token_source.env_var
        )
    })?;
    let admin_state = medmesh_api::AdminState {
        // No real LedgerPort adapter exists yet (M7); the admin API drives the same
        // provisional mock every M4 workflow test uses until then.
        ledger: Arc::new(medmesh_ports::mocks::MockLedger::new()),
        own_org_id: config.node_identity.organization_id,
        admin_token: Arc::from(admin_token.as_str()),
        inbound_shares: Arc::new(medmesh_storage::SqliteInboundShareStore::new(db.clone())),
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

    Ok(BootedNode {
        db,
        peer_id,
        swarm_listen_addrs,
        local_addr,
        transport,
        server_task,
    })
}

/// Maintains the live connected-peer count from the transport's event stream. A `HashSet`
/// (keyed by `NodeId`) avoids double-counting a peer that re-handshakes without an intervening
/// disconnect.
fn spawn_peer_counter(mut events: broadcast::Receiver<TransportEvent>, peers: Arc<AtomicU32>) {
    tokio::spawn(async move {
        let mut connected: HashSet<NodeId> = HashSet::new();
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
        }
    });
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
