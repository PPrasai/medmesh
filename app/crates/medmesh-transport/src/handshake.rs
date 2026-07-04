//! Drives the `Handshake` command over the control protocol (`02_peer-networking.md` T2).
//! Mutual, one round trip: the dialer sends its own signed handshake as the request; the
//! listener validates it and, if accepted, responds with its own signed handshake (or
//! `Rejected` and the caller closes the connection). Membership is checked via the injected
//! `MembershipPort`, never inlined here (plan T2 risk note).

use futures::StreamExt;
use libp2p::multiaddr::Protocol;
use libp2p::request_response;
use libp2p::swarm::SwarmEvent;
use libp2p::{identity::Keypair, Multiaddr, PeerId, Swarm};
use medmesh_core::{NodeId, OrganizationId};
use medmesh_ports::MembershipPort;
use medmesh_protocol::{
    validate_handshake, verify_ed25519, HandshakeCheck, HandshakeMessage, HandshakePayload,
    HandshakeResponse, SignedHandshake,
};
use parity_scale_codec::{Decode, Encode};

use crate::swarm::{MedMeshBehaviour, MedMeshBehaviourEvent};

/// This node's protocol version (`05_protocol_and_ledger.md` §11).
pub const PROTOCOL_VERSION: &str = "1.0.0";

#[derive(Debug, thiserror::Error)]
pub enum HandshakeError {
    #[error("node identity keypair is not Ed25519 (ADR-0011 requires Ed25519)")]
    NotEd25519,
    #[error("failed to sign handshake: {0}")]
    Signing(String),
    #[error("failed to decode handshake bytes: {0}")]
    Codec(String),
    #[error("handshake rejected: {0}")]
    Rejected(String),
    #[error("dial failed: {0}")]
    DialFailed(String),
    #[error("outbound handshake failed: {0}")]
    Outbound(String),
    #[error("inbound handshake failed: {0}")]
    Inbound(String),
}

/// Everything the handshake needs about the local node. Constructed by whoever composes the
/// transport (a test today; `medmesh-node` from M8) — this crate never loads key material
/// itself (`04_architecture.md` §5, "adapters receive already-loaded key material").
#[derive(Clone)]
pub struct LocalIdentity {
    pub node_id: NodeId,
    pub organization_id: OrganizationId,
    pub network_id: String,
    pub keypair: Keypair,
}

impl LocalIdentity {
    fn public_key_bytes(&self) -> Result<Vec<u8>, HandshakeError> {
        self.keypair
            .public()
            .try_into_ed25519()
            .map(|pk| pk.to_bytes().to_vec())
            .map_err(|_| HandshakeError::NotEd25519)
    }

    /// Builds and signs a fresh `SignedHandshake` for this identity. `pub(crate)`: reused by
    /// `node_loop`'s single-swarm, multi-peer event loop (M2 T4).
    pub(crate) fn sign(&self) -> Result<SignedHandshake, HandshakeError> {
        let message = HandshakeMessage {
            sender_node_id: self.node_id,
            protocol_version: PROTOCOL_VERSION.to_string(),
            timestamp: chrono::Utc::now().to_rfc3339(),
            payload: HandshakePayload {
                organization_id: self.organization_id,
                public_key: self.public_key_bytes()?,
                network_id: self.network_id.clone(),
            },
        };
        let signature = self
            .keypair
            .sign(&message.signable_bytes())
            .map_err(|e| HandshakeError::Signing(e.to_string()))?;
        Ok(SignedHandshake { message, signature })
    }
}

/// `pub(crate)`: reused by `node_loop` (M2 T4).
pub(crate) fn check_against<'a>(
    signed: &'a SignedHandshake,
    local: &'a LocalIdentity,
) -> HandshakeCheck<'a> {
    let signature_valid = verify_ed25519(
        &signed.message.payload.public_key,
        &signed.message.signable_bytes(),
        &signed.signature,
    )
    .unwrap_or(false); // malformed key/signature bytes ⇒ an invalid signature, never a panic

    HandshakeCheck {
        signature_valid,
        remote_protocol_version: &signed.message.protocol_version,
        local_protocol_version: PROTOCOL_VERSION,
        remote_network_id: &signed.message.payload.network_id,
        local_network_id: &local.network_id,
        org_membership_active: false, // filled in by the caller once the async lookup returns
    }
}

/// Dials `peer` at `addr`, sends our signed handshake once connected, and awaits + validates
/// the peer's response. Returns the peer's verified `HandshakeMessage` on success.
pub async fn dial_and_handshake(
    swarm: &mut Swarm<MedMeshBehaviour>,
    peer: PeerId,
    addr: Multiaddr,
    identity: &LocalIdentity,
    membership: &dyn MembershipPort,
) -> Result<HandshakeMessage, HandshakeError> {
    swarm
        .dial(addr.with(Protocol::P2p(peer)))
        .map_err(|e| HandshakeError::DialFailed(e.to_string()))?;

    let request_id = loop {
        match swarm.select_next_some().await {
            SwarmEvent::ConnectionEstablished { peer_id, .. } if peer_id == peer => {
                let signed = identity.sign()?;
                break swarm
                    .behaviour_mut()
                    .control
                    .send_request(&peer, signed.encode());
            }
            SwarmEvent::OutgoingConnectionError {
                peer_id: Some(id),
                error,
                ..
            } if id == peer => {
                return Err(HandshakeError::DialFailed(error.to_string()));
            }
            _ => {}
        }
    };

    loop {
        match swarm.select_next_some().await {
            SwarmEvent::Behaviour(MedMeshBehaviourEvent::Control(
                request_response::Event::Message {
                    message:
                        request_response::Message::Response {
                            request_id: id,
                            response,
                        },
                    ..
                },
            )) if id == request_id => {
                return decode_and_validate_response(&response, identity, membership).await;
            }
            SwarmEvent::Behaviour(MedMeshBehaviourEvent::Control(
                request_response::Event::OutboundFailure {
                    request_id: id,
                    error,
                    ..
                },
            )) if id == request_id => {
                return Err(HandshakeError::Outbound(error.to_string()));
            }
            _ => {}
        }
    }
}

async fn decode_and_validate_response(
    bytes: &[u8],
    identity: &LocalIdentity,
    membership: &dyn MembershipPort,
) -> Result<HandshakeMessage, HandshakeError> {
    let response = HandshakeResponse::decode(&mut &bytes[..])
        .map_err(|e| HandshakeError::Codec(e.to_string()))?;
    match response {
        HandshakeResponse::Rejected(reason) => Err(HandshakeError::Rejected(reason)),
        HandshakeResponse::Accepted(signed) => {
            let mut check = check_against(&signed, identity);
            check.org_membership_active = membership
                .is_active_member(signed.message.payload.organization_id)
                .await;
            match validate_handshake(check) {
                Ok(()) => Ok(signed.message),
                Err(e) => Err(HandshakeError::Rejected(e.as_str().to_string())),
            }
        }
    }
}

/// Waits for the next inbound handshake request, validates it, and responds. Returns the
/// dialer's libp2p `PeerId` and its verified `HandshakeMessage` on success; on rejection,
/// sends the rejection reason and returns an error so the caller can close the connection.
pub async fn accept_handshake(
    swarm: &mut Swarm<MedMeshBehaviour>,
    identity: &LocalIdentity,
    membership: &dyn MembershipPort,
) -> Result<(PeerId, HandshakeMessage), HandshakeError> {
    loop {
        if let SwarmEvent::Behaviour(MedMeshBehaviourEvent::Control(
            request_response::Event::Message {
                peer,
                message:
                    request_response::Message::Request {
                        request, channel, ..
                    },
                ..
            },
        )) = swarm.select_next_some().await
        {
            let signed = SignedHandshake::decode(&mut &request[..])
                .map_err(|e| HandshakeError::Codec(e.to_string()))?;

            let mut check = check_against(&signed, identity);
            check.org_membership_active = membership
                .is_active_member(signed.message.payload.organization_id)
                .await;

            return match validate_handshake(check) {
                Ok(()) => {
                    let our_signed = identity.sign()?;
                    let response = HandshakeResponse::Accepted(our_signed);
                    swarm
                        .behaviour_mut()
                        .control
                        .send_response(channel, response.encode())
                        .map_err(|_| {
                            HandshakeError::Inbound("response channel closed".to_string())
                        })?;
                    Ok((peer, signed.message))
                }
                Err(rejection) => {
                    let response = HandshakeResponse::Rejected(rejection.as_str().to_string());
                    let _ = swarm
                        .behaviour_mut()
                        .control
                        .send_response(channel, response.encode());
                    Err(HandshakeError::Rejected(rejection.as_str().to_string()))
                }
            };
        }
    }
}
