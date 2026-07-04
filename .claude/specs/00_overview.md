# 00 — Overview

> The living, human spec. Prose for intent that can't be made executable. Anything
> checkable lives in `.claude/contracts/`. Kept **current**, not historical.

## What we're building

MedMesh is a Rust reference implementation of a **consortium-managed federation protocol for
medical imaging**. Independent healthcare organizations each run a **MedMesh Node** alongside
their existing PACS (Orthanc first). Nodes exchange DICOM studies directly over encrypted
peer-to-peer links (libp2p) and record only significant cross-organization events on a shared,
tamper-evident **consortium ledger** (Substrate). Medical images and PHI never touch the
ledger. The product answers operational questions that are hard today: *was the transfer
completed? who currently has authorized access? was access revoked? did the recipient
acknowledge deletion? can both sides independently verify the same history?*

It is for engineers and healthcare-IT teams evaluating federated, auditable imaging exchange —
and, as a reference implementation, it demonstrates Rust + libp2p + Substrate solving a real
distributed-systems problem. It integrates with existing PACS rather than replacing them.

## Goals (and non-goals)

- Goal: Secure, authenticated, integrity-verified study transfer between **trusted** orgs,
  entirely off-ledger over libp2p.
- Goal: A shared, event-sourced audit ledger from which every member **deterministically
  derives the same federation state**.
- Goal: Full access lifecycle — register → grant → transfer → revoke → deletion
  acknowledgement — with cryptographic non-repudiation.
- Goal: Local-first resilience: local clinical workflow continues during federation/ledger
  outages; every federation workflow is recoverable after a node restart.
- Goal: Strict hexagonal architecture so Orthanc, libp2p, Substrate, and SQLite are each
  replaceable without touching business logic.
- Non-goal: MedMesh is **not** a PACS, DICOM viewer, VNA, cloud storage, AI diagnostic system,
  or a public blockchain. (Out-of-scope list preserved from the original Product Overview §3.)
- Non-goal: FHIR/RIS integration, clinical reporting, multi-region HA clustering, dynamic
  decentralized governance — future work, explicitly excluded from the reference build.
- Non-goal: **no web/GUI frontend** (ADR-0018). The operator interface is the authenticated REST
  admin API (`contracts/openapi/admin_api.yaml`), used via curl/CLI/tests. A UI, if ever wanted,
  slots in later as an inbound adapter over that API.
- Non-goal (honest limitation): MedMesh cannot prove a recipient made no out-of-band copies.
  It proves that **compliant nodes executed** the requested lifecycle operations (see
  `07_security.md`).

## Architecture preferences

Strict **ports & adapters (hexagonal)**. Business logic (`medmesh-application`) depends only on
domain types (`medmesh-core`), protocol types (`medmesh-protocol`), and **port traits**
(`medmesh-ports`). Infrastructure adapters (Orthanc, libp2p, Substrate, SQLite) implement those
ports and are wired in at the composition root (`medmesh-node`). Twelve crates, one unidirected
dependency graph — the full, canonical list and the resolved dependency edges are in
`04_architecture.md` (and were the subject of review blocker B3, resolved in `decisions.md`
ADR-0003). Large study bytes stream through a spool directory and a dedicated libp2p transfer
protocol, isolated from the control plane; they are never fully buffered in memory.

## Tech stack

Rust (edition 2021, Tokio async, `sqlx` for SQLite, `serde`, `thiserror`/`anyhow`), libp2p
(Noise transport security), Substrate (consortium ledger), Orthanc (PACS). Contracts are
language-agnostic: JSON Schema, OpenAPI 3, SQL DDL, JSON test vectors. Binding facts mirrored
in `CLAUDE.md §4`.

## Constraints that matter

- **PHI/image firewall (non-negotiable):** no DICOM pixel data, patient identifiers, accession
  numbers, reports, or other PHI on the consortium ledger or in the local DB. Enforced by
  schema shape (`contracts/`) and by tests.
- **Deterministic derivation:** all members derive identical federation state from identical
  ledger history. Pinned by `contracts/test_vectors/ledger_invariants.vectors.json`.
- **Bounded memory:** studies stream; no full-file buffering (`AsyncRead`/spool only).
- **Interop by canonical serialization:** the transfer payload and its integrity hash have one
  canonical byte form (ADR-0008) so independent implementations agree.
- **Idempotency & replay safety:** every command carries an Operation ID; replayed operations
  return the original result without re-executing; replayed/stale/forged messages are rejected
  (state owned by storage behind ports — ADR-0004).
- **Security:** mutual peer auth + encryption (libp2p Noise), signed messages and ledger
  events, three-key model (ADR-0011), authenticated admin API (ADR-0012).

## Protocol v2 additions (decisions.md ADR-0022–0034)

- **Patient identity crosses orgs via an opaque Federation Patient ID (FPID)**, minted by the
  custodian and placed on-ledger (`StudyRegistered.federation_patient_id`, ADR-0023). Trade-off
  accepted deliberately: an FPID reveals *that* a patient is federated at other custodians (chain
  discovery, ADR-0026) to any member who holds it, in exchange for making "follow the chain"
  possible at all without a raw MRN/national ID ever appearing on the shared ledger. Demographics
  and matching data stay peer-to-peer only (ADR-0024) — the FPID itself carries no PHI.
- **No de-identification; whole-study sharing only (v1)** (ADR-0030). A de-identified imaging
  study is still generally re-identifiable, so a de-id lane would be a false privacy guarantee;
  all shares are full-fidelity and scoped to a whole study, not a series/instance.
- **Governance is out of node/console scope** (ADR-0031): admitting, suspending, removing a
  member org, or rotating its key are consortium governance decisions made via direct
  ledger/admin access or genesis today, and via a separate future governance app later. The node
  (and any future Console) only ever *reads* ledger-derived membership.
- A per-org **Console (SPA) + Console API** is reinstated as a **planned future track**
  (ADR-0022, supersedes ADR-0018) — not built or specced-to-implement during the node milestones.
  The node keeps its operator-token admin API (ADR-0012) unchanged for now.

## Runtime & deployment

How it runs (local + production compose, config via env, one-command start, health smoke) is
in `03_runtime.md` and is part of "done" — not left to the end.

## Definition of done

A feature is complete only when it satisfies the full checklist in `CLAUDE.md §5b`: verify gate
green (fmt + clippy + unit + contract vectors + integration/smoke + placeholder scan), every ★
critical flow in `01_use_cases.md` proven end-to-end through real wiring, derived values
(counts, statuses, access state) proven by state-transition tests, the app runs the documented
way, and the README + `app/.env.example` reflect this project with no leftover template text.
