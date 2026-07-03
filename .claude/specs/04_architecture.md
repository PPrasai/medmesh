# 04 — Architecture (crates, dependency graph, ports)

> Governs **code structure**. Behavioral rules live in `05_protocol_and_ledger.md`; shapes in
> `contracts/`. This document resolves review blocker B3 (see `decisions.md` ADR-0003) — it is
> the single authoritative crate list and dependency graph. If any root `N_*.md` doc disagrees,
> this wins.

## 1. Style

Strict **Ports & Adapters (Hexagonal)**. Dependencies are unidirectional. The domain owns the
abstractions; infrastructure implements them. No crate bypasses a port.

## 2. Canonical workspace (12 crates)

Cargo workspace root at `app/Cargo.toml`; members under `app/crates/`:

| Crate | Role | Async/IO |
|-------|------|----------|
| `medmesh-core` | Domain types, IDs, state enums, the command/event vocabulary, domain errors | no async, no IO |
| `medmesh-ports` | Async **trait** definitions (the hexagon's ports) | async traits, no impls |
| `medmesh-protocol` | Envelope, serde, signature verify, replay/idempotency **pure checks** | pure, no IO |
| `medmesh-application` | Workflows/sagas, business rules, orchestration | async, ports only |
| `medmesh-transport` | libp2p control plane + transfer-stream multiplexing | async IO |
| `medmesh-transfer` | Streaming DICOM transfer engine (spool, resume, integrity) | async IO |
| `medmesh-pacs` | Orthanc adapter (+ mock) | async IO |
| `medmesh-ledger` | Substrate adapter (submit/validate/sync) | async IO |
| `medmesh-storage` | SQLite persistence via `sqlx` (repositories, migrations) | async IO |
| `medmesh-config` | CLI+env+TOML resolution, validation, key loading | sync |
| `medmesh-api` | REST admin/ops API (thin inbound adapter) | async IO |
| `medmesh-node` | Composition root: DI, startup, supervision, shutdown | async IO |

Rationale for the extra `medmesh-ports` crate is ADR-0003: it lets **both** `application` and
every adapter depend only on the port traits, so neither depends on the other, while keeping
`core` free of async.

## 3. Dependency graph (arrow = "depends on")

```
core        (depends on nothing)
 ▲  ▲
 │  └────────── ports ──────────┐            (ports → core)
 │               ▲   ▲          │
protocol ────────┘   │          │            (protocol → core)
 ▲                   │          │
 │   ┌───────────────┘          │
application → core, ports, protocol          (the domain; traits only, no concrete adapters)
 ▲
 │   adapters implement ports:
 │   transport, transfer, pacs, ledger, storage → core, ports (+ protocol where they (de)serialize)
 │   config → core
 │   api    → core, application, ports (only to hold port trait objects it passes through to
 │            application workflow calls — axum's Clone+'static State can't hold a borrowed
 │            AppService; ADR-0021)
 │
node → ALL crates   (composition root; wires adapter impls into application; no business logic)
```

### Forbidden edges (enforced; violation = architectural defect)
- `application → transport | transfer | pacs | ledger | storage` ❌ (talk to ports, not adapters)
- `application → libp2p | substrate | sqlx | reqwest | axum` ❌ (no infra deps in the domain)
- `protocol → application` ❌ ; `protocol → storage/network` ❌ (protocol is pure)
- `core → anything` ❌ (core is the leaf)
- `ledger → storage` ❌ (ledger persists its cursor via the `LedgerSyncPort` → storage, wired
  in `node`; it never touches SQLite directly — the review's "IMPORTANT FIX")
- any adapter → any other adapter ❌ (adapters are siblings; compose in `node`)

## 4. Ports (defined in `medmesh-ports`)

Async traits, `core` types in/out only. Application depends on these; adapters implement them.

- `PacsPort` — discover, export (→ staging artifact), import (← staging artifact), delete,
  metadata. (impl: `medmesh-pacs`)
- `TransferPort` — start/resume a transfer session, stream bytes, report progress, verify
  integrity. (impl: `medmesh-transfer`)
- `TransportPort` — send a protocol message to a peer; subscribe to inbound messages + peer
  lifecycle. (impl: `medmesh-transport`)
- `LedgerPort` — submit an on-ledger event, await confirmation, query ledger state. (impl:
  `medmesh-ledger`)
- `LedgerSyncPort` / `StoragePort` — persist/read the ledger sync cursor, pending operations,
  workflow instances, transfer sessions, audit log, studies, grants, org/peer cache. (impl:
  `medmesh-storage`)
- `ReplayGuardPort` — read/advance per-peer sequence + seen-message-id set. (impl: storage)
- `IdempotencyStorePort` — look up / record the result for an Operation ID. (impl: storage)
- `MembershipPort` — is org X currently an active consortium member? (ledger-derived cache;
  impl: storage, refreshed by the ledger sync task). (ADR-0007)

## 5. Cross-cutting rules

- **Memory/streaming:** never `fs::read`/`Vec<u8>` a whole study; use `tokio::io::AsyncRead`/
  `AsyncWrite` and spool-file references (review §7 / Handoff Pack §7).
- **QoS isolation:** bulk transfers use `/medmesh/transfer/1.0.0`; control uses
  `/medmesh/protocol/1.0.0`. A large transfer must never starve control traffic
  (`medmesh-transport` guarantee).
- **Errors:** library crates use `thiserror`; only `medmesh-node` may use `anyhow`.
- **Observability & recovery:** every crate does structured logging + metrics; every federation
  workflow is recoverable after restart (state in `medmesh-storage`).
- **Keys:** node identity key vs org key vs TLS as per ADR-0011; adapters receive already-loaded
  key material from `config`/`node`, never load secrets themselves.

## 5a. Implementation notes (read before Milestone 1 — prevents predictable first-attempt bugs)

- **Ports must be object-safe.** The composition root injects adapters as trait objects
  (`Arc<dyn PacsPort>`, etc.). Native `async fn` in traits is **not** dyn-compatible, so port
  traits use `#[async_trait::async_trait]` (or return `Pin<Box<dyn Future>>`). Decide once in
  `medmesh-ports` and apply uniformly; don't mix styles.
- **Pin external versions.** libp2p and the Substrate/Polkadot-SDK crates churn hard. Pin exact
  versions in `app/Cargo.toml` (workspace deps) and the toolchain in `rust-toolchain.toml`.
  Substrate is spike-first (ADR-0017) — the spike records the working version set before M7.
- **SCALE vs JSON split.** Types on the signed/wire path derive `parity_scale_codec::{Encode,
  Decode}` (ADR-0016); types on the admin-API/config path derive `serde::{Serialize,
  Deserialize}`. Some domain types derive both; keep the SCALE field order stable (it defines
  the signed bytes).
- **The dependency-direction check** (T2 of Milestone 1) is a `cargo metadata` walk over
  workspace-member edges (not `cargo-deny`, which does licenses/advisories). It fails the build
  if any edge in §3's forbidden list appears.
- **Env→config mapping.** The `MEDMESH_*` env vars in `03_runtime.md` map to the nested paths in
  `config.schema.json` (e.g. `MEDMESH_NODE_ID` → `node_identity.node_id`); `medmesh-config` owns
  that mapping. Config test vectors address fields by their config path, not the env name.
- **Contract vectors are a semi-formal harness.** Vectors use role names (`Custodian`/`Consumer`)
  and short ids (`op-grant`) plus a `reason` taxonomy for rejections. Each owning crate builds a
  small documented loader that maps these to real types; the `reason` strings are the canonical
  rejection codes — assert on them, don't invent new ones. "Custodian" = the org that registered
  the study; "Consumer" = the `consumer_org_id` on the grant/request.

## 6. Architectural invariants (must always hold — tested)

1. Medical images / PHI never enter the ledger or the local DB.
2. Business logic is infrastructure-independent (depends only on `core`/`ports`/`protocol`).
3. Orthanc, libp2p, Substrate, SQLite are each replaceable behind a port.
4. Large transfers never interfere with protocol control traffic.
5. Every federation workflow is recoverable after node restart.
6. Every adapter talks to the domain only through a documented port.
7. No dependency edge violates §3.

> A `cargo-deny`/dependency-graph check in the verify gate (added at Milestone 1) fails the
> build if a forbidden edge appears — invariant 7 is machine-checked, not eyeballed.
