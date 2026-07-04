//! Event-fetching/decoding half of ledger sync (M7 T3). Proves real chain events can be
//! retrieved and decoded; the actual continuous background loop (subscribe -> fold via
//! `medmesh_application::ledger_derivation` -> persist via `LedgerSyncPort`) is wired in
//! `medmesh-node`'s composition root as part of M8 T1's live node event loop (ADR-0037's exact
//! precedent: M6 proved the transfer protocol directly before M8 wired the production bridge;
//! M7 T3 proves ledger sync directly, same reasoning) -- not built here, so as not to half-wire
//! a background task with no other live infrastructure yet to run it against.

use medmesh_ports::LedgerError;
use subxt::ext::scale_value::Composite;
use subxt::{OnlineClient, SubstrateConfig};

use crate::SubstrateLedger;

/// One `MedMeshLedger` pallet event decoded from a finalized block, in the pallet's own field
/// order (matches `pallet_medmesh_ledger::Event`, `app/ledger-node`). Callers fold `fields`
/// into domain state themselves -- this stays a thin, honest decode, not a second copy of the
/// pallet's event shape hand-mirrored in Rust (that would drift the moment the pallet changes).
#[derive(Debug, Clone)]
pub struct LedgerBlockEvent {
    pub variant_name: String,
    pub fields: Composite<u32>,
}

impl SubstrateLedger {
    /// The current finalized block's hash, hex-encoded (`0x...`) -- the cursor value
    /// `LedgerSyncPort::advance_cursor` persists (UC-8).
    pub async fn finalized_block_hash(&self) -> Result<String, LedgerError> {
        let client = self.client_handle().await?;
        let block = client.blocks().at_latest().await.map_err(|e| {
            tracing::error!(error = %e, "failed to fetch the latest finalized block");
            LedgerError::Unavailable
        })?;
        Ok(format!("0x{}", hex_encode(block.hash().as_ref())))
    }

    /// Every `MedMeshLedger` pallet event emitted in the block with hash `block_hash_hex`
    /// (`0x`-prefixed hex, as returned by `finalized_block_hash`).
    pub async fn medmesh_events_in_block(
        &self,
        block_hash_hex: &str,
    ) -> Result<Vec<LedgerBlockEvent>, LedgerError> {
        let hash = parse_block_hash(block_hash_hex)?;
        let client = self.client_handle().await?;
        let block = client.blocks().at(hash).await.map_err(|e| {
            tracing::error!(error = %e, block_hash_hex, "failed to fetch block");
            LedgerError::Unavailable
        })?;
        let events = block.events().await.map_err(|e| {
            tracing::error!(error = %e, block_hash_hex, "failed to fetch block events");
            LedgerError::Unavailable
        })?;

        events
            .iter()
            .filter(|maybe_event| {
                maybe_event
                    .as_ref()
                    .map(|e| e.pallet_name() == "MedMeshLedger")
                    .unwrap_or(false)
            })
            .map(|event| {
                let event = event.map_err(|e| {
                    tracing::error!(error = %e, "failed to decode an event in a MedMeshLedger block");
                    LedgerError::Rejected(e.to_string())
                })?;
                let fields = event.field_values().map_err(|e| {
                    LedgerError::Rejected(format!("failed to decode event field values: {e}"))
                })?;
                Ok(LedgerBlockEvent {
                    variant_name: event.variant_name().to_string(),
                    fields,
                })
            })
            .collect()
    }
}

fn parse_block_hash(
    hex_str: &str,
) -> Result<<SubstrateConfig as subxt::Config>::Hash, LedgerError> {
    let stripped = hex_str.strip_prefix("0x").unwrap_or(hex_str);
    if stripped.len() != 64 {
        return Err(LedgerError::Rejected(format!(
            "expected a 32-byte (64 hex char) block hash, got {} chars",
            stripped.len()
        )));
    }
    let mut bytes = [0u8; 32];
    for i in 0..32 {
        bytes[i] = u8::from_str_radix(&stripped[i * 2..i * 2 + 2], 16)
            .map_err(|_| LedgerError::Rejected("invalid hex block hash".to_string()))?;
    }
    Ok(bytes.into())
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Not currently used by any wired-up caller (the continuous subscription loop is M8 T1's job,
/// see the module doc comment), but proves the subscription API itself works -- exercised by
/// `tests/substrate_integration.rs`'s sync test.
pub async fn subscribe_finalized_blocks(
    client: &OnlineClient<SubstrateConfig>,
) -> Result<
    impl futures::Stream<
        Item = Result<
            subxt::blocks::Block<SubstrateConfig, OnlineClient<SubstrateConfig>>,
            subxt::Error,
        >,
    >,
    LedgerError,
> {
    client.blocks().subscribe_finalized().await.map_err(|e| {
        tracing::error!(error = %e, "failed to subscribe to finalized blocks");
        LedgerError::Unavailable
    })
}
