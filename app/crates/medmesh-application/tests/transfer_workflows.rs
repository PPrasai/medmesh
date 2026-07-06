//! M8 T1 UC-2/UC-3 (e) acceptance: the two inbound-dispatch handlers that don't need a live
//! transfer engine -- `RequestTransfer` (records an INBOUND access_requests row) and
//! `TransferReceipt` (verifies the Consumer's org-key signature before committing
//! `TransferCompleted`, moving the custodian view GRANTED -> ACTIVE; a tampered/wrong-key
//! signature must be rejected and never reach the ledger).

use medmesh_application::{
    handle_request_transfer_notification, handle_transfer_receipt, TransferWorkflowError,
};
use medmesh_core::{
    CustodianAccessState, FederationStudyId, OperationId, OrganizationId, TransferDirection,
};
use medmesh_ports::mocks::{MockLedger, MockOutbox};
use medmesh_ports::AccessRequestStorePort;
use medmesh_protocol::sign_ed25519;
use medmesh_storage::{init_db, SqliteAccessRequestStore};
use parity_scale_codec::Encode;

fn temp_db_path(name: &str) -> std::path::PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "medmesh_app_test_{name}_{}_{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    path
}

async fn seed_org(pool: &sqlx::SqlitePool, org: OrganizationId) {
    sqlx::query(
        "INSERT INTO organizations (organization_id, name, public_key, trust_status, ledger_height, created_at)
         VALUES (?, 'seed-org', 'aa', 'TRUSTED', 0, ?)",
    )
    .bind(org.as_uuid().to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .expect("seed org");
}

#[tokio::test]
async fn request_transfer_notification_records_an_inbound_access_request() {
    let path = temp_db_path("request_transfer_notification");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteAccessRequestStore::new(pool.clone());

    let consumer_org = OrganizationId::new_v4();
    seed_org(&pool, consumer_org).await;
    let study_id = FederationStudyId::new_v4();
    let request_id = OperationId::new_v4();
    let payload = (
        study_id,
        consumer_org,
        false,
        None::<String>,
        None::<medmesh_core::PatientMatchingPayload>,
    )
        .encode();

    let returned = handle_request_transfer_notification(&store, request_id, &payload)
        .await
        .expect("handler succeeds");
    assert!(!returned.emergency);

    let row = store
        .get(request_id)
        .await
        .unwrap()
        .expect("row was created");
    assert_eq!(row.direction, TransferDirection::Inbound);
    assert_eq!(row.federation_study_id, Some(study_id));
    assert_eq!(row.counterparty_org_id, consumer_org);
    assert_eq!(row.status, medmesh_core::AccessRequestStatus::Pending);
    assert!(!row.emergency);

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn request_transfer_notification_carries_emergency_and_reason_through() {
    let path = temp_db_path("request_transfer_emergency");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteAccessRequestStore::new(pool.clone());

    let consumer_org = OrganizationId::new_v4();
    seed_org(&pool, consumer_org).await;
    let study_id = FederationStudyId::new_v4();
    let request_id = OperationId::new_v4();
    let payload = (
        study_id,
        consumer_org,
        true,
        Some("trauma, unresponsive patient".to_string()),
        None::<medmesh_core::PatientMatchingPayload>,
    )
        .encode();

    let returned = handle_request_transfer_notification(&store, request_id, &payload)
        .await
        .expect("handler succeeds");
    assert!(returned.emergency);
    assert_eq!(
        returned.reason_for_access.as_deref(),
        Some("trauma, unresponsive patient")
    );

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn request_transfer_notification_rejects_a_malformed_payload() {
    let path = temp_db_path("request_transfer_malformed");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let store = SqliteAccessRequestStore::new(pool.clone());

    let result =
        handle_request_transfer_notification(&store, OperationId::new_v4(), b"not scale bytes")
            .await;
    assert!(matches!(result, Err(TransferWorkflowError::Decode(_))));

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}

fn sample_receipt(
    federation_study_id: FederationStudyId,
    grant_operation_id: OperationId,
    consumer_org_id: OrganizationId,
    secret: &[u8; 32],
) -> medmesh_protocol::TransferReceipt {
    let mut receipt = medmesh_protocol::TransferReceipt {
        operation_id: OperationId::new_v4(),
        federation_study_id,
        grant_operation_id,
        verified_integrity_hash: "a".repeat(64),
        consumer_org_id,
        consumer_receipt_signature: String::new(),
    };
    let signature = sign_ed25519(secret, &receipt.signable_bytes().unwrap()).unwrap();
    receipt.consumer_receipt_signature = signature.iter().map(|b| format!("{b:02x}")).collect();
    receipt
}

#[tokio::test]
async fn transfer_receipt_with_a_valid_signature_commits_transfer_completed() {
    let ledger = MockLedger::new();
    let outbox = MockOutbox::new();
    let secret = [21u8; 32];
    let public_key = ed25519_dalek::SigningKey::from_bytes(&secret)
        .verifying_key()
        .to_bytes();

    let study_id = FederationStudyId::new_v4();
    let grant_id = OperationId::new_v4();
    let consumer_org = OrganizationId::new_v4();
    let custodian_org = OrganizationId::new_v4();
    let receipt = sample_receipt(study_id, grant_id, consumer_org, &secret);

    let (next_state, _) = handle_transfer_receipt(
        &ledger,
        &outbox,
        CustodianAccessState::Granted,
        custodian_org,
        &public_key,
        &receipt,
    )
    .await
    .expect("valid receipt commits");

    assert_eq!(next_state, CustodianAccessState::Active);
    match &ledger.submitted_events()[0] {
        medmesh_core::OnLedgerEventPayload::TransferCompleted {
            base,
            consumer_org_id,
            grant_operation_id,
            ..
        } => {
            assert_eq!(base.writer_org_id, custodian_org);
            assert_eq!(*consumer_org_id, consumer_org);
            assert_eq!(*grant_operation_id, grant_id);
            // ADR-0050: the committed operation_id must be exactly the one the Consumer's
            // signature covers, not an independently-generated one.
            assert_eq!(base.operation_id, receipt.operation_id);
        }
        other => panic!("expected TransferCompleted, got {other:?}"),
    }
}

#[tokio::test]
async fn transfer_receipt_with_a_wrong_key_signature_is_rejected_and_never_reaches_the_ledger() {
    let ledger = MockLedger::new();
    let outbox = MockOutbox::new();
    let real_secret = [21u8; 32];
    let wrong_public_key = ed25519_dalek::SigningKey::from_bytes(&[99u8; 32])
        .verifying_key()
        .to_bytes();

    let receipt = sample_receipt(
        FederationStudyId::new_v4(),
        OperationId::new_v4(),
        OrganizationId::new_v4(),
        &real_secret,
    );

    let result = handle_transfer_receipt(
        &ledger,
        &outbox,
        CustodianAccessState::Granted,
        OrganizationId::new_v4(),
        &wrong_public_key,
        &receipt,
    )
    .await;

    assert!(matches!(
        result,
        Err(TransferWorkflowError::InvalidReceiptSignature)
    ));
    assert!(ledger.submitted_events().is_empty());
}

#[tokio::test]
async fn transfer_receipt_from_the_wrong_prior_state_is_rejected() {
    let ledger = MockLedger::new();
    let outbox = MockOutbox::new();
    let secret = [21u8; 32];
    let public_key = ed25519_dalek::SigningKey::from_bytes(&secret)
        .verifying_key()
        .to_bytes();
    let receipt = sample_receipt(
        FederationStudyId::new_v4(),
        OperationId::new_v4(),
        OrganizationId::new_v4(),
        &secret,
    );

    // NOT_SHARED has no active grant to complete a transfer for.
    let result = handle_transfer_receipt(
        &ledger,
        &outbox,
        CustodianAccessState::NotShared,
        OrganizationId::new_v4(),
        &public_key,
        &receipt,
    )
    .await;

    assert!(matches!(result, Err(TransferWorkflowError::Workflow(_))));
    assert!(ledger.submitted_events().is_empty());
}
