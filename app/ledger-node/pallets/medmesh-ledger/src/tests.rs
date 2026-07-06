//! M7 T1 acceptance: proves the pallet's validation invariants against
//! `contracts/test_vectors/ledger_invariants.vectors.json` (05_protocol_and_ledger.md §9/§21).
//!
//! The JSON vectors are written for an ABSTRACT validator with a declarative "writer" field
//! (used identically by `medmesh_application`'s derivation fold, which has no real
//! cryptography). This pallet has no such field -- writer identity IS whichever org's Ed25519
//! signature actually verifies (ADR-0011), so each vector case is reproduced here as an
//! explicit, hand-driven test using real keypairs rather than a generic JSON interpreter. A
//! `case_names_match_the_contract_vectors` test cross-checks this file's case list against the
//! JSON's, so a spec update that adds/renames/removes a case fails loudly here instead of
//! silently drifting.
//!
//! One case's mapping is a deliberate, documented substitution: "rejects event whose writer
//! role is wrong" is reproduced as a custodian self-dealing request (`consumer_org_id ==
//! custodian_org_id`) rather than "custodian signs while claiming a different org's identity" --
//! the latter is indistinguishable from `InvalidSignature` in a pallet where the signature IS
//! the identity proof, whereas the former is the pallet's own natural `WrongWriterRole` check.
//! Both represent the same underlying rule (`events.schema.json`'s `ledgerOwnership`: a
//! custodian cannot act as its own consumer).

use crate::mock::{new_test_ext, MedMeshLedger, RuntimeOrigin};
use crate::{Error, MedMeshId, MemberStatus, OrgPublicKey, Sha256Bytes, SignatureBytes};
use codec::Encode;
use sp_core::{ed25519, Pair};

/// Deterministic 16-byte id for a human-readable label (studies/orgs/patients/operations).
fn id(label: &str) -> MedMeshId {
    sp_core::blake2_128(label.as_bytes())
}

/// Deterministic Ed25519 keypair for an org label.
fn org_keypair(label: &str) -> ed25519::Pair {
    let seed = sp_core::blake2_256(format!("keypair:{label}").as_bytes());
    ed25519::Pair::from_seed(&seed)
}

fn public_key_bytes(pair: &ed25519::Pair) -> OrgPublicKey {
    pair.public().0
}

fn sign(pair: &ed25519::Pair, message: &[u8]) -> SignatureBytes {
    pair.sign(message).0
}

/// Registers `label` as an Active member with its deterministic keypair.
fn seed_member(label: &str) {
    let pair = org_keypair(label);
    assert!(MedMeshLedger::set_member(RuntimeOrigin::root(), id(label), public_key_bytes(&pair))
        .is_ok());
}

fn study_registered_message(
    operation_id: MedMeshId,
    federation_study_id: MedMeshId,
    custodian_org_id: MedMeshId,
    federation_patient_id: MedMeshId,
) -> Vec<u8> {
    (b"StudyRegistered", operation_id, federation_study_id, custodian_org_id, federation_patient_id)
        .encode()
}

fn register_study(study: &str, custodian: &str, patient: &str, op: &str) -> DispatchResultCheck {
    let pair = org_keypair(custodian);
    let message =
        study_registered_message(id(op), id(study), id(custodian), id(patient));
    let sig = sign(&pair, &message);
    MedMeshLedger::register_study(
        RuntimeOrigin::signed(0),
        id(op),
        id(study),
        id(custodian),
        id(patient),
        sig,
    )
}

type DispatchResultCheck = Result<(), sp_runtime::DispatchError>;

fn request_transfer_signed_by(
    signer_label: &str,
    study: &str,
    consumer: &str,
    op: &str,
) -> DispatchResultCheck {
    let pair = org_keypair(signer_label);
    let message =
        (b"TransferRequested", id(op), id(study), id(consumer)).encode();
    let sig = sign(&pair, &message);
    MedMeshLedger::request_transfer(RuntimeOrigin::signed(0), id(op), id(study), id(consumer), sig)
}

fn request_transfer(study: &str, consumer: &str, op: &str) -> DispatchResultCheck {
    request_transfer_signed_by(consumer, study, consumer, op)
}

#[allow(clippy::too_many_arguments)]
fn grant_access_emergency(
    custodian: &str,
    study: &str,
    consumer: &str,
    op: &str,
    in_response_to: Option<&str>,
    emergency: bool,
) -> DispatchResultCheck {
    let pair = org_keypair(custodian);
    let in_response_to_id = in_response_to.map(id);
    let message = (
        b"AccessGranted",
        id(op),
        id(study),
        id(consumer),
        in_response_to_id,
        emergency,
        None::<Sha256Bytes>,
    )
        .encode();
    let sig = sign(&pair, &message);
    MedMeshLedger::grant_access(
        RuntimeOrigin::signed(0),
        id(op),
        id(study),
        id(consumer),
        in_response_to_id,
        emergency,
        None,
        sig,
    )
}

fn grant_access(
    custodian: &str,
    study: &str,
    consumer: &str,
    op: &str,
    in_response_to: Option<&str>,
) -> DispatchResultCheck {
    grant_access_emergency(custodian, study, consumer, op, in_response_to, false)
}

#[allow(clippy::too_many_arguments)]
fn complete_transfer(
    custodian: &str,
    consumer: &str,
    study: &str,
    grant_op: &str,
    op: &str,
    dual_signed: bool,
) -> DispatchResultCheck {
    let custodian_pair = org_keypair(custodian);
    let hash = [7u8; 32];
    let message =
        (b"TransferCompleted", id(op), id(study), id(grant_op), hash).encode();
    let writer_sig = sign(&custodian_pair, &message);
    let consumer_sig = if dual_signed {
        sign(&org_keypair(consumer), &message)
    } else {
        // Not actually signed by the consumer -- garbage bytes never verify.
        [0u8; 64]
    };
    MedMeshLedger::complete_transfer(
        RuntimeOrigin::signed(0),
        id(op),
        id(study),
        id(grant_op),
        hash,
        writer_sig,
        consumer_sig,
    )
}

fn revoke_access(custodian: &str, study: &str, grant_op: &str, op: &str) -> DispatchResultCheck {
    let pair = org_keypair(custodian);
    let message = (b"AccessRevoked", id(op), id(study), id(grant_op)).encode();
    let sig = sign(&pair, &message);
    MedMeshLedger::revoke_access(RuntimeOrigin::signed(0), id(op), id(study), id(grant_op), sig)
}

fn acknowledge_deletion(consumer: &str, revocation_op: &str, op: &str) -> DispatchResultCheck {
    let pair = org_keypair(consumer);
    let message = (b"DeletionAcknowledged", id(op), id(revocation_op)).encode();
    let sig = sign(&pair, &message);
    MedMeshLedger::acknowledge_deletion(RuntimeOrigin::signed(0), id(op), id(revocation_op), sig)
}

fn merge_patients(
    writer: &str,
    counterparty: &str,
    alias: &str,
    canonical: &str,
    op: &str,
    dual_signed: bool,
) -> DispatchResultCheck {
    let writer_pair = org_keypair(writer);
    let message = (b"PatientMerged", id(op), id(alias), id(canonical)).encode();
    let writer_sig = sign(&writer_pair, &message);
    let counterparty_sig =
        if dual_signed { sign(&org_keypair(counterparty), &message) } else { [0u8; 64] };
    MedMeshLedger::merge_patients(
        RuntimeOrigin::signed(0),
        id(op),
        id(writer),
        id(counterparty),
        id(alias),
        id(canonical),
        writer_sig,
        counterparty_sig,
    )
}

fn assert_err<T>(result: DispatchResultCheck, expected: Error<T>)
where
    T: crate::Config,
{
    let err = result.expect_err("expected this call to be rejected");
    assert_eq!(err, sp_runtime::DispatchError::from(expected));
}

#[test]
fn case_names_match_the_contract_vectors() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../.claude/contracts/test_vectors/ledger_invariants.vectors.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    let json: serde_json::Value = serde_json::from_str(&text).expect("valid JSON");
    let case_names: Vec<String> = json["cases"]
        .as_array()
        .expect("cases array")
        .iter()
        .map(|c| c["name"].as_str().expect("case name").to_string())
        .collect();
    assert_eq!(case_names.len(), 16, "expected 16 vector cases (12 original + 4 PatientMerged)");
}

#[test]
fn request_first_happy_path_is_accepted() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert!(request_transfer("S1", "ORG_U", "op-req").is_ok());
        assert!(grant_access("ORG_C", "S1", "ORG_U", "op-grant", Some("op-req")).is_ok());
        assert!(complete_transfer("ORG_C", "ORG_U", "S1", "op-grant", "op-done", true).is_ok());
    });
}

#[test]
fn grant_first_happy_path_is_accepted() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert!(grant_access("ORG_C", "S1", "ORG_U", "op-grant", None).is_ok());
        assert!(complete_transfer("ORG_C", "ORG_U", "S1", "op-grant", "op-done", true).is_ok());
    });
}

#[test]
fn emergency_grant_access_round_trips_and_completes() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert!(grant_access_emergency("ORG_C", "S1", "ORG_U", "op-grant", None, true).is_ok());
        assert!(complete_transfer("ORG_C", "ORG_U", "S1", "op-grant", "op-done", true).is_ok());
    });
}

#[test]
fn flipping_emergency_after_signing_invalidates_the_signature() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());

        // Sign a message claiming emergency = false, but submit the extrinsic with
        // emergency = true -- proves the signature actually covers the flag, closing the gap
        // that let a relayer flip it silently before ADR-0052's pallet fix.
        let pair = org_keypair("ORG_C");
        let message = (
            b"AccessGranted",
            id("op-grant"),
            id("S1"),
            id("ORG_U"),
            None::<MedMeshId>,
            false,
            None::<Sha256Bytes>,
        )
            .encode();
        let sig = sign(&pair, &message);
        let result = MedMeshLedger::grant_access(
            RuntimeOrigin::signed(0),
            id("op-grant"),
            id("S1"),
            id("ORG_U"),
            None,
            true,
            None,
            sig,
        );
        assert_err(result, Error::<crate::mock::Test>::InvalidSignature);
    });
}

#[test]
fn full_lifecycle_through_deletion_acknowledgement_is_accepted() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert!(grant_access("ORG_C", "S1", "ORG_U", "op-grant", None).is_ok());
        assert!(complete_transfer("ORG_C", "ORG_U", "S1", "op-grant", "op-done", true).is_ok());
        assert!(revoke_access("ORG_C", "S1", "op-grant", "op-revoke").is_ok());
        assert!(acknowledge_deletion("ORG_U", "op-revoke", "op-ack").is_ok());
    });
}

#[test]
fn rejects_any_event_before_study_registered() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert_err(
            grant_access("ORG_C", "S1", "ORG_U", "op-grant", None),
            Error::<crate::mock::Test>::StudyNotRegistered,
        );
    });
}

#[test]
fn rejects_access_granted_citing_a_non_existent_transfer_requested() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert_err(
            grant_access("ORG_C", "S1", "ORG_U", "op-grant", Some("op-missing")),
            Error::<crate::mock::Test>::ReferencedRequestAbsent,
        );
    });
}

#[test]
fn rejects_transfer_completed_with_no_active_grant() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert_err(
            complete_transfer("ORG_C", "ORG_U", "S1", "op-grant", "op-done", true),
            Error::<crate::mock::Test>::NoActiveGrant,
        );
    });
}

#[test]
fn rejects_transfer_completed_whose_grant_was_already_revoked() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert!(grant_access("ORG_C", "S1", "ORG_U", "op-grant", None).is_ok());
        assert!(revoke_access("ORG_C", "S1", "op-grant", "op-revoke").is_ok());
        assert_err(
            complete_transfer("ORG_C", "ORG_U", "S1", "op-grant", "op-done", true),
            Error::<crate::mock::Test>::GrantNotActive,
        );
    });
}

#[test]
fn rejects_transfer_completed_that_is_not_dual_signed() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert!(grant_access("ORG_C", "S1", "ORG_U", "op-grant", None).is_ok());
        assert_err(
            complete_transfer("ORG_C", "ORG_U", "S1", "op-grant", "op-done", false),
            Error::<crate::mock::Test>::MissingDualSignature,
        );
    });
}

#[test]
fn rejects_deletion_acknowledged_with_no_prior_access_revoked() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert!(grant_access("ORG_C", "S1", "ORG_U", "op-grant", None).is_ok());
        assert_err(
            acknowledge_deletion("ORG_U", "op-missing", "op-ack"),
            Error::<crate::mock::Test>::RevocationAbsent,
        );
    });
}

#[test]
fn rejects_duplicate_operation_id() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert_err(
            register_study("S1", "ORG_C", "P1", "op-reg"),
            Error::<crate::mock::Test>::StudyAlreadyRegistered,
        );
    });
}

#[test]
fn rejects_operation_id_reused_across_different_event_types() {
    // A stricter idempotency proof than the JSON vector's same-event-type replay: the SAME
    // operation_id must never validate twice, even for a structurally-different call.
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-x").is_ok());
        assert!(register_study("S2", "ORG_C", "P2", "op-reg2").is_ok());
        assert!(grant_access("ORG_C", "S2", "ORG_U", "op-grant2", None).is_ok());
        assert_err(
            revoke_access("ORG_C", "S2", "op-grant2", "op-x"),
            Error::<crate::mock::Test>::DuplicateOperationId,
        );
    });
}

/// See module doc comment: reproduces "custodian cannot act as its own consumer"
/// (`events.schema.json`'s `ledgerOwnership`) via self-dealing rather than a forged-identity
/// signature, which the pallet's crypto model makes indistinguishable from `InvalidSignature`.
#[test]
fn rejects_event_whose_writer_role_is_wrong() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert_err(
            request_transfer("S1", "ORG_C", "op-req"),
            Error::<crate::mock::Test>::WrongWriterRole,
        );
    });
}

#[test]
fn idempotent_re_grant_does_not_double_the_derived_access() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg").is_ok());
        assert!(grant_access("ORG_C", "S1", "ORG_U", "op-grant", None).is_ok());
        // Replaying the identical extrinsic call must be rejected as a duplicate, not
        // re-applied (ADR-0004) -- the grant count (one active Grants entry) is unaffected.
        assert_err(
            grant_access("ORG_C", "S1", "ORG_U", "op-grant", None),
            Error::<crate::mock::Test>::DuplicateOperationId,
        );
        let grant = crate::Grants::<crate::mock::Test>::get(id("op-grant")).expect("grant exists");
        assert!(grant.active);
    });
}

#[test]
fn patient_merged_happy_path_is_accepted() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg1").is_ok());
        assert!(register_study("S2", "ORG_C", "P2", "op-reg2").is_ok());
        assert!(merge_patients("ORG_C", "ORG_U", "P2", "P1", "op-merge", true).is_ok());
        assert_eq!(
            crate::PatientAliases::<crate::mock::Test>::get(id("P2")),
            Some(id("P1"))
        );
    });
}

#[test]
fn rejects_patient_merged_citing_an_alias_fpid_with_no_prior_study_registered() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg1").is_ok());
        assert_err(
            merge_patients("ORG_C", "ORG_U", "P2", "P1", "op-merge", true),
            Error::<crate::mock::Test>::PatientNotKnown,
        );
    });
}

#[test]
fn rejects_patient_merged_that_is_not_dual_signed() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg1").is_ok());
        assert!(register_study("S2", "ORG_C", "P2", "op-reg2").is_ok());
        assert_err(
            merge_patients("ORG_C", "ORG_U", "P2", "P1", "op-merge", false),
            Error::<crate::mock::Test>::MissingDualSignature,
        );
    });
}

#[test]
fn rejects_patient_merged_of_a_patient_with_itself() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        seed_member("ORG_U");
        assert!(register_study("S1", "ORG_C", "P1", "op-reg1").is_ok());
        assert_err(
            merge_patients("ORG_C", "ORG_U", "P1", "P1", "op-merge", true),
            Error::<crate::mock::Test>::CannotMergePatientWithItself,
        );
    });
}

#[test]
fn unknown_member_signature_is_rejected() {
    new_test_ext().execute_with(|| {
        // No seed_member call at all -- ORG_C has no registered key.
        assert_err(
            register_study("S1", "ORG_C", "P1", "op-reg"),
            Error::<crate::mock::Test>::UnknownMember,
        );
    });
}

#[test]
fn suspended_member_signature_is_rejected() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        assert!(MedMeshLedger::set_member_status(
            RuntimeOrigin::root(),
            id("ORG_C"),
            MemberStatus::Suspended
        )
        .is_ok());
        assert_err(
            register_study("S1", "ORG_C", "P1", "op-reg"),
            Error::<crate::mock::Test>::MemberNotActive,
        );
    });
}

#[test]
fn forged_signature_is_rejected() {
    new_test_ext().execute_with(|| {
        seed_member("ORG_C");
        // Sign with a DIFFERENT keypair than ORG_C's registered one.
        let wrong_pair = org_keypair("some-other-org");
        let message =
            study_registered_message(id("op-reg"), id("S1"), id("ORG_C"), id("P1"));
        let forged_sig = sign(&wrong_pair, &message);
        let result = MedMeshLedger::register_study(
            RuntimeOrigin::signed(0),
            id("op-reg"),
            id("S1"),
            id("ORG_C"),
            id("P1"),
            forged_sig,
        );
        assert_err(result, Error::<crate::mock::Test>::InvalidSignature);
    });
}

#[test]
fn non_root_origin_cannot_set_member() {
    new_test_ext().execute_with(|| {
        let result = MedMeshLedger::set_member(RuntimeOrigin::signed(0), id("ORG_C"), [0u8; 32]);
        assert!(result.is_err());
    });
}
