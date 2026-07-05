# 08 — Full federation workflow + operational readiness + hardening

Linked intent: all of `.claude/specs/` — this milestone proves the ★ critical flows in
`01_use_cases.md` end-to-end on real wiring and prepares for publication.
Linked contracts: every file in `.claude/contracts/`; `03_runtime.md` (compose, smoke)
Milestone order: ADR-0006 (M8 of 8). Combines the original ops-readiness + hardening milestones.

## Tasks

### T1 — End-to-end two-node federation (all ★ flows on real wiring)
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

### T2 — Operational readiness: health, metrics, audit, diagnostics
- **Precondition:** T1.
- **Change:** complete `medmesh-api` read endpoints (`/transfers`, `/audit`, `/organizations`,
  `/health` with real mode + peer/orthanc/ledger status) per `openapi/admin_api.yaml`; expose
  metrics on the separate bound port; implement the Health Monitor background service.
- **Acceptance:** OpenAPI-conformance test for every endpoint (auth required on mutating paths,
  200 shapes match schemas); `/health` reflects real dependency status when a dep is toggled.
- **Risk / notes:** audit endpoint must expose no PHI — assert on the response shape.

### T3 — Containerization + one-command up + smoke (03_runtime)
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

### T3a — Admin API TLS/mTLS reverse-proxy sidecar (ADR-0038)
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
