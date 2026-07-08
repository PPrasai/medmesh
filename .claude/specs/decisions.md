# Decision log (ADRs)

> One short entry per real decision, newest first. Captures *why* a choice was made so
> future sessions don't re-litigate or quietly drift.

The entries below resolve the findings from the pre-implementation architecture review
(`../../REVIEW_Architecture_Approval.md`) — each blocker (B1–B6) and security-critical major
(M1–M8) — plus decisions from the implementability self-review (ADR-0016 encoding, ADR-0017
ledger spike). These decisions are binding on the specs, contracts, and plans in this repo.

---

## 2026-07-08 — ADR-0064 — A rejected handshake now disconnects the peer, so the existing redial logic can retry it
- Context: M8 T3a's Docker Compose dev smoke test exposed a real, previously-invisible P2P
  lifecycle bug: node-a (the side with a configured `bootstrap_peers` entry) dials node-b
  essentially immediately at swarm startup, which can complete a full handshake round-trip
  before node-a's own `SubstrateLedger::connect_in_background` has finished connecting. When
  that happens, node-a's `is_active_member(node-b's org)` membership check conservatively
  returns `false`, so `validate_handshake` rejects a perfectly valid handshake response.
  `handle_inbound_request`'s `Err(rejection)` branch and `handle_outbound_handshake_response`'s
  failure paths (decode failure, non-`Accepted` response, `validate_handshake` failure) only
  ever sent a `Rejected` control response (or silently returned) -- none of them closed the
  underlying connection. Since `redial_or_forget` (the only place that retries a bootstrap dial)
  is wired solely to `SwarmEvent::ConnectionClosed`/`OutgoingConnectionError`, a rejected-but-
  still-open connection never retried: node-a was reproducibly stuck at `{"mode":"LOCAL_ONLY",
  "peers":0}` forever, confirmed across multiple fresh `docker compose down -v && up` cycles
  (ruling out stale-volume state). Every existing test used `127.0.0.1` with mocked/near-zero-
  latency ledgers, which is exactly why this startup race was invisible until real Docker
  container-to-container timing exercised it (CLAUDE.md §5c: "Docker T0 ... structural failures
  surface only in the container").
- Decision (human-approved): on every handshake-rejection path in both `handle_inbound_request`
  and `handle_outbound_handshake_response` (`crates/medmesh-transport/src/node_loop.rs`), call
  `swarm.disconnect_peer_id(peer)` after the rejection is otherwise handled. This reuses the
  already-tested `ConnectionClosed` -> `redial_or_forget` path unchanged -- no new retry
  machinery, no timing/backoff tuning.
- Why: the smallest correct fix. A transient rejection (a genuine startup race, not a real
  membership/signature/network-id violation) should self-heal within one redial cycle instead
  of leaving the peer stuck forever with no recovery path. Confirmed via `cargo test -p
  medmesh-transport` (all pre-existing handshake/reconnection tests still pass unchanged) and
  two independent fresh `docker compose down -v && up` cycles, both reaching `{"mode":"READY",
  "peers":1}` on both nodes reliably.
- Rules out: adding a fixed startup delay before node-a's bootstrap dial (papers over the race
  instead of fixing the missing retry path, and would still fail under different timing); adding
  a bespoke rejection-specific retry timer (duplicates logic `redial_or_forget` already has).
- Status: accepted

---

## 2026-07-07 — ADR-0063 — libp2p gains the `dns` feature: bootstrap multiaddrs can name a host, not just a raw IP
- Context: M8 T3's Docker Compose topology addresses node-b from node-a via
  `/dns4/node-b/tcp/4002/p2p/<PeerId>` (a Compose service name -- container IPs aren't stable
  across recreations). `medmesh-transport::build_swarm`'s `SwarmBuilder` only had `.with_tcp(...)`
  wired (no DNS resolution), so the raw TCP transport can't parse a `/dns4/` component at all --
  the dial fails synchronously and *completely silently*: `node_loop.rs`'s `let _ =
  swarm.dial(...)` discards the synchronous error, and a transport-unsupported failure never
  even reaches the event loop as a visible `OutgoingConnectionError`. `peers` stayed `0` forever
  with nothing in the logs to explain why.
- Decision: added the `dns` feature to the pinned `libp2p = "=0.56.0"` dependency and
  `.with_dns()` to the `SwarmBuilder` chain in `build_swarm` (`crates/medmesh-transport/src/
  swarm.rs`), right after `.with_tcp(...)`.
- Why: this isn't Docker-specific -- ADR-0039 already documents that a real prod bootstrap peer
  is "a public IP+open port, or a private link/VPN/WireGuard overlay," and operators generally
  reference peers by hostname (DNS entries change less than IPs). Every existing test used
  `127.0.0.1` bootstrap addresses, which is exactly why this gap was invisible until Docker
  Compose's service-name addressing exercised it for the first time (CLAUDE.md §5c: "Docker T0
  ... structural failures surface only in the container").
- Rules out: hardcoding container IPs via Compose's static `ipv4_address` (works, but doesn't
  fix the underlying gap a real DNS-addressed prod bootstrap peer would still hit).
- Status: accepted

---

## 2026-07-07 — ADR-0062 — `medmesh-ledger` uses `OnlineClient::from_insecure_url`, not `from_url`
- Context: M8 T3's dev compose points every node at `ws://substrate-dev:9944` (a Compose service
  name, not `localhost`). `subxt::OnlineClient::from_url` rejects any `ws://`/`http://` URL whose
  host isn't `localhost`/`127.0.0.1` with `Error::Rpc(InsecureUrl(..))` -- its own opinionated
  safety default, not a check either the pallet or any MedMesh spec asks for. Every existing
  ledger test connects via `127.0.0.1`, so this was invisible until the compose topology used a
  real service name for the first time.
- Decision: `SubstrateLedger::connect`/`connect_in_background`'s reconnect loop
  (`crates/medmesh-ledger/src/lib.rs`) and the new `seed_members` bin both now call
  `OnlineClient::from_insecure_url` instead of `from_url`. `from_insecure_url` still accepts
  `wss://` -- it only *stops rejecting* plain `ws://` to a non-localhost host; nothing about the
  actual connection changes for an operator who supplies a `wss://` URL.
- Why: no MedMesh spec requires TLS on the ledger RPC connection (`07_security.md` describes
  none; `03_runtime.md`'s `MEDMESH_TLS_CERT_PATH` covers the admin API); a plain `ws://` to a
  private Docker network or an internal validator endpoint is a legitimate, common deployment
  shape this project never restricted. `from_url`'s rejection is a client-library-level safety
  net for public-internet endpoints, not a MedMesh security requirement.
- Rules out: forcing `wss://` for every deployment (would require standing up TLS termination in
  front of every dev/CI Substrate node for no security requirement this project actually states).
- Status: accepted

---

## 2026-07-07 — ADR-0061 — Docker build supplies `.claude/contracts` as a second named build context, not a widened primary context
- Context: `medmesh-storage::migrate` embeds the schema via
  `include_str!("../../../../.claude/contracts/schemas/db_schema.sql")` -- a path that reaches
  outside `app/` (the natural Docker build context for `app/Dockerfile`) into the repo-root
  `.claude/contracts/` directory, the contracts' single source of truth (CLAUDE.md §1). A build
  with `context: app/` fails: `couldn't read ".../.claude/contracts/schemas/db_schema.sql": No
  such file or directory` -- Docker cannot `COPY` from outside its build context.
- Decision (human-approved before implementing): rather than widening the primary build context
  to the repo root (pulls in the whole repo, including `.claude/spikes`, `.git`, specs, etc., and
  contradicts "the repo root is scaffolding only," CLAUDE.md §4) or duplicating `db_schema.sql`
  into `app/` (violates "one source of truth," CLAUDE.md §5), `docker-compose.yml`/`docker-
  compose.prod.yml`'s `build.additional_contexts: {contracts: ../.claude/contracts}` supplies it
  as a second named context; `app/Dockerfile` does `COPY --from=contracts . /.claude/contracts`
  before the cargo build step, landing the file at the exact absolute path (`/.claude/contracts/
  schemas/db_schema.sql`) the 4-level-up relative `include_str!` resolves to from `/build/crates/
  medmesh-storage/src/`.
- Why: keeps the contracts directory a single, un-duplicated source of truth reachable from
  Docker without smuggling the entire repo root into the build context.
- Rules out: widening the primary context to repo root; copying/vendoring the schema file into
  `app/`; moving `db_schema.sql` itself (a `.claude/contracts/` file, out of scope for a
  build-tooling fix).
- Status: accepted

---

## 2026-07-07 — ADR-0060 — M8 T3 admin API stays loopback-only in Docker; smoke check runs inside the container
- Context: `medmesh-config`'s validator hard-rejects any `admin_api.bind_addr` that isn't
  `127.0.0.1`/`::1`/`localhost` unless `security.tls_enabled=true` -- and `tls_enabled=true` is
  itself *unconditionally* rejected (ADR-0038: no TLS-terminating proxy exists until T3a). A
  container process must bind `0.0.0.0` to be reachable via Docker's `-p` port mapping or from
  another container; a loopback-only bind is reachable only via `docker exec` into that same
  container's own network namespace. As written, no config can make the admin API host-reachable
  today -- which is exactly what `03_runtime.md` already says in prose ("until [T3a] lands,
  exposing the admin API beyond loopback has no supported secure path").
- Decision (human-approved before implementing): `admin_api.bind_addr` stays `127.0.0.1:808x` in
  both `docker-compose.yml` and `docker-compose.prod.yml` -- no config/validation change. The
  boot smoke check (`.claude/scripts/verify.sh`, and this project's own manual verification) runs
  `docker compose exec node-a curl -fsS http://127.0.0.1:8080/health` (inside the container's own
  namespace) instead of curling from a plain host shell. The admin port is never published to the
  host via `ports:` until T3a adds the proxy sidecar.
- Why: zero contract/validation changes, and matches ADR-0038's already-stated intent exactly --
  the alternative (an explicit `security.allow_insecure_bind`-style opt-in) is a real contract
  change that reduces the safety margin ADR-0038 intentionally built in, for a T3 acceptance bar
  that doesn't actually require host-side reachability.
- Rules out: binding `0.0.0.0` and loosening `is_loopback_bind`; a new insecure-bind opt-in flag
  (deferred -- would need its own sign-off if a future milestone genuinely needs it).
- Status: accepted

---

## 2026-07-07 — ADR-0059 — M8 T2 metrics: `metrics`/`metrics-exporter-prometheus`, minimal set, own port
- Context: T2's plan entry calls for "metrics on the separate bound port," but no schema, ADR, or
  prior art pins the format or which metrics to expose -- `03_runtime.md` only reserves a port
  (9090/9091) for scraping. A genuinely open design fork with no existing contract.
- Decision (human-approved, judged low-impact/reversible before implementing): added
  `metrics`/`metrics-exporter-prometheus` (`default-features = false` -- no built-in HTTP
  listener; served instead via `medmesh-api`'s own `/metrics` route on `observability.
  metrics_bind_addr`, never the admin API's port). `PrometheusBuilder::new().install_recorder()`
  runs once in `medmesh-node::bootstrap`, gracefully skipped (logged, not fatal) if a second
  `bootstrap()` call in the same process tries to install the process-global recorder twice
  (every in-process multi-node test keeps `metrics_enabled: false`, so this doesn't fire today,
  but a same-process double-enable must not crash the second node's boot). Five metrics: gauges
  `peers_connected`/`ledger_up`/`orthanc_up` (mirroring the existing health pollers exactly),
  counter `transfers_total{status}` (started/completed/failed, `dispatch.rs`'s inbound transfer
  handler), counter `studies_registered_total` (`POST /studies`), gauge `grants_active`
  (incremented on both a manual `POST /grants` and an emergency auto-release, decremented on
  `POST /grants/{id}/revoke`).
- Why: this surface is purely additive observability -- it touches no port trait, no business
  logic, and nothing else in the system depends on its output shape, so the choice is easily
  revised later without cascading changes. Prometheus text exposition is the de facto standard
  for anything landing on a "scraped on an internal network" port per `03_runtime.md`.
- Rules out: a hand-rolled plaintext exposition format (avoids a dependency but is easy to get
  subtly wrong and gives up client-library correctness for no real benefit); deferring metrics
  entirely (the plan's own T2 acceptance names it explicitly).
- Status: accepted

---

## 2026-07-07 — ADR-0058 — `Study.federation_patient_id` nullable + `StudyRow` gains a real `created_at` (found while wiring `GET /studies`)
- Context: implementing M8 T2's `GET /studies`, found `openapi/admin_api.yaml`'s `Study` schema
  declared `federation_patient_id` and `created_at` both required-and-non-null, but
  `db_schema.sql`'s `studies` table already documents `federation_patient_id` as nullable ("NULL
  until minted/matched" -- true for a Consumer's placeholder managed-copy row seeded by
  `seed_placeholder_study` before its transfer completes), and `StudyRow` (the port struct)
  never carried `created_at` at all -- `POST /studies`'s own response fabricated a fresh
  `now_rfc3339()` at request time, which is correct there but wrong for a later listing (every
  row would report the same fake "now").
- Decision (human-approved before implementing): `Study.federation_patient_id` is now `nullable:
  true` in the OpenAPI schema; `StudyRow` gained a real `created_at: String` field, set by the
  caller at creation time (same "caller computes the timestamp, storage layer never generates
  its own" convention `GrantRow::granted_at` already established) and read back verbatim by
  `list_all`.
- Why: fabricating a nil UUID or a fake timestamp to satisfy an over-strict schema would be
  actively misleading data, not a workaround -- the honest fix is correcting the contract to
  match what the DB schema already knew was true.
- Rules out: filtering placeholder rows out of `GET /studies` entirely (would hide real,
  in-progress Consumer state from an operator who wants visibility) instead of fixing the
  contract.
- Status: accepted

---

## 2026-07-07 — ADR-0057 — UC-16 chain discovery: client-side `Studies` map scan, no pallet change
- Context: ADR-0026 requires a Consumer to "query the ledger for every custodian that has
  registered a study under [an FPID]," but the pallet's `Studies` storage map
  (`app/ledger-node/pallets/medmesh-ledger/src/lib.rs`) is keyed by `federation_study_id`, not
  patient -- no indexed on-chain lookup by FPID exists.
- Decision: spiked (per ADR-0017's spike-first-for-ledger discipline) whether `subxt`'s dynamic
  storage API can iterate a full `StorageMap` client-side (`storage().at_latest().iter(query)`
  with empty keys) -- confirmed working against the live dev chain
  (`subxt-0.38.1`'s `storage_iterating_dynamic.rs` example, verified for real in
  `medmesh-ledger/tests/substrate_integration.rs`'s
  `find_studies_by_patient_returns_every_custodian_for_a_shared_fpid`). `LedgerPort` gains
  `find_studies_by_patient`, implemented as a full scan of `Studies`, decoding each
  `StudyRecord`'s `federation_patient_id`/`custodian_org_id` and filtering client-side.
- Why: a full scan needs zero pallet changes (no new storage map, no migration, no Docker
  rebuild) and the `Studies` map is small in this reference implementation's scale -- the
  simplest correct implementation, matching CLAUDE.md's "smallest correct step." A dedicated
  `FederationPatientId -> Vec<FederationStudyId>` index would only pay for itself at a scale
  this project doesn't target.
- Rules out: a new pallet-indexed storage map (real contract change, another Docker rebuild,
  unjustified complexity at this project's scale); an off-chain indexer/subsquid-style service
  (real infrastructure this reference implementation doesn't run).
- Status: accepted

---

## 2026-07-06 — ADR-0056 — UC-15 schema: patients.local_patient_id nullable, access_requests/access_grants gain matching columns
- Context: implementing UC-15 (identified pull with matching) needed schema support that didn't
  exist: `patients.local_patient_id` was `NOT NULL`, which can't represent an FPID-only row
  minted with no prior local record; `access_requests` had nowhere to persist the
  peer-to-peer demographics, how the FPID was resolved, or who confirmed a non-deterministic
  match; `access_grants` had no flag for ADR-0048's audit requirement.
- Decision (human-approved before implementing): `patients.local_patient_id` changed from
  `NOT NULL` to nullable (SQLite's `UNIQUE` still holds -- each `NULL` is distinct);
  `access_requests` gains `patient_matching_payload` (JSON, local PHI), `match_type`
  (`DETERMINISTIC`/`NON_DETERMINISTIC`, null until matched), and `matched_by_user` (set only for
  `NON_DETERMINISTIC`); `access_grants` gains `non_deterministic_match` (ADR-0048's audit flag).
  New `PatientRepositoryPort`/`SqlitePatientRepository` over `patients`; new
  `AccessRequestStorePort::record_match` to write the resolved FPID + match provenance.
- Why: minimal schema footprint needed to make the already-existing
  `patient_matching_payload.schema.json` contract and ADR-0048's safety policy actually
  implementable, reusing `access_requests.federation_patient_id` (already nullable, already
  anticipated "may be null until matched") rather than inventing a parallel column.
- Rules out: a separate "pending matches" table (the existing `access_requests` row already is
  the pending-decision record for an identified pull; a second table would just duplicate its
  lifecycle).
- Status: accepted

---

## 2026-07-06 — ADR-0055 — `merge_session.schema.json` payloads gain `operation_id` (found before implementation, same bug class as ADR-0050)
- Context: starting UC-17 (federated patient merge), before writing any Rust code -- the
  pallet's `merge_patients` extrinsic (`app/ledger-node/pallets/medmesh-ledger/src/lib.rs`)
  verifies both `writer_signature` and `counterparty_signature` against `(b"PatientMerged",
  operation_id, alias_patient_id, canonical_patient_id).encode()`, but
  `merge_session.schema.json`'s `RequestMergePayload`/`AcceptMergePayload` carried no
  `operation_id` field at all, and `AcceptMergePayload.counterparty_signature`'s description
  claimed the counterparty signs only `(alias_patient_id, canonical_patient_id)`. Following the
  contract as written would have produced a P2P handshake whose accept-signature never verifies
  against the real chain -- identical shape to ADR-0050's `TransferReceipt` gap, caught this time
  during contract review rather than via a failing two-node test.
- Decision (human-approved before implementing): add a required `operation_id` to
  `RequestMergePayload` (minted by the initiator, the same id it will later submit
  `PatientMerged` with) and echo it in `AcceptMergePayload`/`RejectMergePayload` (the latter
  purely for request/response correlation, not signed -- a reject commits nothing on-ledger).
  Corrected `AcceptMergePayload.counterparty_signature`'s description to state the pallet's
  exact verification tuple.
- Why: catching a wire-contract/pallet mismatch at the schema-review stage (before any code
  exists to be wrong) is strictly cheaper than catching it via a failing integration test after
  building the whole handshake against the wrong contract, as ADR-0050 had to.
- Rules out: signing only `(alias_patient_id, canonical_patient_id)` as the schema originally
  described (would never verify against the real pallet); minting the `operation_id` on the
  counterparty's side instead of the initiator's (the initiator is the one that submits
  `PatientMerged`, so it must be the one whose choice of id is authoritative).
- Status: accepted

---

## 2026-07-06 — ADR-0054 — UC-18 app-layer auto-release: entry point, scope, and what's deferred
- Context: ADR-0053 closed the pallet-level gap (emergency reaches the chain); this decision
  covers the application-layer half -- how an emergency request actually triggers an auto-grant
  with no operator action, per UC-18's Flow.
- Decision (human-approved before implementing):
  - **Entry point:** `emergency: bool` + a required `reason_for_access` added to `POST
    /transfers`'s existing DTO (not a new dedicated endpoint) -- reuses the existing
    `TransferRequested` -> `RequestTransfer` P2P notification path rather than duplicating it.
  - **Trigger:** the Custodian's dispatch coordinator (`medmesh-node/src/dispatch.rs`), not the
    admin API, decides whether to auto-release -- it's the side that receives the inbound
    `RequestTransfer` notification and holds `config.sharing.emergency_auto_release`.
  - **Deferred, per explicit sign-off:** the mandatory post-hoc review record (no `AuditPort`
    exists yet, T2's job) -- a `tracing::warn!` is the only record until then. Auto-revoke via
    `emergency_access_ttl_ms` is also not wired in this task -- a distinct acceptance concern
    (time-boxed revocation) from "auto-release happens without an operator," left for a
    follow-up that reuses `spawn_ttl_sweep`'s pattern with ADR-0049's grace window.
- Why: keeps the change surface to exactly "make an already-modeled flag actually do something,"
  matching how `POST /grants` already accepted an operator-supplied `emergency`/
  `reason_for_access_hash` before this task -- the gap was purely that nothing ever set
  `emergency: true` without an operator manually doing so via that endpoint.
- Rules out: a separate `POST /emergency-pulls` endpoint (duplicates most of `POST /transfers`'s
  logic for no real benefit); building a minimal audit table ahead of T2's general `AuditPort`
  (would be redone, not reused, once T2 lands).
- Status: accepted

---

## 2026-07-06 — ADR-0053 — `grant_access` extrinsic gains `emergency`/`reason_for_access_hash`, signature covers both
- Context: starting UC-18 (emergency/break-glass), found `OnLedgerEventPayload::AccessGranted`
  (`medmesh-core`) already modeled `emergency: bool` and `reason_for_access_hash: Option<String>`
  (matching `events.schema.json`), but `pallet-medmesh-ledger`'s `grant_access` extrinsic had no
  parameter for either -- `medmesh-ledger::submit()`'s `AccessGranted` arm used `..` to silently
  drop both fields when building the extrinsic call. So every emergency grant issued through the
  real client would have committed on-chain as an ordinary grant, with no way to ever recover
  that it was actually a break-glass release -- exactly the kind of audit gap UC-18 exists to
  prevent.
- Decision (human-approved before implementing, per CLAUDE.md's contract-change guardrail):
  added `emergency: bool` and `reason_for_access_hash: Option<Sha256Bytes>` params to
  `grant_access`, included both in the signed message tuple (so a relayer can't flip `emergency`
  after the custodian signs), and added both to `Event::AccessGranted`. `GrantRecord` storage is
  unchanged -- no other extrinsic (`revoke_access`, `complete_transfer`) reads either field, so
  the event log is the audit trail, not a second copy in storage. `medmesh-ledger::submit()`
  updated to actually send both values instead of dropping them.
- Why: the event log already declared these fields in the schema and the Rust type; the gap was
  purely that nothing carried them from the app layer through to the chain. Extending the signed
  tuple (rather than leaving the flag unsigned) closes the same class of gap ADR-0050 found in
  `TransferCompleted` -- an unsigned field is a field anyone relaying the extrinsic could tamper
  with.
- Rules out: storing `emergency`/`reason_for_access_hash` in `GrantRecord` (no invariant check
  needs them, would be a second untested copy of what the event already carries); leaving
  `emergency` unsigned as a bare extrinsic arg (defeats the point of embedding authorization in
  the signature per ADR-0011).
- Proven by: `pallet-medmesh-ledger`'s `emergency_grant_access_round_trips_and_completes` and
  `flipping_emergency_after_signing_invalidates_the_signature` (unit, in-process); a real chain
  round-trip in `medmesh-ledger/tests/substrate_integration.rs`'s
  `emergency_grant_reaches_the_chain_with_the_flag_set` (submits a real emergency grant, decodes
  the finalized block's `AccessGranted` event, asserts `emergency == true` on-chain).
- Status: accepted

---

## 2026-07-06 — ADR-0052 — UC-8 crash recovery: conservative terminate-on-restart, no protocol change
- Context: UC-8 ("node restart mid-workflow recovers cleanly") had zero existing
  implementation — `TransferSessionStorePort::list_in_progress()` existed with a doc comment
  anticipating exactly this, but nothing called it. UC-8's prose ("resumes transfer_sessions
  from spool_path") reads as if byte-level resume were in scope, but no wire support for
  resuming a partially-received stream exists (no resume-offset message type, no
  content-range negotiation) and adding one is a protocol change, not a bug fix.
- Decision (human-approved, conservative scope): on every `bootstrap()`, before the dispatch
  coordinator starts accepting inbound envelopes, `recover_interrupted_sessions`
  (`medmesh-node/src/lib.rs`) calls `TransferSessionStorePort::list_in_progress()` and
  transitions every row still `PENDING`/`IN_PROGRESS` to `TransferStatus::Failed`, then
  garbage-collects that session's `spool_path` file from disk (best-effort; a missing file is
  not an error). `workflow_instances` (`WorkflowStorePort`) is untouched: confirmed via grep
  that no code under `medmesh-node`'s real boot/dispatch path ever constructs a
  `WorkflowInstance` — it's exercised only by `medmesh-application`'s own saga-pattern unit
  tests (`app_service.rs`, `two_step_saga.rs`), so there is no live row for a restart to ever
  find `RUNNING`; adding a "list running workflows" reconciler here would be dead code with no
  test surface proving it does anything.
- Why: reusing the existing `Failed` status (rather than adding a new `Aborted` variant to
  `TransferStatus`) keeps this a pure code change with no schema/contract edit — the
  `db_schema.sql` CHECK constraint's `'ABORTED'` value is explicitly reserved by its own
  comment for a revoke/suspension cancelling an in-flight stream (a different trigger,
  wired later per that comment's own note), not a process crash. A crashed session has no
  peer left to resume with regardless of which terminal status it gets, so distinguishing
  "crashed" from "failed" has no behavioral consequence yet.
- Rules out: implementing byte-offset resume (a real protocol/wire change requiring its own
  contract + sign-off, not a "restart recovers cleanly" bug fix); adding a `TransferStatus`
  Aborted variant now (no consumer of the distinction exists yet); reconciling
  `workflow_instances` (no live writer of that table in the real boot path).
- Proven by: `medmesh-node/tests/crash_recovery.rs` — plants an `IN_PROGRESS` session + a
  partial spool file, abandons the booted node without graceful shutdown (simulating
  `SIGKILL`), reboots against the identical sqlite file, asserts the row is now `FAILED` with
  unmodified `bytes_transferred` and the spool file no longer exists.
- Status: accepted

---

## 2026-07-06 — ADR-0051 — libp2p swarm `idle_connection_timeout` raised from the 10s default to 1h
- Context: M8 T1 UC-14 task (l)'s TTL auto-revoke integration test
  (`medmesh-node/tests/push_ttl_expiry.rs`) — the first test with a deliberately long gap of
  zero P2P traffic between the `AccessGranted` notification and the next control message (the
  whole point of a TTL sweep is tolerating an unattended push) — failed with
  `TransportError::PeerNotConnected` when the background sweep (`spawn_ttl_sweep`,
  `medmesh-node/src/lib.rs`) tried to send `RejectTransfer`. Root cause: `build_swarm`
  (`medmesh-transport/src/swarm.rs`) never set `idle_connection_timeout`, so libp2p-swarm's own
  default of 10s applied — the connection to the bootstrap peer was closed well before the
  sweep fired. `redial_or_forget`'s automatic reconnect (the dialer side already redials on
  `ConnectionClosed`) is asynchronous, so a send attempted right as the timeout fires can race a
  still-in-progress redial and fail outright — and because the TTL sweep only calls
  `list_overdue` for rows still `PENDING_ACCEPT`, a failed notify here isn't retried on the next
  tick (the row already moved to `EXPIRED`), unlike the `pending_operations` outbox pattern
  (UC-9) which does retry.
- Decision: set `idle_connection_timeout` to 1 hour via `SwarmBuilder::with_swarm_config` in
  `build_swarm`, comfortably covering both the accept-gate TTL sweep interval
  (`TTL_SWEEP_INTERVAL`, 30s) and ordinary operator pauses between grants, so a known consortium
  peer's connection survives realistic control-plane quiet periods instead of dropping and
  redialing on every idle window.
- Why: a permissioned consortium mesh (fixed `bootstrap_peers`, not a public DHT) has no reason
  to aggressively tear down idle connections between known members — the 10s default is tuned
  for public/untrusted swarms, not this topology; the actual fix is at the transport layer, not
  a retry loop bolted onto one caller.
- Rules out: adding retry/backoff specifically to `spawn_ttl_sweep`'s notify call (treats the
  symptom at one call site instead of the shared root cause every P2P notifier has); an
  unbounded/infinite idle timeout (removes a real safety net for genuinely dead peers).
- Status: accepted

---

## 2026-07-05 — ADR-0050 — `TransferReceipt` carries `operation_id`; its signature covers the pallet's exact `complete_transfer` byte layout
- Context: M8 T1 task (g)'s real two-node integration test (the seam-catcher this milestone
  exists to run) drove a genuine `TransferRequested → AccessGranted → TransferCompleted`
  sequence through the real dispatch coordinator against the live `--dev` ledger, and every
  real `TransferCompleted` was rejected with `MissingDualSignature`. Root cause: the pallet's
  `complete_transfer` extrinsic (`app/ledger-node/pallets/medmesh-ledger/src/lib.rs`) verifies
  `consumer_receipt_signature` against `(b"TransferCompleted", operation_id,
  federation_study_id, grant_operation_id, transfer_integrity_hash).encode()` — but
  `TransferReceipt` (`transfer_session.schema.json`) had no `operation_id` field at all, and
  `medmesh-protocol`'s `TransferReceipt::signable_bytes()` signed an unrelated tuple
  (`federation_study_id, grant_operation_id, verified_integrity_hash, consumer_org_id`, no
  prefix tag, no `operation_id`). The Consumer already mints the relevant `operation_id`
  (`dispatch.rs::send_transfer_receipt`'s `OperationId::new_v4()`, reused as the envelope's
  `operation_id`) — it just never flowed into what got signed, so the mismatch wasn't a
  timing/ordering problem, just a missing field.
- Decision: add a required `operation_id` field to `TransferReceipt`
  (`transfer_session.schema.json`); the Consumer signs `(b"TransferCompleted", operation_id,
  federation_study_id, grant_operation_id, transfer_integrity_hash_bytes)` — byte-for-byte the
  same tuple the pallet checks — and reuses that same `operation_id` for the envelope; the
  Custodian verifies against the identical tuple using the `operation_id` it already receives
  via the envelope, then commits `TransferCompleted` with that same id. No pallet/Docker
  rebuild required — the pallet's contract was already correct; the app-layer wire contract was
  the gap.
- Why: the pallet is the fixed, already-built ground truth (M7, spike-first per ADR-0017); the
  minimal correct fix closes the gap on the side that was actually wrong, without touching a
  deployed contract.
- Rules out: redesigning `complete_transfer`'s verification to drop `operation_id` from the
  signed message (bigger blast radius, touches the one part of the system that's spike-first
  by design); silently reusing `signable_bytes()`'s old shape.
- Status: accepted

---

## 2026-07-04 — ADR-0049 — Clock authority for TTLs (accept / emergency / grant): Option A, issuer clock + grace window
- Context: `sharing.push_accept_ttl_ms`, `sharing.emergency_access_ttl_ms`, and
  `sharing.grant_ttl_ms` all gate time-boxed access, but expiry is evaluated across two
  independently-clocked orgs' nodes (issuer and holder) with no stated authority or skew
  handling (`CONSOLE_design.md` §10.13). Resolved while starting UC-18's emergency
  auto-revoke, which needs this settled before implementation.
- Decision (Option A, human-approved 2026-07-06): the **issuing node's clock is
  authoritative** — `expires_at` is already stored as an absolute UTC timestamp at issuance;
  every node evaluates expiry against its own local clock compared to that timestamp (no sync
  protocol; NTP hygiene is an operational assumption, not protocol-enforced). A bounded grace
  window (`min(5 minutes, 5% of TTL)`) is applied before an EXPIRED decision triggers a
  *destructive* action (auto-revoke), to absorb ordinary drift.
- Why: no new protocol machinery, matches how `expires_at` is already stored (UC-14's push
  accept-gate sweep already works this way, just without an explicit grace window), and a
  bounded grace window is a well-understood mitigation for ordinary clock drift.
- Rules out: Option B (require NTP-synchronized clocks, no grace window — a misconfigured
  node's skew would silently cause early/late auto-revokes with no defense); Option C (derive
  TTL expiry from ledger block height/time — the push accept-gate and emergency TTLs are
  explicitly *local, pre-ledger* decisions per ADR-0025, so this would require
  re-architecting the accept-gate around the ledger).
- Status: accepted. Applies to UC-18's `emergency_access_ttl_ms` auto-revoke sweep going
  forward; UC-14's existing `push_accept_ttl_ms` sweep (`spawn_ttl_sweep`,
  `medmesh-node/src/lib.rs`) predates this grace-window rule and doesn't yet apply it — left
  as-is since retrofitting it isn't required by any currently-failing test, but a future task
  should add the same grace window there for consistency.

## 2026-07-06 — ADR-0048 — Non-deterministic patient-match safeguards [SAFETY]: Option A, two-person review
- Context: UC-15's non-deterministic match path (no national ID; operator confirms from
  demographics) is the system's worst-failure-mode path — a wrong match releases the **wrong
  patient's** imaging to another org (`CONSOLE_design.md` §10.5). ADR-0023 requires the recipient
  operator to confirm, but nothing beyond a single confirmation was mandated or enforced at the
  node level. Resolved while implementing UC-15 for real (M8 T1), since the grant path needed
  this decision before it could be built.
- Decision (Option A, human-approved 2026-07-06): for a match with **no `national_id` present**
  in the matching payload specifically, the node **requires a second, distinct acting-user
  identity** from the one that performed the match confirmation before the grant-issuing call
  succeeds (two-person review, enforced in `medmesh-api::admin::post_grants` itself, not just a
  future Console UI convention), and flags the resulting `access_grants` row
  (`non_deterministic_match`) so an auditor can find every one without cross-referencing
  `access_requests`. Deterministic (national-ID-present) matches are unaffected -- resolved
  automatically by the dispatch coordinator on receipt, no operator/acting-user involved at all.
- Why A: targets the safeguard at the actual risk, and enforcing it in the node (not only a
  future Console) means the protection holds even against direct API access.
- Rules out: Option B (Console-UI-only policy, bypassable via direct API/curl access); Option C
  (two-person review for all grants regardless of match determinism -- adds friction to the
  common, already-safe deterministic case for no gain).
- Proven by: `medmesh-node/tests/identified_pull.rs`'s
  `non_deterministic_match_requires_a_second_distinct_acting_user` -- the same acting-user who
  confirmed the match is rejected (400) when issuing the grant; a distinct one succeeds and the
  resulting grant has `non_deterministic_match: true`.
- Status: accepted.

## 2026-07-04 — ADR-0047 — PROPOSED: Emergency precedence + safety posture [SAFETY]
- Context: three related gaps (`CONSOLE_design.md` §10.5/§10.7): (i) a later **normal** grant for
  the same study should supersede an emergency time-box so an actively-used study isn't yanked;
  (ii) an emergency-TTL auto-revoke that hard-deletes from PACS mid-episode is clinically
  dangerous; (iii) escalation is undefined for an URGENT request with no operator online, and for
  an overdue mandatory post-hoc review (ADR-0028 requires the review but not what happens if it's
  skipped).
- Proposed decision (**awaiting sign-off**):
  1. **Precedence:** a normal `AccessGranted` for the same `(federation_study_id,
     consumer_org_id)` pair issued after an emergency grant supersedes its TTL — the emergency
     auto-revoke sweep skips any grant with a later non-emergency `AccessGranted` on that pair.
  2. **Safety posture:** emergency TTL expiry does **not** auto-delete from PACS. It flags the
     grant for custodian-operator review (a local queue item, not a ledger event); the operator
     decides revoke-and-delete vs. extend. Trades guaranteed automatic cleanup for never yanking
     a study mid-episode without a human looking at it.
  3. **Escalation:** a bounded re-notification/escalation for URGENT requests with no operator
     action within a configurable window, rather than blocking care indefinitely with no signal;
     an overdue post-hoc review escalates to **blocking further auto-release** for that custodian
     until cleared (a safety circuit-breaker), rather than continuing to auto-release indefinitely.
- Why: all three share one principle — a time-boxed automated safety mechanism should degrade to
  "ask a human" rather than "silently do something clinically risky" when its assumptions (short
  access windows, prompt operator attention) don't hold.
- Status: **proposed — awaiting sign-off** [SAFETY]. Do not implement (no precedence logic, no
  flag-for-review state, no escalation) until signed off — this changes ADR-0028's auto-revoke
  behavior, a safety-relevant decision.

## 2026-07-04 — ADR-0046 — PROPOSED: Emergency national-ID-seeded discovery (not covered by ADR-0026)
- Context: ADR-0026 covers FPID-seeded chain discovery. The break-glass path where the receiving
  org holds **only a national ID** (no FPID, no prior relationship) isn't covered by any existing
  ADR, and there must never be a ledger-queryable national-ID index — `CONSOLE_design.md` §5 gives
  a detailed, credible rejection of even a hashed/self-encrypted national-ID-on-ledger scheme as a
  brute-forceable oracle over a low-entropy identifier space (~10⁹ space, seconds on a GPU) that
  also functions as a single-guess confirmation oracle.
- Proposed decision (recommend `CONSOLE_design.md` §5's proposal, **awaiting sign-off**): an
  emergency pull seeded by national ID only is a **bounded, operator-selected P2P fan-out** — the
  initiating clinician/operator picks specific candidate custodian orgs (never the full
  consortium, never the ledger); the national ID travels P2P to each. Each recipient resolves it
  against its **local** `patients` table only (`national_id_assigning_authority` +
  `national_id_value`, ADR-0041) and auto-releases only if opted into
  `sharing.emergency_auto_release`, else queues URGENT (ADR-0028 semantics). Non-transitive,
  partial-fulfillment, same flat-fan-out shape as ADR-0026. Any global national-ID→custodians
  lookup (hashed-ID-on-ledger or otherwise) is rejected outright, not merely deferred — if ever
  required, it needs a wholly separate subsystem (an Oblivious PRF/blind-index service with its
  own trust anchor) and its own ADR.
- Why: the only design that puts nothing national-ID-derived on the shared, fully-replicated
  ledger, while still enabling break-glass discovery when the requester has a real candidate-org
  lead. Accepts strictly less automatic discovery than a directory service in exchange for not
  creating a de-anonymization oracle.
- Rules out (already, not merely proposed — rejected per `CONSOLE_design.md` §5's own analysis):
  `H(national_id)` or symmetric self-encryption on the ledger; any global/automatic national-ID
  resolution without an operator naming candidate orgs.
- Status: **proposed — awaiting sign-off.** The fan-out shape is a strong recommendation
  (`CONSOLE_design.md` already did the hard analysis), but still needs sign-off before UC-18/M6/M7
  build against it — it affects the emergency P2P payload contract and config surface.

## 2026-07-04 — ADR-0045 — PROPOSED: Merge alias-resolution scope, simultaneous cross-merge, and evidence retention (M7)
- Context: ADR-0027 defines a single pairwise merge's mechanics but not: (1) alias-resolution
  **scope** — does every existing studies/grants/requests/consent-withdrawal reference under the
  alias FPID need to resolve to canonical, and where; (2) **simultaneous cross-merge** — both orgs
  independently send `RequestMerge` for the same pair at once, risking two conflicting
  `PatientMerged` commits; (3) **merge-evidence retention after REJECT** — PHI evidence was
  already shared P2P for a merge that didn't happen (`CONSOLE_design.md` §10.6).
- Proposed decision (**awaiting sign-off**):
  1. Alias resolution is **read-time**, not a rewrite: every local FPID-keyed lookup checks
     `patient_aliases` first and substitutes canonical transparently. No historical row is
     rewritten (ledger events are immutable anyway).
  2. Simultaneous cross-merge: deterministic tie-break by **lexicographically-smaller org_id**
     wins; the other side's `RequestMerge` is treated as an implicit `AcceptMerge` of the winning
     proposal instead of a separate conflicting one, collapsing to exactly one `PatientMerged`.
     (Org-id ordering is preferred over operation_id/arrival-order comparison, which isn't
     deterministic across two independently-clocked, independently-networked nodes.)
  3. Evidence retention after REJECT: a bounded local retention window (order of magnitude of
     `sharing.push_accept_ttl_ms`, or a new dedicated config field), after which the rejecting org
     purges the received PHI evidence.
- Why: (1) avoids rewriting immutable history; (2) needs no coordination protocol and is
  independently reproducible by both sides; (3) bounds a PHI-retention risk ADR-0027 didn't
  originally address (it only covered retention during active negotiation).
- Status: **proposed — awaiting sign-off.** No code (read-time resolution, tie-break, purge job)
  until signed off. M7 scope (`PatientMerged` is M7 T1) — must be decided before M7 T1's
  `PatientMerged` validation invariants are authored, not before M7 starts.

## 2026-07-04 — ADR-0044 — PROPOSED: Study mutability/versioning across registration and successive transfers [HIGH IMPACT]
- Context: `StudyRegistered` commits once at registration (ADR-0002), but the underlying Orthanc
  study can gain series afterward; ADR-0008's integrity hash is computed **at transfer time**, so
  two transfers of the same `federation_study_id` can legitimately produce different hashes if
  content changed between them. Nothing today says whether that's expected, whether
  `federation_study_id` must be re-minted for materially different content, or how a consumer
  should interpret "the study I already have" vs. "the study as it exists now"
  (`CONSOLE_design.md` §10.9).
- Proposed decision (recommend Option A, **awaiting sign-off — HIGH IMPACT**):
  - **Option A (recommended):** `federation_study_id` is **stable across content changes** — it
    identifies the study (the registration record), not a content snapshot. Each transfer's
    integrity hash is scoped to that transfer only (already true) and is **never** compared across
    transfers of the same `federation_study_id` for equality — "latest at transfer time" is the
    documented semantic. A consumer receiving a later transfer for an already-held
    `federation_study_id` treats it as a content **refresh** of the same managed study. Zero new
    on-ledger events or schema fields — a clarification of existing semantics.
  - **Option B:** any content change requires re-registering under a **new**
    `federation_study_id`, superseding the old one — more auditable per-snapshot, but multiplies
    FPID/study bookkeeping for routine addenda and breaks UC-1/UC-4's model of
    `federation_study_id` as the grant-keying identity (would need re-granting after every
    content change).
  - **Option C:** `StudyRegistered` gains an explicit version/revision counter, each content
    change committing a new lightweight on-ledger event — most explicit, but adds ledger write
    volume for routine PACS churn nobody has asked to track consortium-wide.
- Why A: matches how imaging actually evolves (addenda are common, not exceptional) and needs no
  new mechanism — it's a documentation decision. B/C are real alternatives if point-in-time
  content auditability ever becomes a stated requirement; it isn't one today.
- Rules out (if A is chosen): comparing integrity hashes **across** different transfers of the
  same `federation_study_id` as a consistency check — they are expected to legitimately differ.
- Status: **proposed — awaiting sign-off** [HIGH IMPACT]. Flagged high-impact because it affects
  `StudyRegistered`'s semantics and every integrity/transfer test's implicit assumptions — resolve
  before M7/M8 write any test assuming hash stability across transfers.

## 2026-07-04 — ADR-0043 — PROPOSED: Grant lifecycle split — REVOKED_UNACKED distinct from DELETED (refines UC-4/ADR-0002)
- Context: the documented lifecycle is ACTIVE → REVOKED → DELETED (`DeletionAcknowledged` closes
  the loop, UC-4), but the ack depends on the consumer's node actually sending it — if it never
  arrives (consumer offline/lost/stuck), the grant stays REVOKED forever, indistinguishable from
  "just revoked, ack imminent" (`CONSOLE_design.md` §10.3/§10.5/§10.8). Separately, this review
  found `access_grants.status`'s CHECK constraint (`db_schema.sql`) currently allows only
  `('ACTIVE','REVOKED','EXPIRED')` — it has **no** `GRANTED` or `DELETED` at all, even though the
  pure state machine (`CustodianAccessState`) has both. Whatever is decided here should also
  settle whether `access_grants` tracks the full 5-state FSM or an intentionally narrower subset.
- Proposed decision (recommend Option A, **awaiting sign-off**):
  - **Option A (recommended):** split REVOKED into `REVOKED_UNACKED` (revoke issued, no ack yet —
    the common, expected-transient case) and `DELETED` (ack received — terminal). Requires adding
    `GRANTED`/`REVOKED_UNACKED`/`DELETED` to `access_grants.status`'s CHECK constraint (closing
    the separately-found gap) and renaming `access_lifecycle.vectors.json`'s `REVOKED` →
    `REVOKED_UNACKED` at the point `RevokeAccess` fires.
  - **Option B:** keep a single `REVOKED` state plus a derived `ack_overdue` flag computed from
    `revoked_at` age — smaller footprint, but conflates state with derived staleness, and an
    auditor has to know to check the flag rather than seeing an honest state.
  - **Option C:** do nothing; rely on `revoked_at` age for operator/auditor judgment — doesn't
    actually address the "never shown as done" honesty gap `CONSOLE_design.md` flagged.
- Why A: consistent with how every other lifecycle stage in this project is modeled (explicit
  states, e.g. `inbound_shares`' PENDING_ACCEPT/ACCEPTED/REJECTED/EXPIRED, not a flag on a generic
  state), and fixes the `access_grants.status` CHECK-constraint gap in the same migration instead
  of two separate ones.
- Rules out: treating REVOKED_UNACKED as a derived/soft value instead of a first-class persisted
  state; leaving `access_grants.status` unable to express GRANTED/DELETED at all.
- Status: **proposed — awaiting sign-off.** No schema/vector/code change until signed off —
  renaming an already-shipped, already-tested vector state (`REVOKED` → `REVOKED_UNACKED`) is a
  breaking-ish contract change that needs explicit sign-off, not a silent rename.

## 2026-07-04 — ADR-0042 — `acting_user` convention for non-human/remote-attributed triggers (refines ADR-0032)
- Context: a Console-track design discovery pass (`CONSOLE_design.md` §10.14) noted that
  `audit_log.acting_user` (ADR-0032) is defined for the direct-operator-call case
  (`X-MedMesh-Acting-User`) but has no defined value for actions with no local human caller at
  all: PACS auto-discovery registering a study, an opted-in custodian's emergency
  auto-grant/auto-accept (ADR-0028), and any future scheduled job (e.g. a TTL-expiry sweep,
  `06_study-transfer.md` T5). Leaving these `NULL` silently loses "why did this happen" exactly
  where an auditor needs it most (AU-1).
- Decision: two conventions for `audit_log.acting_user` beyond the direct-operator-call case:
  1. **Pure system trigger, no external human origin** — `system:<component>`, e.g.
     `system:pacs-discovery`, `system:emergency-auto-release`, `system:ttl-sweep`. `<component>`
     names the subsystem that acted, not a person.
  2. **System-triggered but with a known remote human origin** (e.g. an opted-in custodian's
     emergency auto-release, where a consumer-side clinician did initiate the request even though
     no local operator clicked anything) — `remote:<requesting_org_id>` at minimum, extended to
     `remote:<requesting_org_id>:<clinician_identifier>` once the emergency-request P2P payload
     carries a clinician-identifying field (it does not yet — no schema currently defines the
     emergency pull's P2P payload shape; adding that field is deferred to the milestone that
     specifies it for real, M6/M7/M8, not invented here). Until then, `remote:<requesting_org_id>`
     is the honest minimum: it names which org's clinician acted, not a fabricated identity.
- Why: an auditor reviewing an automated action (especially an emergency auto-release, the
  highest-scrutiny path per ADR-0028) needs to distinguish "the system did this with no human
  input" from "a human elsewhere triggered this automatically on our side" — collapsing both to
  `NULL` or the same generic string erases that distinction. The `system:`/`remote:` prefixes are
  free-form (no schema enum) matching ADR-0032's own "caller-supplied string" pattern -- this is a
  documented vocabulary convention, not a new validated type.
- Rules out: `NULL`/blank `acting_user` for any automated action; inventing a fabricated
  per-clinician identity when only an org-level identity is actually known.
- Status: accepted (refines ADR-0032)

## 2026-07-04 — ADR-0041 — National patient ID is modeled as (assigning_authority, value), not a scalar
- Context: a Console-track design discovery pass (`CONSOLE_design.md` §10.10) flagged that
  `patients.national_patient_id` (a single `TEXT` column, the deterministic patient-match key
  when present, ADR-0023) cannot express which scheme/jurisdiction issued the value. Two
  different assigning authorities (e.g. two countries, or a national vs. a regional/state
  scheme) can validly reuse the same identifier value, so a bare scalar risks a false
  deterministic match across schemes.
- Decision: national ID is modeled as an `(assigning_authority, value)` pair everywhere it
  appears — the local `patients` table and the P2P patient-matching payload (ADR-0041's sibling
  contract addition) — mirroring IHE XCPD's identifier+assigning-authority pattern, an existing
  real-world interoperability convention for exactly this cross-scheme collision problem. Both
  fields are null together or set together (a national ID without a named scheme is not a valid
  deterministic match key).
- Why: this is a modeling correction, not new capability — matching an established
  interoperability standard is safer than inventing an ad hoc single-string convention, and the
  cost (one extra nullable column) is small relative to a wrong-patient-match risk from a
  cross-scheme collision (see also the SAFETY items in `CONSOLE_design.md` §10.5).
- Rules out: treating a bare national ID string as globally unique without a named scheme; any
  deterministic match keyed on value alone.
- Status: accepted

## 2026-07-04 — ADR-0040 — M7 ledger spike (ADR-0017) result: `polkadot-sdk-solochain-template` works, must be built via Docker not natively on Windows, interacted with via `@polkadot/api` over WS
- Context: ADR-0017 required a throwaway spike proving a minimal pallet + `--dev` node + a
  submitted signed extrinsic + a subscribed-to resulting event, before writing any real ledger
  adapter/contract code. Spiked in `.claude/spikes/substrate-probe/` (gitignored, discarded after
  this entry per the spike-lane rule).
- What was tried and failed natively on Windows (dev machine, not a target deployment platform):
  `cargo build -p solochain-template-node` directly first hit a missing `protoc` (fixed via
  `winget install Google.Protobuf` + `PROTOC` env var), then failed again on `tikv-jemalloc-sys`'s
  build script: it invokes an autoconf/`mingw32-make` build through Git Bash's `sh.exe`, which
  breaks on the space in `C:/Program Files/Git` (`cd: null directory`, exit 127). This is a
  toolchain incompatibility, not a quick fix — abandoned rather than chased further.
- What worked: the template repo's own `Dockerfile` (builder stage `FROM
  docker.io/paritytech/ci-unified:latest`, which ships a correct pinned Rust + `protoc` + the
  `wasm32-unknown-unknown` target already) built `solochain-template-node` cleanly with a plain
  `docker build`. This matches the production deployment model already decided in
  `03_runtime.md` (containerized, not a native Windows binary), so the real M7 adapter should
  target the same Docker-built node from day one rather than assuming a native build path exists.
- Repo/commit pinned for reproducibility: `github.com/paritytech/polkadot-sdk-solochain-template`,
  commit `2610f22b838f65bfeec9791ede17827b74e1ac50` (`master` branch — the `stable2512`-named
  branch doesn't exist as such; the actual name is `update-template/stable2512`, master was used
  instead as the simpler, actively-maintained default). Key transitive versions from that
  commit's `Cargo.lock`: `sc-service 0.50.0`, `sp-core 36.1.0`.
- Interaction shape that worked: `docker run -p 9944:9944 -p 9933:9933 <image> --dev
  --rpc-external --rpc-cors=all --rpc-methods=unsafe` serves unified JSON-RPC/WS on `:9944` (the
  legacy HTTP-only `:9933` port did not respond in this version — WS is the real interface, not
  HTTP). Raw `curl` JSON-RPC is impractical for submitting a signed extrinsic (correct SCALE
  encoding of call + era + nonce + a real signature is needed); the practical client is
  `@polkadot/api` (npm, `^16.5.6`) over `ws://host:9944`, using `Keyring({type:'sr25519'})
  .addFromUri('//Alice')` for the well-known dev account. `api.tx.<pallet>.<call>(...)
  .signAndSend(...)` plus `api.query.system.events(...)` proved the full round trip: submitted
  `template.doSomething(424242)` signed by Alice, saw it included then finalized, and received
  the resulting `template.SomethingStored { something, who }` event over the same WS
  subscription (plus an independent direct `api.query.template.something()` storage read
  confirming the value) — all against a real, locally-run `--dev` chain.
- Pallet-to-API name mapping confirmed: a pallet bound in the runtime as `pub type Template =
  pallet_template` (via `#[runtime::pallet_index(N)]`) is addressed as camelCase `template` in
  the JS API (`api.tx.template.*`, `api.query.template.*`, `api.events.template.*`) — useful for
  predicting the real ledger pallet's future API surface once M7 defines it for real.
- Decision: M7's real ledger adapter work proceeds on this proven foundation — Docker-built node
  (never a native Windows build target), `@polkadot/api`-style WS client shape for
  `medmesh-ledger`'s real `LedgerPort` adapter (Rust equivalent: `subxt`, already present as a
  transitive dependency in this template's own `Cargo.lock`, is the natural Rust-native
  counterpart to reach for instead of hand-rolled JSON-RPC). The custom `PatientMerged`/FPID
  pallet fields (ADR-0022–0034) still need to be designed and built for real — this spike only
  proves the harness (build, run, submit, subscribe) works, using the template's pre-existing
  example pallet, not MedMesh's actual ledger schema.
- Rules out: assuming a native Windows Substrate build is a supported dev workflow on this
  machine; using raw curl/JSON-RPC as the extrinsic-submission mechanism for the real adapter.
- Status: accepted; spike code discarded (`.claude/spikes/substrate-probe/`,
  `.claude/spikes/substrate-probe-client/` — both gitignored, never committed).

---

## 2026-07-04 — ADR-0039 — Peer reachability across servers is an accepted v1 boundary (static dialable multiaddrs); relay/hole-punching is future work
- Context: Peer transport is real libp2p Noise (mutually authenticated, encrypted), but
  `bootstrap_peers` is a static list of **directly-dialable** multiaddrs — there is no relay,
  DCUtR hole-punching, or rendezvous/discovery. Two nodes on different servers connect only if
  mutually routable (public IP + open port, or a private link). No decision recorded whether that
  is acceptable for v1.
- Decision: v1 **accepts static, directly-dialable multiaddrs** as the peer-reachability model.
  NAT traversal is the operator's responsibility — a routable public endpoint, or a private
  link / VPN / WireGuard overlay between the orgs' nodes. MedMesh ships **no** relay,
  hole-punching, or rendezvous in v1. libp2p circuit-relay-v2 + DCUtR (and/or a rendezvous point)
  is the named upgrade path, deferred as future work.
- Why: relay/hole-punching is significant surface and operational complexity for a reference
  implementation whose security story (Noise mutual auth) does not depend on it; making the
  boundary explicit stops it being a silent assumption and stops anyone building it
  speculatively.
- Rules out: implementing relay/hole-punching/rendezvous in v1; assuming automatic cross-NAT
  peer connectivity without operator-provided routability.
- Status: accepted

## 2026-07-04 — ADR-0038 — Admin API TLS/mTLS is terminated by an edge reverse proxy, not in-process; `tls_enabled` fails fast until it exists (refines ADR-0012)
- Context: `config.schema.json`'s `security.tls_enabled` / `certificate_path` are validated
  fields, but the node server does a plain `TcpListener::bind` + `axum::serve`
  (`medmesh-node/src/lib.rs`) with no in-process TLS. So `tls_enabled=true` is **silently
  ignored** — the node serves plaintext while claiming TLS, a silent security downgrade.
  ADR-0012 said "exposing beyond loopback requires TLS" but never pinned *who terminates* it.
  The future Console (ADR-0022), reaching the admin API from a different server, needs mutual
  TLS (client-cert auth), not just server TLS.
- Decision: TLS for the admin API — and, for the Console, **mTLS / client-cert auth** — is
  terminated by a **reverse proxy co-located with the node** (sidecar; proxy→node hop stays
  plain-HTTP over loopback/overlay). The node process never terminates TLS itself. The config
  fields are redefined to mean "a fronting proxy terminates TLS," not "the node does it
  in-process." **Until the proxy is built (M8), the node MUST fail fast at startup** if
  `tls_enabled=true` (or `certificate_path` is set) — refusing to start with a clear message
  rather than serving plaintext under a TLS claim. The proxy service is added to **both**
  compose files (§5c parity): self-signed/dev certs locally, real certs + client-cert
  verification in prod.
- Why: client-cert mTLS, rotation, and revocation are robust in nginx/caddy/envoy and
  security-critical if hand-rolled in axum; keeping termination out of the node matches
  ADR-0011's scoping (the node is not a TLS server) and `03_runtime.md`'s existing reverse-proxy
  intent. A fail-fast guard converts a silent plaintext downgrade into a loud refusal **now**,
  without pulling M8's proxy build forward.
- Rules out: in-process TLS termination in `medmesh-node`; accepting `tls_enabled=true` while
  serving plaintext; a prod-only proxy that breaks the two-compose parity rule.
- Status: accepted (refines ADR-0012)

## 2026-07-04 — ADR-0037 — `Libp2pTransport`'s generic send/subscribe bridge stays deferred to M8 T1; M6 proves the transfer protocol with a direct two-swarm harness
- Context: Starting M6 (streaming transfer), inspection of `medmesh-transport` found that
  `run_node` (M2 T4) only ever decodes/handles the raw `SignedHandshake` request/response — it
  has no generic envelope dispatch wired in (no route from an arbitrary inbound message to
  `medmesh-protocol`'s `handle_inbound`, no heartbeat handling despite `Heartbeat` being in the
  vocabulary since ADR-0001). `Libp2pTransport::send`/`subscribe` (`medmesh-ports::TransportPort`'s
  impl) still return `NotYetImplemented` — their own doc comment says they were left stubbed
  "until there's a generic message to send (M3+)," and M3 shipped without anyone circling back.
  M6's `TransferPort` impl needs *some* way to move bytes over `/medmesh/transfer/1.0.0`.
- Decision: This is not a defect to fix inside M6 — it matches ADR-0006's own stated intent
  ("workflows are built early against ports+mocks... real adapters fill in," with M8 T1 being
  where "the complete referral workflow" is wired onto real, live swarms for the first time).
  M6 proves the transfer protocol (chunked streaming, QoS isolation, resume) with a **direct
  two-swarm test harness** (`medmesh-transfer`'s own tests, `medmesh-transport` as a
  dev-dependency — permitted, the forbidden-adapter-edge check only examines normal
  dependencies) that builds real swarms and drives the transfer-protocol codec directly,
  bypassing the not-yet-built `Libp2pTransport` bridge. Completing `Libp2pTransport::send`/
  `subscribe` for real, and wiring generic envelope dispatch (including heartbeats) into
  `run_node`, remains M8 T1's job, where every piece gets connected for the first time.
- Why: Rebuilding `run_node` into a generic command router now would be a large, out-of-scope
  detour from M6's actual deliverable (the transfer engine itself), and would duplicate work
  M8 T1 already owns. A direct swarm-level test proves the wire protocol genuinely works over
  real sockets without requiring the full production bridge to exist yet.
- Rules out: Treating `medmesh-transfer`'s M6 tests as needing to run through `medmesh-node`'s
  production `run_node`/`Libp2pTransport` path; leaving M6 untested at the real-network level
  just because that bridge isn't built (the direct-harness test still exercises real TCP+Noise+
  Yamux+the transfer codec, not mocks).
- Status: accepted

---

## 2026-07-04 — ADR-0036 — Orthanc REST shape (spike finding) + auth_token_source convention for Orthanc
- Context: M5 T2 (Orthanc adapter) required probing the real API first (CLAUDE.md §5 — never
  guess from docs). Spiked against `orthancteam/orthanc:latest` (Orthanc core 1.12.11, API
  version 30) run via `docker run -p 8042:8042 orthancteam/orthanc:latest`. Findings:
  - `POST /instances` (raw DICOM Part-10 bytes as the body) returns
    `{ID, ParentPatient, ParentSeries, ParentStudy, Path, Status}`, where the four `*Id`/`Path`
    fields are Orthanc's own opaque internal ids — never the DICOM UIDs.
  - `GET /studies` returns a bare JSON array of opaque Orthanc study ids (not `StudyInstanceUID`s).
  - `GET /studies/{id}` returns `{ID, MainDicomTags: {StudyInstanceUID}, Series: [ids],
    ParentPatient, PatientMainDicomTags, IsStable, LastUpdate, Labels, Type}`.
  - `GET /studies/{id}/series` returns series objects with `MainDicomTags.Modality` and
    `MainDicomTags.SeriesInstanceUID` — **modality lives at the series level, not the study
    level**; a study with multiple series of different modalities has no single "the" modality
    (this reference implementation takes the first series' modality, a documented limitation).
  - `GET /studies/{id}/instances` returns instance objects with `MainDicomTags.SOPInstanceUID`,
    `FileSize`, `FileUuid`, `ID`.
  - `GET /instances/{id}/file` returns the exact original DICOM Part-10 bytes byte-for-byte
    (confirmed via `diff` against the uploaded fixture).
  - `DELETE /studies/{id}` returns `200`; a subsequent `GET` on that id returns `404` with an
    **empty body** (no JSON error envelope on this Orthanc version — don't parse an error body,
    just branch on the HTTP status).
  - **Auth is HTTP Basic**, not a bearer token: with no `RegisteredUsers` configured, the image
    auto-creates a default user and requires `Authorization: Basic <base64(user:password)>` on
    every request (verified: `orthanc:orthanc` works against this image's default config).
- Decision: `config.schema.json`'s `pacs.auth_token_source` (an existing, already-shipped field
  whose exact usage was never pinned down) is used, for the `orthanc` backend, as a
  `"username:password"` string that the adapter splits on the first `:` and sends as HTTP Basic
  auth. `null` means no auth (an Orthanc configured with `AuthenticationEnabled: false`). This is
  a clarification of existing behavior, not a breaking shape change — the field stays
  `{env_var: string} | null`.
- Why: The field already existed with no pinned semantics; Orthanc's actual default auth
  mechanism is Basic, not bearer, so guessing a bearer scheme would have been wrong. `local_pacs_reference`
  for the Orthanc adapter is Orthanc's own opaque study id (not `StudyInstanceUID`) because every
  subsequent REST call (series, instances, file, delete) needs that id, not the DICOM UID —
  `db_schema.sql`'s comment already allows either ("Orthanc ID / Study Instance UID").
- Rules out: Guessing a bearer-token auth scheme for Orthanc; using `StudyInstanceUID` as
  `local_pacs_reference` for the Orthanc backend (would require an extra lookup on every call).
- Status: accepted

## 2026-07-04 — ADR-0035 — FPID bounded refactor is sequenced between M5 and M6, not before M5 (amends ADR-0006's milestone order for the protocol-v2 insertion point)
- Context: The protocol-v2 handoff says the FPID bounded refactor (patient identity in
  `medmesh-core`/`medmesh-storage`/`events.schema.json`) must land "before M5/M6/M7 build on
  them." But M5 (PACS integration: discover/export/import/delete against Orthanc) never
  references patient identity, FPID, or any protocol-v2 concept — none of its tasks touch
  `studies.federation_patient_id` or the new `patients`/`patient_aliases`/`access_requests`/
  `inbound_shares` tables. M6 (accept-gate, `inbound_shares`) and M7 (`PatientMerged`,
  read-only membership) are the milestones that actually build on the refactor.
- Decision: The FPID bounded refactor is its own plan (`specs/plans/09_protocol-v2.md`),
  sequenced **after M5 completes and before M6 starts** — not before M5. M5 continues
  unblocked (this session's in-flight PacsPort/mock work is unaffected) and additionally picks
  up the `dicomweb` backend (ADR-0033) as one of its own tasks, since that's PACS-scoped, not
  patient-identity-scoped.
- Why: Inserting an unrelated refactor before an already-in-progress, unaffected milestone
  would be exactly the kind of unnecessary rework CLAUDE.md's "smallest correct step" principle
  warns against; the refactor only needs to land before the milestones that actually consume it.
- Rules out: Blocking or re-sequencing M5 on the FPID refactor; starting M6 or M7 before the
  refactor's own acceptance checks (in `09_protocol-v2.md`) pass.
- Status: accepted

## 2026-07-04 — ADR-0034 — Protocol-v2 vocabulary (extends ADR-0001)
- Context: Protocol v2 (patient identity, merge, emergency access) needs new wire primitives
  that ADR-0001's vocabulary doesn't cover.
- Decision: Commands add `RequestMerge`, `AcceptMerge`, `RejectMerge`; on-ledger events add
  `PatientMerged`; `StudyRegistered` gains `federation_patient_id`; `AccessGranted` gains an
  `emergency` flag and an optional `reason_for_access_hash`; the transfer-request (pull) path
  gains an `emergency` flag; `AcceptTransfer`/`RejectTransfer` (already in ADR-0001's vocabulary)
  gain push-gate semantics (ADR-0025) — names unchanged.
- Why: One closed, versioned vocabulary (ADR-0001's own rationale) has to be amended explicitly
  rather than letting v2 fields appear ad hoc in payloads.
- Rules out: Silent divergence of the vocabulary from the contracts; inventing new command/event
  names outside this list.
- Status: accepted

## 2026-07-04 — ADR-0033 — PACS access standardized on DICOMweb (adds a `dicomweb` backend alongside `orthanc`)
- Context: Not every member org self-hosts Orthanc; some use managed/SaaS PACS that only expose
  DICOMweb (QIDO-RS/WADO-RS/STOW-RS), not Orthanc's proprietary REST API.
- Decision: Add a `dicomweb` PACS backend alongside `orthanc`, selected by `pacs.backend_type`.
  `medmesh-pacs`'s `PacsPort` stays PACS-agnostic; the two backends differ only by base URL +
  auth + wire client, not by port shape or by any federation-workflow logic.
- Why: A second backend behind the same port is cheaper than special-casing SaaS PACS in the
  application layer, and keeps `medmesh-pacs` the only place that knows about PACS wire formats.
- Rules out: Hard-coding Orthanc REST as the only PACS integration; PACS-backend-specific logic
  outside `medmesh-pacs`.
- Status: accepted

## 2026-07-04 — ADR-0032 — User attribution flows caller → node → local audit (`X-MedMesh-Acting-User`)
- Context: The admin API authenticates one operator bearer token per node (ADR-0012); it has no
  concept of the individual clinician/operator behind a given call. Reason-for-access,
  break-glass, and future Console-driven actions all need to know *who* acted, for the local
  audit trail.
- Decision: The caller passes the acting user's identity in a request header
  (`X-MedMesh-Acting-User`); the node records it in its **local** `audit_log.acting_user`
  column — never on the ledger. Reason-for-access and break-glass records reference this actor.
- Why: The node deliberately has no user/session model of its own (that's the future Console
  API's job, ADR-0022); a passed-through header is the smallest thing that makes local audit
  attributable without the node taking on authentication it doesn't own.
- Rules out: An audit trail that attributes every action to "the operator"; the node
  implementing its own user accounts/sessions.
- Status: accepted

## 2026-07-04 — ADR-0031 — Governance (admit/suspend/remove/key-rotation) is out of node/console scope; `MembershipPort` becomes read-only
- Context: `04_architecture.md`/M7's original plan had the node's `MembershipPort` implicitly
  carrying governance actions alongside membership reads. Protocol v2 clarifies that admitting,
  suspending, or removing a member org, and rotating its key, are consortium governance
  decisions, not node operations.
- Decision: Governance actions move to a separate, future governance app; for now they happen
  via direct ledger/admin API access or genesis. The node's `MembershipPort` only **reads**
  ledger-derived membership (ADR-0007 is unaffected: the ledger is still the trust anchor). M7's
  membership task shrinks to read-only — no governance commands or UI in the node or any future
  Console.
- Why: Keeps the node's trust surface small: it consumes membership state, it doesn't mint it.
  A governance app is a distinct, higher-stakes trust boundary that shouldn't hide inside the
  per-org node.
- Rules out: Membership-management workflows (admit/suspend/remove/rotate) in the node or the
  future Console/Console API.
- Status: accepted

## 2026-07-04 — ADR-0030 — No de-identification; whole-study sharing granularity (v1)
- Context: De-identification was floated as a possible sharing mode, and per-series/instance
  sharing as a possible granularity refinement.
- Decision: Drop de-identification entirely — a CT/MR series reconstructs the patient regardless
  of stripped tags, so a de-id lane would be a false sense of privacy. All shares are
  full-fidelity, identified. Sharing granularity is the **whole study**; no per-series/instance
  sharing in v1.
- Why: A de-id lane that doesn't actually de-identify (imaging data is inherently
  re-identifiable) adds engineering surface for no real privacy gain; whole-study granularity
  matches ADR-0008's canonical payload (already a whole-study archive) and avoids a partial-
  transfer state machine nobody asked for yet.
- Rules out: A de-identification code path; partial-study (per-series/instance) sharing in v1.
- Status: accepted

## 2026-07-04 — ADR-0029 — Reason-for-access is a local, attributed record; consent withdrawal is a one-action revoke-all
- Context: Every identified access needs a justification for compliance/audit, but PHI-bearing
  reason text must not land on the shared ledger (ADR-0024). Patients also need a way to have
  access "turned off," but a patient-facing app is future work.
- Decision: Every identified request carries a reason-for-access + attestation, stored **locally**
  in `audit_log` (see the `access_requests.reason_for_access` column). Optionally, a node may also
  commit a **hash** of that reason on-ledger — a config toggle (`sharing.reason_for_access_ledger_hash`),
  **default off**. Consent withdrawal is one operator action: "revoke all active grants for this
  FPID" (not a per-grant hunt). A patient-facing self-service data-management app is future/separate.
- Why: Keeping the reason text local (only its hash optionally on-ledger) satisfies audit needs
  without adding PHI-adjacent free text to the shared, tamper-evident ledger every member holds
  a full copy of.
- Rules out: Unattributed access; PHI reason text on the ledger; a per-grant-only revoke path
  with no single "withdraw everything for this patient" action.
- Status: accepted

## 2026-07-04 — ADR-0028 — Emergency / break-glass access is custodian opt-in, time-boxed, and always post-hoc reviewed
- Context: A clinician may need a study before a custodian operator can manually approve a grant
  (e.g. an unconscious patient at another facility). The protocol needs a defined break-glass
  path that doesn't become a standing bypass of authorization.
- Decision: A consumer-initiated **emergency pull** carries a mandatory structured
  justification. If the custodian node has **emergency auto-release enabled** (an explicit,
  per-node opt-in config flag, `sharing.emergency_auto_release`), it auto-grants, auto-accepts
  (skipping the push accept-gate, ADR-0025), and streams immediately; otherwise the request is
  queued flagged URGENT for manual operator action. Safeguards: the requesting user's identity is
  recorded (ADR-0032); `AccessGranted` carries an on-ledger `emergency` flag; the custodian
  operator is notified immediately; access is **time-boxed** (short auto-revoke via
  `sharing.emergency_access_ttl_ms`); every emergency release requires a mandatory post-hoc
  review. Emergency requests are honored across chain fan-out (ADR-0026) — a custodian doesn't
  get to ignore an emergency flag just because the request arrived via chain discovery.
- Why: Auto-release must be something each custodian org explicitly signs up for (opt-in), never
  a federation-wide default, and every auto-release must be visible on-ledger and time-limited so
  it can't quietly become permanent, unaudited access.
- Rules out: A consumer forcing release unilaterally; always-on federation-wide auto-release;
  emergency access with no on-ledger flag, no time-box, or no post-hoc review.
- Status: accepted

## 2026-07-04 — ADR-0027 — Federated patient merge: mutual, dual-signed, operator-confirmed (v1: no auto-unmerge)
- Context: The same patient can be independently registered under two different FPIDs at two
  orgs (e.g. minted before either org knew about the other's record). Reconciling them can't be
  either org's unilateral decision — a false merge conflates two different patients' data.
- Decision: An operator who detects two FPIDs are the same person sends `RequestMerge` (carrying
  PHI evidence, peer-to-peer only, never on-ledger). The counterpart operator responds
  `AcceptMerge` or `RejectMerge`. On mutual agreement, a canonical FPID is chosen
  deterministically (the other becomes an alias) and a **dual-signed** `PatientMerged` event
  (opaque `alias_patient_id → canonical_patient_id`, no PHI) is committed to the ledger so every
  member reconciles the same way. v1 is pairwise (one alias, one canonical per event), operator-
  confirmed, with no automatic un-merge or split.
- Why: Dual-signing is the same non-repudiation pattern already used for `TransferCompleted`
  (ADR-0011) — a merge is a joint claim about two orgs' own data and neither side should be able
  to force it alone; keeping evidence P2P-only preserves the PHI-off-ledger invariant (ADR-0024)
  for merge the same way it already holds for transfer.
- Rules out: A unilateral/single-signed merge; an automatic un-merge or split mechanism in v1;
  PHI evidence appearing in the on-ledger `PatientMerged` event.
- Status: accepted

## 2026-07-04 — ADR-0026 — Chain discovery: flat, non-transitive fan-out by FPID
- Context: A consumer holding a Federation Patient ID (ADR-0023) may want every custodian's copy
  of that patient's studies, not just the one it already knows about — "follow the chain" across
  the consortium.
- Decision: A consumer holding an FPID queries the ledger for every custodian that has registered
  a study under that FPID (via `StudyRegistered.federation_patient_id`) and sends **independent**
  pull requests to each one — a flat fan-out, not a recursive relay through intermediate holders.
  Each custodian authorizes independently (non-transitive trust: being trusted by org A does not
  make you trusted by org B); partial fulfillment (some custodians grant, some don't or can't) is
  the normal, expected outcome. Emergency requests (ADR-0028) are honored across every custodian
  in the fan-out.
- Why: A flat fan-out keeps trust decisions where ADR-0007 already puts them — with each
  custodian, independently — instead of letting a relay path implicitly extend trust between
  orgs that never agreed to it.
- Rules out: Relaying a received managed copy onward to a third org; one custodian's grant
  implying another custodian's grant (transitive auto-grant).
- Status: accepted

## 2026-07-04 — ADR-0025 — Push has an accept-gate (grant alone does not stream); pull's request is its own acceptance
- Context: On the existing grant-first path (ADR-0002), a `GrantAccess` from the custodian could
  be read as authorization to stream immediately — but a push the recipient never asked for
  shouldn't land in their PACS without their own operator confirming they want it.
- Decision: On the **push** (grant-first) path, `AccessGranted` only *authorizes*; the recipient
  must separately issue `AcceptTransfer` (or `RejectTransfer`) — commands already in ADR-0001's
  vocabulary, now carrying push-gate semantics — before the stream begins. This adds a "pending
  inbound" state (`inbound_shares`, `PENDING_ACCEPT`) to the transfer state machine (M6),
  including a TTL (`sharing.push_accept_ttl_ms`) after which an unaccepted push auto-revokes. On
  the **pull** (request-first) path, the `RequestTransfer` itself is the recipient's acceptance,
  so a subsequent grant streams directly — no separate accept step. Accept/Reject stay
  peer-to-peer messages, not on-ledger events; the ledger still records only `TransferCompleted`
  on success.
- Why: A pull already encodes "I asked for this"; a push doesn't, so only the push path needs an
  extra explicit yes from the recipient. Keeping Accept/Reject off-ledger avoids recording every
  offered-but-declined share as permanent consortium history.
- Rules out: A grant auto-streaming on the push path with no recipient confirmation.
- Status: accepted

## 2026-07-04 — ADR-0024 — PHI routing: peer-to-peer only for PHI and matching data; the ledger carries opaque values only
- Context: FPID-on-ledger (ADR-0023) and patient matching both risk pulling PHI onto the shared,
  tamper-evident ledger that every consortium member holds a full copy of, if not constrained
  explicitly.
- Decision: The DICOM payload (name/DOB/sex/national ID) and any pull-request matching data
  travel **peer-to-peer only**. The ledger carries **opaque** values only: FPID,
  `federation_study_id`, org ids, event types, timestamps, hashes, and signatures — plus, per
  ADR-0027, opaque merge mappings.
- Why: This is the FPID/merge-era restatement of the existing PHI firewall (`00_overview.md`,
  `07_security.md`) — adding patient identity and merge to the protocol must not weaken that
  invariant.
- Rules out: Demographics, national ID, or any other matching data in any on-ledger event field.
- Status: accepted

## 2026-07-04 — ADR-0023 — Federation Patient ID (FPID): opaque per-patient UUID, minted by the custodian, placed on-ledger
- Context: "Follow the chain" (ADR-0026) and cross-org patient matching need a stable handle that
  identifies the same patient across independent orgs' local systems, without putting a raw
  MRN/national ID on the shared ledger.
- Decision: An opaque per-patient UUID (FPID), minted by the custodian the first time a patient
  is federated. Each org keeps a **local-only** `local_patient_id ↔ FPID` mapping (may hold a
  national ID locally, per the `patients` table); that mapping never leaves the org. The FPID
  itself **is** placed on the ledger, as a required field of `StudyRegistered`, so any holder of
  an FPID can discover other custodians of the same patient (chain discovery, ADR-0026).
  Matching an incoming FPID/demographics to a local patient record is deterministic when a
  national/regional patient ID is present; absent that, the **recipient operator confirms** the
  match from demographics carried in the P2P payload (ADR-0024) — never silent/automatic.
- Why: The FPID has to be on-ledger for chain discovery to work at all, but it's opaque (a UUID),
  so the "cross-org linkage is now visible to every member" trade-off (an FPID reveals *that* a
  patient is federated somewhere, not *who* they are) is accepted deliberately rather than
  avoided by keeping FPID fully local (which would make chain discovery impossible).
- Rules out: Raw MRN/national ID/StudyUID on the ledger; silent fuzzy auto-linking of patient
  records without operator confirmation.
- Status: accepted

## 2026-07-04 — ADR-0022 — Frontend reinstated as a planned future track (supersedes ADR-0018); node keeps the operator-token admin API for now
- Context: ADR-0018 said "no frontend," reasoning that the REST admin API was a sufficient
  operator interface. Protocol v2's richer operator actions (accept/reject a pending push,
  confirm a patient match, approve an emergency post-hoc review, initiate/accept a merge) make a
  curl-driven workflow increasingly impractical for a real operator, but the frontend's own
  design (screens, auth mechanics, notification transport) isn't decided yet.
- Decision: A per-org **Console (SPA) + Console API (TypeScript/Node BFF)**, co-located in the
  org's trust boundary, is reinstated as a **future** track — planned, recorded (handoff §8), but
  **not** built or specced-to-implement now. The node keeps its existing operator-token admin API
  (ADR-0012) unchanged in the meantime.
- Why: Building UI code against a frontend design that isn't finalized would risk exactly the
  kind of rework CLAUDE.md's "smallest correct step" principle warns against; recording the
  intent now (rather than silently letting ADR-0018 stand as final) avoids re-litigating "should
  there be a frontend" later.
- Rules out: Treating "no frontend" (ADR-0018) as a permanent decision; building Console/Console
  API code or specs during the node milestones (M5–M9).
- Status: accepted (supersedes ADR-0018)

---

## 2026-07-04 — ADR-0021 — `medmesh-api` also depends on `medmesh-ports` (amends `04_architecture.md` §2's "api → core, application")
- Context: M4 T5 wires the mutating admin endpoints to the workflow functions in
  `medmesh-application` (`register_study`, `grant_access`, `revoke_access`), which take
  `&dyn LedgerPort` (a `medmesh-ports` type) as a parameter. `AppService<'a>` (M4 T1) bundles
  the ports as borrowed trait objects, but axum's `State` requires `Clone + 'static`, so the
  admin router's state holds owned `Arc<dyn LedgerPort>` directly rather than a borrowed
  `AppService`. Naming `LedgerPort` in that state struct requires `medmesh-ports` as a direct
  dependency, which the original §2 table ("api → core, application") didn't anticipate.
- Decision: `medmesh-api` may depend on `medmesh-ports` in addition to `core`/`application`,
  strictly to hold port trait objects it passes through to `medmesh-application` workflow
  calls — it still implements no port itself and contains no business logic. The machine-
  checked dependency graph test never forbade this edge (only `application`/`protocol`/the
  adapter crates have forbidden-edge lists); this ADR aligns the prose with that and with what
  axum's ownership model actually requires.
- Why: A borrowed `AppService<'a>` can't satisfy axum's `Clone + 'static` state bound; owned
  `Arc<dyn Port>` fields are the standard fix, and that requires naming the port traits.
- Rules out: `medmesh-api` implementing a port itself, or containing workflow/business logic —
  it still only constructs inputs and calls into `medmesh-application`.
- Status: accepted

## 2026-07-03 — ADR-0020 — Node identity key material is a hex-encoded 32-byte Ed25519 seed
- Context: `config.schema.json`'s `node_private_key_source` says the key is "materialized in
  memory before runtime" but never pins the byte format an operator's key file or env var
  actually holds. M2 T4 (`medmesh-node` composition) needs to load a real
  `libp2p::identity::Keypair` to build the swarm, so the format can no longer stay unspecified.
- Decision: Both `file_path` and `env_var` sources hold the same format: a 64-character
  lowercase hex string decoding to the 32-byte Ed25519 secret seed (whitespace-trimmed). A
  file contains just that string; an env var's value is that string.
  `libp2p::identity::Keypair::ed25519_from_bytes` (or equivalent) derives the keypair from it.
- Why: Hex is already the encoding used for every other key/signature field in the contracts
  (`events.schema.json`, `db_schema.sql`); reusing it keeps one convention instead of adding
  PEM/DER handling for a reference implementation.
- Rules out: PEM/DER/raw-binary key files; different formats for `file_path` vs `env_var`.
- Status: accepted

## 2026-07-03 — ADR-0019 — Handshake payload contract + `network_id` (resolves a gap found implementing M2 T2)
- Context: `05_protocol_and_ledger.md` §2 requires the handshake to exchange "org id, node id,
  public key, protocol version, network id, timestamp, and a signature," but no contract
  defined this payload's shape, and `network_id` did not exist anywhere — not in
  `config.schema.json`, not in `message_envelope.schema.json`, not in any test vector. M2 T2
  (authenticated handshake) cannot be implemented against undefined behavior (CLAUDE.md §1.6).
- Decision: The `Handshake` command's `payload` (carried in the generic envelope,
  `message_envelope.schema.json`, `message_type = "Handshake"`) adds only the fields the
  envelope does not already supply: `organization_id` (uuid) and `public_key` (Ed25519 public
  key, hex). `node_id` is the envelope's `sender_node_id`; `protocol_version`, `timestamp`, and
  `signature` are the envelope's own fields — the handshake payload does not duplicate them.
  `network_id` is a **new required field** in `config.schema.json`'s `networking` object (a
  per-deployment consortium identifier, e.g. distinguishing a testnet from mainnet), carried in
  the handshake payload and checked for an exact match before any membership check; a mismatch
  terminates the connection with reason `network_id_mismatch`. Shape:
  `events.schema.json#/$defs/HandshakePayload`; rejection cases in
  `envelope_validation.vectors.json`.
- Why: Reusing the envelope's own identity/version/timing fields avoids two possibly-conflicting
  copies of the same fact (e.g. a payload `protocol_version` disagreeing with the envelope's);
  `network_id` needs a wire representation because it's the field that lets two otherwise-valid,
  otherwise-signed peers refuse each other when they belong to different consortium networks.
- Rules out: A Handshake payload re-declaring `node_id`/`protocol_version`/`timestamp`; treating
  `network_id` as config-only/implicit with no on-wire check.
- Status: accepted

## 2026-07-01 — ADR-0018 — No web/GUI frontend; the REST admin API is the operator interface
- Context: The design set had no frontend. On review this was questioned as a possible gap, but
  the source docs already list a "web administration interface" as future work
  (`3_Node_Reference_Architecture.md` §17, `4_Reference_Implementation_Plan.md` §8), and the
  node's intended interface is the REST admin API. Decision confirmed with the maintainer this
  session.
- Decision: The reference build ships **no web/GUI frontend**. The operator interface is the
  authenticated REST admin API (`contracts/openapi/admin_api.yaml`), driven by curl / any HTTP
  client / tests. A thin CLI wrapper over that API is permitted as optional future work but is
  not part of the reference build. The success criteria (two Orthancs exchange a study, verify
  integrity, record ledger events, revoke, produce a deletion ack) are entirely API/test
  provable and need no UI.
- Why: Keeps the reference implementation focused on the federation protocol and the Rust/libp2p/
  Substrate demonstration; a UI would add a second language/toolchain and surface area that works
  against the "bug-free first attempt" goal for no gain against the stated goals. If a UI is
  wanted later it slots in cleanly as a new inbound adapter consuming the existing OpenAPI surface
  (a TypeScript + React SPA under `app/frontend/`), without disturbing the hexagonal core.
- Rules out: A web console, server-rendered admin pages, or any GUI in the reference build;
  treating "no frontend" as an unresolved gap.
- Status: accepted

## 2026-07-01 — ADR-0017 — Ledger integration (Substrate) is the highest-risk milestone; spike it before the build lane
- Context: Self-review for first-attempt implementability. Milestones 1–6 are conventional
  async Rust. Milestone 7 (a custom Substrate/Polkadot-SDK pallet + running a dev chain + RPC
  submission + block subscription) is an order of magnitude harder and its API surface churns
  fast; the contracts pin the *event shapes and validation invariants* but not the pallet
  storage layout or extrinsic signatures (deliberately — those are implementation).
- Decision: Treat M7 as **spike-first** (CLAUDE.md §5a). Before the build lane, run a throwaway
  spike proving the exact Substrate/Polkadot-SDK version can: define a minimal pallet, run a
  `--dev` node, submit a signed extrinsic, and subscribe to the resulting event. Record the
  working versions + API shape as a dated decision, then implement M7 through the build lane
  against `ledger_invariants.vectors.json`. Pin the toolchain version in the spike finding.
- Why: The ledger is the only part where "bug-free first attempt" is genuinely at risk from
  external API churn, not from our design. A short spike de-risks it without contaminating the
  gated build.
- Rules out: Going straight to a full pallet implementation on an unpinned Substrate version.
- Status: accepted

## 2026-07-01 — ADR-0016 — Canonical encoding: SCALE for wire/signing, JSON for admin API/config/vectors
- Context: Signature verification and cross-implementation interop require ONE deterministic
  byte encoding for the signed content of protocol envelopes and ledger event payloads. The
  source docs mentioned both `parity-scale-codec` and Serde without saying which governs the
  signed bytes — leaving determinism undefined.
- Decision: The **canonical signable/wire encoding is SCALE** (`parity-scale-codec`) for
  protocol message envelopes, transfer-session control messages, and ledger event payloads. A
  message signature is Ed25519 over the SCALE encoding of the envelope **with the `signature`
  field omitted**; both peers encode identically, so verification is deterministic. Substrate
  already uses SCALE natively, so ledger payloads share the encoding. **JSON (serde)** is used
  only for the admin REST API, the config file, and the JSON Schema/test-vector contracts (which
  define logical shape, not the signed bytes). Field order for SCALE is the struct declaration
  order fixed in `medmesh-core`.
- Why: SCALE is deterministic, compact, and native to the Substrate/Parity stack; one encoding
  for wire + ledger avoids a second serializer on the signed path. JSON stays where humans and
  HTTP clients need it.
- Rules out: Signing over JSON (non-canonical field order/whitespace ⇒ non-deterministic);
  two different wire encodings on the signed path.
- Status: accepted

## 2026-07-01 — ADR-0015 — `.claude/specs` + `.claude/contracts` supersede the root design docs
- Context: The nine root docs (`0_Product_Overview.md` … `8_Handoff_Pack.md`) are the design
  input but contradict each other (see the review). They cannot all be authoritative.
- Decision: The `.claude/specs/` and `.claude/contracts/` in this repo are the authoritative,
  living specification. The root `N_*.md` docs are retained as **historical reference only**
  and are not maintained. Where they conflict with `.claude/`, `.claude/` wins.
- Why: One source of truth (Operating Principle §1.4). Keeps the compact, corrected spec in
  front of every session instead of a contradictory thread.
- Rules out: Editing/citing the root docs as current truth; duplicating their content.
- Status: accepted

## 2026-07-01 — ADR-0014 — Stack: Rust + Cargo workspace + Tokio + sqlx; language-agnostic contracts
- Context: The design mandates the Parity ecosystem (Rust, libp2p, Substrate) and a
  protocol meant to bind *any* conforming implementation.
- Decision: Rust (edition 2021, MSRV pinned), Cargo workspace under `app/`, async on Tokio,
  DB via `sqlx`, errors via `thiserror` (libs) / `anyhow` (node only), serde for
  serialization. Contracts are expressed language-agnostically: JSON Schema, OpenAPI 3, SQL
  DDL, and JSON test vectors that Rust tests iterate.
- Why: Matches the stated goal (demonstrate Rust/libp2p/Substrate) while keeping the protocol
  and ledger contracts implementation-independent per Federation Protocol §1.
- Rules out: Language-specific contract encodings (e.g. Rust structs) as the source of truth.
- Status: accepted

## 2026-07-01 — ADR-0013 — Immutable config lives in memory only; ledger sync cursor is separate mutable state (resolves review M1)
- Context: The config spec says configuration is immutable after startup, but the DB schema
  put a continuously-updated ledger sync cursor (`last_processed_block_hash`, …) in a table
  named `configuration` with an `updated_at` column — conflating immutable config with
  runtime state.
- Decision: Immutable runtime configuration is resolved at startup (CLI > env > TOML),
  validated, and held **in memory only** — it is never written to the DB. Mutable runtime
  progress (the ledger reconciliation cursor) lives in a dedicated `ledger_sync_state` table.
  There is no `configuration` table.
- Why: Preserves the "immutable, no hidden defaults, restart-to-change" guarantee without
  pretending a live cursor is config.
- Rules out: Persisting immutable config to SQLite; storing the sync cursor as "configuration".
- Status: accepted

## 2026-07-01 — ADR-0012 — Admin REST API authentication (resolves review M7)
- Context: The admin API can register studies and grant/revoke federation access but no
  authn/authz was specified.
- Decision: The admin API requires a bearer **operator token** (`admin_api_token`, supplied
  via env/secret, never committed). It binds to loopback by default (`admin_bind_addr`);
  exposing it beyond loopback requires TLS (ADR-0011). All mutating endpoints require the
  token; `/health` and `/metrics` may be unauthenticated but are bound separately.
- Why: An unauthenticated surface that can grant federation access is unacceptable even for a
  reference implementation.
- Rules out: Anonymous admin mutations; sharing the node/org signing keys with API callers.
- Status: accepted

## 2026-07-01 — ADR-0011 — Three-key model; libp2p Noise for peer transport, TLS only for REST/RPC (resolves review M8)
- Context: The config mixed X.509 TLS certs, a node identity key, and libp2p (which uses
  Noise, not X.509) — three key concepts conflated under "security".
- Decision: Exactly three key roles:
  1. **Node identity keypair** (Ed25519): the libp2p `PeerId` **and** the signer for protocol
     message envelopes. One key, both jobs.
  2. **Organization keypair** (Ed25519): the authority that signs consortium **ledger** events
     and transfer receipts. A node signs org-authored events under a key the org authorizes
     (org key, or a node key delegated on-ledger). Org identity ≠ node identity.
  3. **TLS certificates**: used **only** for the REST admin API and outbound RPC/WS to Orthanc
     and the Substrate node. **Not** used for peer-to-peer transport — libp2p Noise provides
     mutual auth + encryption there.
- Why: Removes the X.509-vs-libp2p contradiction; gives each trust decision one unambiguous key.
- Rules out: TLS on the libp2p transport; using the node key as ledger authority; one key for
  everything.
- Status: accepted

## 2026-07-01 — ADR-0010 — Event classification: on-ledger vs local audit; drop `LedgerCommitted` as a domain event (resolves review M5)
- Context: `TransferStarted`, `TransferFailed`, and `LedgerCommitted` appeared in the event
  list with no ledger writer, no catalogue entry, and no validation rule.
- Decision: Two event tiers, fixed in `contracts/schemas/events.schema.json`:
  - **On-ledger events** (committed to the consortium ledger, signed, validated):
    `StudyRegistered, TransferRequested, AccessGranted, TransferCompleted, AccessRevoked,
    DeletionAcknowledged`.
  - **Local audit events** (node's `audit_log` only, never on-ledger): `TransferStarted,
    TransferProgress, TransferFailed, ConnectionEstablished, ConnectionLost`, and similar
    operational events.
  `LedgerCommitted` is **not** a domain event; ledger commit is a confirmation/callback on a
  submitted on-ledger event, surfaced via the `LedgerPort`, not a separate event type.
- Why: Deterministic derivation requires a closed, well-owned on-ledger event set; operational
  noise stays local.
- Rules out: Committing transfer progress/failure to the shared ledger; a dangling
  `LedgerCommitted` type.
- Status: accepted

## 2026-07-01 — ADR-0009 — Chunk size is negotiated per transfer session, not federation-global (resolves review M4)
- Context: The config required `chunk_size` to be "consistent across federation" with no
  distribution mechanism, contradicting the protocol's statement that it does not define
  chunk size.
- Decision: Chunk size is proposed by the sender in the transfer-session handshake and bounded
  by each node's local `[min,max]` config; the receiver accepts within its bounds or the
  session fails. Integrity does **not** depend on chunking because the integrity hash is
  computed over the reassembled canonical payload (ADR-0008), not per chunk. No
  federation-wide chunk-size agreement is required.
- Why: Removes an unenforceable global-consistency requirement and the layer-boundary conflict.
- Rules out: A single hardcoded federation chunk size; per-chunk hashing as the integrity basis.
- Status: accepted

## 2026-07-01 — ADR-0008 — Canonical transfer payload = deterministic uncompressed tar; SHA-256 over it (resolves review M3)
- Context: Interop and integrity rest on a SHA-256 "over the payload," but the payload's
  byte-level form was undefined, so two implementations could hash the same study differently.
- Decision: The transfer payload for a study is a **deterministic POSIX `ustar` archive** of
  its DICOM Part-10 instance files: entries sorted ascending by `SOPInstanceUID`, one file per
  instance, **uncompressed**, with normalized header fields (mtime=0, uid=gid=0, mode=0644,
  owner/group empty). The **Transfer Integrity Hash** is `SHA-256` over this canonical archive
  byte stream. Both peers compute it identically; compression, if any, is a transport-layer
  concern applied *outside* the hashed bytes.
- Why: A single canonical serialization is the only way to make the interop + integrity claims
  true across independent implementations.
- Rules out: Hashing loose files in arbitrary order; letting compression change the hash.
- Status: accepted

## 2026-07-01 — ADR-0007 — The consortium ledger is the authoritative membership registry; local trust is a cache (resolves review M2)
- Context: Membership/trust was specified three ways (Substrate genesis, local
  `trust_status`, handshake), with no single source of truth and no suspension propagation.
- Decision: **The consortium ledger is the single source of truth for membership and trust.**
  Genesis seeds the founding members; membership changes (admit, suspend, remove, key
  rotation) are on-ledger events. The local `organizations.trust_status` column is a
  **read-through cache** of ledger-derived state, never authoritative. A node MUST refuse
  federation operations with an org whose ledger membership is not currently active. Handshake
  authenticates identity; the ledger decides authorization.
- Why: One trust anchor; suspension/removal propagates deterministically to every member.
- Rules out: Treating local DB trust as authoritative; ad-hoc out-of-band trust changes.
- Status: accepted

## 2026-07-01 — ADR-0006 — Single canonical milestone/build order (resolves review B6)
- Context: The overview (6), implementation plan (9), and handoff pack (8) gave three
  different milestone counts and orders (notably PACS-vs-transfer and workflow placement).
- Decision: One ordered sequence of 8 milestones, each with its own plan in `specs/plans/`:
  1. Foundation (workspace, `core`, `ports`, `config`, `storage` init, logging, health)
  2. Peer networking (`transport`: libp2p, handshake, connection lifecycle)
  3. Federation protocol (`protocol`: envelope, serde, signatures, replay validation, version)
  4. Application workflows (`application`: sagas, ports, outbox) against **mock** adapters
  5. PACS integration (`pacs`: Orthanc adapter + mock)
  6. Study transfer (`transfer`: streaming, spool, resume, integrity)
  7. Consortium ledger (`ledger`: Substrate adapter, submit/validate/sync)
  8. Full federation workflow + operational readiness + hardening (end-to-end, admin API, audit)
  Workflows are built early against ports+mocks (vertical slice), then real adapters fill in.
  PACS precedes transfer because the transfer engine moves PACS-produced staging artifacts.
- Why: One order removes churn; the forbidden "implement future milestones early" rule needs a
  single agreed sequence.
- Rules out: The divergent orders in the root docs.
- Status: accepted

## 2026-07-01 — ADR-0005 — Document precedence and change control (resolves review B5)
- Context: Three root docs each claimed to be the sole authoritative source, with no precedence
  rule — unworkable once they conflict.
- Decision: Precedence, highest first: (1) `.claude/contracts/` (executable — behavior and
  shapes), (2) `.claude/specs/` prose (intent that can't be made executable), (3) the root
  `N_*.md` design docs (historical reference). Within specs, behavioral rules
  (`05_protocol_and_ledger.md`) govern behavior; `04_architecture.md` governs code structure.
  A change to behavior lands in contracts first, then prose; scope changes go through the
  spec, not chat (CLAUDE.md §5).
- Why: An implementer (human or AI) must know which document wins on conflict.
- Rules out: "Every doc is authoritative"; changing behavior only in prose.
- Status: accepted

## 2026-07-01 — ADR-0004 — Protocol is pure/stateless; replay + idempotency state lives in storage behind ports (resolves review B4)
- Context: The protocol crate was required to be "stateless" and forbidden from storage, yet
  replay protection (monotonic sequence, seen message-IDs) and idempotency ("return the
  original result for a repeated Operation ID") are inherently stateful and must be crash-safe.
- Decision: `medmesh-protocol` contains only **pure functions**: given the relevant prior
  state (last sequence per peer, whether a message-ID/operation-ID was seen, any cached
  result), it validates/serializes/verifies signatures — it holds no state and does no IO.
  The **state** lives in `medmesh-storage` behind two ports (`ReplayGuardPort`,
  `IdempotencyStorePort`) defined in `medmesh-ports`. `medmesh-application` orchestrates:
  load state → call the pure protocol check → persist updated state, atomically.
- Why: Keeps the protocol testable and deterministic while giving replay/idempotency a durable,
  single home; resolves the "stateless but must remember" contradiction.
- Rules out: In-memory-only replay windows (lost on restart); the protocol crate touching the DB.
- Status: accepted

## 2026-07-01 — ADR-0003 — Canonical 12-crate workspace; ports crate holds the async traits (resolves review B3)
- Context: The Module Contracts and Handoff Pack disagreed on the crate list (the API crate
  was dropped from one), on whether `application` depends on `protocol`, and used an ambiguous
  dependency-arrow notation. Hexagonal ports also created a dependency tension: if ports live
  in `application`, adapters must depend on `application` (forbidden); the domain-async
  restriction means ports can't live in `core` either.
- Decision: **Twelve crates**, with a dedicated `medmesh-ports` crate:
  `core, ports, protocol, application, transport, transfer, pacs, ledger, storage, config,
  api, node`. Dependency edges (arrow = "depends on"):
  - `core → (nothing)`; pure domain types/errors, **no async, no IO**.
  - `ports → core`; **async trait** definitions (LedgerPort, PacsPort, TransferPort,
    StoragePort, TransportPort, ReplayGuardPort, IdempotencyStorePort, MembershipPort).
  - `protocol → core`; pure envelope/serde/signature/replay-check functions.
  - `application → core, ports, protocol`; workflows/sagas; depends on **traits**, never on
    concrete adapters.
  - `transport, transfer, pacs, ledger, storage → core, ports` (+ `protocol` where they
    (de)serialize messages); each **implements** port traits.
  - `config → core`.
  - `api → core, application`; thin inbound adapter, no business logic.
  - `node → all`; composition root, DI wiring, no business logic.
  Both `application` and the adapters depend only on `ports` for the interface, so neither
  depends on the other. Resolves "application vs protocol" (yes: application depends on
  protocol) and restores the API crate.
- Why: A ports crate is the clean hexagonal resolution that satisfies *every* forbidden-edge
  rule from both source docs simultaneously, and keeps `core` async-free.
- Rules out: Ports in `application` (would force adapter→application); ports in `core` (would
  force async into core); dropping `medmesh-api`.
- Status: accepted

## 2026-07-01 — ADR-0002 — Access and transfer support both orderings; the gating invariant is "transfer requires an active grant" (resolves review B2)
- Context: The ledger spec contradicted itself on whether `AccessGranted` precedes or follows
  `TransferRequested`. Product decision (this session): **support both** consumer-initiated
  (request-first) and custodian-initiated (grant-first) flows.
- Decision: Access grant and transfer are separated. A grant may originate from either a
  Consumer `RequestTransfer` (request-first) or a Custodian `GrantAccess` (grant-first). The
  ledger invariants are rewritten so ordering of request vs grant is **not** fixed; the single
  gating rule is: **a `TransferCompleted` MUST reference an active `AccessGranted` for that
  (study, consumer).** Full invariant set is executable in
  `contracts/test_vectors/ledger_invariants.vectors.json`:
  - `StudyRegistered` must exist before any event references its `federation_study_id`.
  - `TransferRequested` (optional) references a registered study.
  - `AccessGranted` references a registered study; if it cites a `TransferRequested`, that
    request must exist. It does **not** require a prior request.
  - `TransferCompleted` references an **active** `AccessGranted` (not revoked) for the
    consumer, and carries a valid dual signature (Consumer receipt + Custodian acceptance).
  - `AccessRevoked` references an active `AccessGranted`.
  - `DeletionAcknowledged` references a prior `AccessRevoked`.
  - Duplicate events for the same `operation_id` are rejected.
- Why: Decouples authorization from request ordering, so both product flows are valid and two
  implementations still derive identical state.
- Rules out: A single hardcoded request→grant order; transferring without an active grant.
- Status: accepted

## 2026-07-01 — ADR-0001 — Canonical command/event vocabulary in `medmesh-core` (resolves review B1)
- Context: Four docs used four different, overlapping sets of command/event names for an
  event-sourced ledger that depends on a fixed vocabulary.
- Decision: One canonical vocabulary, defined once in `medmesh-core` and encoded in
  `contracts/schemas/events.schema.json`; every other document references it by name.
  - **Commands** (request an action): `Handshake, Heartbeat, Disconnect, RegisterStudy,
    RequestTransfer, GrantAccess, AcceptTransfer, RejectTransfer, RevokeAccess,
    RequestDeletion`.
  - **On-ledger events** and **local audit events**: as fixed in ADR-0010.
  Commands and events are disjoint sets; `RequestTransfer` (command) produces
  `TransferRequested` (event), etc. No name appears as both.
- Why: Deterministic derivation and interop require one closed, unambiguous enum.
- Rules out: Per-document naming; overloading a name as both command and event.
- Status: accepted

---

## Template

```
## YYYY-MM-DD — ADR-NNNN — <short title>
- Context: <what forced a decision; the constraint or problem>
- Decision: <what we chose>
- Why: <the reason this beat the alternatives>
- Rules out / consequences: <what this commits us to or forbids>
- Status: accepted | superseded by <entry>
```
