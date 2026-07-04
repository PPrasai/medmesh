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

### T1 — Substrate runtime: events, ownership, validation invariants  ✅ done
- **Precondition:** T0 finding recorded and versions pinned.
- **Change:** `app/ledger-node/` (a separate Cargo workspace, NOT part of `app/Cargo.toml` --
  `medmesh-ledger` is only ever the client adapter, `04_architecture.md` §2) forked from the
  pinned template (ADR-0040) with `pallets/template` replaced by `pallets/medmesh-ledger`.
  Implements all seven on-ledger events as extrinsics (`register_study`, `request_transfer`,
  `grant_access`, `complete_transfer`, `revoke_access`, `acknowledge_deletion`,
  `merge_patients`) plus genesis/root-only `set_member`/`set_member_status` (ADR-0007/ADR-0031 --
  never called by the MedMesh node itself). Every event carries its own embedded Ed25519
  signature verified against the claimed org's registered public key (`Members` storage) --
  independent of whichever account actually submits the extrinsic, matching ADR-0011's org-key
  model. Enforces: study-must-exist before request/grant; `AccessGranted.in_response_to` must
  reference a real request when present; `TransferCompleted`/`AccessRevoked` require an existing,
  active grant; `TransferCompleted`/`PatientMerged` require a second, independently-verified
  signature (dual-sign, ADR-0011/ADR-0027); `DeletionAcknowledged` requires a prior revocation and
  must be acknowledged by that revocation's own consumer; global `operation_id` idempotency
  (ADR-0004); `PatientMerged` requires both FPIDs to have a prior `StudyRegistered` and be
  distinct. `medmesh-application`'s derivation fold (`ledger_derivation.rs`) now implements
  `PatientMerged` for real too (was a `PatientMergeNotYetSupported` stub) so both sides of the
  shared vectors file agree, per this task's own acceptance bar.
- **Acceptance:** `ledger_invariants.vectors.json` extended with `federation_patient_id` on every
  `StudyRegistered` case and four new `PatientMerged` cases (happy path, unknown alias, not
  dual-signed, self-merge) -- **authored in this task**, per the deferred-until-T1 note. 24
  pallet unit tests (`cargo test -p pallet-medmesh-ledger` from `app/ledger-node/`) cover all 16
  vector-derived cases plus signature-specific cases (unknown member, suspended member, forged
  signature) the abstract JSON vectors can't express. `cargo test -p medmesh-application` proves
  the derivation fold agrees (16/16). Full node build verified via `docker build` against the
  `paritytech/ci-unified` image (ADR-0040's proven path); `app/`'s own `./verify.sh` unaffected
  (`ledger-node` is a separate workspace).
- **Risk / notes:** one vector case ("wrong writer role") is reproduced as a documented,
  deliberate substitution rather than a literal replay -- see `pallets/medmesh-ledger/src/
  tests.rs`'s module doc comment: the abstract JSON validator has a declarative "writer" field
  the pallet doesn't have (writer identity IS whichever org's real signature verifies), so
  "custodian signs while claiming a different org's identity" is indistinguishable from
  `InvalidSignature` here; the pallet is tested instead against its own natural
  `WrongWriterRole` trigger (custodian self-dealing as its own consumer), which is the same
  underlying `ledgerOwnership` rule. `PatientMerged`'s ADR-0045 refinements (read-time alias
  resolution scope, simultaneous-cross-merge tie-break, evidence retention) are proposed, not
  signed off, and are deliberately NOT implemented -- only ADR-0027's already-accepted basic
  mechanics are. Weights are flat/unbenchmarked (reference implementation, not production
  throughput-tuned); the validator and the application-side fold sharing one vectors file remains
  the guard against divergence (resolves B1/B2, and now the v2 merge/FPID rules too).

### T2 — `LedgerPort` adapter: submit + await confirmation + query  ✅ done
- **Precondition:** T1.
- **Change:** `SubstrateLedger` (`medmesh-ledger`) implements `LedgerPort` over `subxt`'s
  **dynamic** API (deliberately not codegen'd against a fixed metadata snapshot -- the pallet is
  this project's own, not a stable published chain). Every event is re-encoded and re-signed
  from its own fields (never trusting a passed-in signature string except the dual-sign
  counterpart, matching `medmesh-transfer::session`'s "never trust a passed-in value"
  discipline) and submitted as a `MedMeshLedger` extrinsic; `is_submitted` queries the pallet's
  `SeenOperationIds` storage directly; `is_available` probes `blocks().at_latest()`.
  `LedgerPort` gained `submit_patient_merge(PatientMergedPayload)` as a method distinct from
  `submit` (mirrors why `PatientMergedPayload` isn't an `OnLedgerEventPayload` variant -- it
  isn't study-scoped); `MockLedger` updated to match.
- **Acceptance:** two real integration tests (`medmesh-ledger/tests/substrate_integration.rs`,
  gated on `MEDMESH_TEST_LEDGER_WS_URL` per the M5 Orthanc/DICOMweb pattern) against the T1
  Docker-built node: a `StudyRegistered` round-trip (submit → `is_submitted` → duplicate
  rejected) and the full request-first lifecycle (register → request → grant → dual-signed
  complete) — both pass against a live chain, not a mock. `cargo test -p medmesh-node --test
  dependency_graph` (the `medmesh-ledger -> medmesh-storage` forbidden edge) stays green; no
  `sqlx` dependency was ever needed since `medmesh-ledger` has no cursor persistence logic yet
  (that's T3).
- **Risk / notes:** the cursor-via-port indirection is the review's "IMPORTANT FIX" — keep it,
  lands in T3. One real, non-obvious subxt gotcha found and fixed: encoding a **nested** call
  (e.g. `Sudo.sudo(MedMeshLedger.set_member(..))` used only in the test's membership setup, never
  by the adapter itself per ADR-0031) requires `Value::unnamed_variant` at BOTH the pallet level
  and the call level (`RuntimeCall` is a variant-of-variant: pallet variant wrapping a single
  unnamed field that is itself the call variant) — a `named_composite` guess produced a
  `WrongShape` client-side encoding error before ever reaching the chain. Direct (non-nested)
  calls with `Value::from_bytes` for every `[u8; N]` fixed-array argument worked correctly on
  the first attempt, isolated via a throwaway probe test before fixing the nested case (deleted
  after use, not shipped). Fee-payer for every extrinsic is the well-known dev `//Alice` account
  regardless of which org's event is being submitted -- a documented, reference-implementation
  simplification (see `lib.rs`'s module doc comment); a production deployment would need a real
  per-org or relayer fee-payment account, decoupled from the embedded org signature that does
  the actual authorization.

### T3 — Ledger sync + deterministic reconciliation  ✅ done (fetch/decode + cursor port); ⬜ continuous background loop deferred to M8 T1
- **Precondition:** T2.
- **Change:** new `LedgerSyncPort` (`medmesh-ports`) + `SqliteLedgerSyncStore` (`medmesh-storage`)
  over the single-row `ledger_sync_state` table -- `get_cursor`/`advance_cursor`, proven by a
  real round-trip-and-restart test (`medmesh-storage/tests/ledger_sync.rs`). `SubstrateLedger`
  gained the event-fetching half: `finalized_block_hash()`, `medmesh_events_in_block(hash)`
  (decodes every `MedMeshLedger` pallet event in a block via subxt's dynamic event API --
  `pallet_name()`/`variant_name()`/`field_values()`), and `subscribe_finalized_blocks()`
  (proves the subscription API itself works). All three proven against the real T1 node in
  `medmesh-ledger/tests/substrate_integration.rs`: submit a real extrinsic, capture its exact
  block hash, decode that block's events, and confirm the submitted `StudyRegistered` appears.
- **Deferred to M8 T1 (ADR-0037's exact precedent):** the CONTINUOUS background loop --
  subscribe → fold each new block's events via `medmesh_application::ledger_derivation` →
  `advance_cursor` → repeat -- and replacing `MockLedger` in `medmesh-node`'s composition root
  with a live `SubstrateLedger`. Reasoning mirrors M6 T2 exactly: M6 proved the transfer wire
  protocol with a direct two-swarm harness before M8 wired the production `Libp2pTransport`
  bridge into a live running node; M7 T3 proves ledger sync's two real halves (decode capability
  + cursor persistence) directly, before M8 T1 wires them into medmesh-node's actual event loop
  alongside the rest of the "complete referral workflow ... for the first time" (ADR-0006).
  Half-wiring a background task into `medmesh-node` with no other live infrastructure yet to run
  it against (no admin-API read endpoints consume derived ledger state yet either -- that's M8
  T2) would be a worse "half-done" state than proving it directly and wiring it once, for real,
  when the rest of the live node exists to receive it.
- **Commit-failure / reorg reconciliation** (`CONSOLE_design.md` §10.13): **not implemented,
  deferred alongside the background loop above** -- there is no continuous sync loop yet for a
  submitted-but-unfinalized event or an abandoned fork to be detected *by*. The submit path
  itself (T2) already only returns `Ok` after `wait_for_finalized_success()`, so a rejected or
  never-finalized extrinsic already surfaces as a `LedgerError` today, not a false positive;
  what's deferred is specifically *reconciling already-locally-derived state* against a fork
  reorg, which requires the background loop to exist first.
- **Acceptance:** `cargo test -p medmesh-storage --test ledger_sync` (cursor round-trip +
  restart-resume) and `cargo test -p medmesh-ledger --test substrate_integration` (real
  fetch/decode against the T1 node) both green. Full `./verify.sh` green.
- **Risk / notes:** deterministic derivation across nodes is the ledger's whole point once the
  fold is wired for real (M8 T1) -- assert byte-equal derived state on both nodes then. Reorg
  handling must not be an unhandled panic path when it's built — no `unwrap`/`expect` on a
  reorg-detection branch (CLAUDE.md §4), noted now so it isn't forgotten when M8 T1 implements it.

### T4 — Ledger-derived membership, read-only (`MembershipPort`, ADR-0007, narrowed by ADR-0031)  ✅ done (direct-read port); ⬜ local cache + handshake wiring deferred to M8 T1
- **Precondition:** T3.
- **Change:** `impl MembershipPort for SubstrateLedger` (`medmesh-ledger/src/membership.rs`)
  queries the pallet's `Members` storage directly on every call via subxt's dynamic storage +
  event-value API (no local cache, no background refresh) -- a complete, always-accurate
  `MembershipPort` on its own. Genesis/root-seeded admission and suspension both exist on-chain
  (M7 T1's `set_member`/`set_member_status`, Root-only); per ADR-0031 `medmesh-ledger` never
  calls either — only reads.
- **Deferred to M8 T1 (ADR-0037's exact precedent, same reasoning as T3):** the local
  ledger-derived CACHE (`organizations.trust_status` + `ledger_height`) that ADR-0007 describes,
  its background refresh, and wiring the real check into `medmesh-transport`'s handshake
  (replacing the M2 stub) — all three need the live node event loop that only exists once M8 T1
  assembles it. Until then, the direct-read `SubstrateLedger::is_active_member` is a correct,
  complete `MembershipPort` implementation that M8 T1's cache will sit in front of (for latency,
  not correctness), not a stand-in for a missing feature.
- **Acceptance:** `cargo test -p medmesh-ledger --test substrate_integration`
  (`membership_reflects_real_chain_state_including_suspension`) proves, against the real T1
  node: an org with no on-chain membership row reads inactive; a freshly-seeded member reads
  active; the SAME org reads inactive again immediately after a direct on-chain suspension
  (`set_member_status`, never through `SubstrateLedger`'s own API — mirrors ADR-0031's "direct
  ledger/admin access" path). `grep` over `medmesh-node`/`medmesh-api` confirms no admit/
  suspend/remove/rotate endpoint exists — ADR-0031 holds on the shipped surface, not just in the
  plan text. Full `./verify.sh` green.
- **Risk / notes:** a local cache (M8 T1) must never be treated as authoritative once it exists —
  assert it can't grant access the ledger doesn't, at that point.

## Out of scope for this plan
Decentralized governance, dynamic voting, and any admit/suspend/remove/key-rotation **command**
surface in the node or a future Console (ADR-0031 — that's a separate future governance app). No
PHI ever enters the runtime storage — assert event shapes carry only the §10/§15-permitted fields.
