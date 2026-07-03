# 03 — Federation protocol

Linked intent: `.claude/specs/05_protocol_and_ledger.md` §1–§4, §11; `04_architecture.md`
(`medmesh-protocol`, ports)
Linked contracts: `contracts/schemas/message_envelope.schema.json`,
`contracts/schemas/events.schema.json`, `contracts/test_vectors/envelope_validation.vectors.json`
Milestone order: ADR-0006 (M3 of 8). The pure protocol layer + the storage-backed replay/
idempotency state it depends on (ADR-0004 in practice).

## Tasks

### T1 — Envelope + serialization
- **Precondition:** M2 complete.
- **Change:** in `medmesh-protocol`, define the message envelope (serde) exactly per
  `message_envelope.schema.json`; implement a canonical, deterministic encoding for signing;
  round-trip (de)serialize every command/event payload from `events.schema.json`.
- **Acceptance:** `cargo test -p medmesh-protocol` round-trips every message type and asserts the
  serialized field set matches the schema (no extra/missing fields).
- **Risk / notes:** the signable canonical encoding must be stable — pin it with a fixture hash.

### T2 — Signature verification (pure)
- **Precondition:** T1.
- **Change:** implement pure `verify(envelope, public_key) -> bool` over the canonical encoding
  using the node identity key; no IO, no state.
- **Acceptance:** signature accept/reject cases in `envelope_validation.vectors.json` pass.
- **Risk / notes:** keep it a pure function — the caller supplies the key.

### T3 — Replay + idempotency state in storage (ADR-0004)
- **Precondition:** M1 storage; T1.
- **Change:** in `medmesh-storage`, implement `ReplayGuardPort` (per-peer `last_sequence`,
  `seen_messages`) and `IdempotencyStorePort` (`idempotency_results`) over the M1 tables, with
  atomic advance. `medmesh-protocol` gets pure checks `is_replay(prior_state, msg)` and
  `is_stale_sequence(...)` that operate on supplied state only.
- **Acceptance:** `cargo test -p medmesh-storage` proves seen-id and monotonic-sequence
  persistence survive a reopen (crash-safe); pure replay/stale cases in the vectors pass in
  `medmesh-protocol`.
- **Risk / notes:** this is the review-B4 resolution — protocol stays stateless, state is durable.

### T4 — Application wiring: validate → advance → (stub) execute; idempotent replay
- **Precondition:** T2, T3.
- **Change:** in `medmesh-application`, add the inbound path: load replay/idempotency state via
  ports → call pure protocol checks → for a repeated operation_id return the cached result with
  **no** side effect → otherwise record result + advance state atomically. Handlers are stubs
  that record an intended effect (real effects arrive M4+).
- **Acceptance:** integration test: sending the same command twice yields one recorded effect and
  the cached result on the second (state-transition assertion: effect count stays 1); forged/
  stale/duplicate messages rejected end-to-end.
- **Risk / notes:** proves UC-7 at the seam, not just unit level.

### T5 — Protocol version negotiation
- **Precondition:** T1.
- **Change:** implement major-incompatible rejection, minor-compatible acceptance, and
  ignore-unknown-optional-message-type behavior.
- **Acceptance:** version cases in `envelope_validation.vectors.json` pass; full `./verify.sh`
  green.
- **Risk / notes:** unknown-optional handling must not drop the connection.

## Out of scope for this plan
Workflow/business logic (M4), real ledger submission (M7), transfers (M6). Protocol never does
networking, storage, or workflow execution directly — only pure checks + types.
