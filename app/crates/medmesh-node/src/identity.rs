//! Materializes the node identity keypair from its configured source (ADR-0011, ADR-0020).
//! `medmesh-transport` never loads secrets itself (`04_architecture.md` §5) — this is the
//! composition root's job.

use anyhow::{ensure, Context};
use libp2p::identity::{ed25519, Keypair};
use medmesh_config::KeySource;

/// Loads the 64-hex-character Ed25519 seed from `source` (ADR-0020) and derives the keypair.
pub fn load_node_keypair(source: &KeySource) -> anyhow::Result<Keypair> {
    let hex = match source {
        KeySource::FilePath { file_path } => std::fs::read_to_string(file_path)
            .with_context(|| format!("failed to read node key file {file_path}"))?,
        KeySource::EnvVar { env_var } => std::env::var(env_var)
            .with_context(|| format!("node key env var {env_var} is not set"))?,
    };

    let mut seed = decode_hex_32(hex.trim())?;
    let secret = ed25519::SecretKey::try_from_bytes(&mut seed)
        .map_err(|e| anyhow::anyhow!("invalid Ed25519 seed: {e}"))?;
    Ok(Keypair::from(ed25519::Keypair::from(secret)))
}

fn decode_hex_32(s: &str) -> anyhow::Result<[u8; 32]> {
    ensure!(
        s.len() == 64,
        "node identity key must be 64 hex characters (32-byte Ed25519 seed), got {} characters",
        s.len()
    );
    let mut bytes = [0u8; 32];
    for (i, chunk) in s.as_bytes().chunks(2).enumerate() {
        let hi = (chunk[0] as char)
            .to_digit(16)
            .with_context(|| format!("invalid hex digit in node identity key: {chunk:?}"))?;
        let lo = (chunk[1] as char)
            .to_digit(16)
            .with_context(|| format!("invalid hex digit in node identity key: {chunk:?}"))?;
        bytes[i] = ((hi << 4) | lo) as u8;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_a_valid_seed_from_an_env_var() {
        let seed_hex = "11".repeat(32);
        std::env::set_var("MEDMESH_NODE_TEST_IDENTITY_SEED", &seed_hex);

        let keypair = load_node_keypair(&KeySource::EnvVar {
            env_var: "MEDMESH_NODE_TEST_IDENTITY_SEED".to_string(),
        })
        .expect("valid seed loads");

        assert!(keypair.public().try_into_ed25519().is_ok());
        std::env::remove_var("MEDMESH_NODE_TEST_IDENTITY_SEED");
    }

    #[test]
    fn rejects_a_seed_of_the_wrong_length() {
        std::env::set_var("MEDMESH_NODE_TEST_BAD_SEED", "1234");
        let result = load_node_keypair(&KeySource::EnvVar {
            env_var: "MEDMESH_NODE_TEST_BAD_SEED".to_string(),
        });
        assert!(result.is_err());
        std::env::remove_var("MEDMESH_NODE_TEST_BAD_SEED");
    }
}
