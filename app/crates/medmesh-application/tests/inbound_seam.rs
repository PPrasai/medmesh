//! M3 T4 acceptance: "sending the same command twice yields one recorded effect and the
//! cached result on the second (state-transition assertion: effect count stays 1);
//! forged/stale/duplicate messages rejected end-to-end." Exercises the real seam: real SQLite
//! storage behind the ports, real Ed25519 signatures — not mocks (CLAUDE.md §3a).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use ed25519_dalek::{Signer, SigningKey};
use medmesh_application::{handle_inbound, InboundContext, InboundError, InboundOutcome};
use medmesh_core::{MessageId, NodeId, OperationId};
use medmesh_protocol::Envelope;
use medmesh_storage::{init_db, SqliteIdempotencyStore, SqliteReplayGuard};

fn temp_db_path(name: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    let unique = format!(
        "medmesh_test_{name}_{}_{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock before epoch")
            .as_nanos()
    );
    path.push(unique);
    path
}

fn signed_envelope(
    signing_key: &SigningKey,
    sender: NodeId,
    message_id: MessageId,
    operation_id: OperationId,
    sequence_number: u64,
) -> Envelope {
    let mut envelope = Envelope {
        protocol_version: "1.0.0".to_string(),
        message_type: "RegisterStudy".to_string(),
        message_id,
        operation_id,
        sequence_number,
        sender_node_id: sender,
        timestamp: "2026-07-03T00:00:00+00:00".to_string(),
        payload: vec![],
        signature: Vec::new(),
    };
    envelope.signature = signing_key
        .sign(&envelope.signable_bytes())
        .to_bytes()
        .to_vec();
    envelope
}

#[tokio::test]
async fn repeated_operation_id_executes_once_and_replays_the_cached_result() {
    let db = init_db(temp_db_path("t4_idempotent").to_str().unwrap())
        .await
        .expect("init_db");
    let replay_guard = SqliteReplayGuard::new(db.clone());
    let idempotency_store = SqliteIdempotencyStore::new(db.clone());
    let ctx = InboundContext {
        replay_guard: &replay_guard,
        idempotency_store: &idempotency_store,
    };

    let signing_key = SigningKey::from_bytes(&[5u8; 32]);
    let public_key = signing_key.verifying_key().to_bytes();
    let sender = NodeId::new_v4();
    let operation_id = OperationId::new_v4();
    let effect_count = AtomicU32::new(0);

    // First delivery: a fresh message_id and sequence_number, but the operation the *caller*
    // is retrying (e.g. after a lost response) reuses the same operation_id.
    let first = signed_envelope(&signing_key, sender, MessageId::new_v4(), operation_id, 1);
    let outcome_1 = handle_inbound(&first, &public_key, &ctx, || {
        effect_count.fetch_add(1, Ordering::SeqCst);
        "effect-result".to_string()
    })
    .await
    .expect("first delivery is accepted");
    assert_eq!(
        outcome_1,
        InboundOutcome::Executed {
            result: "effect-result".to_string()
        }
    );

    let second = signed_envelope(&signing_key, sender, MessageId::new_v4(), operation_id, 2);
    let outcome_2 = handle_inbound(&second, &public_key, &ctx, || {
        effect_count.fetch_add(1, Ordering::SeqCst);
        "different-result-if-this-ran".to_string()
    })
    .await
    .expect("retried delivery is accepted");
    assert_eq!(
        outcome_2,
        InboundOutcome::ReplayedCachedResult {
            result: "effect-result".to_string()
        }
    );

    assert_eq!(
        effect_count.load(Ordering::SeqCst),
        1,
        "the effect must run exactly once across both deliveries"
    );

    db.close().await;
}

#[tokio::test]
async fn forged_signature_is_rejected_before_any_effect() {
    let db = init_db(temp_db_path("t4_forged").to_str().unwrap())
        .await
        .expect("init_db");
    let replay_guard = SqliteReplayGuard::new(db.clone());
    let idempotency_store = SqliteIdempotencyStore::new(db.clone());
    let ctx = InboundContext {
        replay_guard: &replay_guard,
        idempotency_store: &idempotency_store,
    };

    let signing_key = SigningKey::from_bytes(&[6u8; 32]);
    let wrong_public_key = SigningKey::from_bytes(&[7u8; 32])
        .verifying_key()
        .to_bytes();
    let envelope = signed_envelope(
        &signing_key,
        NodeId::new_v4(),
        MessageId::new_v4(),
        OperationId::new_v4(),
        1,
    );

    let effect_count = AtomicU32::new(0);
    let result = handle_inbound(&envelope, &wrong_public_key, &ctx, || {
        effect_count.fetch_add(1, Ordering::SeqCst);
        "should-not-run".to_string()
    })
    .await;

    assert!(matches!(result, Err(InboundError::InvalidSignature)));
    assert_eq!(effect_count.load(Ordering::SeqCst), 0);

    db.close().await;
}

#[tokio::test]
async fn duplicate_message_id_is_rejected_end_to_end() {
    let db = init_db(temp_db_path("t4_dup_msg").to_str().unwrap())
        .await
        .expect("init_db");
    let replay_guard = SqliteReplayGuard::new(db.clone());
    let idempotency_store = SqliteIdempotencyStore::new(db.clone());
    let ctx = InboundContext {
        replay_guard: &replay_guard,
        idempotency_store: &idempotency_store,
    };

    let signing_key = SigningKey::from_bytes(&[8u8; 32]);
    let public_key = signing_key.verifying_key().to_bytes();
    let sender = NodeId::new_v4();
    let message_id = MessageId::new_v4();

    let first = signed_envelope(&signing_key, sender, message_id, OperationId::new_v4(), 1);
    handle_inbound(&first, &public_key, &ctx, || "ok".to_string())
        .await
        .expect("first delivery is accepted");

    // Same message_id, different operation_id and sequence: this is a wire-level replay of
    // the exact message, not a legitimate retry.
    let replayed = signed_envelope(&signing_key, sender, message_id, OperationId::new_v4(), 2);
    let effect_count = AtomicU32::new(0);
    let result = handle_inbound(&replayed, &public_key, &ctx, || {
        effect_count.fetch_add(1, Ordering::SeqCst);
        "should-not-run".to_string()
    })
    .await;

    assert!(matches!(result, Err(InboundError::Replay(_))));
    assert_eq!(effect_count.load(Ordering::SeqCst), 0);

    db.close().await;
}

#[tokio::test]
async fn stale_sequence_is_rejected_end_to_end() {
    let db = init_db(temp_db_path("t4_stale_seq").to_str().unwrap())
        .await
        .expect("init_db");
    let replay_guard = SqliteReplayGuard::new(db.clone());
    let idempotency_store = SqliteIdempotencyStore::new(db.clone());
    let ctx = InboundContext {
        replay_guard: &replay_guard,
        idempotency_store: &idempotency_store,
    };

    let signing_key = SigningKey::from_bytes(&[9u8; 32]);
    let public_key = signing_key.verifying_key().to_bytes();
    let sender = NodeId::new_v4();

    let first = signed_envelope(
        &signing_key,
        sender,
        MessageId::new_v4(),
        OperationId::new_v4(),
        5,
    );
    handle_inbound(&first, &public_key, &ctx, || "ok".to_string())
        .await
        .expect("first delivery is accepted");

    // A fresh message_id but a sequence number that doesn't advance past what was recorded.
    let stale = signed_envelope(
        &signing_key,
        sender,
        MessageId::new_v4(),
        OperationId::new_v4(),
        5,
    );
    let effect_count = AtomicU32::new(0);
    let result = handle_inbound(&stale, &public_key, &ctx, || {
        effect_count.fetch_add(1, Ordering::SeqCst);
        "should-not-run".to_string()
    })
    .await;

    assert!(matches!(result, Err(InboundError::Replay(_))));
    assert_eq!(effect_count.load(Ordering::SeqCst), 0);

    db.close().await;
}
