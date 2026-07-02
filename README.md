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

**Milestone 1 (Foundation) complete** — the 12-crate Cargo workspace, the machine-checked
dependency graph, `medmesh-core`'s domain vocabulary, `medmesh-config` resolution/validation,
`medmesh-storage` schema migrations, and `medmesh-node` startup with a working `/health`
endpoint are implemented and gate-green. Milestones 2–8 (peer networking, the federation
protocol, application workflows, PACS/ledger adapters, study transfer, and the full
end-to-end workflow + containerized runtime) are not yet built, so the node currently only
ever reports `LOCAL_ONLY` — there are no peer, PACS, or ledger connections to be `READY`
against yet.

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

Containerized two-node compose (`app/docker-compose.yml`) lands in Milestone 8. Today, a
single node runs directly via Cargo once its required config/env is in place (see
`.claude/specs/03_runtime.md` for the full variable list):

```bash
cd app
cargo run -p medmesh-node
curl -fsS 127.0.0.1:8080/health    # -> 200, {"mode":"LOCAL_ONLY","orthanc":"down","ledger":"down","peers":0}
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
