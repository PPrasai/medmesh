//! `StreamingTransfer`: the `TransferPort` implementation (M6 T2/T3/T4). Chunked send/receive
//! over an injected `TransportPort` (never a concrete transport adapter -- sibling crates can't
//! depend on each other, `04_architecture.md` §3), persisting progress after every chunk so a
//! crash mid-transfer resumes from `bytes_transferred` rather than restarting (T3, UC-8).

use std::io::SeekFrom;
use std::str::FromStr;
use std::sync::Arc;

use medmesh_core::{NodeId, TransferId, TransferStatus};
use medmesh_ports::{
    TransferError, TransferPort, TransferSessionStorePort, TransportEvent, TransportPort,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

use crate::hash::sha256_hex_of_file;

pub struct StreamingTransfer<T: TransportPort> {
    transport: Arc<T>,
    sessions: Arc<dyn TransferSessionStorePort>,
}

impl<T: TransportPort> StreamingTransfer<T> {
    pub fn new(transport: Arc<T>, sessions: Arc<dyn TransferSessionStorePort>) -> Self {
        Self {
            transport,
            sessions,
        }
    }
}

fn parse_peer(
    field: &str,
    which: &'static str,
    transfer_id: TransferId,
) -> Result<NodeId, TransferError> {
    Uuid::from_str(field)
        .map(NodeId::from)
        .map_err(|_| TransferError::IncompleteSession(transfer_id, which))
}

#[async_trait::async_trait]
impl<T: TransportPort + Send + Sync> TransferPort for StreamingTransfer<T> {
    async fn send(&self, transfer_id: TransferId) -> Result<(), TransferError> {
        let session = self
            .sessions
            .get(transfer_id)
            .await
            .map_err(|e| TransferError::Failed(e.to_string()))?
            .ok_or(TransferError::SessionNotFound(transfer_id))?;

        let peer = parse_peer(&session.to_peer, "to_peer", transfer_id)?;
        let total_bytes = session
            .total_bytes
            .ok_or(TransferError::IncompleteSession(transfer_id, "total_bytes"))?;

        let mut file = tokio::fs::File::open(&session.spool_path)
            .await
            .map_err(|e| TransferError::Failed(format!("open spool file: {e}")))?;
        file.seek(SeekFrom::Start(session.bytes_transferred))
            .await
            .map_err(|e| TransferError::Failed(format!("seek spool file: {e}")))?;

        let chunk_size = session.negotiated_chunk_size as usize;
        let mut buf = vec![0u8; chunk_size];
        let mut sent = session.bytes_transferred;

        while sent < total_bytes {
            let to_read = std::cmp::min(chunk_size as u64, total_bytes - sent) as usize;
            file.read_exact(&mut buf[..to_read])
                .await
                .map_err(|e| TransferError::Failed(format!("read spool file: {e}")))?;

            self.transport
                .send_chunk(peer, buf[..to_read].to_vec())
                .await
                .map_err(|e| TransferError::Failed(format!("send chunk: {e}")))?;

            sent += to_read as u64;
            self.sessions
                .update_progress(transfer_id, sent, TransferStatus::InProgress)
                .await
                .map_err(|e| TransferError::Failed(e.to_string()))?;
        }

        self.sessions
            .update_progress(transfer_id, sent, TransferStatus::Completed)
            .await
            .map_err(|e| TransferError::Failed(e.to_string()))?;
        Ok(())
    }

    async fn receive(&self, transfer_id: TransferId) -> Result<(), TransferError> {
        let session = self
            .sessions
            .get(transfer_id)
            .await
            .map_err(|e| TransferError::Failed(e.to_string()))?
            .ok_or(TransferError::SessionNotFound(transfer_id))?;

        let peer = parse_peer(&session.from_peer, "from_peer", transfer_id)?;
        let total_bytes = session
            .total_bytes
            .ok_or(TransferError::IncompleteSession(transfer_id, "total_bytes"))?;
        let expected_hash =
            session
                .integrity_hash
                .clone()
                .ok_or(TransferError::IncompleteSession(
                    transfer_id,
                    "integrity_hash",
                ))?;

        let mut events = self
            .transport
            .subscribe()
            .await
            .map_err(|e| TransferError::Failed(format!("subscribe: {e}")))?;

        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&session.spool_path)
            .await
            .map_err(|e| TransferError::Failed(format!("open spool file: {e}")))?;

        let mut received = session.bytes_transferred;
        while received < total_bytes {
            match events.recv().await {
                Ok(TransportEvent::InboundChunk { from, payload }) if from == peer => {
                    file.write_all(&payload)
                        .await
                        .map_err(|e| TransferError::Failed(format!("write spool file: {e}")))?;
                    received += payload.len() as u64;
                    self.sessions
                        .update_progress(transfer_id, received, TransferStatus::InProgress)
                        .await
                        .map_err(|e| TransferError::Failed(e.to_string()))?;
                }
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    return Err(TransferError::Failed(
                        "transport event stream closed mid-transfer".to_string(),
                    ));
                }
            }
        }
        file.flush()
            .await
            .map_err(|e| TransferError::Failed(format!("flush spool file: {e}")))?;
        drop(file);

        let actual_hash = sha256_hex_of_file(std::path::Path::new(&session.spool_path))
            .await
            .map_err(|e| TransferError::Failed(format!("hash spool file: {e}")))?;

        if actual_hash != expected_hash {
            self.sessions
                .update_progress(transfer_id, received, TransferStatus::Failed)
                .await
                .map_err(|e| TransferError::Failed(e.to_string()))?;
            tracing::error!(
                %transfer_id, expected = %expected_hash, actual = %actual_hash,
                "transfer integrity mismatch -- import aborted (UC-6)"
            );
            return Err(TransferError::IntegrityMismatch {
                transfer_id,
                expected: expected_hash,
                actual: actual_hash,
            });
        }

        self.sessions
            .update_progress(transfer_id, received, TransferStatus::Completed)
            .await
            .map_err(|e| TransferError::Failed(e.to_string()))?;
        Ok(())
    }
}
