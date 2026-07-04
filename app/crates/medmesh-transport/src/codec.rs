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
const MAX_CONTROL_MESSAGE_BYTES: u32 = 1024 * 1024;

/// Transfer-plane frames carry one negotiated chunk of the canonical payload (ADR-0009). This
/// ceiling matches `config.schema.json`'s `chunk_size_max_bytes` upper bound (64 MiB) — a chunk
/// is bounded, so this cap is a fixed constant, never proportional to study size
/// (`04_architecture.md` §5: never buffer a whole study).
const MAX_TRANSFER_CHUNK_BYTES: u32 = 64 * 1024 * 1024;

fn max_frame_bytes(protocol: &StreamProtocol) -> u32 {
    if *protocol == TRANSFER_PROTOCOL {
        MAX_TRANSFER_CHUNK_BYTES
    } else {
        MAX_CONTROL_MESSAGE_BYTES
    }
}

/// The single codec registered for both `CONTROL_PROTOCOL` and `TRANSFER_PROTOCOL` on the one
/// `request_response::Behaviour` (`swarm.rs`) -- `request_response::Behaviour<C>` takes one
/// codec type for every protocol it's given, so the frame-size cap is made protocol-aware here
/// (via the `&Self::Protocol` each method already receives) rather than splitting into two
/// separate behaviours.
#[derive(Debug, Default, Clone, Copy)]
pub struct ControlCodec;

#[async_trait]
impl request_response::Codec for ControlCodec {
    type Protocol = StreamProtocol;
    type Request = Vec<u8>;
    type Response = Vec<u8>;

    async fn read_request<T>(
        &mut self,
        protocol: &Self::Protocol,
        io: &mut T,
    ) -> std::io::Result<Self::Request>
    where
        T: AsyncRead + Unpin + Send,
    {
        read_frame(io, max_frame_bytes(protocol)).await
    }

    async fn read_response<T>(
        &mut self,
        protocol: &Self::Protocol,
        io: &mut T,
    ) -> std::io::Result<Self::Response>
    where
        T: AsyncRead + Unpin + Send,
    {
        read_frame(io, max_frame_bytes(protocol)).await
    }

    async fn write_request<T>(
        &mut self,
        protocol: &Self::Protocol,
        io: &mut T,
        req: Self::Request,
    ) -> std::io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        write_frame(io, &req, max_frame_bytes(protocol)).await
    }

    async fn write_response<T>(
        &mut self,
        protocol: &Self::Protocol,
        io: &mut T,
        res: Self::Response,
    ) -> std::io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        write_frame(io, &res, max_frame_bytes(protocol)).await
    }
}

async fn read_frame<T: AsyncRead + Unpin + Send>(
    io: &mut T,
    max_bytes: u32,
) -> std::io::Result<Vec<u8>> {
    let mut len_bytes = [0u8; 4];
    io.read_exact(&mut len_bytes).await?;
    let len = u32::from_be_bytes(len_bytes);
    if len > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("frame of {len} bytes exceeds the {max_bytes}-byte limit"),
        ));
    }
    let mut buf = vec![0u8; len as usize];
    io.read_exact(&mut buf).await?;
    Ok(buf)
}

async fn write_frame<T: AsyncWrite + Unpin + Send>(
    io: &mut T,
    payload: &[u8],
    max_bytes: u32,
) -> std::io::Result<()> {
    let len: u32 = payload
        .len()
        .try_into()
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "frame too large"))?;
    if len > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("frame of {len} bytes exceeds the {max_bytes}-byte limit"),
        ));
    }
    io.write_all(&len.to_be_bytes()).await?;
    io.write_all(payload).await
}
