# contracts/ — the executable spec

This is where intent becomes **checkable**. Anything a machine can verify lives here, not in
prose. Generated code is built and verified *against* these files. If behavior can slip past
these contracts, the system can ship code that's "valid but wrong" — so the quality of this
folder is the quality of everything else. Contracts sit at the **top of the precedence order**
(`decisions.md` ADR-0005): on any conflict with prose, the contract wins.

MedMesh contracts are **language-agnostic on purpose** — the federation protocol and ledger are
meant to bind any conforming implementation (`specs/05_protocol_and_ledger.md` §12), not just
this Rust one.

## Layout

- `schemas/`
  - `events.schema.json` — the **canonical** command + event vocabulary (ADR-0001), on-ledger vs
    local classification (ADR-0010), event payload shapes, ledger-writer ownership, and the
    `Handshake` command's payload shape (`HandshakePayload`, ADR-0019).
  - `message_envelope.schema.json` — the protocol message envelope + replay fields.
  - `transfer_session.schema.json` — transfer-session control messages
    (`TransferSessionProposal`/`Accept`/`Receipt`), including delivery of the expected integrity
    hash and per-session chunk negotiation (ADR-0009).
  - `config.schema.json` — full runtime configuration schema + validation bounds (ADR-0013).
  - `db_schema.sql` — the local SQLite DDL (the persistence contract), including the
    identity-mapping and PHI-absence invariants and the separate `ledger_sync_state` table.
- `openapi/`
  - `admin_api.yaml` — the REST admin/ops surface with the `bearerAuth` scheme (ADR-0012).
- `test_vectors/` — input → expected records that pin tricky behavior. A Rust test in the owning
  crate iterates each file and asserts. Negative and edge cases are part of the contract.
  - `envelope_validation.vectors.json` — signature/replay/version accept+reject cases (UC-5, UC-7).
  - `ledger_invariants.vectors.json` — event **sequences** that must be accepted or rejected,
    covering both request-first and grant-first orderings (ADR-0002; UC-2, UC-3, UC-4).
  - `access_lifecycle.vectors.json` — custodian/consumer state-machine transitions (UC-4).
  - `integrity_hash.vectors.json` — canonical-payload hashing + mismatch abort (ADR-0008; UC-6).
  - `config_validation.vectors.json` — valid/invalid config, fail-fast (UC-12).

## Rules

1. **Tight beats loose.** Constrain every field that can be constrained.
2. **Include the negatives.** What must be *rejected* is part of the contract.
3. **Pin the edges.** Empty, zero, boundary, null-vs-missing, duplicate, stale.
4. **Make it run.** Every contract is wired into the verify gate (a test loads it), or it's just
   prose. Each vectors file names the crate + test that consumes it.
5. **One concept per file.** Easier to diff, review, and regenerate.

## Which crate proves which contract

| Contract | Proven by (crate / test) |
|----------|--------------------------|
| `events.schema.json` | `medmesh-core` (enum round-trip) + `medmesh-ledger` (writer rules) |
| `message_envelope.schema.json` + `envelope_validation.vectors.json` | `medmesh-protocol` |
| `transfer_session.schema.json` | `medmesh-transfer` + `medmesh-protocol` |
| `ledger_invariants.vectors.json` | `medmesh-ledger` (validation) + `medmesh-application` (derivation) |
| `access_lifecycle.vectors.json` | `medmesh-core` (state machine) + `medmesh-application` |
| `integrity_hash.vectors.json` | `medmesh-transfer` |
| `config.schema.json` + `config_validation.vectors.json` | `medmesh-config` |
| `db_schema.sql` | `medmesh-storage` (migrations + integrity rules) |
| `openapi/admin_api.yaml` | `medmesh-api` (handler conformance) |
