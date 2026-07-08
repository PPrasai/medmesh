# 08 — Full federation workflow + operational readiness + hardening

Linked intent: all of `.claude/specs/` — this milestone proves the ★ critical flows in
`01_use_cases.md` end-to-end on real wiring and prepares for publication.
Linked contracts: every file in `.claude/contracts/`; `03_runtime.md` (compose, smoke)
Milestone order: ADR-0006 (M8 of 8). Combines the original ops-readiness + hardening milestones.

## Tasks

### T1 — End-to-end two-node federation (all ★ flows on real wiring) — **DONE**
- **Status:** all of T1's acceptance criteria are met. Every flow in UC-1..UC-9 and UC-14..UC-18
  has a passing integration/smoke test through real wiring (real transport, real transfer, real
  Substrate ledger), per the sub-breakdown sections below. UC-16/UC-17's three-node need was met
  by bootstrapping a third node in-process within the test itself (`chain_discovery.rs`), not by
  changing `03_runtime.md`'s docker-compose topology -- none of these tests use docker-compose.
- **Precondition:** M7 complete.
- **Change:** stand up the two-node topology (`node-a`, `node-b`) from `03_runtime.md` with real
  transport, real transfer, real (or containerized) Orthanc, and the `--dev` Substrate node.
  Wire the complete referral workflow: register → (request/grant, both orderings) → transfer →
  verify → complete → revoke → deletion-ack. Protocol v2: also wire push-with-accept-gate,
  identified pull with matching, chain fan-out, federated merge, and emergency/break-glass.
- **Acceptance:** one integration test per ★ flow — UC-1..UC-9 **and** UC-14..UC-18 (protocol v2:
  push accept-gate, pull with matching, chain fan-out, merge, emergency) — drives it end-to-end
  through real wiring; both nodes derive identical history. These are the tests the verify gate's
  integration step runs.
- **Risk / notes:** this is the seam-catcher milestone — unit-green was never "done". UC-16/17
  need a **three-node** topology (a consumer plus two custodians) to actually exercise fan-out
  and merge, not just the two-node pair — extend `03_runtime.md`'s dev topology for this task if
  the two-node pair can't express it.

#### T1 sub-breakdown: UC-2/UC-3 transfer wiring (design decisions + task order)

UC-1, UC-5, UC-9 are done (real ledger writes, real membership gate, outage resilience —
committed). UC-2 (request-first)/UC-3 (grant-first) share nearly all machinery after a grant
exists, so they're built together. Three design decisions were confirmed with the human before
starting (none were dictated by the existing spec/contracts):

1. **Transfer trigger:** the custodian's node auto-initiates the session proposal (export →
   build proposal → send) the instant its `grant_access` workflow commits `AccessGranted` — for
   *both* UC-2 and UC-3. No separate consumer-side "pull" endpoint/message. UC-3's "Consumer
   later pulls" prose is satisfied at the ledger/state level (no `TransferRequested` present;
   transfer still completes), not via a literal pull action.
2. **Peer addressing:** there is no org→NodeId directory. The operator supplies the
   counterparty's live `node_id` explicitly in the admin API request body (same pattern as
   `networking.bootstrap_peers` already being config-supplied, not auto-discovered).
3. **Request visibility:** the custodian *does* get a durable, queryable record of inbound
   `RequestTransfer`s (UC-2) — the existing-but-unwired `access_requests` table (schema already
   present, `direction='INBOUND'`) gets a real port + a new `GET /access-requests` admin
   endpoint, and granting references it via `AccessGranted.in_response_to`.

Task order (each its own commit, acceptance named up front):
- **(a) Receipt signing primitive.** `medmesh-protocol::signature` only has `verify_ed25519`;
  add `sign_ed25519`. Acceptance: unit test round-trips sign → verify, and rejects a tampered
  message.
- **(b) Peer NodeId→public-key lookup.** `peers` table has no `node_id` column (only libp2p
  `PeerId`, org, pubkey) — the node-loop's live `NodeId→PeerId` map is in-memory only. Add
  `node_id` to `peers` (migration), populate it in `mark_ready` (already has `known.node_id`),
  and add `PeerCachePort::public_key_for_node(NodeId) -> Option<String>`. Needed to verify an
  inbound envelope's signature by sender `NodeId` (`medmesh-application::inbound`'s existing
  `handle_inbound` seam takes a raw pubkey, not a lookup mechanism). Acceptance:
  `medmesh-storage` state-transition test proves the column round-trips and is queryable by
  `node_id` after `mark_ready`'s upsert.
- **(c) `AccessRequestStorePort` + `SqliteAccessRequestStore`.** Mirrors the `InboundShareStorePort`
  pattern (M6 T5): `create` (INBOUND, PENDING), `get`, `decide` (APPROVED/DENIED, exactly once),
  `list_pending`. Acceptance: `cargo test -p medmesh-storage --test access_request` proves the
  state machine (create → approve exactly once; a second decision is a typed error).
- **(d) `POST /transfers` (Consumer) + `GET /access-requests` (Custodian) admin endpoints.**
  `POST /transfers` commits `TransferRequested` via `submit_or_queue` and creates an OUTBOUND
  `access_requests` row locally; also sends a `RequestTransfer` envelope P2P to the supplied
  `custodian_node_id` (best-effort notification — the ledger event is authoritative, not the
  P2P delivery). `GET /access-requests` lists pending INBOUND rows. Acceptance: OpenAPI-shape +
  admin_api integration test (401 without token, 201/200 happy path).
- **(e) Inbound envelope dispatch coordinator (medmesh-node).** A background task subscribing to
  `Libp2pTransport::subscribe()`'s `TransportEvent::Inbound`, decoding each payload as an
  `Envelope`, looking up the sender's pubkey via (b), running it through `handle_inbound` (c's
  replay/idempotency gate), then dispatching by `message_type` to real async workflow handlers
  in a new `medmesh-application::transfer_workflows` module (kept out of `medmesh-node` per
  "no business logic in adapter crates," §4). Handles: `RequestTransfer` (record an INBOUND
  `access_requests` row), `TransferSessionProposal` (Consumer: `accept_proposal`, spawn
  `engine.receive`, reply with `TransferSessionAccept`), `TransferSessionAccept` (Custodian:
  `create_outbound_session`, spawn `engine.send`), `TransferReceipt` (Custodian: verify
  signature, commit dual-signed `TransferCompleted` via `submit_or_queue`). Acceptance:
  `cargo test -p medmesh-transport`/`-p medmesh-application` unit tests per handler; wired
  end-to-end by (f).
- **(f) `grant_access` gains the auto-push side effect + PACS wiring into `bootstrap()`.**
  `medmesh_node::bootstrap` constructs a real `PacsPort` (config already selects
  orthanc/dicomweb/mock), a `TransferSessionStorePort`, and passes them + `transport` into the
  grant workflow so a successful grant immediately exports and sends the proposal. Acceptance:
  the two-node integration tests below.
- **(g) End-to-end integration tests (`medmesh-node/tests/`).** `transfer_request_first.rs`
  (UC-2: two real nodes, mock PACS, full register→request→grant→transfer→receipt→
  `TransferCompleted` sequence, asserts `transfer_sessions.status=COMPLETED`,
  `bytes_transferred==total_bytes`, ledger holds the three events in order) and
  `transfer_grant_first.rs` (UC-3: same, skipping the request step, asserting **no**
  `TransferRequested` is present). These are the acceptance checks T1's own entry above already
  names for UC-2/UC-3.
  - **Seam bug found + fixed (ADR-0050):** the first real run of `transfer_request_first.rs`
    against the live dev ledger proved `TransferCompleted` was rejected with
    `MissingDualSignature` on every real P2P-driven transfer -- `TransferReceipt` had no
    `operation_id` field, so `consumer_receipt_signature` never covered the exact byte layout
    `pallet_medmesh_ledger::complete_transfer` verifies. Fixed by adding `operation_id` to
    `TransferReceipt` (`transfer_session.schema.json`) and aligning
    `medmesh-protocol`/`medmesh-node::dispatch`/`medmesh-application` to sign and verify that
    exact tuple. Exactly the class of bug this task exists to catch (CLAUDE.md §3a).
  - **Gap found, not yet fixed:** `dispatch.rs`'s Consumer-side `handle_transfer_session_proposal`
    spawns `engine.receive`, verifies the hash, and sends the receipt -- it never calls
    `PacsPort::import`. UC-2/UC-3's own acceptance ("Recipient Orthanc contains the study") is
    unmet, and UC-4 (revoke → delete the managed copy) has nothing to delete. Tasks (h)/(i) below
    close this before UC-4 can be built.

- **(h) Consumer imports the received study after a verified receive.** `handle_transfer_session_
  proposal`'s spawned task calls `ctx.pacs.import(spool_path)` after `engine.receive` succeeds
  (before sending the receipt -- a failed import must not send an attestation the Custodian will
  trust), then updates the Consumer's `studies` row (seeded as a placeholder by task (e)'s FK fix)
  from its placeholder `local_pacs_reference` to the real one `import` returns via a new
  `StudyStorePort::set_local_pacs_reference(federation_study_id, new_reference)` (an `UPDATE`,
  not `create` -- the placeholder row already exists so `create`'s already-exists guard would
  reject it). `DispatchContext` gains a `pacs: Arc<dyn PacsPort>` field (`bootstrap` already
  constructs one for `GrantPusher`; the same `Arc` is reused, not a second instance). Acceptance:
  `transfer_request_first.rs`/`transfer_grant_first.rs` (task g) extended to assert the
  Consumer's `studies.local_pacs_reference` no longer starts with `remote-` after completion, and
  a new `medmesh-storage` unit test proves `set_local_pacs_reference` updates exactly one row and
  errors `NotFound` for an unknown id.
- **(i) UC-4: revoke notification, local deletion, `DeletionAcknowledged`.** `post_revoke` gains
  a best-effort P2P notify of the grant's consumer (same "ledger event is authoritative, push is
  best-effort" pattern as task (f)'s grant auto-push) carrying `grant_operation_id` +
  `federation_study_id` over a new `AccessRevoked` envelope message (already reserved in
  `message_type.rs`'s enum, never wired). The Consumer's dispatch handler for it: looks up its
  `studies` row, calls `PacsPort::delete(local_pacs_reference)`, tombstones the row
  (`studies.tombstoned=1`, `db_schema.sql` already has the column), and commits a signed
  `DeletionAcknowledged` directly via `medmesh_application::acknowledge_deletion` (already built,
  unused until now) referencing the revocation. Needs the Consumer's own org signing key in
  `DispatchContext` (already there as `org_secret_key`) and a `LedgerPort`/`OutboxPort` (already
  there). Acceptance: a new `medmesh-node/tests/revoke_and_delete.rs` two-node integration test
  (UC-4): after a completed transfer (task g's flow), `POST /grants/{id}/revoke` on the Custodian,
  then assert the Consumer's `studies` row for that study is tombstoned, its mock-PACS entry is
  gone (`MockPacs::metadata` returns `NotFound`), and the ledger holds `AccessRevoked` then
  `DeletionAcknowledged` in order (same finalized-event-collector technique as task (g)).

#### T1 sub-breakdown: UC-14 push accept-gate (ADR-0025) -- confirmed with the human, tasks (j)-(l)

Discovered while starting UC-14: task (f)'s "custodian auto-pushes the instant AccessGranted
commits" applies to grant-first (UC-3) exactly as much as request-first (UC-2) -- but ADR-0025
(recorded before this session, `decisions.md`) already decided the **push** (grant-first) path
must NOT stream off the grant alone; it needs an explicit `AcceptTransfer`/`RejectTransfer` from
the recipient first. `in_response_to` on `GrantAccessInputDto` is exactly the discriminator
already in hand: `Some` = pull (request-first, UC-2) = unchanged, auto-push stands (a request is
its own acceptance, ADR-0025). `None` = push (grant-first, UC-3/UC-14) = now gated. Confirmed
with the human to implement properly now rather than leave the conflict between task (f)'s
shipped behavior and ADR-0025 unresolved.

- **(j) Grant-first pushes create a `PENDING_ACCEPT` row instead of streaming.** Schema: add
  `access_grants.consumer_node_id` (nullable, local-only, `db_schema.sql`) -- the Custodian needs
  to re-address the Consumer when an asynchronous Accept/Reject arrives later, potentially after
  a restart, so this can't stay a transient function argument the way it was for task (f)'s
  synchronous auto-push. `post_grants`: when `in_response_to.is_none()`, persist
  `consumer_node_id` on the `GrantRow` and send a new best-effort `notify_access_granted` P2P
  notification (mirrors `notify_access_revoked`) carrying `federation_study_id`,
  `grant_operation_id`, `from_org`, and `expires_at` (computed from
  `sharing.push_accept_ttl_ms`, threaded into `AdminState`) -- instead of calling
  `grant_push.push_transfer` (task f's auto-push, now conditional on `in_response_to.is_some()`).
  The Consumer's new dispatch handler for this notification creates the local `inbound_shares`
  `PENDING_ACCEPT` row (`InboundShareStorePort::create`, already built M6 T5, unused until now).
  Acceptance: a `medmesh-node` integration test proves a grant-first `POST /grants` with no
  `in_response_to` produces a `PENDING_ACCEPT` row on the Consumer and **no** proposal/streaming
  activity, while `in_response_to: <id>` (pull) still streams immediately as task (g) already
  proves. **Done:** `transfer_grant_first.rs`'s updated flow asserts the `PENDING_ACCEPT` row +
  no `transfer_sessions` row before accept; `transfer_request_first.rs` (task g) already proves
  the pull path streams immediately.
- **(k) Accept triggers the transfer; reject/expiry revokes the grant.** `post_inbound_share_
  accept`/`_reject` (already transition the local row, M6 T5) additionally best-effort notify the
  Custodian: accept sends `AcceptTransfer` (new dispatch handler on the Custodian: looks up the
  `GrantRow` by `grant_operation_id`, resolves the study via `StudyStorePort`, and calls the same
  export+propose+send logic `GrantPusher::push_transfer` already implements -- reused, not
  duplicated); reject sends `RejectTransfer` (Custodian's handler calls `revoke_access` (task i's
  already-built workflow) since ADR-0025's "auto-revokes" means the on-ledger `AccessRevoked`
  UC-4 already provides, not a new off-ledger mechanism -- "Accept/Reject stay peer-to-peer" means
  no new *event*, not that revoking itself skips the ledger). Acceptance: two-node integration
  tests for both outcomes -- accept completes a real transfer end-to-end (reusing task (g)'s
  completion assertions), reject results in the Custodian committing `AccessRevoked` with no
  transfer ever streaming. **Done:** accept path proven by `transfer_grant_first.rs`'s updated
  flow and `revoke_and_delete.rs`'s updated flow (both now accept before asserting completion);
  reject path proven by the new `push_reject.rs` (`AccessRevoked` on-ledger, no
  `transfer_sessions` row on either side).
- **(l) TTL auto-revoke for an unanswered push.** A background sweep (polling
  `InboundShareStorePort::list_overdue`, already built M6 T5, unused until now) on the Consumer:
  for each overdue `PENDING_ACCEPT` row, `decide`s it `EXPIRED` locally and sends the same
  `RejectTransfer` notification task (k) wires, so the Custodian revokes exactly as it would for
  an explicit reject. Acceptance: a test seeding a row with `expires_at` in the past proves the
  sweep expires it and the Custodian's grant ends up `REVOKED` on-ledger. **Done:**
  `spawn_ttl_sweep` (`medmesh-node/src/lib.rs`, polls every `TTL_SWEEP_INTERVAL` = 30s); proven
  by the new `push_ttl_expiry.rs` (a near-zero `sharing.push_accept_ttl_ms` makes the row overdue
  immediately, so the sweep's first tick expires it and revokes the grant on-ledger with no
  operator action). Surfaced a real transport bug fixed as ADR-0051 (libp2p's default 10s
  `idle_connection_timeout` was dropping the connection during the TTL's idle gap).

#### T1 sub-breakdown: UC-6 integrity failure (two-node acceptance test)

- **UC-6 (integrity failure aborts import).** The hash-mismatch mechanism itself
  (`medmesh-transfer::engine::receive`) was already unit-proven; missing was a *real* two-node
  test through the full admin-API/dispatch/ledger wiring. New `integrity_failure.rs`: a real
  request-first (UC-2) transfer, with a background task racing the Custodian's own dispatch
  coordinator -- it polls the Custodian's local `transfer_sessions` for the OUTBOUND row
  `create_outbound_session` persists *right before* `engine.send` is spawned, and the instant
  that row appears, overwrites the exported spool file's bytes on disk (same length, so
  `total_bytes` stays consistent) -- the last possible moment before the (single-chunk) file
  gets read. A `tokio::task::yield_now()` busy-poll (not a timer-based `sleep`, which lost the
  race in testing) reliably wins in practice; confirmed across multiple runs against the live
  ledger. Asserts: Consumer's INBOUND session reaches `FAILED` (never `COMPLETED`), the
  Consumer's `studies.local_pacs_reference` placeholder is never replaced (import never called),
  and no `TransferCompleted` lands on-ledger for the grant even after a settle window.
  **Gap found, not yet fixed:** per `01_use_cases.md`'s UC-6 Flow, a hash mismatch should also
  notify the Custodian and record a local audit event -- `dispatch.rs` currently only logs the
  failure (`tracing::error!`), no P2P notification, no audit_log write (no `AuditPort` exists
  yet at all, T2's job). Not required by UC-6's own stated acceptance bar ("proven by
  integrity_hash vectors + an integration test injecting a corrupted payload"), so left for a
  future task rather than expanding this one's scope.

#### T1 sub-breakdown: UC-7 (replay/duplicate rejection) and UC-8 (crash recovery)

- **UC-7 (replayed/stale/duplicate messages are rejected).** No new work: `handle_inbound`
  (`medmesh-application/src/inbound.rs`) — verify signature -> replay-check -> idempotency-check
  -> execute-once -> record — is the exact function `medmesh-node/src/dispatch.rs`'s
  `handle_envelope` calls for every real inbound P2P envelope, and
  `medmesh-application/tests/inbound_seam.rs` (pre-existing, M3 T4) already proves it against
  real (not mocked) `SqliteReplayGuard`/`SqliteIdempotencyStore`: forged signatures, stale
  sequence numbers, duplicate message ids, and repeated operation ids (effect-count-stays-1)
  are all covered end-to-end. UC-7's acceptance bar was already met before this milestone.
- **UC-8 (node restart mid-workflow recovers cleanly) — conservative scope, ADR-0052.**
  `recover_interrupted_sessions` (`medmesh-node/src/lib.rs`) runs on every `bootstrap()`, before
  the dispatch coordinator starts: lists every `transfer_sessions` row still
  `PENDING`/`IN_PROGRESS` (`TransferSessionStorePort::list_in_progress()`, already built,
  previously unused), marks each `FAILED`, and deletes its `spool_path` file from disk
  (best-effort; a missing file isn't an error). No protocol/wire change, no new
  `TransferStatus` variant, no `workflow_instances` reconciliation (confirmed unused by the
  real boot/dispatch path — see ADR-0052). **Done:** proven by
  `medmesh-node/tests/crash_recovery.rs` — boots a node, plants an `IN_PROGRESS` session row +
  a partial spool file exactly as a `SIGKILL` would leave them, abandons that node without a
  graceful shutdown, reboots against the same sqlite file, and asserts the row is now `FAILED`
  with `bytes_transferred` untouched and the spool file gone.

#### T1 sub-breakdown: UC-18 emergency/break-glass -- part A (pallet contract fix, ADR-0053)

- **Gap found starting UC-18:** `OnLedgerEventPayload::AccessGranted` (`medmesh-core`) already
  modeled `emergency: bool` / `reason_for_access_hash: Option<String>` (matching
  `events.schema.json`), but `pallet-medmesh-ledger`'s `grant_access` extrinsic had no parameter
  for either -- `medmesh-ledger::submit()`'s `AccessGranted` arm used `..` to silently drop both
  fields. Every emergency grant would have committed on-chain indistinguishable from an ordinary
  grant.
- **Fix (ADR-0053, human-approved before implementing):** `grant_access` gains `emergency: bool`
  and `reason_for_access_hash: Option<Sha256Bytes>` params, both included in the signed message
  tuple (so a relayer can't flip `emergency` post-signature) and in `Event::AccessGranted`.
  `GrantRecord` storage unchanged (no other extrinsic reads either field). `medmesh-ledger`'s
  `submit()` updated to actually send both instead of dropping them.
- **Done:** `pallet-medmesh-ledger`'s `emergency_grant_access_round_trips_and_completes` +
  `flipping_emergency_after_signing_invalidates_the_signature` (in-process pallet tests, 26/26
  passing); the Docker image (`app/ledger-node/Dockerfile`) rebuilt and the test chain restarted
  on the new pallet code; `medmesh-ledger/tests/substrate_integration.rs`'s new
  `emergency_grant_reaches_the_chain_with_the_flag_set` submits a real emergency grant and
  decodes the finalized block's event to assert `emergency == true` on-chain (passing against the
  rebuilt chain, alongside the 4 pre-existing live-chain tests with no regression); full
  `medmesh-node --test '*'` suite re-run against the rebuilt chain, all green.
- **Also resolved:** ADR-0049 (clock authority for TTLs), needed before UC-18's part B
  (auto-grant/auto-accept/`emergency_access_ttl_ms` auto-revoke) -- Option A (issuer clock +
  bounded grace window) confirmed.
#### T1 sub-breakdown: UC-18 emergency/break-glass -- part B (app-layer auto-release)

- **Entry point:** `POST /transfers`'s `RequestTransferInputDto` gains `emergency: bool`
  (default false); when true, `reason_for_access` is mandatory (400 otherwise) -- the "mandatory
  structured justification" UC-18's Flow requires. Threaded through the OUTBOUND `access_requests`
  row (previously hardcoded `emergency: false`) and into `notify_request_transfer`'s payload
  (extended from `(study, consumer_org)` to `(study, consumer_org, emergency,
  reason_for_access)`).
- **Auto-release:** `handle_request_transfer_notification` (`medmesh-application`) now returns the
  created `AccessRequestRow` (previously `()`), so `medmesh-node/src/dispatch.rs`'s `RequestTransfer`
  handler can inspect it. When `row.emergency && ctx.emergency_auto_release`,
  `auto_release_emergency_grant` runs the same `grant_access` + local `GrantRow` + `grant_push`
  auto-push sequence a manual `POST /studies/{id}/grants` pull triggers -- no operator action.
  `reason_for_access_hash` is computed (SHA-256 hex) only when `config.sharing.
  reason_for_access_ledger_hash` is set, matching ADR-0029's "off by default".
  Best-effort/logged like every other auto-action in this milestone (task f's auto-push, UC-9's
  outbox pattern) -- a failure here never wedges the dispatch coordinator's event loop.
- **Not-emergency / not-opted-in path is unchanged:** the INBOUND `access_requests` row is still
  created and visible in `GET /access-requests` with `emergency`/`reason_for_access` populated --
  satisfies "queued flagged URGENT for manual operator action" (no new `access_requests.status`
  value needed; `emergency: true` + `status: PENDING` already conveys it).
- **Circular-dependency fix (incidental, forced by adding `grant_push` to `DispatchContext`):**
  `GrantPusher` previously held a whole `DispatchContext`, which would have made `DispatchContext`
  and `GrantPusher` unable to construct each other once `DispatchContext` itself needed a
  `grant_push` field. `GrantPusher` now holds only the specific `Arc`s it needs (`transport`,
  `node_secret_key`, `own_node_id`, and a new `PendingProposals` type alias shared with
  `DispatchContext`, both constructed by `bootstrap` before either). `handle_accept_transfer`
  (UC-14) simplified to call `ctx.grant_push` directly instead of constructing its own ad-hoc
  `GrantPusher`.
- **Deferred (per human sign-off):** the mandatory post-hoc review record UC-18's Flow also calls
  for -- no `AuditPort`/audit_log exists yet (T2's job); a `tracing::warn!` at auto-release time is
  the only record until that lands. Auto-revoke via `emergency_access_ttl_ms` (ADR-0049's grace
  window) is not yet wired -- no background sweep reads that config field yet, analogous to
  `spawn_ttl_sweep` but for emergency grants; left for a follow-up task since it's a distinct
  acceptance concern (time-boxed auto-revoke) from "auto-release happens" (this task's scope).
- **Done:** `medmesh-application/tests/transfer_workflows.rs`'s updated
  `request_transfer_notification_records_an_inbound_access_request` (asserts `emergency`/
  `reason_for_access` round-trip false/None) + new
  `request_transfer_notification_carries_emergency_and_reason_through` (true/Some case); new
  `medmesh-node/tests/emergency_auto_release.rs`'s
  `emergency_request_auto_releases_with_no_operator_grant_call` -- two real nodes, Custodian with
  `emergency_auto_release: true`, Consumer POSTs an emergency `/transfers` with a justification,
  no `POST /grants` call anywhere in the test; asserts a local `access_grants` row appears with
  `emergency = 1`, the transfer completes end-to-end on both sides, and the finalized
  `AccessGranted` ledger event's `emergency` field decodes to `true` (proving ADR-0053's pallet
  fix through real two-node wiring, not just the direct-submit test in `medmesh-ledger`). Passed
  twice consecutively against the live rebuilt chain; full `medmesh-node --test '*'` suite
  re-run with no regressions (one unrelated pre-existing flake reproduced and confirmed: parallel
  `sudo(set_member)` tx-pool nonce contention across test binaries, passes cleanly alone -- not a
  regression from this change).

#### T1 sub-breakdown: UC-17 federated patient merge

- **Contract fix found before any code (ADR-0055):** `merge_session.schema.json`'s
  `RequestMergePayload`/`AcceptMergePayload` carried no `operation_id`, but the pallet's
  `merge_patients` verifies both signatures over `(b"PatientMerged", operation_id,
  alias_patient_id, canonical_patient_id)` -- same bug class as ADR-0050's `TransferReceipt`.
  Fixed the schema (added `operation_id`, echoed in `AcceptMergePayload`/`RejectMergePayload`,
  corrected the signature description) before writing any Rust code against it.
- **Scope (ADR-0054-extension decisions, human-approved):** ADR-0045 item 1 only (read-time
  alias resolution) -- items 2/3 (simultaneous cross-merge tie-break, post-reject evidence
  retention/purge) explicitly deferred, same treatment as UC-6/UC-18's deferred gaps. Pending
  merge requests held in-memory only (`PendingInboundMerge`/`PendingOutboundMerge`,
  `medmesh-ports`), matching `PendingProposal`'s existing precedent -- no new schema table.
- **New pieces:** `medmesh-protocol::merge_session` (`RequestMergePayload`/`AcceptMergePayload`/
  `RejectMergePayload`, the latter's `signable_bytes()` matching the pallet exactly);
  `RequestMerge`/`AcceptMerge`/`RejectMerge` added to `KNOWN_MESSAGE_TYPES`;
  `PatientAliasStorePort` + `SqlitePatientAliasStore` (`patient_aliases` table, previously
  unused); `medmesh-application::merge_patients` (thin wrapper over
  `LedgerPort::submit_patient_merge`, no outbox -- UC-9 resilience out of scope here) +
  `notify_request_merge`/`notify_accept_merge`/`notify_reject_merge` (the latter two build and
  sign the protocol-layer payload internally, so `medmesh-api` -- which may not depend on
  `medmesh-protocol`, `04_architecture.md` §3 -- only ever passes raw fields).
  `medmesh-node/src/dispatch.rs` handles inbound `RequestMerge` (records pending, counterparty
  side), `AcceptMerge` (cross-checks against a `pending_outbound_merges` entry this node's own
  operator actually sent -- a peer can't get this node to submit `PatientMerged` as
  writer/initiator for a merge nobody here proposed -- then commits + records its own
  `patient_aliases` row), `RejectMerge` (discards the pending outbound entry).
  `medmesh-api`'s `POST /merge-requests` (initiator), `GET /merge-requests` +
  `POST /merge-requests/{id}/accept` + `POST /merge-requests/{id}/reject` (counterparty) --
  the pending-merge maps are constructed once by `bootstrap` and shared between
  `DispatchContext` and `AdminState` (neither crate may depend on the other).
- **Deferred, per scope decision:** the "every member reconciles patient_aliases" language in
  ADR-0027/UC-17 is satisfied only for the initiator + counterparty (each writes its own row
  directly); a general ledger-event-driven reconciliation consumer for every *other* consortium
  member is not built (no such generic FPID-lookup infrastructure exists yet to retrofit either).
- **Done:** `medmesh-protocol`'s `accept_merge_signable_bytes_matches_the_pallet_tuple_shape`
  (unit); new `medmesh-node/tests/patient_merge.rs` -- two real nodes, each independently
  registers a study under a different FPID for "the same patient" (UC-17's own actor
  description), `accepted_merge_commits_dual_signed_and_reconciles_both_sides` (initiator
  proposes, counterparty accepts, asserts both sides' `patient_aliases` resolve alias ->
  canonical and the dual-signed `PatientMerged` lands on the real chain) and
  `rejected_merge_produces_no_ledger_event_and_no_alias` (asserts no `PatientMerged` event and no
  alias row on either side). Both passing against the live rebuilt chain; full
  `medmesh-node --test '*'` suite re-run with no regressions (same pre-existing tx-pool nonce
  flake as UC-18, confirmed unrelated).

#### T1 sub-breakdown: UC-15 identified pull with patient matching

- **Two safety-critical design forks resolved before implementing (human-approved):**
  ADR-0048 [SAFETY] (two-person review for a non-deterministic match, enforced in
  `medmesh-api::admin::post_grants` itself, not just a future Console convention) and the
  mint-vs-hold open question in `01_use_cases.md` (mint an FPID-only `patients` row pending a
  later operator link, resolved for the Custodian's matching path specifically -- UC-16's own
  manifestation remains open). A third schema decision (ADR-0056) covers the concrete columns:
  `patients.local_patient_id` made nullable, `access_requests` gains
  `patient_matching_payload`/`match_type`/`matched_by_user`, `access_grants` gains
  `non_deterministic_match`.
- **New pieces:** `medmesh_core::patient_matching` (`PatientMatchingPayload`/`NationalId`, with a
  `.validate()` covering what a plain Rust type can't express structurally -- `sex`'s enum,
  non-empty strings -- since no JSON-schema-validator library is used anywhere in this codebase);
  `MatchType` (`medmesh-core::state`); `PatientRepositoryPort`/`SqlitePatientRepository` over
  `patients`; `AccessRequestStorePort::record_match`. `POST /transfers` gains an optional
  `patient_matching_payload`, threaded through `notify_request_transfer`'s payload (now 5
  fields) to the Custodian.
- **Matching logic (`medmesh-node/src/dispatch.rs`'s `RequestTransfer` handler):** a
  `national_id` present triggers `auto_match_deterministic` automatically -- looks up
  `patients` by `(assigning_authority, value)`, mints a fresh FPID-only row if this exact
  national ID has never been seen (still deterministic: "not seen before" is unambiguous), no
  operator involved (`matched_by_user: None`). No `national_id` leaves the request unmatched for
  the operator's new `POST /access-requests/{id}/match` (link an existing FPID or `mint_new`),
  which is always `NonDeterministic`.
- **ADR-0048 enforcement:** `post_grants` now checks, when `in_response_to` references a
  `NonDeterministic`-matched request, that the granting call's acting-user differs from the
  request's `matched_by_user` -- 400 otherwise. `GrantRow`/`GrantDto` carry
  `non_deterministic_match` for audit visibility.
- **Done:** `medmesh-core::patient_matching`'s 5 unit tests (valid/invalid payloads -- satisfies
  UC-15's "schema-conformance test... valid/invalid matching payloads" acceptance bar, since no
  JSON-schema-validator library is used in this codebase; a hand-written Rust check mirroring
  the schema's constraints is this project's established convention); new
  `medmesh-node/tests/identified_pull.rs` --
  `deterministic_match_resolves_automatically_and_transfer_completes` (national ID present, no
  operator action, transfer completes end-to-end) and
  `non_deterministic_match_requires_a_second_distinct_acting_user` (ADR-0048's gate: same
  acting-user rejected 400, distinct acting-user succeeds with `non_deterministic_match: true`
  on the resulting grant). Both passing against the live rebuilt chain (one individually-
  confirmed-passing instance of the same pre-existing tx-pool nonce flake as UC-17/UC-18 -- a
  leaked background task from a prior test's `bootstrap()` call in the same process, not fixed
  here since it predates this session's work and affects every two-node test file equally).

#### T1 sub-breakdown: UC-16 follow the chain

- **Design fork resolved via a spike (ADR-0057, ADR-0017's spike-first-for-ledger discipline):**
  the pallet's `Studies` map is keyed by `federation_study_id`, not patient -- no indexed
  on-chain lookup by FPID exists. Spiked whether `subxt`'s dynamic API can iterate a full
  `StorageMap` client-side (confirmed against the live chain); chose that over adding a new
  pallet-indexed storage map, since a full scan needs zero pallet changes (no migration, no
  Docker rebuild) and the `Studies` map is small at this reference implementation's scale.
- **New pieces:** `LedgerPort::find_studies_by_patient` (a full `Studies` scan, decoding each
  `StudyRecord` and filtering by `federation_patient_id` client-side); `MockLedger` impl (filters
  its own `submitted` map); `GET /patients/{federationPatientId}/studies` admin endpoint
  (returns `custodian_org_id` only -- no peer directory service exists yet, so the operator
  still supplies `custodian_node_id` per pull, same pattern as every other cross-node call in
  this API).
- **No new orchestration code for the fan-out itself:** "follow the chain" is just the operator
  calling the *existing* `POST /transfers` once per discovered custodian -- each pull already
  creates its own independent `access_requests` row with no linkage to any other, so partial
  fulfillment (one custodian grants, another never acts) falls out naturally from machinery
  already built for UC-2, not new code.
- **Done:** `medmesh-ledger/tests/substrate_integration.rs`'s
  `find_studies_by_patient_returns_every_custodian_for_a_shared_fpid` (two orgs register under
  the same FPID; both are found; an unrelated FPID returns neither) against the live chain; new
  `medmesh-node/tests/chain_discovery.rs`'s `independent_fan_out_with_partial_fulfillment` --
  **three** real nodes (a Consumer, two independent Custodians who've never coordinated),
  bootstrapped in-process (no docker-compose topology change needed, since these tests never use
  docker-compose); the Consumer discovers both custodians via `GET /patients/{fpid}/studies`,
  sends an independent pull to each, Custodian A grants and its transfer completes end-to-end,
  Custodian B never acts and its `access_requests` row stays `PENDING` with no `transfer_sessions`
  row ever created on the Consumer's side for it -- proving neither custodian's outcome is
  contingent on the other's (ADR-0026). Passing twice consecutively against the live rebuilt
  chain; full `medmesh-node --test '*'` suite re-run with no regressions (one instance of the
  same pre-existing tx-pool nonce flake, this time in a different, unrelated test file --
  confirming it's genuinely environmental/random, not specific to any one test's code; passes
  cleanly alone).

### T2 — Operational readiness: health, metrics, audit, diagnostics — **DONE**
- **Precondition:** T1.
- **Change:** complete `medmesh-api` read endpoints (`/transfers`, `/audit`, `/organizations`,
  `/health` with real mode + peer/orthanc/ledger status) per `openapi/admin_api.yaml`; expose
  metrics on the separate bound port; implement the Health Monitor background service.
- **Acceptance:** OpenAPI-conformance test for every endpoint (auth required on mutating paths,
  200 shapes match schemas); `/health` reflects real dependency status when a dep is toggled.
- **Risk / notes:** audit endpoint must expose no PHI — assert on the response shape.
- **Status:** all read endpoints wired (`GET /studies`, `/transfers`, `/audit`, `/organizations`)
  with new `StudyStorePort::list_all`/`TransferSessionStorePort::list_all`/`OrganizationsPort`/
  `AuditLogPort` + Sqlite adapters, all auth-gated and asserted against real HTTP requests in
  `admin_api.rs`. Fixed a real contract gap found while wiring `GET /studies`: `Study.
  federation_patient_id` is now `nullable: true` (a Consumer's placeholder managed-copy row has
  none yet) and `StudyRow` gained a real `created_at` field (previously only fabricated at
  `POST /studies` response time, never persisted for a later listing) -- human-approved before
  implementing. The Health Monitor now really polls `PacsPort::discover` on a fixed interval
  (`spawn_orthanc_health_monitor`, mirroring the existing ledger reconciler) so `orthanc_up` is a
  live flag, not a hardcoded `false`; proven both ways (`health_endpoint.rs`'s mock-backend "up"
  case, `orthanc_outage.rs`'s real-`OrthancPacs`-pointed-at-an-unreachable-port "down" case,
  mirroring `ledger_outage.rs`'s existing convention). `GET /audit` is backed by a real
  `SqliteAuditLogStore`, wired at the fixed `LocalAuditEvent` vocabulary's natural call sites
  (`TransferStarted`/`TransferFailed` in `dispatch.rs`'s inbound transfer handler,
  `ConnectionEstablished`/`ConnectionLost` via a second transport-event subscriber in
  `bootstrap`) plus the UC-18 emergency auto-release post-hoc review record ADR-0054 explicitly
  deferred to this task (mirrors the just-committed `AccessGranted` with the ADR-0042 `system:`
  attribution convention) -- all four proven end-to-end against the real dev ledger
  (`integrity_failure.rs`, `peer_discovery.rs`, `emergency_auto_release.rs`). `TransferProgress`
  (the fifth vocabulary member) is deliberately NOT wired: no cadence is specified anywhere
  (per-chunk would bloat `audit_log` for no defined benefit), so this is left as a documented gap
  rather than a guessed-at interval -- record a decision if/when a real cadence requirement shows
  up. Metrics: added `metrics`/`metrics-exporter-prometheus` (Prometheus text exposition, no
  built-in HTTP listener -- served via `medmesh-api`'s own `/metrics` route, human-approved
  low-impact choice), a process-global recorder installed once in `bootstrap` (gracefully skipped,
  not fatal, if a second `bootstrap()` in the same process tries to install it twice -- every
  in-process multi-node test), bound on `observability.metrics_bind_addr` (`BootedNode.
  metrics_local_addr`, always distinct from the admin API port). Five metrics wired:
  `peers_connected`/`ledger_up`/`orthanc_up` (gauges, mirroring the existing health pollers),
  `transfers_total{status}` (counter: started/completed/failed), `studies_registered_total`
  (counter), `grants_active` (gauge, incremented on both a manual and an emergency-auto-released
  grant, decremented on revoke) -- proven end-to-end in `metrics_endpoint.rs` (a real `POST
  /studies` is reflected in `studies_registered_total` read back from `/metrics`, not asserted by
  inspection). Full gate green (fmt, clippy, unit, integration incl. every live-ledger-gated test,
  placeholder scan).

### T3 — Containerization + one-command up + smoke (03_runtime) — **DONE**
- **Precondition:** T1.
- **Change:** author `app/docker-compose.yml` (dev) and `app/docker-compose.prod.yml` (prod
  parity: TLS/proxy, no debug ports, env secrets) and `app/.env.example` with every variable from
  `03_runtime.md`. Add the boot smoke check to the verify gate. Every `sharing.*` config field
  (protocol v2, `config.schema.json`) needs a documented `.env.example` entry with a safe dummy
  value, same as every other required field. `medmesh-node`'s admin API stays plain-HTTP
  internally in both files (ADR-0038) — the TLS-terminating proxy itself is T3a, below.
- **Acceptance:** from a clean checkout, `docker compose -f app/docker-compose.yml up --build`
  brings both nodes up; `curl -fsS localhost:8080/health` returns 200/READY and node-a lists
  node-b as a peer. Prod compose builds and boots. Placeholder scan finds nothing.
- **Risk / notes:** build success ≠ running app — the gate boots the stack, not just builds it.
  The future Console + Console API get their own service(s) added to **both** compose files
  under the parity rule (CLAUDE.md §5c) **when they're built** (ADR-0022) — not a placeholder
  service now.
- **Status:** `app/Dockerfile` (multi-stage, pinned `rust:1.96.1-slim`/`debian:trixie-slim`),
  `app/docker-compose.yml` (dev: node-a/node-b, orthanc-a/orthanc-b pinned by digest, a real
  `--dev` Substrate chain built from `app/ledger-node`, a one-off `chain-seed` service seeding
  consortium membership), `app/docker-compose.prod.yml` (parity: named volumes, `restart:
  unless-stopped`, no `.env` file, real healthchecks, no debug/metrics ports published), and
  `app/.env.example` (dev secrets as real `KEY=value` lines; prod's env vars documented as
  comments only, to avoid a real bug found while testing this file -- see below). The literal
  acceptance command passes: both nodes reach `{"mode":"READY", "peers":1, ...}`.
  **Three real, previously-invisible bugs found and fixed via actually running this (per
  CLAUDE.md §5c's "Docker T0" guardrail), all recorded as ADRs:**
  1. (ADR-0060, human-approved) `admin_api.bind_addr` can't be host-reachable at all today
     without a config/validation change (loopback-or-TLS, and TLS is unconditionally rejected
     until T3a) -- kept loopback-only, the boot smoke check runs `docker compose exec node-a
     curl ...` inside the container's own namespace instead of from the host shell.
  2. (ADR-0061, human-approved before implementing) `medmesh-storage`'s schema `include_str!`
     reaches outside the Docker build context into `.claude/contracts/` -- fixed via a second
     named build context (`additional_contexts: {contracts: ../.claude/contracts}`), not a
     widened primary context or a duplicated schema file.
  3. (ADR-0062) `medmesh-ledger` used `subxt`'s `from_url` (rejects non-`localhost` `ws://`),
     breaking any real deployment referencing the ledger by a Compose service name or private
     hostname -- switched to `from_insecure_url` (still accepts `wss://`).
  4. (ADR-0063) `medmesh-transport`'s `SwarmBuilder` had no DNS resolution wired, so a
     `/dns4/<host>/...` bootstrap multiaddr (Compose service names, real prod hostnames per
     ADR-0039) failed to dial *completely silently* (`peers` stuck at 0, nothing in the logs) --
     added libp2p's `dns` feature + `.with_dns()`.
  The `./verify.sh` gate now includes the Docker build+boot+health smoke check (`--env-file
  .env.example`, deterministic dummy values, teardown via a trap); ran end-to-end and printed
  `verify: OK`, confirmed once with the manually-run live-ledger test container
  (`medmesh-ledger-test-t1g`) stopped first to free ports 9933/9944 (documented as the same
  class of pre-existing environmental port/nonce interaction as the tx-pool flake).

### T3a — Admin API TLS/mTLS reverse-proxy sidecar (ADR-0038) — **DONE**
- **Precondition:** T3.
- **Change:** add a reverse-proxy service (nginx/caddy/envoy) in front of each node's admin API
  in **both** compose files (§5c parity — not prod-only): in `docker-compose.yml`, the proxy
  terminates TLS with locally-generated self-signed dev certs; in `docker-compose.prod.yml`, it
  terminates TLS with real certs from the environment/secrets manager and additionally verifies
  client certificates (mTLS) before forwarding to the node's plain-HTTP loopback admin listener
  — the mTLS half is what lets the future Console (ADR-0022) authenticate to the admin API from
  a different server without the node itself holding TLS material. `medmesh-node` is unchanged
  by this task (per ADR-0038 it never terminates TLS); this is purely a new compose service +
  proxy config.
- **Acceptance:** `curl -fsS --cacert <dev-ca> https://localhost:<proxy-port>/health` succeeds
  through the dev proxy; a request without a client certificate to a mutating endpoint is
  rejected by the proxy in the prod compose config (asserted in the boot smoke check alongside
  T3's). Both compose files pass the §5c parity check (proxy service present in both, differing
  only in cert source + mTLS enforcement).
- **Risk / notes:** this task exists so `security.tls_enabled`'s fail-fast guard (ADR-0038,
  landed pre-M8) has a real termination point to point operators at — until this task ships, the
  documented answer for "how do I expose the admin API" is "you can't yet, only loopback."
- **Status:** `app/proxy/nginx.dev-{a,b}.conf` (TLS termination only) and
  `app/proxy/nginx.prod-{a,b}.conf` (TLS + optional-mTLS: `/health` exempted, every other path
  403s without a valid client cert) added, chosen via `AskUserQuestion` (nginx over Caddy).
  `app/proxy/gen-certs.sh` generates a dev CA + server + client cert at compose-up time into a
  named `certs` volume (chosen over committing fixed certs, also via `AskUserQuestion`) — a
  one-off `gen-certs` service in `docker-compose.yml` runs it; prod's `certs` volume is
  operator-provisioned (no gen-certs step there, matching real-cert-from-secrets-manager
  intent). Both compose files gained `proxy-a`/`proxy-b` sidecars using
  `network_mode: "service:node-a"`/`"service:node-b"` (reaches the node's loopback admin
  listener directly; port mappings `8443:443`/`8444:443` moved onto the owning node service
  since a `network_mode: service:x` service can't declare its own `ports:`). The acceptance
  command passes in both files: dev TLS proxy returns `READY` through `--cacert <dev-ca>`; prod
  proxy returns 200 on `/health` and 403 on `POST /studies` with no client cert presented.
  **A real, previously-invisible P2P lifecycle bug was found and fixed while proving this end-
  to-end (ADR-0064, human-approved before implementing):** real Docker container-to-container
  timing (as opposed to every existing test's `127.0.0.1`/near-zero-latency setup) exposed a
  startup race where node-a's bootstrap dial could complete a handshake round-trip before its
  own ledger connection was live, causing a valid handshake to be rejected — and that rejection
  never closed the connection, so the existing redial-on-`ConnectionClosed` logic never fired,
  leaving node-a stuck at `peers: 0` forever. Fixed by calling `swarm.disconnect_peer_id(peer)`
  on every handshake-rejection path in `handle_inbound_request`/`handle_outbound_handshake_
  response` (`crates/medmesh-transport/src/node_loop.rs`), reusing the already-tested redial
  path. Confirmed via `cargo test -p medmesh-transport` (no regressions in the existing
  handshake/reconnection/membership-gate/peer-discovery/swarm-connectivity tests) and two
  independent fresh `docker compose down -v && up` cycles, both reaching `{"mode":"READY",
  "peers":1}` on both nodes reliably. A second bug was found in `.claude/scripts/verify.sh`
  itself: the dev smoke block's teardown used `down -v`, deleting the `certs` volume the prod
  mTLS block's own comment said it reused — fixed by dropping `-v` from the dev block's
  teardown (final cleanup now happens via `-v` on the prod block's teardown instead). Also
  fixed the unrelated Windows/Git-Bash `MSYS_NO_PATHCONV` path-mangling bug affecting every
  `docker run .../certs/...` invocation in the gate. Full gate green end-to-end
  (`verify: OK`), including both new proxy smoke checks.

### T4 — Security review + key lifecycle checks
- **Precondition:** T1.
- **Change:** verify the three-key model end-to-end (ADR-0011): node key ≠ org key ≠ TLS; peer
  transport is Noise (no TLS); admin API requires the operator token. Add tests for org key
  rotation and suspension propagation (from M7). Run `cargo audit`/`cargo deny` in the gate.
  **Rate-limit + audit identified requests** (`CONSOLE_design.md` §10.11): a repeated P2P
  identified pull (UC-15, carrying `patient_matching_payload.schema.json`) to the same org is the
  P2P analog of a confirmation attack — probing whether a given patient's demographics/national
  ID resolve to a local record without ever completing a real transfer. Rate-limit outbound
  identified requests per counterparty and audit every inbound one (accepted or not) in
  `audit_log`, so repeated-probe patterns are visible to an auditor even when no grant results.
- **Acceptance:** tests prove: a forged peer is rejected; an unauthenticated admin mutation is
  401; a suspended org cannot transact; a rotated org key is accepted only after its on-ledger
  event; an inbound identified request beyond the configured rate limit is rejected and every
  inbound identified request (accepted or rejected) has a corresponding `audit_log` row.
  `cargo audit` clean (or documented waivers).
- **Risk / notes:** these are the review's security-critical majors (M2, M6, M7, M8) made
  executable — required before any non-test deployment.

### T5 — Hardening: docs, performance baseline, final gate
- **Precondition:** T1–T4.
- **Change:** finalize README + `.env.example` (no template text), document public interfaces,
  capture a performance baseline (transfer throughput, memory ceiling), remove any placeholder
  implementations, and confirm all architectural invariants (`04_architecture.md` §6) hold.
- **Acceptance:** full `./verify.sh` green including integration + placeholder scan; the DoD
  checklist in `CLAUDE.md §5b` is satisfied for every ★ flow; no known critical defects.
- **Risk / notes:** "ready for public release" = the whole DoD, not just passing tests.

## Out of scope for this plan
FHIR/RIS, AI workflows, alternative PACS adapters, multi-region HA, decentralized governance,
web admin UI — all future work per `00_overview.md` non-goals.
