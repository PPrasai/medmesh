//! T1 acceptance (`02_peer-networking.md`): two in-process swarms, each keyed by an Ed25519
//! node identity keypair, dial and establish a Noise-secured connection; the peer id each
//! side observes matches the other's configured key.

use futures::StreamExt;
use libp2p::multiaddr::Protocol;
use libp2p::swarm::SwarmEvent;
use libp2p::{Multiaddr, PeerId};
use medmesh_transport::{build_swarm, Keypair};

#[tokio::test]
async fn two_swarms_dial_and_establish_a_noise_secured_connection() {
    let keypair_a = Keypair::generate_ed25519();
    let keypair_b = Keypair::generate_ed25519();
    let peer_id_a = PeerId::from(keypair_a.public());
    let peer_id_b = PeerId::from(keypair_b.public());

    let unbound: Multiaddr = "/ip4/127.0.0.1/tcp/0".parse().unwrap();
    let mut swarm_a =
        build_swarm(keypair_a, std::slice::from_ref(&unbound)).expect("swarm a builds");
    let mut swarm_b = build_swarm(keypair_b, &[unbound]).expect("swarm b builds");

    let listen_addr_a = loop {
        if let SwarmEvent::NewListenAddr { address, .. } = swarm_a.select_next_some().await {
            break address;
        }
    };

    swarm_b
        .dial(listen_addr_a.with(Protocol::P2p(peer_id_a)))
        .expect("dial is accepted");

    let (mut a_saw, mut b_saw) = (None, None);
    while a_saw.is_none() || b_saw.is_none() {
        tokio::select! {
            event = swarm_a.select_next_some() => {
                if let SwarmEvent::ConnectionEstablished { peer_id, .. } = event {
                    a_saw = Some(peer_id);
                }
            }
            event = swarm_b.select_next_some() => {
                if let SwarmEvent::ConnectionEstablished { peer_id, .. } = event {
                    b_saw = Some(peer_id);
                }
            }
        }
    }

    assert_eq!(
        a_saw,
        Some(peer_id_b),
        "node A must see node B's configured peer id"
    );
    assert_eq!(
        b_saw,
        Some(peer_id_a),
        "node B must see node A's configured peer id"
    );
}
