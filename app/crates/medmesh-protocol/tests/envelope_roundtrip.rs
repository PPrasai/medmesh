//! M3 T1 acceptance: "round-trips every message type and asserts the serialized field set
//! matches the schema (no extra/missing fields)"; "round-trip (de)serialize every command/
//! event payload from events.schema.json."

use medmesh_core::{FederationStudyId, MessageId, NodeId, OperationId, OrganizationId};
use medmesh_protocol::{Envelope, LedgerEventBase, OnLedgerEventPayload, ENVELOPE_FIELDS};
use serde_json::Value;
use std::collections::BTreeSet;

/// Every `message_type` the envelope schema declares (`message_envelope.schema.json`).
const ALL_MESSAGE_TYPES: &[&str] = &[
    "Handshake",
    "Heartbeat",
    "Disconnect",
    "RegisterStudy",
    "RequestTransfer",
    "GrantAccess",
    "AcceptTransfer",
    "RejectTransfer",
    "RevokeAccess",
    "RequestDeletion",
    "StudyRegistered",
    "TransferRequested",
    "AccessGranted",
    "TransferCompleted",
    "AccessRevoked",
    "DeletionAcknowledged",
    "TransferReceipt",
    "TransferSessionProposal",
    "TransferSessionAccept",
];

fn sample_envelope(message_type: &str) -> Envelope {
    Envelope {
        protocol_version: "1.0.0".to_string(),
        message_type: message_type.to_string(),
        message_id: MessageId::new_v4(),
        operation_id: OperationId::new_v4(),
        sequence_number: 42,
        sender_node_id: NodeId::new_v4(),
        timestamp: "2026-07-03T00:00:00+00:00".to_string(),
        payload: vec![1, 2, 3],
        signature: vec![0u8; 64],
    }
}

fn object_keys(value: &Value) -> BTreeSet<String> {
    value
        .as_object()
        .expect("envelope must serialize to a JSON object")
        .keys()
        .cloned()
        .collect()
}

#[test]
fn every_message_type_round_trips_with_the_exact_schema_field_set() {
    let expected_fields: BTreeSet<String> = ENVELOPE_FIELDS.iter().map(|s| s.to_string()).collect();

    for &message_type in ALL_MESSAGE_TYPES {
        let envelope = sample_envelope(message_type);

        let json = serde_json::to_value(&envelope).expect("envelope serializes to JSON");
        assert_eq!(
            object_keys(&json),
            expected_fields,
            "message_type `{message_type}`: field set must match message_envelope.schema.json exactly"
        );

        let round_tripped: Envelope =
            serde_json::from_value(json).expect("envelope deserializes back");
        assert_eq!(
            round_tripped, envelope,
            "message_type `{message_type}` must round-trip byte-for-byte"
        );
    }
}

#[test]
fn signable_bytes_excludes_only_the_signature_field() {
    let mut envelope = sample_envelope("Heartbeat");
    let original_bytes = envelope.signable_bytes();

    // Changing the signature must not change the signable bytes...
    envelope.signature = vec![9u8; 64];
    assert_eq!(envelope.signable_bytes(), original_bytes);

    // ...but changing any other field must.
    envelope.sequence_number += 1;
    assert_ne!(envelope.signable_bytes(), original_bytes);
}

fn ledger_event_base() -> LedgerEventBase {
    LedgerEventBase {
        operation_id: OperationId::new_v4(),
        federation_study_id: FederationStudyId::new_v4(),
        writer_org_id: OrganizationId::new_v4(),
        timestamp: "2026-07-03T00:00:00+00:00".to_string(),
        protocol_version: "1.0.0".to_string(),
        writer_signature: "aa".repeat(64),
    }
}

fn assert_round_trips_with_fields(payload: OnLedgerEventPayload, expected_fields: &[&str]) {
    let json = serde_json::to_value(&payload).expect("payload serializes to JSON");
    let expected: BTreeSet<String> = expected_fields.iter().map(|s| s.to_string()).collect();
    assert_eq!(object_keys(&json), expected);

    let round_tripped: OnLedgerEventPayload =
        serde_json::from_value(json).expect("payload deserializes back");
    assert_eq!(round_tripped, payload);
}

#[test]
fn every_on_ledger_event_payload_round_trips_with_the_exact_schema_field_set() {
    const BASE_FIELDS: &[&str] = &[
        "event_type",
        "operation_id",
        "federation_study_id",
        "writer_org_id",
        "timestamp",
        "protocol_version",
        "writer_signature",
    ];

    assert_round_trips_with_fields(
        OnLedgerEventPayload::StudyRegistered {
            base: ledger_event_base(),
        },
        BASE_FIELDS,
    );

    assert_round_trips_with_fields(
        OnLedgerEventPayload::TransferRequested {
            base: ledger_event_base(),
            consumer_org_id: OrganizationId::new_v4(),
        },
        &[BASE_FIELDS, &["consumer_org_id"]].concat(),
    );

    assert_round_trips_with_fields(
        OnLedgerEventPayload::AccessGranted {
            base: ledger_event_base(),
            consumer_org_id: OrganizationId::new_v4(),
            in_response_to: Some(OperationId::new_v4()),
        },
        &[BASE_FIELDS, &["consumer_org_id", "in_response_to"]].concat(),
    );

    // grant-first: in_response_to omitted entirely (ADR-0002), not present as JSON null.
    assert_round_trips_with_fields(
        OnLedgerEventPayload::AccessGranted {
            base: ledger_event_base(),
            consumer_org_id: OrganizationId::new_v4(),
            in_response_to: None,
        },
        &[BASE_FIELDS, &["consumer_org_id"]].concat(),
    );

    assert_round_trips_with_fields(
        OnLedgerEventPayload::TransferCompleted {
            base: ledger_event_base(),
            consumer_org_id: OrganizationId::new_v4(),
            grant_operation_id: OperationId::new_v4(),
            transfer_integrity_hash: "b".repeat(64),
            consumer_receipt_signature: "c".repeat(128),
        },
        &[
            BASE_FIELDS,
            &[
                "consumer_org_id",
                "grant_operation_id",
                "transfer_integrity_hash",
                "consumer_receipt_signature",
            ],
        ]
        .concat(),
    );

    assert_round_trips_with_fields(
        OnLedgerEventPayload::AccessRevoked {
            base: ledger_event_base(),
            consumer_org_id: OrganizationId::new_v4(),
            grant_operation_id: OperationId::new_v4(),
        },
        &[BASE_FIELDS, &["consumer_org_id", "grant_operation_id"]].concat(),
    );

    assert_round_trips_with_fields(
        OnLedgerEventPayload::DeletionAcknowledged {
            base: ledger_event_base(),
            revocation_operation_id: OperationId::new_v4(),
        },
        &[BASE_FIELDS, &["revocation_operation_id"]].concat(),
    );
}
