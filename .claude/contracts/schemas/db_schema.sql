-- MedMesh local persistence contract (SQLite) — the executable form of the local store.
-- Authoritative over the original Database Schema doc. Applies the review fixes:
--   * NO `configuration` table; immutable config is in-memory only (ADR-0013).
--   * Mutable ledger cursor lives in `ledger_sync_state` (ADR-0013).
--   * organizations.trust_status is a ledger-derived CACHE, not authoritative (ADR-0007).
--   * federation_study_id vs local_pacs_reference kept strictly distinct (identity mapping).
--   * NO PHI / DICOM pixel data anywhere (PHI firewall). Only ids, hashes, references, state.
-- The local DB is an OPERATIONAL store, not a system of record: the ledger owns global state,
-- the PACS owns images. Critical tables are append-first / immutable-transition.
-- sqlx runs these as ordered migrations; medmesh-storage asserts the integrity rules below.

PRAGMA foreign_keys = ON;
PRAGMA journal_mode = WAL;

-- ── organizations ─────────────────────────────────────────────────────────────
-- Trusted entities in the federation. trust_status is a READ-THROUGH CACHE of the
-- ledger-derived membership (ADR-0007); the ledger is authoritative. Never deleted.
CREATE TABLE organizations (
  organization_id TEXT PRIMARY KEY,               -- UUID
  name            TEXT NOT NULL,
  public_key      TEXT NOT NULL,                  -- org authority key (hex)
  trust_status    TEXT NOT NULL CHECK (trust_status IN ('PENDING','TRUSTED','SUSPENDED')),
  ledger_height   INTEGER NOT NULL DEFAULT 0,     -- ledger height this cache row reflects
  created_at      TEXT NOT NULL
);

-- ── peers ─────────────────────────────────────────────────────────────────────
CREATE TABLE peers (
  peer_id          TEXT PRIMARY KEY,              -- libp2p PeerId (node identity)
  organization_id  TEXT NOT NULL REFERENCES organizations(organization_id),
  public_key       TEXT NOT NULL,                 -- node identity key (hex)
  multiaddr        TEXT NOT NULL,
  last_seen        TEXT,
  connection_state TEXT NOT NULL CHECK (connection_state IN
                     ('DISCONNECTED','CONNECTING','HANDSHAKE','AUTHENTICATED','READY'))
);

-- ── studies ───────────────────────────────────────────────────────────────────
-- Bridges two identity domains. NOT the image. Identity-mapping invariant:
-- federation_study_id (global) and local_pacs_reference (local) are DISTINCT and never
-- conflated. `modality` is non-PHI technical metadata; no patient fields permitted.
CREATE TABLE studies (
  federation_study_id TEXT PRIMARY KEY,           -- UUID; ledger + protocol identity
  local_pacs_reference TEXT NOT NULL,             -- Orthanc ID / Study Instance UID (stays local)
  custodian_org_id    TEXT NOT NULL REFERENCES organizations(organization_id),
  modality            TEXT,                       -- e.g. 'CT' (technical, non-PHI)
  source_pacs         TEXT NOT NULL,
  tombstoned          INTEGER NOT NULL DEFAULT 0, -- logical delete on managed-copy removal
  created_at          TEXT NOT NULL,
  UNIQUE (local_pacs_reference, source_pacs)
);

-- ── access_grants ─────────────────────────────────────────────────────────────
-- Derived from ledger events + local pending confirmation. A grant is always backed by
-- ledger-confirmed state or an in-flight pending_operation.
CREATE TABLE access_grants (
  grant_id            TEXT PRIMARY KEY,           -- = the AccessGranted operation_id
  federation_study_id TEXT NOT NULL REFERENCES studies(federation_study_id),
  from_org            TEXT NOT NULL REFERENCES organizations(organization_id),  -- custodian
  to_org              TEXT NOT NULL REFERENCES organizations(organization_id),  -- consumer
  in_response_to      TEXT,                       -- TransferRequested operation_id, or NULL (grant-first)
  status              TEXT NOT NULL CHECK (status IN ('ACTIVE','REVOKED','EXPIRED')),
  granted_at          TEXT NOT NULL,
  revoked_at          TEXT
);

-- ── transfer_sessions ─────────────────────────────────────────────────────────
CREATE TABLE transfer_sessions (
  transfer_id         TEXT PRIMARY KEY,
  federation_study_id TEXT NOT NULL REFERENCES studies(federation_study_id),
  grant_id            TEXT NOT NULL REFERENCES access_grants(grant_id),
  from_peer           TEXT NOT NULL,
  to_peer             TEXT NOT NULL,
  direction           TEXT NOT NULL CHECK (direction IN ('OUTBOUND','INBOUND')),
  status              TEXT NOT NULL CHECK (status IN ('PENDING','IN_PROGRESS','COMPLETED','FAILED')),
  negotiated_chunk_size INTEGER NOT NULL,         -- per-session, within config [min,max] (ADR-0009)
  bytes_transferred   INTEGER NOT NULL DEFAULT 0,
  total_bytes         INTEGER,
  integrity_hash      TEXT,                       -- SHA-256 over canonical payload (ADR-0008)
  spool_path          TEXT NOT NULL,
  retry_count         INTEGER NOT NULL DEFAULT 0,
  started_at          TEXT NOT NULL,
  completed_at        TEXT
);

-- ── pending_operations (resilience backbone / outbox) ─────────────────────────
-- Everything requiring ledger confirmation, retry, deferred execution, or crash recovery.
-- Append-first; status transitions only. Nothing is ever lost.
CREATE TABLE pending_operations (
  operation_id   TEXT PRIMARY KEY,                -- also the idempotency key
  operation_type TEXT NOT NULL,                   -- e.g. 'AccessGranted','TransferCompleted'
  payload        TEXT NOT NULL,                   -- JSON; NO PHI
  status         TEXT NOT NULL CHECK (status IN ('PENDING','CONFIRMED','FAILED')),
  retry_count    INTEGER NOT NULL DEFAULT 0,
  last_error     TEXT,
  created_at     TEXT NOT NULL,
  updated_at     TEXT NOT NULL
);

-- ── idempotency_results ───────────────────────────────────────────────────────
-- Crash-safe home for "return the original result for a repeated operation_id" (ADR-0004).
CREATE TABLE idempotency_results (
  operation_id  TEXT PRIMARY KEY,
  result_json   TEXT NOT NULL,                    -- the original result; NO PHI
  created_at    TEXT NOT NULL
);

-- ── replay_state ──────────────────────────────────────────────────────────────
-- Per-peer monotonic sequence + seen message ids for replay protection (ADR-0004).
CREATE TABLE replay_state (
  sender_node_id     TEXT PRIMARY KEY,
  last_sequence      INTEGER NOT NULL,
  updated_at         TEXT NOT NULL
);
CREATE TABLE seen_messages (
  message_id  TEXT PRIMARY KEY,
  seen_at     TEXT NOT NULL
);

-- ── workflow_instances (saga orchestration) ───────────────────────────────────
-- WHAT should happen (state machine). Distinct from pending_operations (the execution
-- queue / outbox). These two remain conceptually separate.
CREATE TABLE workflow_instances (
  workflow_id         TEXT PRIMARY KEY,
  workflow_type       TEXT NOT NULL,
  current_state       TEXT NOT NULL,
  federation_study_id TEXT REFERENCES studies(federation_study_id),
  context             TEXT NOT NULL,              -- JSON; NO PHI
  status              TEXT NOT NULL CHECK (status IN ('RUNNING','COMPLETED','FAILED')),
  started_at          TEXT NOT NULL,
  updated_at          TEXT NOT NULL
);

-- ── audit_log (immutable, append-only) ────────────────────────────────────────
-- Local compliance + traceability. Never modified, never deleted. NO PHI in metadata.
CREATE TABLE audit_log (
  event_id            TEXT PRIMARY KEY,
  event_type          TEXT NOT NULL,              -- on-ledger OR local audit event name
  actor               TEXT NOT NULL,
  federation_study_id TEXT,
  timestamp           TEXT NOT NULL,
  metadata_hash       TEXT,                       -- hash of details; NOT the details themselves
  ledger_reference    TEXT                        -- block/extrinsic ref once committed; nullable
);

-- ── ledger_sync_state (the ONLY mutable "config-like" runtime state) ──────────
-- Replaces the old `configuration` table's sync fields (ADR-0013). Single row.
CREATE TABLE ledger_sync_state (
  id                       INTEGER PRIMARY KEY CHECK (id = 1),
  last_processed_block_hash TEXT,
  last_processed_event_id   TEXT,
  last_synced_at            TEXT
);

-- ── migrations ────────────────────────────────────────────────────────────────
CREATE TABLE migrations (
  version    INTEGER PRIMARY KEY,
  applied_at TEXT NOT NULL
);

-- Integrity rules asserted by medmesh-storage tests (recovery + invariants):
--   * No orphaned transfer_sessions (each references a study + grant).
--   * No unresolved pending_operations after reconciliation.
--   * No access_grants without ledger backing once synced.
--   * No study without a PACS origin (source_pacs NOT NULL).
--   * No PHI in audit_log metadata (only metadata_hash).
--   * No dangling spool_path artifacts after recovery GC.
--   * federation_study_id and local_pacs_reference never equal / never conflated.
