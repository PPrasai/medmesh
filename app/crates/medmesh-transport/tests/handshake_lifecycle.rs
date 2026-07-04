//! T2 acceptance (`02_peer-networking.md`): "a valid peer reaches READY; a bad signature or
//! mismatched network id is terminated before READY." `dial_and_handshake`/`accept_handshake`
//! are exercised directly against two real, in-process libp2p swarms (Noise-secured, from T1).

use async_trait::async_trait;
use futures::StreamExt;
use libp2p::identity::Keypair;
use libp2p::multiaddr::Protocol;
use libp2p::swarm::SwarmEvent;
use libp2p::{Multiaddr, PeerId, Swarm};
use medmesh_core::{NodeId, OrganizationId};
use medmesh_ports::MembershipPort;
use medmesh_protocol::{HandshakeMessage, HandshakePayload, SignedHandshake};
use medmesh_transport::{
    accept_handshake, build_swarm, dial_and_handshake, HandshakeError, LocalIdentity,
    MedMeshBehaviour,
};
use parity_scale_codec::Encode;

/// M2 T2's stub: membership is always active. The real ledger-derived check is M7's
/// `MembershipPort` impl (plan risk note: "don't inline membership logic in transport").
struct AlwaysActiveMembership;

#[async_trait]
impl MembershipPort for AlwaysActiveMembership {
    async fn is_active_member(&self, _org: OrganizationId) -> bool {
        true
    }
}

fn identity(network_id: &str) -> LocalIdentity {
    LocalIdentity {
        node_id: NodeId::new_v4(),
        organization_id: OrganizationId::new_v4(),
        network_id: network_id.to_string(),
        keypair: Keypair::generate_ed25519(),
    }
}

async fn first_listen_addr(swarm: &mut Swarm<MedMeshBehaviour>) -> Multiaddr {
    loop {
        if let SwarmEvent::NewListenAddr { address, .. } = swarm.select_next_some().await {
            return address;
        }
    }
}

#[tokio::test]
async fn valid_peer_completes_a_mutual_handshake() {
    let unbound: Multiaddr = "/ip4/127.0.0.1/tcp/0".parse().unwrap();
    let identity_a = identity("medmesh-test-network");
    let identity_b = identity("medmesh-test-network");
    let peer_id_a = PeerId::from(identity_a.keypair.public());

    let mut swarm_a = build_swarm(identity_a.keypair.clone(), std::slice::from_ref(&unbound))
        .expect("swarm a builds");
    let mut swarm_b = build_swarm(identity_b.keypair.clone(), &[unbound]).expect("swarm b builds");
    let addr_a = first_listen_addr(&mut swarm_a).await;

    let membership = AlwaysActiveMembership;

    let (dial_result, accept_result) = tokio::join!(
        dial_and_handshake(&mut swarm_b, peer_id_a, addr_a, &identity_b, &membership),
        accept_handshake(&mut swarm_a, &identity_a, &membership),
    );

    let seen_by_dialer = dial_result.expect("dialer completes the handshake");
    let (listener_saw_peer_id, seen_by_listener) =
        accept_result.expect("listener completes the handshake");

    assert_eq!(seen_by_dialer.sender_node_id, identity_a.node_id);
    assert_eq!(seen_by_listener.sender_node_id, identity_b.node_id);
    assert_eq!(
        listener_saw_peer_id,
        PeerId::from(identity_b.keypair.public())
    );
}

#[tokio::test]
async fn mismatched_network_id_is_rejected_on_both_sides() {
    let unbound: Multiaddr = "/ip4/127.0.0.1/tcp/0".parse().unwrap();
    let identity_a = identity("medmesh-test-network");
    let identity_b = identity("some-other-network");
    let peer_id_a = PeerId::from(identity_a.keypair.public());

    let mut swarm_a = build_swarm(identity_a.keypair.clone(), std::slice::from_ref(&unbound))
        .expect("swarm a builds");
    let mut swarm_b = build_swarm(identity_b.keypair.clone(), &[unbound]).expect("swarm b builds");
    let addr_a = first_listen_addr(&mut swarm_a).await;

    let membership = AlwaysActiveMembership;

    let (dial_result, accept_result) = tokio::join!(
        dial_and_handshake(&mut swarm_b, peer_id_a, addr_a, &identity_b, &membership),
        accept_handshake(&mut swarm_a, &identity_a, &membership),
    );

    assert!(
        matches!(dial_result, Err(HandshakeError::Rejected(ref r)) if r == "network_id_mismatch"),
        "dialer must see network_id_mismatch, got {dial_result:?}"
    );
    assert!(
        matches!(accept_result, Err(HandshakeError::Rejected(ref r)) if r == "network_id_mismatch"),
        "listener must see network_id_mismatch, got {accept_result:?}"
    );
}

#[tokio::test]
async fn bad_signature_is_rejected_before_ready() {
    let unbound: Multiaddr = "/ip4/127.0.0.1/tcp/0".parse().unwrap();
    let identity_a = identity("medmesh-test-network");
    let identity_b = identity("medmesh-test-network");
    let peer_id_a = PeerId::from(identity_a.keypair.public());

    let mut swarm_a = build_swarm(identity_a.keypair.clone(), std::slice::from_ref(&unbound))
        .expect("swarm a builds");
    let mut swarm_b = build_swarm(identity_b.keypair.clone(), &[unbound]).expect("swarm b builds");
    let addr_a = first_listen_addr(&mut swarm_a).await;

    // Construct a handshake with a deliberately corrupted signature, bypassing the honest
    // `dial_and_handshake` signing path — this is the only way to exercise "bad signature"
    // since the crate's own dialer always signs correctly.
    let public_key = identity_b
        .keypair
        .public()
        .try_into_ed25519()
        .unwrap()
        .to_bytes()
        .to_vec();
    let message = HandshakeMessage {
        sender_node_id: identity_b.node_id,
        protocol_version: "1.0.0".to_string(),
        timestamp: "2026-01-01T00:00:00+00:00".to_string(),
        payload: HandshakePayload {
            organization_id: identity_b.organization_id,
            public_key,
            network_id: identity_b.network_id.clone(),
        },
    };
    let mut signature = identity_b.keypair.sign(&message.signable_bytes()).unwrap();
    signature[0] ^= 0xFF;
    let tampered = SignedHandshake { message, signature };

    let membership = AlwaysActiveMembership;
    let accept_fut = accept_handshake(&mut swarm_a, &identity_a, &membership);
    tokio::pin!(accept_fut);

    swarm_b
        .dial(addr_a.with(Protocol::P2p(peer_id_a)))
        .expect("dial is accepted");
    let mut request_sent = false;

    let accept_result = loop {
        tokio::select! {
            event = swarm_b.select_next_some() => {
                if !request_sent {
                    if let SwarmEvent::ConnectionEstablished { peer_id, .. } = event {
                        if peer_id == peer_id_a {
                            swarm_b
                                .behaviour_mut()
                                .control
                                .send_request(&peer_id_a, tampered.encode());
                            request_sent = true;
                        }
                    }
                }
            }
            result = &mut accept_fut => {
                break result;
            }
        }
    };

    assert!(
        matches!(accept_result, Err(HandshakeError::Rejected(ref r)) if r == "invalid_signature"),
        "listener must reject a tampered signature, got {accept_result:?}"
    );
}
