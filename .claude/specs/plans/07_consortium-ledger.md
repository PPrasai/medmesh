# 07 — Consortium ledger (Substrate)

Linked intent: `.claude/specs/05_protocol_and_ledger.md` §8–§10, §17 (merge), §20–§21 (v2
ownership/invariants refresh); `07_security.md` §3 (membership), §6 (v2 safeguards);
`04_architecture.md` (`medmesh-ledger`, `LedgerPort`, forbidden `ledger→storage`)
Linked contracts: `contracts/schemas/events.schema.json` (`PatientMerged`,
`StudyRegistered.federation_patient_id`), `contracts/test_vectors/ledger_invariants.vectors.json`,
`contracts/schemas/db_schema.sql` (`ledger_sync_state`, `organizations` cache, `patient_aliases`)
Milestone order: ADR-0006 (M7 of 8). Replace the mock ledger with the real Substrate adapter;
add on-chain validation, sync, and ledger-derived membership.
**Precondition (protocol v2): `09_protocol-v2.md`'s FPID bounded refactor must land first**
(ADR-0035) — T1 below implements `PatientMerged` validation against that refactor's types.
**ADR-0031 also shrinks T4** (below) to read-only: no governance commands land in this milestone.

> **Highest-risk milestone — spike first (ADR-0017).** Before starting the build lane below, run
> a throwaway spike (`.claude/spikes/`) that proves the chosen Substrate/Polkadot-SDK version
> can: define a minimal pallet, run a `--dev` node, submit a signed extrinsic, and subscribe to
> the emitted event. Record the working version set + API shape as a dated entry in
> `decisions.md`, pin those versions, then implement T1–T4 through the gated build lane. This
> keeps external-API churn from derailing the first attempt.

## Tasks

### T0 — De-risking spike (throwaway; precedes the build lane)  ✅ done
- **Precondition:** M6 complete.
- **Change:** in `.claude/spikes/`, stand up a minimal pallet + `--dev` node; submit one signed
  extrinsic; subscribe to its event over WS. Not merged, not in `app/`.
- **Acceptance:** the spike round-trips one extrinsic→event locally; the working
  Substrate/Polkadot-SDK + subxt (or equivalent) versions are recorded in `decisions.md` and
  pinned in `app/Cargo.toml` before T1 begins.
- **Result (ADR-0040):** `polkadot-sdk-solochain-template` @ commit `2610f22b838f65bfeec9791ede
  17827b74e1ac50` does not build natively on Windows (`tikv-jemalloc-sys`'s autoconf/mingw script
  breaks on the space in `C:/Program Files`) — built via the template's own Dockerfile instead
  (matches the already-decided containerized deployment model). Submitted `template.doSomething`
  signed by the `//Alice` dev account via `@polkadot/api` over WS, saw it finalized, and received
  the resulting `template.SomethingStored` event on the same subscription. `subxt = "0.38"`
  pinned in `app/Cargo.toml` as the Rust-native equivalent for T2's real adapter.
- **Risk / notes:** spike code discarded (`.claude/spikes/substrate-probe*`, gitignored); only
  the recorded version set + API shape survive, per plan.

### T1 — Substrate runtime: events, ownership, validation invariants
- **Precondition:** T0 finding recorded and versions pinned.
- **Change:** implement the consortium pallet(s): the on-ledger events with their ownership
  (spec §8/§20 — six single-writer events plus the dual-signed `PatientMerged` exception),
  signature verification by an **active member**, and the §9/§21 validation invariants (both
  transfer orderings; transfer gated on active grant; duplicate operation_id rejected;
  `StudyRegistered` requires `federation_patient_id`; `PatientMerged` requires both FPIDs to
  pre-exist and a valid dual signature; alias→canonical resolution after a merge).
- **Acceptance:** runtime tests iterate `ledger_invariants.vectors.json` — **author the
  `PatientMerged`/FPID cases in this task** (handoff §2d's "author as you implement": adding
  them earlier would fail against `medmesh-core`'s pre-refactor vocabulary enum, so they were
  deliberately deferred to here, not added during the protocol-v2 spec pass). Every accept/reject
  matches the same vectors the M4 derivation fold uses (validator and derivation agree).
- **Risk / notes:** the validator and the application-side fold MUST agree — sharing one vectors
  file is the guard against divergence (resolves B1/B2 across both layers, and now the v2
  merge/FPID rules too).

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
  root with the real adapter. **Commit-failure / reorg reconciliation**
  (`CONSOLE_design.md` §10.13): a submitted event can fail to finalize (rejected, or finalized on
  a fork that's later abandoned). Define and implement the retry/reconciliation behavior — the
  node's local derivation must not treat a not-yet-finalized submission as committed, and must
  detect + recover if `last_processed_block_hash` turns out to be on an abandoned fork (reconcile
  from the last common ancestor, not silently diverge).
- **Acceptance:** integration test: two nodes commit a full lifecycle; both derive **identical**
  federation state from the same history; a restarted node reconciles to the same state with no
  reprocessing. A submitted event that fails to finalize is surfaced as a distinct
  pending/failed state (not silently dropped or silently treated as committed), consistent with
  `pending_operations`' existing retry semantics (M4).
- **Risk / notes:** deterministic derivation across nodes is the ledger's whole point — assert
  byte-equal derived state on both. Reorg handling is rare in practice but must not be an
  unhandled panic path — no `unwrap`/`expect` on a reorg-detection branch (CLAUDE.md §4).

### T4 — Ledger-derived membership, read-only (`MembershipPort`, ADR-0007, narrowed by ADR-0031)
- **Precondition:** T3.
- **Change:** genesis seeds founding members; admit/suspend/remove/key-rotation are on-ledger
  events, but per ADR-0031 the **node never originates them** — they land via direct ledger/admin
  access or genesis, outside this node's code paths. `MembershipPort` only **reads** the
  ledger-derived cache (`organizations.trust_status` + `ledger_height`), refreshed by the sync
  task. Replace the M2 stub membership check in the handshake with the real ledger-derived check.
- **Acceptance:** integration test: suspend an org on-ledger (via direct RPC/test harness, not
  through any node-exposed command) → both nodes refuse new federation ops with it and reject its
  handshakes (UC-5); the local cache matches ledger-derived membership. Full `./verify.sh` green.
- **Risk / notes:** local `trust_status` is a cache, never authoritative — assert it can't grant
  access the ledger doesn't. Assert `medmesh-node`/`medmesh-api` expose no admit/suspend/remove/
  rotate endpoint — ADR-0031 must be true of the shipped surface, not just the plan text.

## Out of scope for this plan
Decentralized governance, dynamic voting, and any admit/suspend/remove/key-rotation **command**
surface in the node or a future Console (ADR-0031 — that's a separate future governance app). No
PHI ever enters the runtime storage — assert event shapes carry only the §10/§15-permitted fields.
