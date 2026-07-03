//! M3 T3 acceptance: "proves seen-id and monotonic-sequence persistence survive a reopen
//! (crash-safe)."

use std::path::PathBuf;

use medmesh_core::{MessageId, NodeId};
use medmesh_ports::ReplayGuardPort;
use medmesh_storage::{init_db, SqliteReplayGuard};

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

#[tokio::test]
async fn seen_id_and_sequence_survive_a_reopen() {
    let path = temp_db_path("replay_guard_reopen");
    let sender = NodeId::new_v4();
    let message_id = MessageId::new_v4();

    {
        let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
        let guard = SqliteReplayGuard::new(pool.clone());

        assert_eq!(guard.last_sequence(sender).await.unwrap(), None);
        assert!(!guard.is_message_seen(message_id).await.unwrap());

        guard
            .advance(sender, 42, message_id)
            .await
            .expect("advance");

        assert_eq!(guard.last_sequence(sender).await.unwrap(), Some(42));
        assert!(guard.is_message_seen(message_id).await.unwrap());

        pool.close().await;
    }

    // Reopen the same file (simulating a process restart) — nothing about this state was
    // in-memory only.
    let reopened_pool = init_db(path.to_str().unwrap())
        .await
        .expect("reopen init_db");
    let guard = SqliteReplayGuard::new(reopened_pool.clone());

    assert_eq!(
        guard.last_sequence(sender).await.unwrap(),
        Some(42),
        "last_sequence must survive a reopen"
    );
    assert!(
        guard.is_message_seen(message_id).await.unwrap(),
        "seen message id must survive a reopen"
    );

    reopened_pool.close().await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn advance_is_monotonic_across_repeated_calls() {
    let path = temp_db_path("replay_guard_monotonic");
    let pool = init_db(path.to_str().unwrap()).await.expect("init_db");
    let guard = SqliteReplayGuard::new(pool.clone());
    let sender = NodeId::new_v4();

    for seq in 1..=5u64 {
        guard
            .advance(sender, seq, MessageId::new_v4())
            .await
            .expect("advance");
        assert_eq!(guard.last_sequence(sender).await.unwrap(), Some(seq));
    }

    pool.close().await;
    let _ = std::fs::remove_file(&path);
}
