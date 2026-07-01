# 06 — Study transfer

Linked intent: `.claude/specs/05_protocol_and_ledger.md` §6; `04_architecture.md`
(`medmesh-transfer`, QoS isolation); `01_use_cases.md` UC-2, UC-3, UC-6, UC-8
Linked contracts: `contracts/test_vectors/integrity_hash.vectors.json`,
`contracts/schemas/transfer_session.schema.json` (proposal/accept/receipt + expected-hash delivery)
Milestone order: ADR-0006 (M6 of 8). Streaming transfer of the canonical payload over the
dedicated libp2p transfer protocol, with resume, bounded memory, and integrity verification.

## Tasks

### T1 — Transfer-session negotiation (ADR-0009)
- **Precondition:** M5 complete.
- **Change:** implement session setup over `/medmesh/protocol/1.0.0` using the
  `TransferSessionProposal` / `TransferSessionAccept` shapes in `transfer_session.schema.json`:
  the Custodian sends the proposal (expected integrity hash + total_bytes + proposed chunk size),
  the Consumer accepts a size within its `[min,max]` or rejects. Persist a `transfer_sessions`
  row with the negotiated size and the expected hash.
- **Acceptance:** `cargo test -p medmesh-transfer` proves negotiation picks a size within both
  nodes' bounds, rejects out-of-range proposals, and that the Consumer stores the expected hash
  from the proposal for later verification.
- **Risk / notes:** integrity does not depend on chunk size (hash is over the reassembled
  canonical payload) — assert that explicitly.

### T2 — Streaming over `/medmesh/transfer/1.0.0` with bounded memory
- **Precondition:** T1.
- **Change:** stream the staging artifact through the spool dir over the dedicated transfer
  protocol using `AsyncRead`/`AsyncWrite`; never buffer a whole study. Guarantee QoS isolation:
  control traffic stays responsive during a large transfer.
- **Acceptance:** integration test transfers a large synthetic study with a hard cap on process
  memory (assert peak << study size); a concurrent heartbeat on the control protocol keeps
  responding during the transfer.
- **Risk / notes:** memory bound is a HARD constraint (Handoff Pack §7) — measure it in the test.

### T3 — Resume + retry + crash recovery
- **Precondition:** T2.
- **Change:** implement resume from `bytes_transferred`/`spool_path`, retry with backoff, and
  recovery on restart (resume in-flight sessions, GC terminal/orphaned spool files).
- **Acceptance:** integration test: interrupt a transfer mid-stream, restart, assert it resumes
  and completes with the same integrity hash; no dangling spool files after GC (UC-8).
- **Risk / notes:** ties into M1 recovery sequence — reuse `transfer_sessions` + spool GC rules.

### T4 — Integrity verification + receipt + completion / abort
- **Precondition:** T3.
- **Change:** on the consumer, recompute SHA-256 over the reassembled canonical payload; on
  match → import (M5) → sign Transfer Receipt → custodian verifies → dual-signed
  `TransferCompleted` (mock ledger until M7). On mismatch → abort import, record `TransferFailed`
  audit event, mark session FAILED, notify custodian, commit no completion.
- **Acceptance:** integration test covers UC-2/UC-3 (success, both orderings) and UC-6 (corrupted
  payload → aborted import, session FAILED, no `TransferCompleted`). Matches
  `integrity_hash.vectors.json`. Full `./verify.sh` green.
- **Risk / notes:** the "no completion on mismatch" negative is as important as the happy path.

## Out of scope for this plan
Real Substrate commit (M7) — completion uses the mock `LedgerPort` here. Transfer engine never
interprets DICOM, submits ledger events, or executes workflows.
