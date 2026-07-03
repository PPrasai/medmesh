//! Reserved libp2p application-protocol identifiers for the MedMesh control and transfer
//! planes (05_protocol_and_ledger.md §2; QoS isolation rule in 04_architecture.md §5). Both
//! ids are registered on the swarm now (M2 T1) so M6 does not have to renegotiate a new
//! protocol id, only add the real streaming behaviour behind `TRANSFER_PROTOCOL`.
//!
//! `ControlCodec` is a length-prefixed raw-byte framing used for the control plane only.
//! Envelope (de)serialization is `medmesh-protocol`'s job (M3); this codec just moves opaque
//! bytes. Bulk transfer bytes never flow through it — control messages are small by
//! construction, so the frame cap below is not the "never buffer a whole study" boundary
//! (`04_architecture.md` §5).

use async_trait::async_trait;
use futures::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use libp2p::{request_response, StreamProtocol};

pub const CONTROL_PROTOCOL: StreamProtocol = StreamProtocol::new("/medmesh/protocol/1.0.0");
pub const TRANSFER_PROTOCOL: StreamProtocol = StreamProtocol::new("/medmesh/transfer/1.0.0");

/// Control-plane messages are handshakes, heartbeats, and envelope-carried commands/events —
/// never DICOM bytes. 1 MiB is generous headroom over any realistic envelope payload.
const MAX_MESSAGE_BYTES: u32 = 1024 * 1024;

#[derive(Debug, Default, Clone, Copy)]
pub struct ControlCodec;

#[async_trait]
impl request_response::Codec for ControlCodec {
    type Protocol = StreamProtocol;
    type Request = Vec<u8>;
    type Response = Vec<u8>;

    async fn read_request<T>(
        &mut self,
        _: &Self::Protocol,
        io: &mut T,
    ) -> std::io::Result<Self::Request>
    where
        T: AsyncRead + Unpin + Send,
    {
        read_frame(io).await
    }

    async fn read_response<T>(
        &mut self,
        _: &Self::Protocol,
        io: &mut T,
    ) -> std::io::Result<Self::Response>
    where
        T: AsyncRead + Unpin + Send,
    {
        read_frame(io).await
    }

    async fn write_request<T>(
        &mut self,
        _: &Self::Protocol,
        io: &mut T,
        req: Self::Request,
    ) -> std::io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        write_frame(io, &req).await
    }

    async fn write_response<T>(
        &mut self,
        _: &Self::Protocol,
        io: &mut T,
        res: Self::Response,
    ) -> std::io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        write_frame(io, &res).await
    }
}

async fn read_frame<T: AsyncRead + Unpin + Send>(io: &mut T) -> std::io::Result<Vec<u8>> {
    let mut len_bytes = [0u8; 4];
    io.read_exact(&mut len_bytes).await?;
    let len = u32::from_be_bytes(len_bytes);
    if len > MAX_MESSAGE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "frame of {len} bytes exceeds the {MAX_MESSAGE_BYTES}-byte control-plane limit"
            ),
        ));
    }
    let mut buf = vec![0u8; len as usize];
    io.read_exact(&mut buf).await?;
    Ok(buf)
}

async fn write_frame<T: AsyncWrite + Unpin + Send>(
    io: &mut T,
    payload: &[u8],
) -> std::io::Result<()> {
    let len: u32 = payload.len().try_into().map_err(|_| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "control frame too large")
    })?;
    if len > MAX_MESSAGE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "frame of {len} bytes exceeds the {MAX_MESSAGE_BYTES}-byte control-plane limit"
            ),
        ));
    }
    io.write_all(&len.to_be_bytes()).await?;
    io.write_all(payload).await
}
