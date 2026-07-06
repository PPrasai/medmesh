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
use subxt::ext::scale_value::{Composite, Primitive, ValueDef};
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

/// UC-16 (ADR-0026/ADR-0057): two different orgs each register a study under the same FPID
/// (the actor scenario UC-16 itself describes -- "the same patient" independently federated by
/// two custodians); `find_studies_by_patient` must return both, and an unrelated FPID must
/// return neither -- proves the client-side `Studies` storage-map scan works against a real
/// chain, not just the mock.
#[tokio::test]
async fn find_studies_by_patient_returns_every_custodian_for_a_shared_fpid() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    let client = OnlineClient::<SubstrateConfig>::from_url(&url)
        .await
        .expect("connect to real ledger node");

    let org_a = OrganizationId::new_v4();
    let key_a = SigningKey::from_bytes(&rand::random::<[u8; 32]>());
    seed_member(&client, org_a.as_uuid(), key_a.verifying_key().to_bytes()).await;
    let org_b = OrganizationId::new_v4();
    let key_b = SigningKey::from_bytes(&rand::random::<[u8; 32]>());
    seed_member(&client, org_b.as_uuid(), key_b.verifying_key().to_bytes()).await;

    let ledger_a = SubstrateLedger::connect(&url, key_a)
        .await
        .expect("ledger_a connects");
    let ledger_b = SubstrateLedger::connect(&url, key_b)
        .await
        .expect("ledger_b connects");

    let shared_patient_id = FederationPatientId::new_v4();
    let study_a = FederationStudyId::new_v4();
    let study_b = FederationStudyId::new_v4();

    ledger_a
        .submit(OnLedgerEventPayload::StudyRegistered {
            base: base_event(OperationId::new_v4(), study_a, org_a),
            federation_patient_id: shared_patient_id,
        })
        .await
        .expect("org_a registers under the shared FPID");
    ledger_b
        .submit(OnLedgerEventPayload::StudyRegistered {
            base: base_event(OperationId::new_v4(), study_b, org_b),
            federation_patient_id: shared_patient_id,
        })
        .await
        .expect("org_b registers under the shared FPID");

    let found = ledger_a
        .find_studies_by_patient(shared_patient_id)
        .await
        .expect("find_studies_by_patient succeeds");
    assert!(
        found.contains(&(study_a, org_a)),
        "expected org_a's study in {found:?}"
    );
    assert!(
        found.contains(&(study_b, org_b)),
        "expected org_b's study in {found:?}"
    );

    let unrelated = ledger_a
        .find_studies_by_patient(FederationPatientId::new_v4())
        .await
        .expect("find_studies_by_patient succeeds for an unrelated FPID");
    assert!(
        !unrelated
            .iter()
            .any(|(s, _)| *s == study_a || *s == study_b),
        "an unrelated FPID must not return either study: {unrelated:?}"
    );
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

/// ADR-0052: proves `emergency`/`reason_for_access_hash` actually reach the chain -- before
/// this fix, `SubstrateLedger::submit`'s `AccessGranted` arm silently dropped both fields, so
/// no on-ledger event ever showed emergency=true even though the Rust type carried it.
#[tokio::test]
async fn emergency_grant_reaches_the_chain_with_the_flag_set() {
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
    seed_member(
        &client,
        consumer_org.as_uuid(),
        SigningKey::from_bytes(&rand::random::<[u8; 32]>())
            .verifying_key()
            .to_bytes(),
    )
    .await;

    let custodian_ledger = SubstrateLedger::connect(&url, custodian_key.clone())
        .await
        .expect("custodian adapter");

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

    let grant_op = OperationId::new_v4();
    let reason_hash = hex_encode(&[3u8; 32]);
    custodian_ledger
        .submit(OnLedgerEventPayload::AccessGranted {
            base: base_event(grant_op, study_id, custodian_org),
            consumer_org_id: consumer_org,
            in_response_to: None,
            emergency: true,
            reason_for_access_hash: Some(reason_hash),
        })
        .await
        .expect("grant_access");

    // Poll for the finalized block and decode its events -- proves the flag actually landed
    // on-chain, not just that submit() didn't error.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    let emergency_field = loop {
        let block_hash = custodian_ledger
            .finalized_block_hash()
            .await
            .expect("finalized_block_hash");
        let decoded = custodian_ledger
            .medmesh_events_in_block(&block_hash)
            .await
            .expect("medmesh_events_in_block");
        if let Some(event) = decoded.iter().find(|e| e.variant_name == "AccessGranted") {
            let Composite::Named(fields) = &event.fields else {
                panic!(
                    "expected AccessGranted's fields to be named, got: {:?}",
                    event.fields
                );
            };
            if let Some((_, value)) = fields.iter().find(|(name, _)| name == "emergency") {
                break value.value.clone();
            }
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("timed out waiting for a finalized AccessGranted event");
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    };
    assert!(
        matches!(emergency_field, ValueDef::Primitive(Primitive::Bool(true))),
        "expected AccessGranted.emergency == true on-chain, got: {emergency_field:?}"
    );
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// M7 T3 acceptance: proves the sync half (fetch + decode real chain events), not just submit.
/// Submits directly (bypassing `SubstrateLedger::submit`, which doesn't surface a block hash
/// through the `LedgerPort` trait) so the test can capture exactly which block the event landed
/// in via `ExtrinsicEvents::block_hash`, then proves `medmesh_events_in_block` decodes it.
#[tokio::test]
async fn finalized_block_events_are_fetchable_and_decodable() {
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

    let ledger = SubstrateLedger::connect(&url, signing_key.clone())
        .await
        .expect("connect adapter");

    let study_id = FederationStudyId::new_v4();
    let op_id = OperationId::new_v4();
    let patient_id = FederationPatientId::new_v4();
    let op = id16(op_id.as_uuid());
    let study = id16(study_id.as_uuid());
    let custodian = id16(custodian_org.as_uuid());
    let patient = id16(patient_id.as_uuid());
    let message = (b"StudyRegistered", op, study, custodian, patient).encode();
    let sig = signing_key.sign(&message).to_bytes();

    let tx = subxt::dynamic::tx(
        "MedMeshLedger",
        "register_study",
        vec![
            Value::from_bytes(op),
            Value::from_bytes(study),
            Value::from_bytes(custodian),
            Value::from_bytes(patient),
            Value::from_bytes(sig),
        ],
    );
    let alice = dev::alice();
    let progress = client
        .tx()
        .sign_and_submit_then_watch_default(&tx, &alice)
        .await
        .expect("submit register_study");
    let in_block = progress.wait_for_finalized().await.expect("finalized");
    let block_hash = format!("0x{}", hex_encode(in_block.block_hash().as_ref()));
    in_block
        .wait_for_success()
        .await
        .expect("register_study succeeded");

    let decoded = ledger
        .medmesh_events_in_block(&block_hash)
        .await
        .expect("medmesh_events_in_block");
    assert!(
        decoded.iter().any(|e| e.variant_name == "StudyRegistered"),
        "expected a decoded StudyRegistered event in block {block_hash}, got: {decoded:?}"
    );

    // Also prove finalized_block_hash() itself returns a well-formed value.
    let latest = ledger
        .finalized_block_hash()
        .await
        .expect("finalized_block_hash");
    assert!(latest.starts_with("0x"));
    assert_eq!(latest.len(), 66, "0x + 64 hex chars for a 32-byte hash");
}

/// Test-only setup: suspends `org_id` via the Root-only `set_member_status` call, wrapped in
/// `Sudo.sudo` -- same nested-call shape as `seed_member`.
async fn suspend_member(client: &OnlineClient<SubstrateConfig>, org_id: uuid::Uuid) {
    let alice = dev::alice();
    let inner_call = Value::unnamed_variant(
        "MedMeshLedger",
        [Value::unnamed_variant(
            "set_member_status",
            [
                Value::from_bytes(id16(org_id)),
                Value::unnamed_variant("Suspended", []),
            ],
        )],
    );
    let tx = subxt::dynamic::tx("Sudo", "sudo", vec![inner_call]);
    let progress = client
        .tx()
        .sign_and_submit_then_watch_default(&tx, &alice)
        .await
        .expect("submit sudo(set_member_status)");
    progress
        .wait_for_finalized_success()
        .await
        .expect("sudo(set_member_status) finalized");
}

/// M7 T4 acceptance: `MembershipPort::is_active_member` reflects real on-chain membership state,
/// including a suspension applied directly on-chain (never through `SubstrateLedger`'s own API,
/// per ADR-0031 -- this test's `suspend_member` mirrors direct chain/governance access).
#[tokio::test]
async fn membership_reflects_real_chain_state_including_suspension() {
    let Some(url) = ledger_url() else {
        eprintln!("skipping: MEDMESH_TEST_LEDGER_WS_URL not set");
        return;
    };

    let client = OnlineClient::<SubstrateConfig>::from_url(&url)
        .await
        .expect("connect to real ledger node");

    let org = OrganizationId::new_v4();
    let unknown_org = OrganizationId::new_v4();
    let signing_key = SigningKey::from_bytes(&rand::random::<[u8; 32]>());

    let ledger = SubstrateLedger::connect(&url, signing_key.clone())
        .await
        .expect("connect adapter");

    // An org with no on-chain membership row at all is not active.
    assert!(!medmesh_ports::MembershipPort::is_active_member(&ledger, unknown_org).await);

    seed_member(
        &client,
        org.as_uuid(),
        signing_key.verifying_key().to_bytes(),
    )
    .await;
    assert!(
        medmesh_ports::MembershipPort::is_active_member(&ledger, org).await,
        "freshly-seeded member must be active"
    );

    suspend_member(&client, org.as_uuid()).await;
    assert!(
        !medmesh_ports::MembershipPort::is_active_member(&ledger, org).await,
        "a suspended member must no longer read as active"
    );
}
