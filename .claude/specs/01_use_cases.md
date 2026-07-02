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
