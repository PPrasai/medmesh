# 01 — Foundation

Linked intent: `.claude/specs/00_overview.md`, `04_architecture.md`, `03_runtime.md`
Linked contracts: `contracts/schemas/config.schema.json`,
`contracts/test_vectors/config_validation.vectors.json`, `contracts/schemas/db_schema.sql`
Milestone order: ADR-0006 (M1 of 8). Establishes the workspace, the domain leaf crates, config,
storage init, logging, and a health endpoint — the skeleton every later milestone builds on.

## Tasks

### T1 — Cargo workspace with the canonical 12 crates
- **Precondition:** empty `app/`.
- **Change:** create `app/Cargo.toml` (workspace) + `app/crates/medmesh-{core,ports,protocol,application,transport,transfer,pacs,ledger,storage,config,api,node}` each with a stub `lib.rs` (or `main.rs` for `node`). Add `rust-toolchain.toml` (pinned stable) and workspace lints. Wire the dependency edges exactly as `04_architecture.md` §3.
- **Acceptance:** `cd app && cargo build --workspace` exits 0; `./verify.sh --fast` green.
- **Risk / notes:** get the dep edges right now — T2 machine-checks them.

### T2 — Machine-check the dependency graph
- **Precondition:** T1.
- **Change:** add a `cargo-deny`/`cargo-metadata`-based check (script under `.claude/scripts/` invoked by the gate) that fails if any forbidden edge from `04_architecture.md` §3 appears (e.g. `application`→any adapter/infra crate; `core`→anything; `ledger`→`storage`).
- **Acceptance:** the check passes on the clean graph; a deliberately-added bad edge makes it exit non-zero (prove both directions), then revert.
- **Risk / notes:** this is invariant #7 made executable — keep it in the gate forever.

### T3 — `medmesh-core`: domain types + canonical vocabulary
- **Precondition:** T1.
- **Change:** define `FederationStudyId`, `OrganizationId`, `NodeId`, `OperationId` (UUID newtypes); `Command`, `OnLedgerEvent`, `LocalAuditEvent`, `LedgerWriter` enums exactly matching `contracts/schemas/events.schema.json`; access state enums; domain error types (`thiserror`). No async, no IO.
- **Acceptance:** `cargo test -p medmesh-core` passes a round-trip test asserting the enums serialize to the exact names in `events.schema.json` (load the schema `enum` arrays and compare).
- **Risk / notes:** any drift from the schema breaks interop — the test is the guard (resolves B1 at code level).

### T4 — `medmesh-config`: resolve + validate config
- **Precondition:** T3.
- **Change:** implement CLI>env>TOML resolution, key-source materialization (in memory), and fail-fast validation against `config.schema.json` + the cross-field rules. Immutable after load; never written to DB (ADR-0013).
- **Acceptance:** `cargo test -p medmesh-config` iterates `config_validation.vectors.json` and every case matches (valid starts, each invalid rejected on the named field).
- **Risk / notes:** cross-field rules (chunk min/max, public-bind-needs-TLS, key-must-load) aren't in JSON Schema alone — implement + test them explicitly.

### T5 — `medmesh-storage`: schema migrations + init
- **Precondition:** T3.
- **Change:** embed `db_schema.sql` as ordered `sqlx` migrations; open the DB, enable WAL, run migrations idempotently on startup; implement the `migrations` bookkeeping.
- **Acceptance:** `cargo test -p medmesh-storage` creates a fresh DB, runs migrations, asserts all 13 tables exist and the identity-mapping + PHI-absence column shapes match `db_schema.sql`; re-running migrations is a no-op.
- **Risk / notes:** keep repositories out of scope here — just schema + init.

### T6 — `medmesh-node` + `medmesh-api`: startup, logging, health endpoint
- **Precondition:** T4, T5.
- **Change:** composition root loads config → inits logging (structured, level/format from config) → opens storage → determines operating mode → starts `medmesh-api` serving `GET /health` per `openapi/admin_api.yaml`. With no federation deps, mode is `LOCAL_ONLY`; with them (stubbed) up, `READY`.
- **Acceptance:** integration test in `medmesh-node/tests/`: boot the node with a temp config+DB, `GET /health` returns 200 with a valid `Health` body; `./verify.sh` (full gate) green.
- **Risk / notes:** first end-to-end wire — proves config→storage→api seam, not just units.

## Out of scope for this plan
Networking, protocol messages, Orthanc, ledger, transfers, auth on mutating endpoints (health
only). Those are later milestones. New ideas go through the spec, not inline.
