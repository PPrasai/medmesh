//! Substrate adapter (submit/validate/sync) implementing `LedgerPort` (M7 T2). Talks to the
//! `pallet-medmesh-ledger` consortium ledger (`app/ledger-node/`, M7 T1) over subxt's dynamic
//! API -- deliberately not codegen'd against a fixed metadata snapshot, since the pallet is
//! this project's own, not a stable published chain. Never touches SQLite directly -- persists
//! its sync cursor via `LedgerSyncPort` (T3), wired in `medmesh-node`.
//!
//! **Reference-implementation simplification:** every event carries its own embedded Ed25519
//! signature verified against the claimed org's registered key (ADR-0011) -- that is the real
//! authorization. The extrinsic's outer signed origin only pays transaction fees and is
//! unrelated to event authorship; this adapter uses the well-known `//Alice` dev account as a
//! shared fee-payer for every org, which is appropriate for this reference implementation's
//! permissioned `--dev`-style consortium chain but would need a real per-org (or relayer)
//! fee-payment account in a production deployment.

mod discovery;
mod membership;
mod sync;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use ed25519_dalek::{Signer, SigningKey};
use medmesh_core::{OnLedgerEventPayload, OperationId, OrganizationId, PatientMergedPayload};
use medmesh_ports::{LedgerError, LedgerPort};
use parity_scale_codec::Encode;
use subxt::dynamic::Value;
use subxt::{OnlineClient, SubstrateConfig};
use subxt_signer::sr25519::dev;
use tokio::sync::RwLock;

pub use sync::{subscribe_finalized_blocks, LedgerBlockEvent};

/// How often `connect_in_background`'s reconnect loop retries a disconnected chain (UC-9).
const RECONNECT_INTERVAL: Duration = Duration::from_secs(5);

/// Bridges `medmesh-core`'s UUID newtypes to the pallet's raw-byte `MedMeshId` ([u8; 16]).
fn id16(uuid: uuid::Uuid) -> [u8; 16] {
    *uuid.as_bytes()
}

/// Decodes a lowercase hex string (this codebase's convention, e.g.
/// `medmesh-transport::lifecycle::to_hex`) into a fixed-size byte array.
fn decode_hex_fixed<const N: usize>(s: &str) -> Result<[u8; N], LedgerError> {
    if s.len() != N * 2 {
        return Err(LedgerError::Rejected(format!(
            "expected a {}-character hex string, got {}",
            N * 2,
            s.len()
        )));
    }
    let mut out = [0u8; N];
    for i in 0..N {
        out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16)
            .map_err(|_| LedgerError::Rejected("invalid hex signature".to_string()))?;
    }
    Ok(out)
}

pub struct SubstrateLedger {
    url: String,
    client: RwLock<Option<OnlineClient<SubstrateConfig>>>,
    /// This node's org Ed25519 keypair (ADR-0011) -- signs the embedded event content, never
    /// the extrinsic's outer origin.
    org_signing_key: SigningKey,
}

impl SubstrateLedger {
    /// Connects to a running `pallet-medmesh-ledger` node's WS RPC endpoint (e.g.
    /// `ws://localhost:9944`) right now -- fails if it isn't reachable yet. For a node's
    /// composition root, prefer `connect_in_background` (UC-9: startup must not block on the
    /// consortium chain being up).
    pub async fn connect(url: &str, org_signing_key: SigningKey) -> Result<Self, LedgerError> {
        // `from_insecure_url` (not `from_url`): plain `ws://` to a non-localhost host (a Docker
        // service name, a private-network validator) is a legitimate deployment shape this
        // project never restricted to TLS -- `from_url`'s "insecure URL" rejection is subxt's
        // own opinionated default, not a MedMesh security requirement (`07_security.md` has no
        // such rule; `MEDMESH_TLS_CERT_PATH` covers the admin API, not ledger RPC). Still accepts
        // `wss://` for an operator who wants it.
        let client = OnlineClient::<SubstrateConfig>::from_insecure_url(url)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, url, "failed to connect to the consortium ledger");
                LedgerError::Unavailable
            })?;
        Ok(Self {
            url: url.to_string(),
            client: RwLock::new(Some(client)),
            org_signing_key,
        })
    }

    /// Never fails: if `url` isn't reachable yet (or drops later), this starts/goes
    /// disconnected (`is_available() == false`, every write returns `LedgerError::Unavailable`)
    /// and a background task keeps retrying every `RECONNECT_INTERVAL` until it reconnects.
    /// Callers already gate ledger *writes* on `is_available()`
    /// (`medmesh_application::submit_or_queue`, UC-9), so a node must be able to finish booting
    /// and keep serving local reads even when the consortium chain is down.
    pub fn connect_in_background(url: String, org_signing_key: SigningKey) -> Arc<Self> {
        let ledger = Arc::new(Self {
            url,
            client: RwLock::new(None),
            org_signing_key,
        });
        tokio::spawn(reconnect_loop(ledger.clone()));
        ledger
    }

    /// The current live client, if connected. `Unavailable` (never a panic/hang) when the
    /// chain is down -- every `LedgerPort` method routes through this.
    async fn client_handle(&self) -> Result<OnlineClient<SubstrateConfig>, LedgerError> {
        self.client
            .read()
            .await
            .clone()
            .ok_or(LedgerError::Unavailable)
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.org_signing_key.sign(message).to_bytes()
    }
}

async fn reconnect_loop(ledger: Arc<SubstrateLedger>) {
    loop {
        let disconnected = ledger.client.read().await.is_none();
        if disconnected {
            match OnlineClient::<SubstrateConfig>::from_insecure_url(&ledger.url).await {
                Ok(client) => {
                    tracing::info!(url = %ledger.url, "connected to the consortium ledger");
                    *ledger.client.write().await = Some(client);
                }
                Err(e) => {
                    tracing::error!(error = %e, url = %ledger.url, "consortium ledger unreachable, will retry");
                }
            }
        }
        tokio::time::sleep(RECONNECT_INTERVAL).await;
    }
}

#[async_trait]
impl LedgerPort for SubstrateLedger {
    async fn submit(&self, event: OnLedgerEventPayload) -> Result<(), LedgerError> {
        let tx = match &event {
            OnLedgerEventPayload::StudyRegistered {
                base,
                federation_patient_id,
            } => {
                let op = id16(base.operation_id.as_uuid());
                let study = id16(base.federation_study_id.as_uuid());
                let custodian = id16(base.writer_org_id.as_uuid());
                let patient = id16(federation_patient_id.as_uuid());
                let message = (b"StudyRegistered", op, study, custodian, patient).encode();
                let sig = self.sign(&message);
                subxt::dynamic::tx(
                    "MedMeshLedger",
                    "register_study",
                    vec![
                        Value::from_bytes(op),
                        Value::from_bytes(study),
                        Value::from_bytes(custodian),
                        Value::from_bytes(patient),
                        Value::from_bytes(sig),
                    ],
                )
            }
            OnLedgerEventPayload::TransferRequested {
                base,
                consumer_org_id,
            } => {
                let op = id16(base.operation_id.as_uuid());
                let study = id16(base.federation_study_id.as_uuid());
                let consumer = id16(consumer_org_id.as_uuid());
                let message = (b"TransferRequested", op, study, consumer).encode();
                let sig = self.sign(&message);
                subxt::dynamic::tx(
                    "MedMeshLedger",
                    "request_transfer",
                    vec![
                        Value::from_bytes(op),
                        Value::from_bytes(study),
                        Value::from_bytes(consumer),
                        Value::from_bytes(sig),
                    ],
                )
            }
            OnLedgerEventPayload::AccessGranted {
                base,
                consumer_org_id,
                in_response_to,
                emergency,
                reason_for_access_hash,
            } => {
                let op = id16(base.operation_id.as_uuid());
                let study = id16(base.federation_study_id.as_uuid());
                let consumer = id16(consumer_org_id.as_uuid());
                let in_response_to_id = in_response_to.map(|o| id16(o.as_uuid()));
                let reason_hash: Option<[u8; 32]> = reason_for_access_hash
                    .as_deref()
                    .map(decode_hex_fixed::<32>)
                    .transpose()?;
                let message = (
                    b"AccessGranted",
                    op,
                    study,
                    consumer,
                    in_response_to_id,
                    emergency,
                    reason_hash,
                )
                    .encode();
                let sig = self.sign(&message);
                let in_response_to_value = match in_response_to_id {
                    Some(bytes) => Value::unnamed_variant("Some", vec![Value::from_bytes(bytes)]),
                    None => Value::unnamed_variant("None", vec![]),
                };
                let reason_hash_value = match reason_hash {
                    Some(bytes) => Value::unnamed_variant("Some", vec![Value::from_bytes(bytes)]),
                    None => Value::unnamed_variant("None", vec![]),
                };
                subxt::dynamic::tx(
                    "MedMeshLedger",
                    "grant_access",
                    vec![
                        Value::from_bytes(op),
                        Value::from_bytes(study),
                        Value::from_bytes(consumer),
                        in_response_to_value,
                        Value::bool(*emergency),
                        reason_hash_value,
                        Value::from_bytes(sig),
                    ],
                )
            }
            OnLedgerEventPayload::TransferCompleted {
                base,
                grant_operation_id,
                transfer_integrity_hash,
                consumer_receipt_signature,
                ..
            } => {
                let op = id16(base.operation_id.as_uuid());
                let study = id16(base.federation_study_id.as_uuid());
                let grant_op = id16(grant_operation_id.as_uuid());
                let hash: [u8; 32] = decode_hex_fixed(transfer_integrity_hash)?;
                let message = (b"TransferCompleted", op, study, grant_op, hash).encode();
                let writer_sig = self.sign(&message);
                let consumer_sig: [u8; 64] = decode_hex_fixed(consumer_receipt_signature)?;
                subxt::dynamic::tx(
                    "MedMeshLedger",
                    "complete_transfer",
                    vec![
                        Value::from_bytes(op),
                        Value::from_bytes(study),
                        Value::from_bytes(grant_op),
                        Value::from_bytes(hash),
                        Value::from_bytes(writer_sig),
                        Value::from_bytes(consumer_sig),
                    ],
                )
            }
            OnLedgerEventPayload::AccessRevoked {
                base,
                grant_operation_id,
                ..
            } => {
                let op = id16(base.operation_id.as_uuid());
                let study = id16(base.federation_study_id.as_uuid());
                let grant_op = id16(grant_operation_id.as_uuid());
                let message = (b"AccessRevoked", op, study, grant_op).encode();
                let sig = self.sign(&message);
                subxt::dynamic::tx(
                    "MedMeshLedger",
                    "revoke_access",
                    vec![
                        Value::from_bytes(op),
                        Value::from_bytes(study),
                        Value::from_bytes(grant_op),
                        Value::from_bytes(sig),
                    ],
                )
            }
            OnLedgerEventPayload::DeletionAcknowledged {
                base,
                revocation_operation_id,
            } => {
                let op = id16(base.operation_id.as_uuid());
                let revocation_op = id16(revocation_operation_id.as_uuid());
                let message = (b"DeletionAcknowledged", op, revocation_op).encode();
                let sig = self.sign(&message);
                subxt::dynamic::tx(
                    "MedMeshLedger",
                    "acknowledge_deletion",
                    vec![
                        Value::from_bytes(op),
                        Value::from_bytes(revocation_op),
                        Value::from_bytes(sig),
                    ],
                )
            }
        };

        let client = self.client_handle().await?;
        submit_and_wait(&client, &tx).await
    }

    async fn submit_patient_merge(&self, event: PatientMergedPayload) -> Result<(), LedgerError> {
        let op = id16(event.operation_id.as_uuid());
        let writer = id16(event.writer_org_id.as_uuid());
        let counterparty = id16(event.counterparty_org_id.as_uuid());
        let alias = id16(event.alias_patient_id.as_uuid());
        let canonical = id16(event.canonical_patient_id.as_uuid());
        let message = (b"PatientMerged", op, alias, canonical).encode();
        // The writer's own signature is recomputed here (never trusted from the payload) --
        // same "never trust a passed-in value" discipline as `medmesh-transfer::session`'s
        // proposal hashing.
        let writer_sig = self.sign(&message);
        let counterparty_sig: [u8; 64] = decode_hex_fixed(&event.counterparty_signature)?;

        let tx = subxt::dynamic::tx(
            "MedMeshLedger",
            "merge_patients",
            vec![
                Value::from_bytes(op),
                Value::from_bytes(writer),
                Value::from_bytes(counterparty),
                Value::from_bytes(alias),
                Value::from_bytes(canonical),
                Value::from_bytes(writer_sig),
                Value::from_bytes(counterparty_sig),
            ],
        );
        let client = self.client_handle().await?;
        submit_and_wait(&client, &tx).await
    }

    async fn is_submitted(&self, operation_id: OperationId) -> bool {
        let op = id16(operation_id.as_uuid());
        let addr = subxt::dynamic::storage(
            "MedMeshLedger",
            "SeenOperationIds",
            vec![Value::from_bytes(op)],
        );
        let Ok(client) = self.client_handle().await else {
            return false;
        };
        let Ok(storage) = client.storage().at_latest().await else {
            return false;
        };
        matches!(storage.fetch(&addr).await, Ok(Some(_)))
    }

    /// A live check, not just "did we ever connect": actively probes the cached client and
    /// drops it (so `reconnect_loop` retries) the moment a call fails, rather than reporting
    /// stale liveness until some unrelated write happens to notice the chain is gone.
    async fn is_available(&self) -> bool {
        let Some(client) = self.client.read().await.clone() else {
            return false;
        };
        if client.blocks().at_latest().await.is_ok() {
            true
        } else {
            *self.client.write().await = None;
            false
        }
    }

    /// `MemberInfo` on-chain is SCALE-encoded as `public_key: [u8; 32]` followed by the
    /// `status` enum (`pallet lib.rs`'s field order) -- reading the raw encoded bytes directly
    /// avoids needing to also decode the status enum (`membership.rs`'s dynamic `to_value()`
    /// path) just to reach a field before it.
    async fn organization_public_key(
        &self,
        org: OrganizationId,
    ) -> Result<Option<Vec<u8>>, LedgerError> {
        let org_id = *org.as_uuid().as_bytes();
        let addr =
            subxt::dynamic::storage("MedMeshLedger", "Members", vec![Value::from_bytes(org_id)]);
        let client = self.client_handle().await?;
        let storage = client
            .storage()
            .at_latest()
            .await
            .map_err(|e| LedgerError::Rejected(e.to_string()))?;
        let Some(member_info) = storage
            .fetch(&addr)
            .await
            .map_err(|e| LedgerError::Rejected(e.to_string()))?
        else {
            return Ok(None);
        };

        let bytes = member_info.encoded();
        if bytes.len() < 32 {
            return Err(LedgerError::Rejected(
                "malformed MemberInfo: public_key truncated".to_string(),
            ));
        }
        Ok(Some(bytes[..32].to_vec()))
    }

    async fn find_studies_by_patient(
        &self,
        federation_patient_id: medmesh_core::FederationPatientId,
    ) -> Result<Vec<(medmesh_core::FederationStudyId, OrganizationId)>, LedgerError> {
        self.find_studies_by_patient_impl(federation_patient_id)
            .await
    }
}

async fn submit_and_wait(
    client: &OnlineClient<SubstrateConfig>,
    tx: &impl subxt::tx::Payload,
) -> Result<(), LedgerError> {
    let signer = dev::alice();
    let progress = client
        .tx()
        .sign_and_submit_then_watch_default(tx, &signer)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "failed to submit extrinsic to the consortium ledger");
            LedgerError::Unavailable
        })?;
    let events = progress.wait_for_finalized_success().await.map_err(|e| {
        tracing::error!(error = %e, "extrinsic rejected by the consortium ledger");
        LedgerError::Rejected(e.to_string())
    })?;
    let _ = events;
    Ok(())
}
