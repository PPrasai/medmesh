//! M7 T2 acceptance: integration test against a REAL running `pallet-medmesh-ledger` node
//! (the Docker image built in M7 T1). Gated on `MEDMESH_TEST_LEDGER_WS_URL` being set, matching
//! the existing `MEDMESH_TEST_ORTHANC_URL`/`MEDMESH_TEST_DICOMWEB_URL` convention (M5) for
//! tests that need a live external service.

use ed25519_dalek::{Signer, SigningKey};
use medmesh_core::{
    FederationPatientId, FederationStudyId, LedgerEventBase, OnLedgerEventPayload, OperationId,
    OrganizationId,
};
use medmesh_ledger::SubstrateLedger;
use medmesh_ports::{LedgerError, LedgerPort};
use parity_scale_codec::Encode;
use subxt::dynamic::Value;
use subxt::{OnlineClient, SubstrateConfig};
use subxt_signer::sr25519::dev;

fn ledger_url() -> Option<String> {
    std::env::var("MEDMESH_TEST_LEDGER_WS_URL").ok()
}

fn id16(u: uuid::Uuid) -> [u8; 16] {
    *u.as_bytes()
}

/// Test-only setup: registers `org_id`'s Ed25519 public key as an Active member via the
/// Root-only `set_member` call, wrapped in `Sudo.sudo` (matching how a real chain operator
/// would seed membership directly -- never through `medmesh-ledger`'s own adapter, ADR-0031).
async fn seed_member(
    client: &OnlineClient<SubstrateConfig>,
    org_id: uuid::Uuid,
    public_key: [u8; 32],
) {
    let alice = dev::alice();
    // RuntimeCall::MedMeshLedger(pallet_medmesh_ledger::Call::set_member { .. }) is a
    // variant-of-variant: the outer "MedMeshLedger" pallet variant wraps a single unnamed field
    // that is itself the "set_member" call variant, positional args (not a named struct field).
    let inner_call = Value::unnamed_variant(
        "MedMeshLedger",
        [Value::unnamed_variant(
            "set_member",
            [
                Value::from_bytes(id16(org_id)),
                Value::from_bytes(public_key),
            ],
        )],
    );
    let tx = subxt::dynamic::tx("Sudo", "sudo", vec![inner_call]);
    let progress = client
        .tx()
        .sign_and_submit_then_watch_default(&tx, &alice)
        .await
        .expect("submit sudo(set_member)");
    progress
        .wait_for_finalized_success()
        .await
        .expect("sudo(set_member) finalized");
}

fn base_event(
    operation_id: OperationId,
    federation_study_id: FederationStudyId,
    writer_org_id: OrganizationId,
) -> LedgerEventBase {
    LedgerEventBase {
        operation_id,
        federation_study_id,
        writer_org_id,
        timestamp: chrono::Utc::now().to_rfc3339(),
        protocol_version: "1.0.0".to_string(),
        writer_signature: String::new(), // recomputed by SubstrateLedger, never trusted here
    }
}

#[tokio::test]
async fn register_study_round_trips_against_a_real_ledger_node() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    let client = OnlineClient::<SubstrateConfig>::from_url(&url)
        .await
        .expect("connect to real ledger node");

    let custodian_org = OrganizationId::new_v4();
    let signing_key = SigningKey::from_bytes(&rand::random::<[u8; 32]>());
    seed_member(
        &client,
        custodian_org.as_uuid(),
        signing_key.verifying_key().to_bytes(),
    )
    .await;

    let ledger = SubstrateLedger::connect(&url, signing_key)
        .await
        .expect("connect adapter");

    let study_id = FederationStudyId::new_v4();
    let op_id = OperationId::new_v4();
    let patient_id = FederationPatientId::new_v4();

    let event = OnLedgerEventPayload::StudyRegistered {
        base: base_event(op_id, study_id, custodian_org),
        federation_patient_id: patient_id,
    };

    assert!(
        !ledger.is_submitted(op_id).await,
        "must not be submitted before we submit it"
    );
    ledger
        .submit(event.clone())
        .await
        .expect("first submission succeeds");
    assert!(
        ledger.is_submitted(op_id).await,
        "must be submitted after a successful submit"
    );

    // Duplicate operation_id is rejected, not silently re-applied (ADR-0004).
    let result = ledger.submit(event).await;
    assert!(
        matches!(result, Err(LedgerError::Rejected(_))),
        "duplicate must be rejected: {result:?}"
    );

    assert!(ledger.is_available().await);
}

#[tokio::test]
async fn full_request_first_lifecycle_against_a_real_ledger_node() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    let client = OnlineClient::<SubstrateConfig>::from_url(&url)
        .await
        .expect("connect to real ledger node");

    let custodian_org = OrganizationId::new_v4();
    let custodian_key = SigningKey::from_bytes(&rand::random::<[u8; 32]>());
    seed_member(
        &client,
        custodian_org.as_uuid(),
        custodian_key.verifying_key().to_bytes(),
    )
    .await;

    let consumer_org = OrganizationId::new_v4();
    let consumer_key = SigningKey::from_bytes(&rand::random::<[u8; 32]>());
    seed_member(
        &client,
        consumer_org.as_uuid(),
        consumer_key.verifying_key().to_bytes(),
    )
    .await;

    let custodian_ledger = SubstrateLedger::connect(&url, custodian_key.clone())
        .await
        .expect("custodian adapter");
    let consumer_ledger = SubstrateLedger::connect(&url, consumer_key.clone())
        .await
        .expect("consumer adapter");

    let study_id = FederationStudyId::new_v4();
    let patient_id = FederationPatientId::new_v4();
    let reg_op = OperationId::new_v4();
    custodian_ledger
        .submit(OnLedgerEventPayload::StudyRegistered {
            base: base_event(reg_op, study_id, custodian_org),
            federation_patient_id: patient_id,
        })
        .await
        .expect("register_study");

    let req_op = OperationId::new_v4();
    consumer_ledger
        .submit(OnLedgerEventPayload::TransferRequested {
            base: base_event(req_op, study_id, consumer_org),
            consumer_org_id: consumer_org,
        })
        .await
        .expect("request_transfer");

    let grant_op = OperationId::new_v4();
    custodian_ledger
        .submit(OnLedgerEventPayload::AccessGranted {
            base: base_event(grant_op, study_id, custodian_org),
            consumer_org_id: consumer_org,
            in_response_to: Some(req_op),
            emergency: false,
            reason_for_access_hash: None,
        })
        .await
        .expect("grant_access");

    // TransferCompleted needs the consumer's own signature over the same message the custodian
    // signs -- compute it exactly as the pallet expects (SCALE tuple, ADR-0011 dual-sign).
    let done_op = OperationId::new_v4();
    let hash = [9u8; 32];
    let message = (
        b"TransferCompleted",
        id16(done_op.as_uuid()),
        id16(study_id.as_uuid()),
        id16(grant_op.as_uuid()),
        hash,
    )
        .encode();
    let consumer_sig = consumer_key.sign(&message).to_bytes();

    custodian_ledger
        .submit(OnLedgerEventPayload::TransferCompleted {
            base: base_event(done_op, study_id, custodian_org),
            consumer_org_id: consumer_org,
            grant_operation_id: grant_op,
            transfer_integrity_hash: hex_encode(&hash),
            consumer_receipt_signature: hex_encode(&consumer_sig),
        })
        .await
        .expect("complete_transfer");

    assert!(custodian_ledger.is_submitted(done_op).await);
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
