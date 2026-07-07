//! One-off consortium-membership seeding tool (M8 T3): the compose topology's dev chain starts
//! with no registered members, but `MembershipPort` requires an org to be an Active member
//! before its handshake is accepted (ADR-0007, UC-5) -- so the two-node dev federation cannot
//! reach `READY` on a fresh `docker compose up` without this. Submits the same Root-only
//! `sudo(set_member)` extrinsic the integration tests use (e.g.
//! `medmesh-node/tests/peer_discovery.rs`), against a real `--dev` chain whose Sudo key is
//! `//Alice`. Exits 0 once every member is finalized; never runs against a non-dev chain (no
//! real chain has an Alice-controlled sudo key).
//!
//! Input: `MEDMESH_SEED_LEDGER_WS_URL` (e.g. `ws://substrate-dev:9944`) and
//! `MEDMESH_SEED_MEMBERS`, a comma-separated list of `org_id_uuid:ed25519_pubkey_hex` pairs.

use subxt::dynamic::Value as DynValue;
use subxt::{OnlineClient, SubstrateConfig};
use subxt_signer::sr25519::dev;

fn id16(u: uuid::Uuid) -> [u8; 16] {
    *u.as_bytes()
}

async fn connect_with_retry(
    ws_url: &str,
) -> Result<OnlineClient<SubstrateConfig>, Box<dyn std::error::Error>> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match OnlineClient::<SubstrateConfig>::from_insecure_url(ws_url).await {
            Ok(client) => return Ok(client),
            Err(e) if std::time::Instant::now() < deadline => {
                eprintln!("waiting for the ledger to accept connections: {e}");
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            Err(e) => return Err(e.into()),
        }
    }
}

fn parse_pubkey(hex: &str) -> [u8; 32] {
    let mut bytes = [0u8; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
            .unwrap_or_else(|e| panic!("invalid hex byte in public key {hex}: {e}"));
    }
    bytes
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let ws_url = std::env::var("MEDMESH_SEED_LEDGER_WS_URL")
        .map_err(|_| "MEDMESH_SEED_LEDGER_WS_URL is not set")?;
    let members_raw =
        std::env::var("MEDMESH_SEED_MEMBERS").map_err(|_| "MEDMESH_SEED_MEMBERS is not set")?;

    // The dev chain container has no shell/curl to back a Docker HEALTHCHECK (a deliberately
    // minimal image, ADR-0017), so readiness is awaited here instead: retry the WS connection
    // for up to 60s rather than requiring `docker-compose.yml`'s `depends_on` to prove liveness.
    let client = connect_with_retry(&ws_url).await?;
    let alice = dev::alice();

    for pair in members_raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let (org_id_str, pubkey_hex) = pair
            .split_once(':')
            .ok_or(format!("malformed MEDMESH_SEED_MEMBERS entry: {pair}"))?;
        let org_id = uuid::Uuid::parse_str(org_id_str)?;
        let public_key = parse_pubkey(pubkey_hex);

        let inner_call = DynValue::unnamed_variant(
            "MedMeshLedger",
            [DynValue::unnamed_variant(
                "set_member",
                [
                    DynValue::from_bytes(id16(org_id)),
                    DynValue::from_bytes(public_key),
                ],
            )],
        );
        let tx = subxt::dynamic::tx("Sudo", "sudo", vec![inner_call]);
        let progress = client
            .tx()
            .sign_and_submit_then_watch_default(&tx, &alice)
            .await?;
        progress.wait_for_finalized_success().await?;
        println!("seeded consortium member: org_id={org_id}");
    }

    Ok(())
}
