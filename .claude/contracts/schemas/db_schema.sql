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
--
-- Protocol v2 (patient identity / accept-gate / emergency, decisions.md ADR-0023/0025/0027/
-- 0028/0029) adds: the `patients` FPID<->local-id mapping, `patient_aliases` (merge
-- reconciliation), `access_requests` (reason-for-access + emergency), `inbound_shares`
-- (push accept-gate), and columns on `studies`/`access_grants`/`audit_log` below. These carry
-- LOCAL PHI (national_patient_id, reason_for_access) that never leaves the org and never
-- reaches the ledger — same firewall as everywhere else in this file, just now explicit that
-- "local" tables MAY hold PHI while the ledger-facing event shapes (events.schema.json) never do.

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
  node_id          TEXT,                          -- domain NodeId (ADR-0037); NULL until a
                                                    -- handshake completes and the peer reaches
                                                    -- READY (mark_ready is the only writer).
                                                    -- Lets a workflow resolve "who signed this
                                                    -- inbound envelope" without a live in-memory
                                                    -- lookup (M8 T1 UC-2/UC-3).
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
  federation_patient_id TEXT,                     -- opaque FPID (ADR-0023); NULL until minted/matched.
                                                   -- No FK to patients(federation_patient_id): a
                                                   -- consumer may learn an FPID via chain discovery
                                                   -- (ADR-0026) before it has a local patients row.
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
  revoked_at          TEXT,
  expires_at          TEXT,                       -- optional grant TTL (ADR-0029); NULL = no expiry (v1 default)
  emergency           INTEGER NOT NULL DEFAULT 0, -- break-glass grant (ADR-0028); mirrors AccessGranted.emergency
  non_deterministic_match INTEGER NOT NULL DEFAULT 0, -- ADR-0048 [SAFETY]: this study was released
                                                   -- via a non-deterministic (no-national-ID)
                                                   -- patient match -- flagged so an auditor can find
                                                   -- every one without cross-referencing access_requests.
  consumer_node_id    TEXT                        -- operator-supplied at grant time (M8 T1, no peer
                                                   -- directory service exists yet), never ledger-carried
                                                   -- (the ledger only knows orgs, not nodes). Needed by the
                                                   -- Custodian to re-address the Consumer when an
                                                   -- asynchronous AcceptTransfer/RejectTransfer arrives for a
                                                   -- grant-first push (ADR-0025, UC-14, M8 T1 task j) --
                                                   -- in_response_to IS NOT NULL (pull) never needs this since
                                                   -- it streams synchronously off the grant call itself.
);

-- ── transfer_sessions ─────────────────────────────────────────────────────────
CREATE TABLE transfer_sessions (
  transfer_id         TEXT PRIMARY KEY,
  federation_study_id TEXT NOT NULL REFERENCES studies(federation_study_id),
  grant_id            TEXT NOT NULL REFERENCES access_grants(grant_id),
  from_peer           TEXT NOT NULL,
  to_peer             TEXT NOT NULL,
  direction           TEXT NOT NULL CHECK (direction IN ('OUTBOUND','INBOUND')),
  status              TEXT NOT NULL CHECK (status IN ('PENDING','IN_PROGRESS','COMPLETED','FAILED','ABORTED')),
                                                    -- ABORTED = a revoke/suspension cancelled an in-flight
                                                    -- stream (CONSOLE_design.md §10.3/§10.8); partial spool
                                                    -- is GC'd, never imported. Trigger wiring lands with
                                                    -- M8's live event loop (same pattern as ADR-0037).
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
  ledger_reference    TEXT,                       -- block/extrinsic ref once committed; nullable
  acting_user         TEXT                        -- caller-supplied user identity (ADR-0032, X-MedMesh-Acting-User);
                                                    -- nullable, local only. Non-human/remote triggers use the
                                                    -- system:<component> / remote:<org_id>[:<clinician_id>]
                                                    -- convention (ADR-0042) instead of leaving this NULL.
);

-- ── patients (LOCAL ONLY; may hold PHI) ───────────────────────────────────────
-- FPID <-> local patient mapping (ADR-0023). national_id_* is the deterministic match key when
-- present, modeled as (assigning_authority, value) per IHE XCPD -- a bare value collides across
-- schemes/jurisdictions (ADR-0041). This table NEVER leaves the org and is never exported to
-- the ledger.
CREATE TABLE patients (
  federation_patient_id       TEXT PRIMARY KEY,   -- opaque FPID (also on ledger, StudyRegistered)
  local_patient_id            TEXT,               -- the org's own MRN/patient id (PHI, local); NULL
                                                   -- for an FPID-only row minted from an identified
                                                   -- pull with no prior local record (UC-15) --
                                                   -- pending a later operator link. UNIQUE below
                                                   -- still holds: SQLite treats each NULL as distinct.
  national_id_assigning_authority TEXT,           -- issuing scheme/jurisdiction (ADR-0041); PHI-adjacent, local
  national_id_value           TEXT,               -- deterministic match key when present (PHI, local)
  created_at                  TEXT NOT NULL,
  UNIQUE (local_patient_id),
  CHECK ((national_id_assigning_authority IS NULL) = (national_id_value IS NULL))
);

-- ── patient_aliases ────────────────────────────────────────────────────────────
-- Mirrors on-ledger PatientMerged (ADR-0027) so local FPID lookups resolve alias -> canonical.
CREATE TABLE patient_aliases (
  alias_patient_id      TEXT PRIMARY KEY,
  canonical_patient_id  TEXT NOT NULL,
  merged_at             TEXT NOT NULL
);

-- ── access_requests (LOCAL ONLY; reason_for_access may be PHI-adjacent) ───────
-- Inbound/outbound requests carrying reason-for-access + emergency flag (ADR-0028/0029).
CREATE TABLE access_requests (
  request_id            TEXT PRIMARY KEY,
  direction             TEXT NOT NULL CHECK (direction IN ('INBOUND','OUTBOUND')),
  federation_patient_id TEXT,                     -- may be null until matched
  federation_study_id   TEXT,                     -- may be null for a pull before the study is known
  counterparty_org_id   TEXT NOT NULL REFERENCES organizations(organization_id),
  reason_for_access     TEXT,                     -- PHI-ish justification; LOCAL only
  emergency             INTEGER NOT NULL DEFAULT 0,
  status                TEXT NOT NULL CHECK (status IN ('PENDING','APPROVED','DENIED','EXPIRED')),
  requested_by_user     TEXT,                     -- acting user (ADR-0032)
  patient_matching_payload TEXT,                  -- JSON-serialized PatientMatchingPayload
                                                   -- (UC-15, ADR-0023); PHI, LOCAL only, peer-to-peer
                                                   -- carried, never on-ledger (ADR-0024).
  match_type            TEXT CHECK (match_type IN ('DETERMINISTIC','NON_DETERMINISTIC')),
                                                   -- NULL until matched. DETERMINISTIC = national_id
                                                   -- present, resolved automatically; NON_DETERMINISTIC
                                                   -- = operator manually confirmed from demographics
                                                   -- (ADR-0048 two-person-review gate applies).
  matched_by_user       TEXT,                     -- acting user who confirmed a NON_DETERMINISTIC
                                                   -- match (ADR-0032/ADR-0048); NULL for DETERMINISTIC
                                                   -- (no human involved) or unmatched.
  created_at            TEXT NOT NULL
);

-- ── inbound_shares (push accept-gate, ADR-0025) ───────────────────────────────
-- A pending push (AccessGranted on the grant-first path) awaiting the recipient operator's
-- AcceptTransfer/RejectTransfer before any bytes stream.
CREATE TABLE inbound_shares (
  grant_operation_id    TEXT PRIMARY KEY,         -- the AccessGranted being offered
  federation_study_id   TEXT NOT NULL REFERENCES studies(federation_study_id),
  from_org              TEXT NOT NULL REFERENCES organizations(organization_id),
  custodian_node_id     TEXT NOT NULL,            -- captured from the inbound AccessGranted
                                                    -- envelope's sender_node_id (M8 T1 UC-14, task
                                                    -- j/k) -- re-addresses the Custodian for
                                                    -- AcceptTransfer/RejectTransfer without an
                                                    -- operator-supplied node_id or a directory
                                                    -- lookup by org.
  status                TEXT NOT NULL CHECK (status IN ('PENDING_ACCEPT','ACCEPTED','REJECTED','EXPIRED','WITHDRAWN')),
                                                    -- WITHDRAWN = the custodian revoked the offered push
                                                    -- while still PENDING_ACCEPT (CONSOLE_design.md §10.3).
                                                    -- Endpoint + trigger wiring land with M8's live wiring,
                                                    -- same pattern as accept/reject (M6 T5).
  expires_at            TEXT,                     -- push TTL (ADR-0025, config sharing.push_accept_ttl_ms)
  decided_by_user       TEXT,                     -- acting user (ADR-0032)
  created_at            TEXT NOT NULL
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
--   * No inbound_shares row survives past its expires_at without transitioning out of
--     PENDING_ACCEPT (push accept-gate TTL, ADR-0025).
--   * patient_aliases.alias_patient_id never also appears as a live (non-aliased)
--     federation_patient_id elsewhere (a merged FPID always resolves through the alias table).
--   * No PHI (patient name, DOB, etc.) in patients/access_requests beyond the documented
--     local_patient_id/national_patient_id/reason_for_access columns -- and none of those three
--     columns, nor any patients/access_requests row, is ever exported to the ledger.
