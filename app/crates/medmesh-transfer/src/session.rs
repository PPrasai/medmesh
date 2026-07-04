//! Session setup (M6 T1, ADR-0009): the Custodian builds a `TransferSessionProposal` from a
//! staged spool file; the Consumer negotiates it (via `medmesh-protocol::negotiate_chunk_size`)
//! into a `TransferSessionAccept` and persists the resulting `transfer_sessions` row; the
//! Custodian persists its own mirror row once it sees the accept. Both rows share the same
//! `from_peer`/`to_peer` convention regardless of whose database they live in: `from_peer` is
//! always the sender (Custodian), `to_peer` always the receiver (Consumer) -- matching
//! `engine.rs`'s `send()`/`receive()`, which read `to_peer`/`from_peer` respectively.

use std::path::Path;

use medmesh_core::{
    FederationStudyId, NodeId, OperationId, TransferDirection, TransferId, TransferStatus,
};
use medmesh_ports::{TransferSessionRow, TransferSessionStoreError, TransferSessionStorePort};
use medmesh_protocol::{
    negotiate_chunk_size, TransferSessionAccept, TransferSessionProposal, TRANSFER_PROTOCOL_ID,
};

use crate::hash::sha256_hex_of_file;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("hash spool file: {0}")]
    Hash(String),
    #[error("stat spool file: {0}")]
    Stat(String),
    #[error("session store: {0}")]
    Store(#[from] TransferSessionStoreError),
}

/// Custodian side: builds the proposal to send the Consumer, from a staged canonical payload
/// already sitting at `spool_path` (produced by `medmesh-pacs::export`). Computes the integrity
/// hash independently here (never trusting a value handed in) so two implementations that both
/// hash the same bytes always agree (ADR-0008).
pub async fn build_proposal(
    federation_study_id: FederationStudyId,
    grant_operation_id: OperationId,
    spool_path: &Path,
    proposed_chunk_size_bytes: u32,
    resume_from_byte: u64,
) -> Result<TransferSessionProposal, SessionError> {
    let expected_integrity_hash = sha256_hex_of_file(spool_path)
        .await
        .map_err(|e| SessionError::Hash(e.to_string()))?;
    let total_bytes = tokio::fs::metadata(spool_path)
        .await
        .map_err(|e| SessionError::Stat(e.to_string()))?
        .len();

    Ok(TransferSessionProposal {
        federation_study_id,
        grant_operation_id,
        expected_integrity_hash,
        total_bytes,
        proposed_chunk_size_bytes,
        transfer_protocol: TRANSFER_PROTOCOL_ID.to_string(),
        resume_from_byte,
    })
}

/// Consumer side: negotiates `proposal` against local chunk-size bounds
/// (`config.schema.json` `transport_limits`), persists a fresh inbound `transfer_sessions` row,
/// and returns `(transfer_id, accept-message-to-send-back)`.
pub async fn accept_proposal(
    sessions: &dyn TransferSessionStorePort,
    proposal: &TransferSessionProposal,
    custodian: NodeId,
    consumer: NodeId,
    local_chunk_min: u32,
    local_chunk_max: u32,
    spool_path: String,
) -> Result<(TransferId, TransferSessionAccept), SessionError> {
    let negotiated_chunk_size_bytes = negotiate_chunk_size(
        proposal.proposed_chunk_size_bytes,
        local_chunk_min,
        local_chunk_max,
    );

    let transfer_id = TransferId::new_v4();
    sessions
        .create(TransferSessionRow {
            transfer_id,
            federation_study_id: proposal.federation_study_id,
            grant_id: proposal.grant_operation_id,
            from_peer: custodian.as_uuid().to_string(),
            to_peer: consumer.as_uuid().to_string(),
            direction: TransferDirection::Inbound,
            status: TransferStatus::Pending,
            negotiated_chunk_size: negotiated_chunk_size_bytes,
            bytes_transferred: proposal.resume_from_byte,
            total_bytes: Some(proposal.total_bytes),
            integrity_hash: Some(proposal.expected_integrity_hash.clone()),
            spool_path,
            retry_count: 0,
        })
        .await?;

    Ok((
        transfer_id,
        TransferSessionAccept {
            federation_study_id: proposal.federation_study_id,
            grant_operation_id: proposal.grant_operation_id,
            accepted: true,
            negotiated_chunk_size_bytes,
            reject_reason: None,
        },
    ))
}

/// Custodian side: once the Consumer's accept arrives, persists the matching outbound
/// `transfer_sessions` row before calling `TransferPort::send`.
pub async fn create_outbound_session(
    sessions: &dyn TransferSessionStorePort,
    proposal: &TransferSessionProposal,
    accept: &TransferSessionAccept,
    custodian: NodeId,
    consumer: NodeId,
    spool_path: String,
) -> Result<TransferId, SessionError> {
    let transfer_id = TransferId::new_v4();
    sessions
        .create(TransferSessionRow {
            transfer_id,
            federation_study_id: proposal.federation_study_id,
            grant_id: proposal.grant_operation_id,
            from_peer: custodian.as_uuid().to_string(),
            to_peer: consumer.as_uuid().to_string(),
            direction: TransferDirection::Outbound,
            status: TransferStatus::Pending,
            negotiated_chunk_size: accept.negotiated_chunk_size_bytes,
            bytes_transferred: proposal.resume_from_byte,
            total_bytes: Some(proposal.total_bytes),
            integrity_hash: Some(proposal.expected_integrity_hash.clone()),
            spool_path,
            retry_count: 0,
        })
        .await?;
    Ok(transfer_id)
}
