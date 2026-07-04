//! `SHA-256` over a spool file's bytes, lowercase hex -- the Transfer Integrity Hash (ADR-0008).
//! Streams in bounded chunks, never loads the whole file into memory (`04_architecture.md` §5).
//! Duplicated from `medmesh-pacs::sha256_hex_of_file` rather than shared: `medmesh-pacs` and
//! `medmesh-transfer` are sibling adapter crates that cannot depend on each other
//! (`04_architecture.md` §3) -- the async/sync split (this is async, medmesh-pacs's is sync)
//! would make sharing awkward anyway.

use std::path::Path;

use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;

pub async fn sha256_hex_of_file(path: &Path) -> std::io::Result<String> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}
