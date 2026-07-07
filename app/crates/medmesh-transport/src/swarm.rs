//! Builds the MedMesh libp2p swarm: TCP transport secured with Noise, multiplexed with
//! Yamux, keyed by the node identity Ed25519 keypair (ADR-0011 — this same keypair signs
//! protocol envelopes and doubles as the libp2p `PeerId`).

use std::time::Duration;

use libp2p::swarm::NetworkBehaviour;
use libp2p::{identity::Keypair, request_response, Multiaddr, Swarm, SwarmBuilder};

use crate::codec::{ControlCodec, CONTROL_PROTOCOL, TRANSFER_PROTOCOL};
use crate::error::Error;

/// libp2p-swarm's own default (`idle_connection_timeout`) is 10s -- far too short for a
/// consortium node, whose control-plane traffic (a grant, an accept/reject, a TTL sweep) can
/// legitimately go quiet for minutes between events. Left at the default, a connection to a
/// known bootstrap peer drops the instant nothing is in flight, and `redial_or_forget`'s
/// reconnect is asynchronous -- a send attempted right as the idle timeout fires can race a
/// still-in-progress redial and fail with `PeerNotConnected` (found via the UC-14 TTL
/// auto-revoke integration test, `medmesh-node/tests/push_ttl_expiry.rs`, whose whole point is
/// a long idle gap before the next control message). An hour comfortably covers the accept-gate
/// TTL sweep interval and ordinary operator pauses between grants.
const IDLE_CONNECTION_TIMEOUT: Duration = Duration::from_secs(3600);

/// One request/response sub-behaviour per protocol plane. `request_response::Behaviour::
/// send_request` cannot target a specific protocol when several are registered on the SAME
/// behaviour instance — libp2p negotiates whichever protocol both peers support, the same way
/// every time — so genuine QoS isolation (a large transfer must never starve control traffic,
/// `04_architecture.md` §5) requires two independent behaviours, each registered with exactly
/// one protocol, combined here via `#[derive(NetworkBehaviour)]` (the standard libp2p pattern
/// for "several distinct protocols on one swarm"). This corrects M2 T1's original single-
/// behaviour registration, which could open a substream for `TRANSFER_PROTOCOL` but had no way
/// to actually *address* a request to it over `send_request` (discovered implementing M6 T2).
#[derive(NetworkBehaviour)]
pub struct MedMeshBehaviour {
    pub control: request_response::Behaviour<ControlCodec>,
    pub transfer: request_response::Behaviour<ControlCodec>,
}

/// Builds a swarm identified by `keypair` and starts listening on every address in
/// `listen_addresses`.
pub fn build_swarm(
    keypair: Keypair,
    listen_addresses: &[Multiaddr],
) -> Result<Swarm<MedMeshBehaviour>, Error> {
    let mut swarm = SwarmBuilder::with_existing_identity(keypair)
        .with_tokio()
        .with_tcp(
            libp2p::tcp::Config::default(),
            libp2p::noise::Config::new,
            libp2p::yamux::Config::default,
        )
        .map_err(|e| Error::Build(e.to_string()))?
        // A bootstrap multiaddr naming a DNS host (a Docker Compose service name, a real
        // hostname per ADR-0039's "directly dialable" requirement) is otherwise silently
        // undialable: the raw TCP transport has no `/dns4/`/`/dns6/` component support at all,
        // and a dial against an address it can't resolve fails synchronously with nothing
        // logged (`node_loop.rs`'s `let _ = swarm.dial(...)`), never even reaching the event
        // loop as a visible `OutgoingConnectionError` -- found wiring M8 T3's Docker topology,
        // whose bootstrap_peers reference each other by Compose service name.
        .with_dns()
        .map_err(|e| Error::Build(e.to_string()))?
        .with_behaviour(|_key| MedMeshBehaviour {
            control: request_response::Behaviour::<ControlCodec>::new(
                [(CONTROL_PROTOCOL, request_response::ProtocolSupport::Full)],
                request_response::Config::default(),
            ),
            transfer: request_response::Behaviour::<ControlCodec>::new(
                [(TRANSFER_PROTOCOL, request_response::ProtocolSupport::Full)],
                request_response::Config::default(),
            ),
        })
        .map_err(|e| Error::Build(e.to_string()))?
        .with_swarm_config(|c| c.with_idle_connection_timeout(IDLE_CONNECTION_TIMEOUT))
        .build();

    for addr in listen_addresses {
        swarm
            .listen_on(addr.clone())
            .map_err(|e| Error::Listen(addr.clone(), e.to_string()))?;
    }

    Ok(swarm)
}
