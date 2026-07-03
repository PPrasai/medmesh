# 07 — Consortium ledger (Substrate)

Linked intent: `.claude/specs/05_protocol_and_ledger.md` §8–§10; `07_security.md` §3
(membership); `04_architecture.md` (`medmesh-ledger`, `LedgerPort`, forbidden `ledger→storage`)
Linked contracts: `contracts/schemas/events.schema.json`,
`contracts/test_vectors/ledger_invariants.vectors.json`, `contracts/schemas/db_schema.sql`
(`ledger_sync_state`, `organizations` cache)
Milestone order: ADR-0006 (M7 of 8). Replace the mock ledger with the real Substrate adapter;
add on-chain validation, sync, and ledger-derived membership.

> **Highest-risk milestone — spike first (ADR-0017).** Before starting the build lane below, run
> a throwaway spike (`.claude/spikes/`) that proves the chosen Substrate/Polkadot-SDK version
> can: define a minimal pallet, run a `--dev` node, submit a signed extrinsic, and subscribe to
> the emitted event. Record the working version set + API shape as a dated entry in
> `decisions.md`, pin those versions, then implement T1–T4 through the gated build lane. This
> keeps external-API churn from derailing the first attempt.

## Tasks

### T0 — De-risking spike (throwaway; precedes the build lane)
- **Precondition:** M6 complete.
- **Change:** in `.claude/spikes/`, stand up a minimal pallet + `--dev` node; submit one signed
  extrinsic; subscribe to its event over WS. Not merged, not in `app/`.
- **Acceptance:** the spike round-trips one extrinsic→event locally; the working
  Substrate/Polkadot-SDK + subxt (or equivalent) versions are recorded in `decisions.md` and
  pinned in `app/Cargo.toml` before T1 begins.
- **Risk / notes:** spike code is discarded; only the recorded version set + API shape survive.

### T1 — Substrate runtime: events, ownership, validation invariants
- **Precondition:** T0 finding recorded and versions pinned.
- **Change:** implement the consortium pallet(s): the six on-ledger events with single-writer
  ownership (spec §8), signature verification by an **active member**, and the §9 validation
  invariants (both orderings; transfer gated on active grant; duplicate operation_id rejected).
- **Acceptance:** runtime tests iterate `ledger_invariants.vectors.json`; every accept/reject
  matches the same vectors the M4 derivation fold uses (validator and derivation agree).
- **Risk / notes:** the validator and the application-side fold MUST agree — sharing one vectors
  file is the guard against divergence (resolves B1/B2 across both layers).

### T2 — `LedgerPort` adapter: submit + await confirmation + query
- **Precondition:** T1.
- **Change:** implement `medmesh-ledger`: submit signed events via RPC, await confirmation,
  query ledger state. The adapter persists its sync cursor **only** via `LedgerSyncPort` →
  storage (it never touches SQLite directly — `ledger→storage` is forbidden, `04_architecture.md`
  §3).
- **Acceptance:** integration test against a local `--dev` Substrate node: submit each event
  type, confirm inclusion, reject an invalid event; assert `medmesh-ledger` has no `sqlx`/DB
  dependency (dep-graph check from M1/T2 stays green).
- **Risk / notes:** the cursor-via-port indirection is the review's "IMPORTANT FIX" — keep it.

### T3 — Ledger sync + deterministic reconciliation
- **Precondition:** T2.
- **Change:** subscribe to new blocks/events, fold them into derived state, and advance
  `ledger_sync_state` (`last_processed_block_hash`, `last_processed_event_id`, `last_synced_at`).
  On restart, reconcile from the cursor (UC-8). Replace the M4 mock ledger in the composition
  root with the real adapter.
- **Acceptance:** integration test: two nodes commit a full lifecycle; both derive **identical**
  federation state from the same history; a restarted node reconciles to the same state with no
  reprocessing.
- **Risk / notes:** deterministic derivation across nodes is the ledger's whole point — assert
  byte-equal derived state on both.

### T4 — Ledger-derived membership (`MembershipPort`, ADR-0007)
- **Precondition:** T3.
- **Change:** genesis seeds founding members; admit/suspend/remove/key-rotation are on-ledger
  events. `MembershipPort` reads the ledger-derived cache (`organizations.trust_status` +
  `ledger_height`), refreshed by the sync task. Replace the M2 stub membership check in the
  handshake with the real ledger-derived check.
- **Acceptance:** integration test: suspend an org on-ledger → both nodes refuse new federation
  ops with it and reject its handshakes (UC-5); the local cache matches ledger-derived
  membership. Full `./verify.sh` green.
- **Risk / notes:** local `trust_status` is a cache, never authoritative — assert it can't grant
  access the ledger doesn't.

## Out of scope for this plan
Decentralized governance, dynamic voting (future work). No PHI ever enters the runtime storage —
assert event shapes carry only the §10-permitted fields.
