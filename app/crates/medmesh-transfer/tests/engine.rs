//! M6 T1/T3/T4 acceptance, mock-transport level: session negotiation persists the expected hash
//! and negotiated size; send/receive round-trip a real file through chunked mock transports;
//! resume picks up from `bytes_transferred`; a corrupted payload aborts with no completion
//! (UC-6). Real-network proof (bounded memory, QoS isolation) lives in `streaming.rs`.

use std::path::PathBuf;
use std::sync::Arc;

use medmesh_core::{FederationStudyId, NodeId, OperationId, TransferStatus};
use medmesh_ports::mocks::{MockTransferSessionStore, MockTransportPort};
use medmesh_ports::{TransferPort, TransferSessionStorePort, TransportEvent};
use medmesh_transfer::{
    accept_proposal, build_proposal, create_outbound_session, StreamingTransfer,
};

fn temp_file(name: &str, contents: &[u8]) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "medmesh_transfer_test_{name}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::write(&path, contents).expect("write temp file");
    path
}

/// Relays every chunk `custodian_transport` records as an `InboundChunk` on
/// `consumer_transport`, simulating the network for engine-level tests (not a proof that real
/// sockets work -- that's `streaming.rs`).
fn relay_chunks(
    custodian_transport: &MockTransportPort,
    consumer_transport: &MockTransportPort,
    from: NodeId,
) {
    for (_peer, chunk) in custodian_transport.sent_chunks() {
        consumer_transport.push_event(TransportEvent::InboundChunk {
            from,
            payload: chunk,
        });
    }
}

#[tokio::test]
async fn negotiation_persists_the_expected_hash_and_negotiated_size_on_both_sides() {
    let payload = temp_file("negotiation_payload", &vec![7u8; 500_000]);
    let custodian = NodeId::new_v4();
    let consumer = NodeId::new_v4();
    let study_id = FederationStudyId::new_v4();
    let grant_id = OperationId::new_v4();

    let proposal = build_proposal(study_id, grant_id, &payload, 10_000_000, 0)
        .await
        .expect("build_proposal succeeds");
    assert_eq!(proposal.total_bytes, 500_000);

    let consumer_sessions = MockTransferSessionStore::new();
    let consumer_spool = temp_file("negotiation_consumer_spool", &[]);
    let (consumer_transfer_id, accept) = accept_proposal(
        &consumer_sessions,
        &proposal,
        custodian,
        consumer,
        4096,
        1_048_576, // local max is below the 10MB proposal -- must clamp down, not reject
        consumer_spool.to_str().unwrap().to_string(),
    )
    .await
    .expect("accept_proposal succeeds");

    assert!(accept.accepted);
    assert_eq!(
        accept.negotiated_chunk_size_bytes, 1_048_576,
        "an out-of-range proposal is clamped into bounds, not rejected"
    );

    let consumer_row = consumer_sessions
        .get(consumer_transfer_id)
        .await
        .unwrap()
        .expect("consumer session persisted");
    assert_eq!(
        consumer_row.integrity_hash.as_deref(),
        Some(proposal.expected_integrity_hash.as_str())
    );
    assert_eq!(consumer_row.total_bytes, Some(500_000));
    assert_eq!(consumer_row.status, TransferStatus::Pending);

    let custodian_sessions = MockTransferSessionStore::new();
    let custodian_transfer_id = create_outbound_session(
        &custodian_sessions,
        &proposal,
        &accept,
        custodian,
        consumer,
        payload.to_str().unwrap().to_string(),
    )
    .await
    .expect("create_outbound_session succeeds");

    let custodian_row = custodian_sessions
        .get(custodian_transfer_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        custodian_row.negotiated_chunk_size,
        accept.negotiated_chunk_size_bytes
    );
    assert_eq!(custodian_row.integrity_hash, consumer_row.integrity_hash);

    let _ = std::fs::remove_file(&payload);
    let _ = std::fs::remove_file(&consumer_spool);
}

#[tokio::test]
async fn send_then_receive_round_trips_the_exact_bytes_and_completes_both_sessions() {
    let contents: Vec<u8> = (0u32..300_000).map(|i| (i % 256) as u8).collect();
    let payload = temp_file("roundtrip_source", &contents);
    let consumer_spool = temp_file("roundtrip_dest", &[]);
    std::fs::write(&consumer_spool, []).unwrap(); // start empty, receive() appends

    let custodian = NodeId::new_v4();
    let consumer = NodeId::new_v4();
    let study_id = FederationStudyId::new_v4();
    let grant_id = OperationId::new_v4();

    let proposal = build_proposal(study_id, grant_id, &payload, 65536, 0)
        .await
        .unwrap();

    let consumer_sessions = Arc::new(MockTransferSessionStore::new());
    let (consumer_transfer_id, accept) = accept_proposal(
        consumer_sessions.as_ref(),
        &proposal,
        custodian,
        consumer,
        4096,
        1_048_576,
        consumer_spool.to_str().unwrap().to_string(),
    )
    .await
    .unwrap();

    let custodian_sessions = Arc::new(MockTransferSessionStore::new());
    let custodian_transfer_id = create_outbound_session(
        custodian_sessions.as_ref(),
        &proposal,
        &accept,
        custodian,
        consumer,
        payload.to_str().unwrap().to_string(),
    )
    .await
    .unwrap();

    let custodian_transport = Arc::new(MockTransportPort::new());
    let consumer_transport = Arc::new(MockTransportPort::new());

    // receive() must be subscribed before any chunk is pushed -- a tokio broadcast channel
    // never replays history to a subscriber that arrives after the fact (the mock's own send()
    // silently drops the event if no one is listening yet, same as a real transport would).
    let consumer_engine =
        StreamingTransfer::new(consumer_transport.clone(), consumer_sessions.clone());
    let receive_task =
        tokio::spawn(async move { consumer_engine.receive(consumer_transfer_id).await });
    while consumer_transport.subscriber_count() == 0 {
        tokio::task::yield_now().await;
    }

    let custodian_engine =
        StreamingTransfer::new(custodian_transport.clone(), custodian_sessions.clone());
    custodian_engine
        .send(custodian_transfer_id)
        .await
        .expect("send succeeds");

    relay_chunks(&custodian_transport, &consumer_transport, custodian);

    receive_task
        .await
        .expect("receive task doesn't panic")
        .expect("receive succeeds");

    let received = std::fs::read(&consumer_spool).unwrap();
    assert_eq!(
        received, contents,
        "reassembled bytes must match the original exactly"
    );

    let custodian_row = custodian_sessions
        .get(custodian_transfer_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(custodian_row.status, TransferStatus::Completed);
    assert_eq!(custodian_row.bytes_transferred, 300_000);

    let consumer_row = consumer_sessions
        .get(consumer_transfer_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(consumer_row.status, TransferStatus::Completed);
    assert_eq!(consumer_row.bytes_transferred, 300_000);

    let _ = std::fs::remove_file(&payload);
    let _ = std::fs::remove_file(&consumer_spool);
}

#[tokio::test]
async fn send_resumes_from_bytes_transferred_instead_of_restarting() {
    let contents: Vec<u8> = (0u32..100_000).map(|i| (i % 256) as u8).collect();
    let payload = temp_file("resume_source", &contents);

    let sessions = Arc::new(MockTransferSessionStore::new());
    let custodian = NodeId::new_v4();
    let consumer = NodeId::new_v4();
    let study_id = FederationStudyId::new_v4();
    let grant_id = OperationId::new_v4();
    let proposal = build_proposal(study_id, grant_id, &payload, 20_000, 40_000)
        .await
        .unwrap(); // resume_from_byte = 40_000: simulates a prior crash after 40KB sent
    let accept = medmesh_protocol::TransferSessionAccept {
        federation_study_id: proposal.federation_study_id,
        grant_operation_id: proposal.grant_operation_id,
        accepted: true,
        negotiated_chunk_size_bytes: 20_000,
        reject_reason: None,
    };
    let transfer_id = create_outbound_session(
        sessions.as_ref(),
        &proposal,
        &accept,
        custodian,
        consumer,
        payload.to_str().unwrap().to_string(),
    )
    .await
    .unwrap();

    let transport = Arc::new(MockTransportPort::new());
    let engine = StreamingTransfer::new(transport.clone(), sessions.clone());
    engine.send(transfer_id).await.expect("send succeeds");

    let sent_total: usize = transport.sent_chunks().iter().map(|(_, c)| c.len()).sum();
    assert_eq!(
        sent_total, 60_000,
        "only the remaining 100_000 - 40_000 bytes should be sent, not the whole file again"
    );

    let row = sessions.get(transfer_id).await.unwrap().unwrap();
    assert_eq!(row.bytes_transferred, 100_000);
    assert_eq!(row.status, TransferStatus::Completed);

    let _ = std::fs::remove_file(&payload);
}

#[tokio::test]
async fn receive_rejects_a_corrupted_payload_marks_session_failed_and_completes_nothing() {
    let contents = vec![1u8; 50_000];
    let payload = temp_file("corrupt_source", &contents);
    let consumer_spool = temp_file("corrupt_dest", &[]);

    let custodian = NodeId::new_v4();
    let consumer = NodeId::new_v4();
    let study_id = FederationStudyId::new_v4();
    let grant_id = OperationId::new_v4();
    let proposal = build_proposal(study_id, grant_id, &payload, 10_000, 0)
        .await
        .unwrap();

    let consumer_sessions = Arc::new(MockTransferSessionStore::new());
    let (consumer_transfer_id, _accept) = accept_proposal(
        consumer_sessions.as_ref(),
        &proposal,
        custodian,
        consumer,
        4096,
        1_048_576,
        consumer_spool.to_str().unwrap().to_string(),
    )
    .await
    .unwrap();

    // Simulate corruption in transit: the consumer's transport delivers different bytes than
    // what the custodian actually sent (never touching the custodian's real send path).
    let consumer_transport = Arc::new(MockTransportPort::new());
    let consumer_engine =
        StreamingTransfer::new(consumer_transport.clone(), consumer_sessions.clone());
    let receive_task =
        tokio::spawn(async move { consumer_engine.receive(consumer_transfer_id).await });
    while consumer_transport.subscriber_count() == 0 {
        tokio::task::yield_now().await;
    }

    let mut corrupted = contents.clone();
    corrupted[0] ^= 0xFF;
    consumer_transport.push_event(TransportEvent::InboundChunk {
        from: custodian,
        payload: corrupted,
    });

    let result = receive_task.await.expect("receive task doesn't panic");

    assert!(
        matches!(
            result,
            Err(medmesh_ports::TransferError::IntegrityMismatch { .. })
        ),
        "expected IntegrityMismatch, got {result:?}"
    );

    let row = consumer_sessions
        .get(consumer_transfer_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.status,
        TransferStatus::Failed,
        "no partial success on hash mismatch (UC-6)"
    );

    let _ = std::fs::remove_file(&payload);
    let _ = std::fs::remove_file(&consumer_spool);
}
