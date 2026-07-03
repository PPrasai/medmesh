# 04 — Application workflows (against mock adapters)

Linked intent: `.claude/specs/05_protocol_and_ledger.md` §5–§9; `04_architecture.md` (ports,
`medmesh-application`); `01_use_cases.md` UC-1..UC-4, UC-8, UC-9
Linked contracts: `contracts/test_vectors/ledger_invariants.vectors.json`,
`access_lifecycle.vectors.json`, `contracts/schemas/db_schema.sql`
Milestone order: ADR-0006 (M4 of 8). Build the orchestration core early against **mock** ports
(vertical slice); real adapters fill in at M5–M7.

## Tasks

### T1 — Port traits + in-memory mock adapters
- **Precondition:** M3 complete.
- **Change:** finalize the port traits in `medmesh-ports` (`PacsPort`, `TransferPort`,
  `TransportPort`, `LedgerPort`, `StoragePort`, `MembershipPort`, replay/idempotency). Provide
  in-memory mocks for each (test-only), so workflows run with no external services.
- **Acceptance:** `cargo test -p medmesh-application` constructs the full app service with mocks
  and drives a no-op workflow to completion.
- **Risk / notes:** mocks must honor the same contracts as real adapters (share the vectors).

### T2 — Saga engine: `workflow_instances` + `pending_operations` (outbox)
- **Precondition:** T1; M1 storage.
- **Change:** implement the saga/outbox pattern: `workflow_instances` = orchestration state,
  `pending_operations` = execution queue, kept conceptually separate (`db_schema.sql` §3.7). A
  step records intent to the outbox, then executes, then confirms — all crash-safe.
- **Acceptance:** state-transition test: a two-step workflow persists the right rows at each
  step; killing after step 1 and resuming reaches the same terminal state (UC-8).
- **Risk / notes:** derived workflow status is a top drift risk — assert exact states.

### T3 — Register / Grant / Revoke / Deletion-ack workflows
- **Precondition:** T2.
- **Change:** implement the four custodian/consumer workflows producing the correct on-ledger
  events (via mock `LedgerPort`) with the correct writers, honoring both access orderings
  (ADR-0002). Enforce the access lifecycle state machine.
- **Acceptance:** `cargo test -p medmesh-application` iterates `ledger_invariants.vectors.json`
  (derivation side) and `access_lifecycle.vectors.json` — every accept/reject and transition
  matches. Duplicate-command idempotency keeps `active_grant_count = 1`.
- **Risk / notes:** the derivation fold and the ledger validator (M7) must agree — same vectors
  drive both.

### T4 — Local-only mode + PENDING_LEDGER queueing
- **Precondition:** T3.
- **Change:** when the (mock) ledger is unavailable, queue federation state changes as
  `pending_operations` (PENDING_LEDGER) and drain them on recovery, exactly once.
- **Acceptance:** integration test: ledger-down → queue a grant → ledger-up → exactly one
  committed event; local reads remain available throughout (UC-9).
- **Risk / notes:** exactly-once on drain relies on the idempotency store from M3 — reuse it.

### T5 — Wire workflows to the admin API (authenticated)
- **Precondition:** T3; M1 api.
- **Change:** implement the mutating admin endpoints (`POST /studies`, `/grants`, `/revoke`)
  per `openapi/admin_api.yaml`, guarded by the bearer operator token (ADR-0012); calls drive the
  workflows.
- **Acceptance:** integration test: authorized `POST /studies` then `POST /grants` produces the
  expected events (mock ledger) and rows; a missing/invalid token returns 401. Full `./verify.sh`
  green.
- **Risk / notes:** first authenticated mutation path — proves the API→application seam.

## Out of scope for this plan
Real Orthanc (M5), real byte transfer (M6), real Substrate (M7). Everything runs on mocks; no
adapter crate is touched except to keep its port trait stable.
