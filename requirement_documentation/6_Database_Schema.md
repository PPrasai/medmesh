# 06_DATABASE_SCHEMA.md (Final v1.1)

---

# 1. Purpose

This document defines the local persistence model for a MedMesh node.

The database is implemented using SQLite and serves only as a local operational store, not a system of record.

The authoritative system of record remains:
- The Consortium Ledger (global state)
- The PACS system (medical imaging data)

The database exists to ensure:
- Crash recovery
- Workflow continuity
- Transfer resilience
- Local caching
- Audit traceability
- Offline operation support

---

# 2. Design Principles

## 2.1 Local-First Storage

The system MUST continue functioning without network or ledger connectivity.

However, federation state changes MUST be persisted as pending operations until confirmed.

---

## 2.2 No Medical Image Storage

The database MUST NOT store:
- DICOM pixel data
- Raw imaging files
- Any PHI-bearing binary payload

Only metadata, hashes, and references are allowed.

---

## 2.3 Event Traceability

All critical state transitions MUST be traceable.

The system MUST be able to reconstruct:
- Who initiated an action
- When it was initiated
- What state it affected
- Whether it was completed or pending

---

## 2.4 Append-First Design (for critical tables)

Tables such as:
- audit_log
- pending_operations
- transfer_sessions

MUST prefer append-only semantics or immutable state transitions.

---

# 3. Core Entities

---

# 3.1 organizations

Represents trusted entities in the federation.

### Purpose
Identify hospitals or institutions participating in MedMesh.

### Lifecycle
Created when:
- Node is onboarded into federation

Updated when:
- Trust status changes

Never deleted (historical integrity preserved)

### Fields (conceptual)
- organization_id (UUID)
- name
- public_key
- trust_status (PENDING | TRUSTED | SUSPENDED)
- created_at

---

# 3.2 peers

Represents known MedMesh nodes.

### Purpose
Track network participants and their connectivity metadata.

### Lifecycle
Created on first handshake.
Updated on reconnection or key rotation.

### Fields
- peer_id
- organization_id
- public_key
- multiaddr
- last_seen
- connection_state

---

# 3.3 studies

Local metadata representation of imaging studies.

### Important Constraint
This is NOT the image.

This table bridges two identity domains:

- Federation domain identity (global)
- PACS domain identity (local)

### Fields
- federation_study_id (UUID used in ledger + protocol messages)
- local_pacs_reference (Orthanc ID / DICOM Study Instance UID)
- modality
- created_at
- source_pacs

### Lifecycle
Created when discovered via PACS adapter.
Updated when transferred or revoked.

---

# 3.4 access_grants

Represents active access permissions between organizations.

### Purpose
Derived from ledger events and local state.

### Fields
- grant_id
- federation_study_id
- from_org
- to_org
- status (ACTIVE | REVOKED | EXPIRED)
- granted_at
- revoked_at (nullable)

### Invariant
A grant is always derived from ledger-confirmed state or pending confirmation.

---

# 3.5 transfer_sessions

Tracks study transfer operations.

### Purpose
Represents one transfer attempt between nodes.

### Fields
- transfer_id
- federation_study_id
- from_peer
- to_peer
- status (PENDING | IN_PROGRESS | COMPLETED | FAILED)
- bytes_transferred
- total_bytes
- integrity_hash
- spool_path
- retry_count
- started_at
- completed_at

### Lifecycle
Created when transfer is initiated.
Updated during streaming.
Finalized after integrity verification.

---

# 3.6 pending_operations ⭐

Critical resilience backbone.

### Purpose
Stores all operations requiring:
- ledger confirmation
- retry
- deferred execution
- crash recovery

### Example operations
- GrantAccessRequested
- TransferCompletedPendingLedger
- StudyDeletionRequested
- AccessRevocationPending

### Fields
- operation_id
- operation_type
- payload (JSON)
- status (PENDING | CONFIRMED | FAILED)
- retry_count
- last_error
- created_at
- updated_at

### Invariant
Nothing is ever lost. Everything is recoverable.

---

# 3.7 workflow_instances

Represents business-level orchestration state machines.

### Purpose
Defines *what should happen* in a multi-step workflow (Saga pattern).

### Fields
- workflow_id
- workflow_type
- current_state
- federation_study_id
- context (JSON)
- status (RUNNING | COMPLETED | FAILED)
- started_at
- updated_at

### Relationship to pending_operations
- workflow_instances = orchestration state
- pending_operations = execution queue (outbox pattern)

These MUST remain conceptually separate.

---

# 3.8 audit_log

Immutable audit trail.

### Purpose
Local compliance and traceability.

### Fields
- event_id
- event_type
- actor
- federation_study_id
- timestamp
- metadata_hash
- ledger_reference (nullable)

### Invariant
Append-only. Never modified. Never deleted.

---

# 3.9 configuration

Persistent runtime configuration.

### Fields
- key
- value
- updated_at

### Additional Fields (Ledger Sync State)

To support efficient ledger reconciliation, the configuration table MUST include:

- last_processed_block_hash
- last_processed_event_id
- last_synced_at

### Invariant
Atomic updates only.

---

# 3.10 migrations

Tracks schema version history.

### Fields
- version
- applied_at

---

# 4. Relationships

Logical flow:

organizations
    ↓
peers
    ↓
studies
    ↓
access_grants
    ↓
transfer_sessions
    ↓
pending_operations
    ↓
workflow_instances
    ↓
audit_log

Note: These are conceptual relationships, not strict foreign key chains.

---

# 5. Transactional Boundaries

## Grant Access (atomic)
- access_grants
- pending_operations
- audit_log
- workflow_instances

## Transfer Completion (atomic)
- transfer_sessions
- pending_operations
- audit_log

## Study Deletion (atomic)
- studies (tombstone or logical delete)
- pending_operations
- audit_log

---

# 6. Recovery Model

On restart, the system MUST execute the following sequence:

1. Load pending_operations
2. Resume incomplete workflow_instances
3. Resume transfer_sessions using spool_path
4. Reconcile ledger state using:
   - last_processed_block_hash
   - last_processed_event_id
5. Validate filesystem spool directory
6. Garbage collection step:
   - Remove orphaned or terminal spool files
   - Clean FAILED or COMPLETED transfer artifacts
7. Rebuild in-memory state caches

The system MUST return to a consistent operational state without manual intervention.

---

# 7. Identity Mapping Invariant

Each study MUST maintain two distinct identifiers:

- federation_study_id → global identity (ledger + protocol)
- local_pacs_reference → PACS/Orthanc identity

These MUST NEVER be conflated.

This enables:
- PACS replacement
- cross-system migration
- federation independence

---

# 8. Integrity Rules

- No orphaned transfer_sessions
- No unresolved pending_operations after reconciliation
- No access_grants without ledger backing (once synced)
- No study without PACS origin
- No PHI in audit_log metadata
- No dangling spool_path artifacts after recovery

---

# 9. Storage Guarantees

SQLite MUST guarantee:
- ACID transactions
- crash-safe recovery
- deterministic state reconstruction

The system MUST assume disk failure is possible and recoverable via retry logic at higher layers.

---

# 10. Future Extensions

This schema MUST remain portable to:
- PostgreSQL
- embedded KV stores
- distributed storage systems

without requiring changes to application logic.

---

# 11. Summary

This schema defines the complete local persistence model of a MedMesh node.

It ensures:
- crash recovery
- workflow resilience
- strict identity separation
- audit traceability
- deterministic ledger reconciliation
- safe handling of large file transfers

It is the final foundational layer required before implementation begins.