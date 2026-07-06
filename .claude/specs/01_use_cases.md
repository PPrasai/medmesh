# 01 — Use cases

> Concrete scenarios the system must support. Each should be specific enough to point at the
> contract or test that proves it. Vague use cases produce vague code.

## Critical flows (★)

The ★ flows below are MedMesh's reason to exist. Each gets an end-to-end integration/smoke test
through real wiring (real routes, real persistence, real serialization; adapters mocked only
where an external service can't run in CI), not just unit coverage. The verify gate's
integration step runs one test per ★ flow. A ★ flow with only unit tests is **not** done.

Vocabulary (commands/events) is the canonical set from `decisions.md` ADR-0001 and
`contracts/schemas/events.schema.json`. Access/transfer ordering follows ADR-0002 (both
orderings supported; transfer gated on an active grant).

---

## UC-1 — Register a study  ★
- **Actor:** Custodian operator (via admin API) / Orthanc study discovery.
- **Trigger:** A new study is registered with MedMesh (admin `POST /studies` or PACS discovery).
- **Flow:** Node mints a `federation_study_id` (UUID), maps it to the local PACS reference,
  persists a `studies` row, and submits a signed `StudyRegistered` on-ledger event (writer:
  Custodian).
- **Expected result:** A `studies` row exists with distinct `federation_study_id` and
  `local_pacs_reference`; ledger holds exactly one `StudyRegistered` for that id; **no PHI** in
  the event.
- **Proven by:** `contracts/schemas/db_schema.sql` (identity mapping), `events.schema.json`,
  and an integration test that registers a study and asserts the ledger event + row.

## UC-2 — Consumer requests, Custodian grants, study transfers, receipt recorded  ★
- **Actor:** Consumer operator (request-first flow).
- **Trigger:** `RequestTransfer` for a registered study.
- **Flow:** Consumer submits `TransferRequested`; Custodian validates membership + permission
  and issues `AccessGranted`; a transfer session is negotiated (chunk size within bounds,
  ADR-0009); the PACS-exported **canonical payload** (ADR-0008) streams over
  `/medmesh/transfer/1.0.0` through the spool dir; Consumer recomputes the SHA-256 integrity
  hash, imports into Orthanc, signs a Transfer Receipt; Custodian verifies the receipt and
  commits dual-signed `TransferCompleted`.
- **Expected result:** Recipient Orthanc contains the study; `transfer_sessions.status =
  COMPLETED` with `bytes_transferred == total_bytes`; ledger holds `TransferRequested`,
  `AccessGranted`, `TransferCompleted` (dual-signed) in a valid sequence; both nodes derive
  identical state.
- **Proven by:** `ledger_invariants.vectors.json`, `integrity_hash.vectors.json`, and an
  end-to-end integration test across two nodes (mock or real Orthanc).

## UC-3 — Custodian proactively grants, then Consumer pulls (grant-first)  ★
- **Actor:** Custodian operator (grant-first flow).
- **Trigger:** `GrantAccess` issued with no prior `TransferRequested`.
- **Flow:** Custodian commits `AccessGranted` referencing a registered study and a target
  consumer org; Consumer later pulls the study; transfer + receipt + `TransferCompleted` as in
  UC-2.
- **Expected result:** Transfer completes with **no** `TransferRequested` event present; the
  gating invariant (`TransferCompleted` references an active `AccessGranted`) still holds.
- **Proven by:** grant-first cases in `ledger_invariants.vectors.json` + an integration test.

## UC-4 — Revoke access and receive a signed deletion acknowledgement  ★
- **Actor:** Custodian operator, months later.
- **Trigger:** `RevokeAccess` for an active grant.
- **Flow:** Custodian commits `AccessRevoked` (references an active grant); the Consumer node
  removes the managed study from its Orthanc, writes a signed `DeletionAcknowledged` (writer:
  Consumer) referencing the revocation, and notifies the Custodian.
- **Expected result:** Recipient Orthanc no longer holds the managed study; local access state
  transitions `ACTIVE → REVOKED → DELETED`; ledger holds `AccessRevoked` then
  `DeletionAcknowledged`; both sides derive an identical final history.
- **Proven by:** `access_lifecycle.vectors.json` (state transitions), `ledger_invariants`, and
  a two-node integration test asserting the study is gone and the ack is on-ledger.

## UC-5 — Authenticated handshake; untrusted/forged peers rejected  ★
- **Actor:** Two nodes; plus an untrusted/forged peer.
- **Trigger:** Connection attempt.
- **Flow:** Handshake exchanges org id, node id, public key, protocol version, network id,
  timestamp, signature; the node verifies the signature and checks **ledger-derived**
  membership (ADR-0007). Trusted + compatible → `READY`; otherwise the connection is terminated.
- **Expected result:** Trusted peer reaches `READY`; a bad signature, an unknown/suspended org,
  or an incompatible major version is rejected and never reaches `READY`.
- **Proven by:** `envelope_validation.vectors.json` (handshake + signature cases) and an
  integration test with a trusted and an untrusted peer.

## UC-6 — Integrity failure aborts import  ★ (failure case)
- **Actor:** Consumer node.
- **Trigger:** Received payload's recomputed SHA-256 ≠ expected Transfer Integrity Hash.
- **Flow:** Import is aborted; **no** study enters Orthanc; a local `TransferFailed` audit event
  is recorded; the Custodian is notified; `transfer_sessions.status = FAILED`; **no**
  `TransferCompleted` is committed.
- **Expected result:** Recipient Orthanc unchanged; no `TransferCompleted` on-ledger; session
  marked FAILED; spool artifacts cleaned on recovery.
- **Proven by:** `integrity_hash.vectors.json` (mismatch case) + an integration test injecting
  a corrupted payload.

## UC-7 — Replayed / stale / duplicate messages are rejected  ★ (failure case)
- **Actor:** Any peer (or attacker) replaying a captured message.
- **Trigger:** A message with a duplicate Message ID, a stale sequence number, or an invalid
  signature; or a command re-sent with a previously-seen Operation ID.
- **Flow:** The pure protocol check (`medmesh-protocol`) consults replay/idempotency state
  loaded from storage (ADR-0004): forged/stale/duplicate messages are rejected; a repeated
  Operation ID returns the **original** result without re-executing the side effect.
- **Expected result:** No duplicate side effects (e.g. exactly one `AccessGranted` despite two
  identical commands); forged/stale messages rejected.
- **Proven by:** `envelope_validation.vectors.json` (replay cases) + a state-transition test
  asserting the derived event count does not double.

## UC-8 — Node restart mid-workflow recovers cleanly  ★
- **Actor:** A node killed during an in-flight transfer / pending ledger op.
- **Trigger:** Restart.
- **Flow:** Startup loads `pending_operations`, resumes `workflow_instances`, resumes
  `transfer_sessions` from `spool_path`, reconciles ledger via `ledger_sync_state`, validates
  the spool dir, garbage-collects terminal/orphaned artifacts, and rebuilds caches.
- **Expected result:** The workflow reaches the same terminal state it would have without the
  crash; no orphaned sessions, no unresolved pending ops after reconciliation, no dangling
  spool files.
- **Proven by:** a crash-recovery integration test (start workflow → kill → restart → assert
  completion + integrity rules in `db_schema.sql` §Integrity).

## UC-9 — Local-only mode during federation/ledger outage  ★
- **Actor:** Node with the ledger or peers unreachable.
- **Trigger:** Federation dependency unavailable at startup or at runtime.
- **Flow:** Node enters/continues in `LOCAL_ONLY`; local Orthanc integration, REST admin reads,
  and audit history remain available; new federation state changes queue as
  `pending_operations` (PENDING_LEDGER); on reconnect it auto-transitions to `READY` and drains
  the queue.
- **Expected result:** Local operations never blocked by federation outage; queued ops commit
  exactly once after recovery.
- **Proven by:** an integration test that starts with the ledger down, queues a grant, then
  brings the ledger up and asserts a single committed event.

---

## Non-critical / supporting use cases

- UC-10 — Operator views transfer status, audit history, node health via admin API (auth
  required, ADR-0012). Proven by OpenAPI contract + handler tests.
- UC-11 — Operator lists trusted organizations (ledger-derived cache). Proven by a repository
  test asserting the cache matches ledger-derived membership.
- UC-12 — Config validation fails fast: an invalid/missing required field prevents startup with
  no partial init. Proven by `config_validation.vectors.json`.
- UC-13 — Protocol version negotiation: incompatible **major** versions reject the connection;
  unknown optional message types are ignored. Proven by envelope vectors.

> Derived-value note: UC-2/UC-4/UC-7 change **derived** values (access state, event counts,
> `bytes_transferred`). State the exact before/after in the test and assert it with a
> state-transition test — never "the status should update." These silently drift.

---

## Protocol v2 use cases (decisions.md ADR-0022–0034)

> Added by the protocol-v2 handoff. Vocabulary: ADR-0034. These extend, not replace, UC-1..UC-13
> above — e.g. UC-2/UC-3 still hold, but the push half of UC-3 now goes through the accept-gate
> below instead of streaming straight off `AccessGranted`.

## UC-14 — Push with accept-gate  ★
- **Actor:** Custodian operator (grant-first / push), Consumer operator.
- **Trigger:** Custodian issues `GrantAccess` for a study the consumer did not request.
- **Flow:** `AccessGranted` commits on-ledger but only *authorizes*; the node records an
  `inbound_shares` row (`PENDING_ACCEPT`). The recipient operator sees the pending inbound and
  issues `AcceptTransfer` (streams as in UC-2/UC-3) or `RejectTransfer` (nothing transfers). An
  unaccepted push auto-revokes after `sharing.push_accept_ttl_ms` (ADR-0025).
- **Expected result:** Accept → study streams & imports, same as a pull. Reject or TTL-expiry →
  no bytes move, `inbound_shares.status` reflects the outcome, no `TransferCompleted` on-ledger.
- **Proven by:** the accept-gate cases in `patient_sharing_v2.vectors.json` (authored with M6,
  ADR-0025) + a state-transition test on `inbound_shares.status`.

## UC-15 — Pull with patient matching  ★
- **Actor:** Consumer operator (identified pull), Custodian operator.
- **Trigger:** Consumer sends a pull request carrying a national ID or demographics (peer-to-peer,
  never on-ledger, ADR-0024) plus a reason-for-access. The demographics ride a typed contract,
  `contracts/schemas/patient_matching_payload.schema.json` (name, date of birth, sex, optional
  `(assigning_authority, value)` national ID, ADR-0041) — never a free-form/untyped payload.
- **Flow:** Custodian operator matches the incoming request to a local patient — deterministically
  if a national/regional ID is present, otherwise by manual confirmation of demographics
  (ADR-0023). On match, the Custodian grants (or a clinician is routed the request); transfer
  proceeds as in UC-2.
- **Expected result:** A matched, attributed grant references the correct local `patients` row;
  reason-for-access is recorded locally (`access_requests.reason_for_access`); no demographics or
  national ID ever appear in an on-ledger event.
- **Proven by:** FPID matching cases (authored with the FPID bounded refactor + M6) + a PHI-firewall
  assertion on the resulting ledger event + a schema-conformance test loading
  `patient_matching_payload.schema.json` against valid/invalid matching payloads (authored with
  the M6/M7 milestone that implements the identified-pull flow for real).
- **Resolved for the Custodian's matching path (M8 T1, human-approved):** when no local
  `patients` row exists yet for the incoming request (first-ever contact for this patient at
  this org, whether via a matched `national_id` or an operator's manual confirmation), the
  Custodian mints an FPID-only row (`local_patient_id: NULL`) pending a later operator link,
  rather than holding the study unlinked. `db_schema.sql`'s `patients.local_patient_id` was
  changed from `NOT NULL` to nullable to support this. UC-16's own manifestation of this
  question (a Consumer learning an FPID via chain discovery, `CONSOLE_design.md` §10.9) is a
  distinct scenario, not yet built — the same mint-not-hold principle would apply if/when UC-16
  is implemented, but that specific case remains open until then.

## UC-16 — Follow the chain  ★
- **Actor:** Consumer operator holding a Federation Patient ID.
- **Trigger:** Consumer queries the ledger for all custodians of a known FPID.
- **Flow:** Consumer reads every `StudyRegistered.federation_patient_id` match and sends
  **independent** pull requests to each custodian found (ADR-0026) — a flat fan-out, never a
  relay through an already-received copy. Each custodian authorizes independently; some may
  grant, some may not.
- **Expected result:** Per-org partial fulfillment is normal, not an error; no custodian's grant
  is contingent on another's.
- **Proven by:** a chain-discovery integration test (authored with M7, once `StudyRegistered`
  carries `federation_patient_id` for real) asserting independent per-org grant/deny outcomes.

## UC-17 — Federated patient merge  ★
- **Actor:** Operators at two orgs who independently registered the same patient under different
  FPIDs.
- **Trigger:** An operator detects the duplicate (e.g. while reviewing a chain-discovery result).
- **Flow:** Operator sends `RequestMerge` (PHI evidence, peer-to-peer only, ADR-0024/0027) to the
  counterpart org. The counterpart operator reviews and responds `AcceptMerge` (dual-signed) or
  `RejectMerge`. On acceptance, a canonical FPID is chosen deterministically and a dual-signed
  `PatientMerged` event commits on-ledger (opaque `alias_patient_id → canonical_patient_id`, no
  PHI); every member reconciles `patient_aliases` to the same mapping.
- **Expected result:** Both orgs' subsequent lookups of the alias FPID resolve to the canonical
  FPID; the on-ledger event carries no PHI; a reject leaves both FPIDs distinct and unmerged.
- **Proven by:** merge cases in `ledger_invariants.vectors.json` (authored with M7's `PatientMerged`
  implementation, per this handoff's §2d) — dual-signature required, both FPIDs must exist,
  post-merge alias resolution.

## UC-18 — Emergency / break-glass  ★ (failure+audit)
- **Actor:** Consumer operator/clinician needing urgent access; Custodian (opted in or not).
- **Trigger:** An emergency pull carrying a mandatory structured justification.
- **Flow:** If the custodian has `sharing.emergency_auto_release` enabled, the node auto-grants,
  auto-accepts (skips the UC-14 accept-gate), and streams immediately, with an on-ledger
  `emergency` flag on `AccessGranted`, immediate operator notification, and a
  `sharing.emergency_access_ttl_ms` auto-revoke. If not opted in, the request queues flagged
  URGENT for manual operator action. Every emergency release requires a mandatory post-hoc
  review record. Emergency requests are honored across chain fan-out (UC-16).
- **Expected result:** Opt-in custodian → immediate, time-boxed, on-ledger-flagged access with a
  pending post-hoc review; opt-out custodian → no auto-release, request queued URGENT instead.
- **Proven by:** emergency cases in `patient_sharing_v2.vectors.json` (authored with M6/M7) +
  a state-transition test asserting the time-boxed auto-revoke actually fires.

## UC-19 — Consent withdrawal
- **Actor:** Custodian operator, acting on a patient's request.
- **Trigger:** Operator selects "revoke all active grants for this FPID."
- **Flow:** Node looks up every active `access_grants` row for studies under that
  `federation_patient_id` and issues `RevokeAccess` (UC-4) for each, in one operator action.
- **Expected result:** No active grant remains for the FPID across any study the custodian holds
  for that patient; each revocation still produces its own `AccessRevoked` +
  `DeletionAcknowledged` pair (UC-4) — withdrawal is a batch of individually-provable revocations,
  not a new ledger primitive.
- **Proven by:** a state-transition test asserting `active_grant_count` for the FPID drops to 0
  and each underlying revocation matches UC-4's proof.

> Derived-value note (v2): `inbound_shares` pending-count and per-org chain-fan-out fulfillment
> counts are also derived values (CLAUDE.md §1a) — pin them with state-transition tests, same
> discipline as the note above.
