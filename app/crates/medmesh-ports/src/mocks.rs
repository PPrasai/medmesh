//! In-memory mock adapters (M4 T1, `04_application-workflows.md`): let
//! `medmesh-application`'s workflows run against every port with no external services. Each
//! mock honors the same port contract a real adapter must — nothing here is special-cased for
//! a particular test.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use async_trait::async_trait;
use medmesh_core::{
    FederationPatientId, FederationStudyId, MessageId, NodeId, OnLedgerEventPayload, OperationId,
    OrganizationId, PatientMergedPayload, TransferId, WorkflowId,
};

use crate::idempotency::{IdempotencyError, IdempotencyStorePort};
use crate::ledger::{LedgerError, LedgerPort};
use crate::ledger_sync::{LedgerSyncCursor, LedgerSyncPort, LedgerSyncStoreError};
use crate::membership::MembershipPort;
use crate::outbox::{OutboxError, OutboxPort, PendingOperation};
use crate::pacs::{PacsError, PacsPort};
use crate::replay_guard::{ReplayGuardError, ReplayGuardPort};
use crate::transfer::{TransferError, TransferPort};
use crate::transfer_session::{
    TransferSessionRow, TransferSessionStoreError, TransferSessionStorePort,
};
use crate::workflow::{WorkflowInstance, WorkflowStoreError, WorkflowStorePort};

/// An in-memory `LedgerPort`. Rejects a re-submitted `operation_id`
/// (`ledger_invariants.vectors.json` "duplicate_operation_id") and can simulate an outage via
/// `set_available(false)` for T4's PENDING_LEDGER queueing scenario.
#[derive(Default)]
pub struct MockLedger {
    submitted: Mutex<HashMap<OperationId, OnLedgerEventPayload>>,
    merges: Mutex<HashMap<OperationId, PatientMergedPayload>>,
    available: AtomicBool,
    org_public_keys: Mutex<HashMap<OrganizationId, Vec<u8>>>,
}

impl MockLedger {
    pub fn new() -> Self {
        Self {
            submitted: Mutex::new(HashMap::new()),
            merges: Mutex::new(HashMap::new()),
            available: AtomicBool::new(true),
            org_public_keys: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_available(&self, available: bool) {
        self.available.store(available, Ordering::SeqCst);
    }

    pub fn submitted_events(&self) -> Vec<OnLedgerEventPayload> {
        self.submitted.lock().unwrap().values().cloned().collect()
    }

    pub fn submitted_merges(&self) -> Vec<PatientMergedPayload> {
        self.merges.lock().unwrap().values().cloned().collect()
    }

    /// Test/mock-only setter -- a real `LedgerPort` reads this from consortium membership,
    /// which `medmesh-ledger`'s `SubstrateLedger` alone can materialize.
    pub fn set_organization_public_key(&self, org: OrganizationId, public_key: Vec<u8>) {
        self.org_public_keys.lock().unwrap().insert(org, public_key);
    }
}

#[async_trait]
impl LedgerPort for MockLedger {
    async fn submit(&self, event: OnLedgerEventPayload) -> Result<(), LedgerError> {
        if !self.available.load(Ordering::SeqCst) {
            return Err(LedgerError::Unavailable);
        }
        let operation_id = event.operation_id();
        let mut submitted = self.submitted.lock().unwrap();
        if submitted.contains_key(&operation_id) {
            return Err(LedgerError::Rejected("duplicate_operation_id".to_string()));
        }
        submitted.insert(operation_id, event);
        Ok(())
    }

    async fn submit_patient_merge(&self, event: PatientMergedPayload) -> Result<(), LedgerError> {
        if !self.available.load(Ordering::SeqCst) {
            return Err(LedgerError::Unavailable);
        }
        let mut merges = self.merges.lock().unwrap();
        if merges.contains_key(&event.operation_id) {
            return Err(LedgerError::Rejected("duplicate_operation_id".to_string()));
        }
        merges.insert(event.operation_id, event);
        Ok(())
    }

    async fn is_submitted(&self, operation_id: OperationId) -> bool {
        self.submitted.lock().unwrap().contains_key(&operation_id)
            || self.merges.lock().unwrap().contains_key(&operation_id)
    }

    async fn is_available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }

    async fn organization_public_key(
        &self,
        org: OrganizationId,
    ) -> Result<Option<Vec<u8>>, LedgerError> {
        Ok(self.org_public_keys.lock().unwrap().get(&org).cloned())
    }

    async fn find_studies_by_patient(
        &self,
        federation_patient_id: FederationPatientId,
    ) -> Result<Vec<(FederationStudyId, OrganizationId)>, LedgerError> {
        Ok(self
            .submitted
            .lock()
            .unwrap()
            .values()
            .filter_map(|event| match event {
                OnLedgerEventPayload::StudyRegistered {
                    base,
                    federation_patient_id: fpid,
                } if *fpid == federation_patient_id => {
                    Some((base.federation_study_id, base.writer_org_id))
                }
                _ => None,
            })
            .collect())
    }
}

/// An in-memory `WorkflowStorePort`.
#[derive(Default)]
pub struct MockWorkflowStore {
    instances: Mutex<HashMap<WorkflowId, WorkflowInstance>>,
}

impl MockWorkflowStore {
    pub fn new() -> Self {
        Self {
            instances: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl WorkflowStorePort for MockWorkflowStore {
    async fn create(&self, instance: WorkflowInstance) -> Result<(), WorkflowStoreError> {
        self.instances
            .lock()
            .unwrap()
            .insert(instance.workflow_id, instance);
        Ok(())
    }

    async fn update(
        &self,
        workflow_id: WorkflowId,
        current_state: &str,
        status: medmesh_core::WorkflowStatus,
        context: &str,
    ) -> Result<(), WorkflowStoreError> {
        let mut instances = self.instances.lock().unwrap();
        let instance = instances.get_mut(&workflow_id).ok_or_else(|| {
            WorkflowStoreError::Storage(format!("no such workflow instance: {workflow_id}"))
        })?;
        instance.current_state = current_state.to_string();
        instance.status = status;
        instance.context = context.to_string();
        Ok(())
    }

    async fn get(
        &self,
        workflow_id: WorkflowId,
    ) -> Result<Option<WorkflowInstance>, WorkflowStoreError> {
        Ok(self.instances.lock().unwrap().get(&workflow_id).cloned())
    }
}

/// An in-memory `OutboxPort`.
#[derive(Default)]
pub struct MockOutbox {
    ops: Mutex<HashMap<OperationId, PendingOperation>>,
}

impl MockOutbox {
    pub fn new() -> Self {
        Self {
            ops: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl OutboxPort for MockOutbox {
    async fn enqueue(&self, op: PendingOperation) -> Result<(), OutboxError> {
        // A crash-safe caller may re-enqueue the same operation_id on resume — first write
        // wins, matching `SqliteOutbox`'s `ON CONFLICT DO NOTHING`.
        self.ops
            .lock()
            .unwrap()
            .entry(op.operation_id)
            .or_insert(op);
        Ok(())
    }

    async fn mark_confirmed(&self, operation_id: OperationId) -> Result<(), OutboxError> {
        if let Some(op) = self.ops.lock().unwrap().get_mut(&operation_id) {
            op.status = medmesh_core::PendingOperationStatus::Confirmed;
        }
        Ok(())
    }

    async fn mark_failed(&self, operation_id: OperationId, error: &str) -> Result<(), OutboxError> {
        let mut ops = self.ops.lock().unwrap();
        if let Some(op) = ops.get_mut(&operation_id) {
            op.status = medmesh_core::PendingOperationStatus::Failed;
            tracing::warn!(%operation_id, error, "pending operation marked failed");
        }
        Ok(())
    }

    async fn pending(&self) -> Result<Vec<PendingOperation>, OutboxError> {
        Ok(self
            .ops
            .lock()
            .unwrap()
            .values()
            .filter(|op| op.status == medmesh_core::PendingOperationStatus::Pending)
            .cloned()
            .collect())
    }
}

/// Every org is an active member — lets application-layer tests exercise workflows without a
/// real ledger; `medmesh-node` wires the real ledger-derived `SubstrateLedger` (M7/M8 T1).
#[derive(Default)]
pub struct MockMembership;

#[async_trait]
impl MembershipPort for MockMembership {
    async fn is_active_member(&self, _org: OrganizationId) -> bool {
        true
    }
}

/// Unused by M4's workflows (real export/import lands with M5's Orthanc adapter) but provided
/// so the app service can be constructed with every port mocked.
#[derive(Default)]
pub struct MockPacs;

#[async_trait]
impl PacsPort for MockPacs {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    async fn discover(&self) -> Result<Vec<crate::PacsStudyMetadata>, PacsError> {
        Ok(Vec::new())
    }

    async fn metadata(
        &self,
        local_pacs_reference: &str,
    ) -> Result<crate::PacsStudyMetadata, PacsError> {
        Err(PacsError::NotFound(local_pacs_reference.to_string()))
    }

    async fn export(&self, _local_pacs_reference: &str) -> Result<PathBuf, PacsError> {
        Err(PacsError::Unavailable)
    }

    async fn import(&self, _staged_path: &Path) -> Result<String, PacsError> {
        Err(PacsError::Unavailable)
    }

    async fn delete(&self, _local_pacs_reference: &str) -> Result<(), PacsError> {
        Err(PacsError::Unavailable)
    }
}

/// Unused by M4's workflows (bulk transfer lands with M6) but provided so the app service can
/// be constructed with every port mocked.
#[derive(Default)]
pub struct MockTransfer;

#[async_trait]
impl TransferPort for MockTransfer {
    async fn send(&self, transfer_id: TransferId) -> Result<(), TransferError> {
        Err(TransferError::SessionNotFound(transfer_id))
    }

    async fn receive(&self, transfer_id: TransferId) -> Result<(), TransferError> {
        Err(TransferError::SessionNotFound(transfer_id))
    }
}

/// An in-memory `TransferSessionStorePort` (M6 T1/T3).
#[derive(Default)]
pub struct MockTransferSessionStore {
    sessions: Mutex<HashMap<TransferId, TransferSessionRow>>,
}

impl MockTransferSessionStore {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl TransferSessionStorePort for MockTransferSessionStore {
    async fn create(&self, session: TransferSessionRow) -> Result<(), TransferSessionStoreError> {
        self.sessions
            .lock()
            .unwrap()
            .insert(session.transfer_id, session);
        Ok(())
    }

    async fn update_progress(
        &self,
        transfer_id: TransferId,
        bytes_transferred: u64,
        status: medmesh_core::TransferStatus,
    ) -> Result<(), TransferSessionStoreError> {
        let mut sessions = self.sessions.lock().unwrap();
        let session = sessions.get_mut(&transfer_id).ok_or_else(|| {
            TransferSessionStoreError::Storage(format!("no such transfer session: {transfer_id}"))
        })?;
        session.bytes_transferred = bytes_transferred;
        session.status = status;
        Ok(())
    }

    async fn get(
        &self,
        transfer_id: TransferId,
    ) -> Result<Option<TransferSessionRow>, TransferSessionStoreError> {
        Ok(self.sessions.lock().unwrap().get(&transfer_id).cloned())
    }

    async fn list_in_progress(&self) -> Result<Vec<TransferSessionRow>, TransferSessionStoreError> {
        use medmesh_core::TransferStatus;
        Ok(self
            .sessions
            .lock()
            .unwrap()
            .values()
            .filter(|s| {
                matches!(
                    s.status,
                    TransferStatus::Pending | TransferStatus::InProgress
                )
            })
            .cloned()
            .collect())
    }

    async fn list_all(&self) -> Result<Vec<TransferSessionRow>, TransferSessionStoreError> {
        Ok(self.sessions.lock().unwrap().values().cloned().collect())
    }
}

/// An in-memory `TransportPort` for a single simulated peer: whatever is `send`/`send_chunk`ed
/// is immediately queryable via `sent`/`sent_chunks`, and events pushed via `push_event` are
/// what `subscribe`'s receiver yields. No real network -- for unit-testing ports/adapters that
/// depend on `TransportPort` without a live swarm (M6's engine logic; real two-swarm proof
/// lives in `medmesh-transfer`'s own integration tests per ADR-0037).
pub struct MockTransportPort {
    sent: Mutex<Vec<(NodeId, Vec<u8>)>>,
    sent_chunks: Mutex<Vec<(NodeId, Vec<u8>)>>,
    events_tx: tokio::sync::broadcast::Sender<crate::transport::TransportEvent>,
}

impl Default for MockTransportPort {
    fn default() -> Self {
        let (events_tx, _) = tokio::sync::broadcast::channel(1024);
        Self {
            sent: Mutex::new(Vec::new()),
            sent_chunks: Mutex::new(Vec::new()),
            events_tx,
        }
    }
}

impl MockTransportPort {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sent_chunks(&self) -> Vec<(NodeId, Vec<u8>)> {
        self.sent_chunks.lock().unwrap().clone()
    }

    /// Pushes an event every current/future `subscribe()`r will see (broadcast semantics --
    /// like a real transport, an event pushed before anyone has subscribed is lost, not
    /// replayed; callers driving both sides of a test must subscribe (start `receive()`) before
    /// pushing, e.g. by polling `subscriber_count()`).
    pub fn push_event(&self, event: crate::transport::TransportEvent) {
        let _ = self.events_tx.send(event);
    }

    /// Number of live `subscribe()` receivers -- lets a test wait for a concurrently-spawned
    /// receiver to actually be listening before pushing events (tokio broadcast channels never
    /// replay history to a subscriber that arrives after the fact).
    pub fn subscriber_count(&self) -> usize {
        self.events_tx.receiver_count()
    }
}

#[async_trait]
impl crate::transport::TransportPort for MockTransportPort {
    async fn send(
        &self,
        peer: NodeId,
        payload: Vec<u8>,
    ) -> Result<(), crate::transport::TransportError> {
        self.sent.lock().unwrap().push((peer, payload));
        Ok(())
    }

    async fn send_chunk(
        &self,
        peer: NodeId,
        chunk: Vec<u8>,
    ) -> Result<(), crate::transport::TransportError> {
        self.sent_chunks.lock().unwrap().push((peer, chunk));
        Ok(())
    }

    async fn subscribe(
        &self,
    ) -> Result<
        tokio::sync::broadcast::Receiver<crate::transport::TransportEvent>,
        crate::transport::TransportError,
    > {
        Ok(self.events_tx.subscribe())
    }
}

/// An in-memory `ReplayGuardPort`. The real `SqliteReplayGuard` (M3 T3) is crash-safe; this
/// mock is not (state is lost when it drops) — fine for workflow tests that don't exercise
/// restart behavior.
#[derive(Default)]
pub struct MockReplayGuard {
    last_sequence: Mutex<HashMap<NodeId, u64>>,
    seen_messages: Mutex<std::collections::HashSet<MessageId>>,
}

impl MockReplayGuard {
    pub fn new() -> Self {
        Self {
            last_sequence: Mutex::new(HashMap::new()),
            seen_messages: Mutex::new(std::collections::HashSet::new()),
        }
    }
}

#[async_trait]
impl ReplayGuardPort for MockReplayGuard {
    async fn last_sequence(&self, sender: NodeId) -> Result<Option<u64>, ReplayGuardError> {
        Ok(self.last_sequence.lock().unwrap().get(&sender).copied())
    }

    async fn is_message_seen(&self, message_id: MessageId) -> Result<bool, ReplayGuardError> {
        Ok(self.seen_messages.lock().unwrap().contains(&message_id))
    }

    async fn advance(
        &self,
        sender: NodeId,
        sequence_number: u64,
        message_id: MessageId,
    ) -> Result<(), ReplayGuardError> {
        self.last_sequence
            .lock()
            .unwrap()
            .insert(sender, sequence_number);
        self.seen_messages.lock().unwrap().insert(message_id);
        Ok(())
    }
}

/// An in-memory `IdempotencyStorePort`. The first recorded result wins, matching the real
/// `SqliteIdempotencyStore` (M3 T3, ADR-0004).
#[derive(Default)]
pub struct MockIdempotencyStore {
    results: Mutex<HashMap<OperationId, String>>,
}

impl MockIdempotencyStore {
    pub fn new() -> Self {
        Self {
            results: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl IdempotencyStorePort for MockIdempotencyStore {
    async fn get_result(
        &self,
        operation_id: OperationId,
    ) -> Result<Option<String>, IdempotencyError> {
        Ok(self.results.lock().unwrap().get(&operation_id).cloned())
    }

    async fn record_result(
        &self,
        operation_id: OperationId,
        result_json: String,
    ) -> Result<(), IdempotencyError> {
        self.results
            .lock()
            .unwrap()
            .entry(operation_id)
            .or_insert(result_json);
        Ok(())
    }
}

/// An in-memory `LedgerSyncPort`.
#[derive(Default)]
pub struct MockLedgerSyncStore {
    cursor: Mutex<LedgerSyncCursor>,
}

impl MockLedgerSyncStore {
    pub fn new() -> Self {
        Self {
            cursor: Mutex::new(LedgerSyncCursor::default()),
        }
    }
}

#[async_trait]
impl LedgerSyncPort for MockLedgerSyncStore {
    async fn get_cursor(&self) -> Result<LedgerSyncCursor, LedgerSyncStoreError> {
        Ok(self.cursor.lock().unwrap().clone())
    }

    async fn advance_cursor(&self, cursor: LedgerSyncCursor) -> Result<(), LedgerSyncStoreError> {
        *self.cursor.lock().unwrap() = cursor;
        Ok(())
    }
}
