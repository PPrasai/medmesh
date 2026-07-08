# MedMesh

A Rust reference implementation of a **consortium-managed federation protocol for medical
imaging**. Independent healthcare organizations run a MedMesh node alongside their existing PACS
(Orthanc), exchange DICOM studies directly over encrypted libp2p, and record only significant
cross-organization events on a shared, tamper-evident Substrate ledger. **Medical images and PHI
never touch the ledger.** MedMesh answers: was the transfer completed, who has access now, was
it revoked, was deletion acknowledged, and can both sides verify the same history.

MedMesh is a federation layer that sits *alongside* existing PACS — not a PACS, viewer, VNA, or
public blockchain.

## Status

**Milestones 1–7 complete**, plus Milestone 8's T1–T3a: the 12-crate Cargo workspace; peer
networking (libp2p, Noise-authenticated handshake); the federation protocol (envelopes,
signatures, replay/idempotency); application workflows against real ports; the Orthanc/DICOMweb
PACS adapter; streaming study transfer with resume + integrity verification; the real Substrate
consortium ledger adapter; every ★ critical flow (UC-1..UC-9, UC-14..UC-18) proven end-to-end on
real two/three-node wiring; operational readiness (`/audit`, `/organizations`, `/transfers`, a
real Health Monitor, Prometheus metrics); and full containerization — a one-command two-node
dev federation plus a TLS/mTLS reverse-proxy sidecar in front of each node's admin API. Remaining:
Milestone 8's T4 (security review + key lifecycle checks) and T5 (final hardening).

The full, self-consistent specification lives under `.claude/` and is authoritative; the
numbered design docs at the repo root (`0_*.md` … `8_Handoff_Pack.md`) are the original input,
retained as historical reference only (see `.claude/specs/decisions.md` ADR-0015).
`REVIEW_Architecture_Approval.md` is the architecture review that these specs resolve.

## How to build & verify

Implementation code lives under `app/` (a Cargo workspace); the repo root is scaffolding.

```bash
./verify.sh          # full gate: fmt + clippy + dependency graph + unit + contract vectors + integration + placeholder scan
./verify.sh --fast   # inner loop: fmt + clippy + dependency graph + unit only
```

## How to run today

**One-command two-node dev federation:**

```bash
cd app
cp .env.example .env    # dev dummy secrets; never commit real values
docker compose up --build
```

Brings up two MedMesh nodes, their own Orthanc, a real `--dev` Substrate chain, and a TLS
reverse-proxy sidecar per node. Since the admin API stays loopback-only until an operator's own
TLS proxy is in front of it (ADR-0038), check health from inside the node's container:

```bash
docker compose exec node-a curl -fsS http://127.0.0.1:8080/health
# -> {"mode":"READY","orthanc":"up","ledger":"up","peers":1}
```

...or through the dev TLS proxy (self-signed cert, generated once by the `gen-certs` service into
the `certs` volume):

```bash
docker run --rm --network container:app-node-a-1 -v app_certs:/certs curlimages/curl \
  -fsS --cacert /certs/ca.crt https://127.0.0.1:443/health
```

`docker compose -f docker-compose.prod.yml up -d` runs the production topology (named volumes,
`restart: unless-stopped`, mTLS-enforcing proxy, no `.env` file — every secret comes from the
environment/secrets manager; see `.claude/specs/03_runtime.md`'s variable table).

A single node can still run directly via Cargo for quick iteration (see
`.claude/specs/03_runtime.md` for the full config/env variable list):

```bash
cd app
cargo run -p medmesh-node
curl -fsS 127.0.0.1:8080/health
```

## Where things live

- `.claude/specs/` — the living specification: `00_overview`, `01_use_cases` (★ critical flows),
  `03_runtime`, `04_architecture`, `05_protocol_and_ledger`, `07_security`, and `decisions.md`
  (ADRs, including the resolutions to every review blocker).
- `.claude/contracts/` — the executable spec: JSON Schemas, OpenAPI, SQL DDL, and test vectors
  that the verify gate asserts against.
- `.claude/specs/plans/` — one execution plan per milestone (01–08), each task with an explicit
  acceptance check.
- `.claude/CLAUDE.md` — how we build (operating principles, the verify gate, stack facts).
- `app/` — all implementation code (Cargo workspace, `crates/*`).

## Architecture in one paragraph

Strict hexagonal, twelve crates. `medmesh-core` holds domain types; `medmesh-ports` holds the
async port traits; `medmesh-protocol` holds pure envelope/signature/replay logic;
`medmesh-application` holds workflows and depends only on core/ports/protocol; the adapters
(`transport`, `transfer`, `pacs`, `ledger`, `storage`, `config`, `api`) implement ports; and
`medmesh-node` wires everything at the composition root. The dependency graph is unidirectional
and machine-checked. Full detail: `.claude/specs/04_architecture.md`.

## Design history

MedMesh began as nine design documents that, on review, contradicted each other on the event
vocabulary, the crate dependency graph, the workspace crate list, the build order, and which
document was authoritative. Those blockers were resolved into the decisions recorded in
`.claude/specs/decisions.md` (ADR-0001 … ADR-0015) before implementation. The build follows the
methodology in `.claude/CLAUDE.md`: contracts before code, acceptance before plan, a verify gate
that covers the seams, and human-held merge authority.
