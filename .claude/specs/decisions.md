# Decision log (ADRs)

> One short entry per real decision, newest first. Captures *why* a choice was made so
> future sessions don't re-litigate or quietly drift.

The entries below resolve the findings from the pre-implementation architecture review
(`../../REVIEW_Architecture_Approval.md`) — each blocker (B1–B6) and security-critical major
(M1–M8) — plus decisions from the implementability self-review (ADR-0016 encoding, ADR-0017
ledger spike). These decisions are binding on the specs, contracts, and plans in this repo.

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
