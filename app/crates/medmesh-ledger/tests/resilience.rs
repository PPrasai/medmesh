//! UC-9 acceptance (`01_use_cases.md`): "Local operations never blocked by federation outage."
//! `SubstrateLedger::connect_in_background` must never fail or hang just because the
//! consortium chain isn't reachable yet -- the node has to finish booting regardless. No real
//! chain needed here (unlike `substrate_integration.rs`): a refused TCP connection is enough
//! to prove the adapter degrades gracefully instead of blocking or panicking.

use std::time::Duration;

use ed25519_dalek::SigningKey;
use medmesh_core::{
    FederationPatientId, FederationStudyId, LedgerEventBase, OnLedgerEventPayload, OperationId,
    OrganizationId,
};
use medmesh_ledger::SubstrateLedger;
use medmesh_ports::{LedgerError, LedgerPort};

fn unreachable_url() -> String {
    // Port 1 is a reserved, never-listened-on port -- the connection attempt fails fast
    // (connection refused) instead of timing out slowly, keeping this test quick.
    "ws://127.0.0.1:1".to_string()
}

#[tokio::test]
async fn construction_never_blocks_and_reports_unavailable_until_reachable() {
    let signing_key = SigningKey::from_bytes(&rand::random::<[u8; 32]>());

    let ledger = tokio::time::timeout(
        Duration::from_secs(2),
        std::future::ready(SubstrateLedger::connect_in_background(
            unreachable_url(),
            signing_key,
        )),
    )
    .await
    .expect("connect_in_background must return immediately, never block on the chain being up");

    assert!(
        !ledger.is_available().await,
        "an unreachable chain must report unavailable, not panic or hang"
    );

    let event = OnLedgerEventPayload::StudyRegistered {
        base: LedgerEventBase {
            operation_id: OperationId::new_v4(),
            federation_study_id: FederationStudyId::new_v4(),
            writer_org_id: OrganizationId::new_v4(),
            timestamp: "2026-07-04T00:00:00+00:00".to_string(),
            protocol_version: "1.0.0".to_string(),
            writer_signature: String::new(),
        },
        federation_patient_id: FederationPatientId::new_v4(),
    };
    let result = ledger.submit(event).await;
    assert!(
        matches!(result, Err(LedgerError::Unavailable)),
        "a write against an unreachable chain must fail as Unavailable, not hang: {result:?}"
    );
}
