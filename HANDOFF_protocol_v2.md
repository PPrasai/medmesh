# MedMesh Protocol v2 — implementation handoff (for the node build agent)

> **STATUS**
> - **Apply now (this document):** the backend protocol-v2 decisions below. Fold them into
>   `.claude/specs` + `.claude/contracts` with the `update-spec` skill, then re-plan the
>   remaining node milestones (§7). These change the protocol, ledger, and local data model —
>   the layers you are building.
> - **Deferred (do NOT build or spec yet):** the per-org **Console** (frontend SPA) and its
>   **Console API** (a TypeScript/Node backend-for-frontend). Frontend specifics aren't decided;
>   the Console API will be written *together with* the frontend later. The node keeps its current
>   operator-token admin API (ADR-0012) for now. §8 records what's known so it isn't lost.
> - **Everything ships dockerized** (§6).
>
> The concrete JSON/SQL/config blocks below are illustrative shapes to apply — keep your house
> style and the `unevaluatedProperties: false` pattern; validate every contract in the gate.
> Author test vectors and OpenAPI entries **per primitive / per endpoint as you implement**
> (the as-you-go discipline), not all up front.

---

## 1. ADRs to add (prepend to `decisions.md`, newest first — numbering continues from ADR-0021)

### ADR-0022 — Frontend reinstated as a planned future track (supersedes ADR-0018)
- Context: ADR-0018 said "no frontend." We now will build one, but it is still in design.
- Decision: A **per-org Console (SPA) + Console API (TS/Node BFF)** is planned as a *future*
  track, co-located in the org's trust boundary. It is **not** built or specced-to-implement
  yet. The node keeps the operator-token admin API (ADR-0012) unchanged for now.
- Rules out: treating "no frontend" as final; building console code during the node milestones.
- Status: accepted (supersedes ADR-0018)

### ADR-0023 — Federation Patient ID (FPID)
- Context: sharing and "follow the chain" need a stable cross-org patient handle without PHI on
  the ledger.
- Decision: an **opaque per-patient UUID (FPID)**, minted by the custodian on first federation of
  a patient. Each org keeps a **local** `local_patient_id ↔ FPID` mapping (may hold national ID
  locally); that mapping never leaves the org. FPID **is placed on the ledger** as a field of
  `StudyRegistered` so any holder of an FPID can discover the other custodians (chain discovery,
  ADR-0026). Matching to a local patient: national/regional patient ID = deterministic; absent
  that, the **recipient operator confirms** the match from demographics carried with the payload.
- Rules out: raw MRN/StudyUID on the ledger; silent fuzzy auto-linking.
- Status: accepted

### ADR-0024 — PHI routing: peer-to-peer for PHI, opaque-only on the ledger
- Decision: the DICOM payload (carries name/DOB/sex/national ID) **and** pull-request matching
  data travel **peer-to-peer** only. The ledger carries **opaque** values only: FPID,
  federation_study_id, org ids, event types, timestamps, hashes, signatures, merge mappings.
- Rules out: demographics or matching data in any on-ledger event.
- Status: accepted

### ADR-0025 — Push has an accept-gate (pull does not)
- Decision: on the **push** (grant-first) path, `AccessGranted` only *authorizes*; the recipient
  must issue **`AcceptTransfer`** before the stream begins (or `RejectTransfer`). On the **pull**
  (request-first) path the request is the acceptance, so a grant streams directly. Adds a
  "pending inbound" state to the transfer state machine (M6). Accept/Reject stay **peer-to-peer
  messages**, not on-ledger; the ledger still records only `TransferCompleted` (success).
- Rules out: a grant auto-streaming on the push path.
- Status: accepted

### ADR-0026 — Chained fan-out by FPID (non-transitive, emergency-honored)
- Decision: a consumer holding an FPID queries the ledger for all custodians of that FPID and
  sends **independent** pull requests to each — a **flat fan-out, not recursive relay**. Each
  custodian authorizes independently (**non-transitive trust**); partial fulfillment is normal.
  **Emergency requests (ADR-0028) are honored across the chain.**
- Rules out: relaying a received managed copy; transitive auto-grant.
- Status: accepted

### ADR-0027 — Federated patient merge
- Decision: a node's operator that detects two FPIDs are the same person sends **`RequestMerge`**
  (PHI evidence peer-to-peer); the counterpart operator **`AcceptMerge`/`RejectMerge`**
  (mutual, dual-signed). On agreement a canonical FPID is chosen deterministically (the other an
  alias) and a **`PatientMerged`** event is committed to the ledger (opaque `alias → canonical`)
  so all members reconcile. v1: pairwise, operator-confirmed, no automatic un-merge/split.
- Rules out: unilateral merge; auto un-merge in v1.
- Status: accepted

### ADR-0028 — Emergency / break-glass (custodian opt-in)
- Decision: a consumer-initiated **emergency pull** with a mandatory structured justification. If
  the custodian node has **emergency auto-release enabled** (opt-in), it auto-grants,
  **auto-accepts** (skips the gate), and streams; otherwise it queues flagged URGENT. Safeguards:
  requesting-user identity recorded; an **on-ledger emergency flag** on `AccessGranted`; immediate
  operator notification; **time-boxed access** (short auto-revoke); a mandatory post-hoc review.
- Rules out: consumer forcing release; always-on federation-wide auto-release.
- Status: accepted

### ADR-0029 — Reason-for-access + consent withdrawal
- Decision: every identified request carries a **reason-for-access + attestation**, stored
  **locally in the audit log**; optionally an on-ledger **hash** of it (config toggle, **default
  off**). Consent withdrawal is an operator action **"revoke all active grants for this FPID."**
  A patient-facing data-management app is future/separate.
- Rules out: unattributed access; PHI reason text on the ledger.
- Status: accepted

### ADR-0030 — No de-identification; whole-study granularity
- Decision: drop de-identification entirely (a CT reconstructs the patient regardless). All shares
  are full-fidelity identified. Sharing granularity is the **whole study** (no per-series/instance)
  in v1.
- Rules out: a de-id lane; partial-study sharing in v1.
- Status: accepted

### ADR-0031 — Governance is out of node/console scope
- Decision: admit/suspend/remove member orgs and key rotation move to a **separate governance
  app** (future). For now, membership changes are made via **direct ledger/admin API / genesis**.
  The node only needs to **read** ledger-derived membership. **M7's membership task shrinks to
  read-only** — no governance commands/UI in the node.
- Rules out: membership-management workflows in this node.
- Status: accepted

### ADR-0032 — User attribution flows Console API → node → local audit
- Decision: because the node sees a single operator token, the acting **user identity** must be
  passed by the caller (a request header, e.g. `X-MedMesh-Acting-User`) and recorded by the node
  in its **local** `audit_log` (never on the ledger). Reason-for-access and break-glass records
  reference this actor.
- Rules out: an audit trail that attributes everything to "the operator."
- Status: accepted

### ADR-0033 — PACS access standardized on DICOMweb
- Decision: add a **`dicomweb`** PACS backend (QIDO-RS / WADO-RS / STOW-RS) alongside `orthanc`,
  so self-hosted and managed/SaaS PACS are one code path differing only by base URL + auth. The
  `medmesh-pacs` port stays PACS-agnostic; `backend_type` selects the client.
- Rules out: hard-coding Orthanc REST as the only PACS.
- Status: accepted

### ADR-0034 — Protocol-v2 vocabulary (extends ADR-0001)
- Decision: Commands add `RequestMerge`, `AcceptMerge`, `RejectMerge`; on-ledger events add
  `PatientMerged`; `StudyRegistered` gains `federation_patient_id`; `AccessGranted` gains an
  `emergency` flag and an optional `reason_for_access_hash`; the transfer-request path gains an
  `emergency` flag. `AcceptTransfer`/`RejectTransfer` gain push-gate semantics (names unchanged).
- Rules out: silent divergence of the vocabulary from the contracts.
- Status: accepted

---

## 2. Contract deltas (apply into `.claude/contracts/`)

### 2a. `events.schema.json`
- `Command.enum` **+=** `"RequestMerge", "AcceptMerge", "RejectMerge"`.
- `OnLedgerEvent.enum` **+=** `"PatientMerged"`.
- `StudyRegistered.properties` **+=**
  `"federation_patient_id": { "$ref": "#/$defs/Uuid", "description": "Opaque FPID; enables chain discovery (ADR-0023/0026)." }`
  and add `"federation_patient_id"` to its `required`.
- `AccessGranted.properties` **+=**
  `"emergency": { "type": "boolean", "default": false, "description": "Break-glass grant (ADR-0028)." }`,
  `"reason_for_access_hash": { "oneOf": [{ "$ref": "#/$defs/Sha256Hex" }, { "type": "null" }], "description": "Optional; off by default (ADR-0029)." }`.
- New `$def` **`PatientMerged`** — note it is patient-level, so it does **not** extend
  `LedgerEventBase` (no `federation_study_id`). Own required set:
  ```json
  "PatientMerged": {
    "type": "object",
    "required": ["event_type","operation_id","writer_org_id","timestamp","writer_signature",
                 "alias_patient_id","canonical_patient_id","counterparty_org_id","counterparty_signature"],
    "properties": {
      "event_type": { "const": "PatientMerged" },
      "operation_id": { "$ref": "#/$defs/Uuid" },
      "writer_org_id": { "$ref": "#/$defs/Uuid" },
      "counterparty_org_id": { "$ref": "#/$defs/Uuid" },
      "timestamp": { "$ref": "#/$defs/Timestamp" },
      "protocol_version": { "type": "string", "pattern": "^\\d+\\.\\d+\\.\\d+$", "default": "1.0.0" },
      "alias_patient_id": { "$ref": "#/$defs/Uuid", "description": "FPID being retired." },
      "canonical_patient_id": { "$ref": "#/$defs/Uuid", "description": "Surviving FPID." },
      "writer_signature": { "$ref": "#/$defs/SignatureHex" },
      "counterparty_signature": { "$ref": "#/$defs/SignatureHex", "description": "Dual-sign: both orgs agree (ADR-0027)." }
    },
    "unevaluatedProperties": false
  }
  ```
- `ledgerOwnership.const` **+=** `"PatientMerged": "Custodian"` (either party may be the writer;
  the writer is the initiator, counterparty co-signs — document this nuance in spec 05 §8).
- (Transfer-session control messages `RequestMerge`/`AcceptMerge`/`RejectMerge` and the
  emergency-flagged request are **peer-to-peer**; add them to `message_envelope.schema.json`'s
  `message_type` enum and, where they carry a body, to `transfer_session.schema.json` /a new
  `merge_session.schema.json`. Matching PHI stays in the P2P body, never the envelope's opaque
  fields.)

### 2b. `db_schema.sql` (add tables + columns; all local, PHI allowed locally, never exported to ledger)
```sql
-- FPID ↔ local patient mapping (national_id may live here; LOCAL ONLY)
CREATE TABLE patients (
  federation_patient_id TEXT PRIMARY KEY,     -- opaque FPID (also on ledger)
  local_patient_id      TEXT NOT NULL,        -- the org's own MRN/patient id (PHI, local)
  national_patient_id   TEXT,                 -- deterministic match key when present (PHI, local)
  created_at            TEXT NOT NULL,
  UNIQUE (local_patient_id)
);
-- merge aliases (mirrors on-ledger PatientMerged so lookups resolve to canonical)
CREATE TABLE patient_aliases (
  alias_patient_id      TEXT PRIMARY KEY,
  canonical_patient_id  TEXT NOT NULL,
  merged_at             TEXT NOT NULL
);
-- inbound/outbound access requests (reason-for-access + emergency)
CREATE TABLE access_requests (
  request_id            TEXT PRIMARY KEY,
  direction             TEXT NOT NULL CHECK (direction IN ('INBOUND','OUTBOUND')),
  federation_patient_id TEXT,                 -- may be null until matched
  federation_study_id   TEXT,                 -- may be null for a pull before the study is known
  counterparty_org_id   TEXT NOT NULL,
  reason_for_access     TEXT,                 -- PHI-ish justification; LOCAL only
  emergency             INTEGER NOT NULL DEFAULT 0,
  status                TEXT NOT NULL CHECK (status IN ('PENDING','APPROVED','DENIED','EXPIRED')),
  requested_by_user     TEXT,                 -- acting user (ADR-0032)
  created_at            TEXT NOT NULL
);
-- pending inbound push awaiting operator accept (accept-gate, ADR-0025)
CREATE TABLE inbound_shares (
  grant_operation_id    TEXT PRIMARY KEY,     -- the AccessGranted being offered
  federation_study_id   TEXT NOT NULL,
  from_org              TEXT NOT NULL,
  status                TEXT NOT NULL CHECK (status IN ('PENDING_ACCEPT','ACCEPTED','REJECTED','EXPIRED')),
  expires_at            TEXT,                 -- push TTL (ADR-0025)
  decided_by_user       TEXT,
  created_at            TEXT NOT NULL
);
-- studies: add the FPID association
ALTER TABLE studies ADD COLUMN federation_patient_id TEXT;   -- links a local study to its FPID
-- access_grants: add optional expiry (grant TTL, default off) + emergency
ALTER TABLE access_grants ADD COLUMN expires_at TEXT;        -- nullable = no expiry
ALTER TABLE access_grants ADD COLUMN emergency  INTEGER NOT NULL DEFAULT 0;
-- audit_log: add acting-user attribution (ADR-0032)
ALTER TABLE audit_log ADD COLUMN acting_user TEXT;
```
(Express these as ordered `sqlx` migrations, not literal ALTERs on the frozen v1 CREATE if that
suits your migration model — the point is the resulting schema.)

### 2c. `config.schema.json`
- `pacs.backend_type.enum` **+=** `"dicomweb"`.
- New top-level `"sharing"` object (add to `required`):
  ```json
  "sharing": {
    "type": "object", "additionalProperties": false,
    "required": ["push_accept_ttl_ms", "emergency_auto_release", "reason_for_access_ledger_hash"],
    "properties": {
      "push_accept_ttl_ms": { "type": "integer", "minimum": 60000, "description": "Unaccepted push auto-revokes after this (ADR-0025)." },
      "grant_ttl_ms": { "type": ["integer","null"], "minimum": 60000, "description": "Optional accepted-grant expiry; null = off (ADR-0029/v1 default)." },
      "emergency_auto_release": { "type": "boolean", "description": "Custodian opt-in for break-glass auto-grant (ADR-0028)." },
      "emergency_access_ttl_ms": { "type": "integer", "minimum": 60000, "description": "Time-box for emergency-granted access." },
      "reason_for_access_ledger_hash": { "type": "boolean", "description": "Also commit a hash of the reason on-ledger (ADR-0029, default false)." }
    }
  }
  ```

### 2d. New / extended test vectors (author as you implement)
- Extend `ledger_invariants.vectors.json`: `PatientMerged` accepted only when dual-signed and both
  FPIDs exist; after merge, events referencing the alias resolve to canonical; `StudyRegistered`
  requires `federation_patient_id`.
- New `patient_sharing_v2.vectors.json`: accept-gate (grant → pending → accept → transfer;
  grant → reject → no transfer; grant → TTL expiry → auto-revoke), chain fan-out (partial
  fulfillment; non-transitive), emergency (opt-in auto-release + time-box; opt-out → queued).

---

## 3. New use-cases (add to `01_use_cases.md`, mark ★ where critical)
- **UC — Push with accept-gate ★:** custodian grants → recipient sees pending inbound → operator
  accepts → study streams & imports; reject or TTL-expiry → nothing transfers.
- **UC — Pull with patient matching ★:** consumer requests by national ID or demographics (P2P) +
  reason-for-access → custodian operator matches locally, grants (or routes to a clinician) →
  streams.
- **UC — Follow the chain ★:** consumer holding an FPID fans out independent pulls to all
  custodians of that FPID; per-org partial fulfillment.
- **UC — Federated merge ★:** operator detects a duplicate → RequestMerge (P2P evidence) →
  counterparty AcceptMerge → PatientMerged on ledger → both reconcile to canonical FPID.
- **UC — Emergency / break-glass ★ (failure+audit):** emergency pull; auto-released only if the
  custodian opted in; on-ledger emergency flag, time-boxed, post-hoc review recorded.
- **UC — Consent withdrawal:** operator revokes all active grants for an FPID in one action.

---

## 4. Protocol behavior to fold into `05_protocol_and_ledger.md`
- **§ Accept-gate:** define the push flow `GrantAccess → (recipient) pending inbound →
  AcceptTransfer → stream → TransferCompleted`, vs pull `RequestTransfer → GrantAccess → stream`.
  Accept/Reject are P2P; `TransferCompleted` is the only on-ledger record of a successful push.
- **§ Patient identity (FPID):** minting, local mapping, on-ledger placement on `StudyRegistered`,
  matching rules (national ID deterministic; else operator-confirmed).
- **§ PHI routing:** the P2P-vs-opaque-ledger split (ADR-0024) as an explicit invariant.
- **§ Chain discovery:** the "custodians for FPID" ledger read + independent fan-out.
- **§ Merge:** RequestMerge/AcceptMerge/RejectMerge + PatientMerged, dual-sign, alias→canonical
  reconciliation, the writer/counterparty ownership nuance for §8's table.
- **§ Emergency:** custodian opt-in, on-ledger flag, time-box, post-hoc review.
- **§ Reason-for-access & consent withdrawal:** local audit + optional on-ledger hash; revoke-all.
- Refresh the §8 ledger-ownership table and §9 validation invariants to include `PatientMerged`
  and the `federation_patient_id` requirement. Update `00_overview.md` (FPID-on-ledger trade-off,
  no-de-id, governance-out) and `07_security.md` (PHI-routing invariant, emergency safeguards,
  the acknowledged opaque cross-org linkage from FPID-on-ledger).

## 5. Milestone re-plan (sequence to avoid rework)
1. **FPID bounded refactor first.** Introduce `federation_patient_id` into `medmesh-core`,
   `medmesh-storage` (the tables/columns above), and `events.schema` **before** M5/M6/M7 build on
   them. Add the `patients` mapping + `MembershipPort` stays read-only.
2. **M5 (PACS):** implement the `orthanc` adapter **and** add the `dicomweb` backend (ADR-0033)
   behind the same port; the export/import canonical-payload path is unchanged.
3. **M6 (transfer):** add the **accept-gate** state (`inbound_shares`, pending → accept/reject →
   stream), push TTL auto-revoke, and suspension-cancels-in-flight.
4. **M7 (ledger):** add `PatientMerged` + FPID to the pallet/runtime; **membership is read-only**
   (ADR-0031); wire merge + emergency flags. **Keep it spike-first (ADR-0017).** Vector-drive the
   new rules so the on-chain validator and the application derivation fold agree.
5. **M8 (hardening):** end-to-end ★ flows incl. accept-gate, merge, emergency, chain fan-out;
   dockerized stack smoke (§6).
- Pin the new derived state with state-transition tests (CLAUDE.md §1a): the "pending inbound"
  count and chain fan-out per-org fulfillment counts.

## 6. Dockerization (required, not optional)
The whole stack must run dockerized for testing and deployment, per CLAUDE.md §5c (two compose
files, both smoke-tested):
- `app/docker-compose.yml` (dev) brings up the **two-node federation** + each node's **PACS**
  (Orthanc container, or a `dicomweb` mock) + a `--dev` **Substrate** node, one command up.
- `app/docker-compose.prod.yml` (deployed): named volumes, restart policies, healthchecks,
  secrets via env, only public ports exposed.
- The verify gate's integration step boots the compose stack and smokes `GET /health` on each
  node (build success ≠ running app). `.dockerignore` excludes `**/target`, spool, `.env*`.
- When the Console + Console API arrive later, they get their own service(s) in the same compose
  files (parity rule) — not now.

## 7. How to apply
- Use the `update-spec` skill: prepend §1 ADRs to `decisions.md`; apply §2 contract deltas;
  fold §3 use-cases and §4 behavior into the specs; re-plan per §5 (a new
  `specs/plans/09_protocol-v2.md` is reasonable, plus edits to the M5–M8 plans).
- **Contracts + OpenAPI are per-primitive / per-endpoint as you implement** (the as-you-go
  discipline): every new endpoint lands in `openapi/admin_api.yaml` in the same task with a
  handler-conformance test; every new ledger primitive lands in `events.schema` +
  `ledger_invariants` with a test. No primitive/endpoint ships undocumented.
- Run the verify gate green after each task; one commit per task naming its acceptance check.
- Nothing here changes the v1 invariants you've already shipped (PHI-off-ledger, deterministic
  derivation, bounded-memory streaming, idempotency, hexagonal boundaries) — v2 extends them.

## 8. Deferred — Console + Console API (design notes only; build later with the frontend)
Recorded so it isn't lost; **do not implement now**.
- **Per-org Console (SPA) + Console API (TypeScript/Node BFF)**, co-located in the org's trust
  boundary. The Console talks only to the Console API; the Console API talks to (a) the node admin
  API for federation actions/monitoring and (b) the PACS via **DICOMweb** for the worklist/PHI.
  The browser never holds PACS/node credentials.
- Console API must be **well-architected, modular, extensible, with unit + integration tests**,
  and dockerized as its own compose service (added to both compose files under the parity rule).
- It owns login/session + the **additive** roles (Clinician/Operator/Auditor; Governance is the
  separate app), enforces "clinician proposes / operator commits," and passes the acting-user
  identity to the node (ADR-0032).
- MVP (Phase 1) = the everyday sharing loop for a single node (worklist + register, propose →
  grant/push, pull request + reason, accept/reject inbound, monitoring, revoke). Defer merge UI,
  emergency UI, multi-node aggregation, SSE, MFA.
- Still-open frontend questions: overall UI/screens, auth mechanics (cookie sessions, first-admin
  bootstrap, MFA), notification/queue transport (poll → SSE). These are resolved when we design
  the frontend — not part of this handoff.
