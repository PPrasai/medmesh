//! Builds the MedMesh libp2p swarm: TCP transport secured with Noise, multiplexed with
//! Yamux, keyed by the node identity Ed25519 keypair (ADR-0011 — this same keypair signs
//! protocol envelopes and doubles as the libp2p `PeerId`).

use libp2p::{identity::Keypair, request_response, Multiaddr, Swarm, SwarmBuilder};

use crate::codec::{ControlCodec, CONTROL_PROTOCOL, TRANSFER_PROTOCOL};
use crate::error::Error;

/// The swarm's sole behaviour: a request/response protocol registered for both the control
/// plane (`CONTROL_PROTOCOL`, used from M2 T2) and the transfer plane (`TRANSFER_PROTOCOL`,
/// reserved and unused until M6). Registering both now means M6 adds streaming logic, not a
/// new protocol negotiation on the swarm (01_foundation... see `02_peer-networking.md` T1).
pub type ControlBehaviour = request_response::Behaviour<ControlCodec>;

/// Builds a swarm identified by `keypair` and starts listening on every address in
/// `listen_addresses`.
pub fn build_swarm(
    keypair: Keypair,
    listen_addresses: &[Multiaddr],
) -> Result<Swarm<ControlBehaviour>, Error> {
    let mut swarm = SwarmBuilder::with_existing_identity(keypair)
        .with_tokio()
        .with_tcp(
            libp2p::tcp::Config::default(),
            libp2p::noise::Config::new,
            libp2p::yamux::Config::default,
        )
        .map_err(|e| Error::Build(e.to_string()))?
        .with_behaviour(|_key| {
            request_response::Behaviour::<ControlCodec>::new(
                [
                    (CONTROL_PROTOCOL, request_response::ProtocolSupport::Full),
                    (TRANSFER_PROTOCOL, request_response::ProtocolSupport::Full),
                ],
                request_response::Config::default(),
            )
        })
        .map_err(|e| Error::Build(e.to_string()))?
        .build();

    for addr in listen_addresses {
        swarm
            .listen_on(addr.clone())
            .map_err(|e| Error::Listen(addr.clone(), e.to_string()))?;
    }

    Ok(swarm)
}
