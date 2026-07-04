# 06 — Study transfer

Linked intent: `.claude/specs/05_protocol_and_ledger.md` §6, §13 (push accept-gate);
`04_architecture.md` (`medmesh-transfer`, QoS isolation);
`01_use_cases.md` UC-2, UC-3, UC-6, UC-8, UC-14 (accept-gate)
Linked contracts: `contracts/test_vectors/integrity_hash.vectors.json`,
`contracts/schemas/transfer_session.schema.json` (proposal/accept/receipt + expected-hash delivery),
`contracts/schemas/db_schema.sql` (`inbound_shares`), `contracts/schemas/config.schema.json`
(`sharing.push_accept_ttl_ms`)
Milestone order: ADR-0006 (M6 of 8). Streaming transfer of the canonical payload over the
dedicated libp2p transfer protocol, with resume, bounded memory, and integrity verification.
**Precondition (protocol v2): the FPID bounded refactor in `09_protocol-v2.md` must land first**
(ADR-0035) — this milestone's T5 below builds directly on the `inbound_shares` table it adds.

## Tasks

### T1 — Transfer-session negotiation (ADR-0009)  ✅ done
- **Precondition:** M5 complete.
- **Change:** `medmesh-protocol::transfer_session` defines `TransferSessionProposal`/
  `TransferSessionAccept`/`TransferReceipt` (matching `transfer_session.schema.json`) plus the
  pure `negotiate_chunk_size` (clamps an out-of-range proposal into `[local_min, local_max]`
  rather than rejecting — the schema's own formula; see the doc comment for why). `medmesh-
  transfer::session` builds the Custodian's proposal from a staged spool file (hashing it
  independently, never trusting a passed-in value) and persists the `transfer_sessions` row on
  both sides via the new `TransferSessionStorePort`/`SqliteTransferSessionStore`.
- **Acceptance:** `cargo test -p medmesh-transfer --test engine` (`negotiation_persists_...`)
  proves the negotiated size and expected hash land identically in both sides' persisted rows.
- **Risk / notes:** integrity does not depend on chunk size (hash is over the reassembled
  canonical payload) — asserted explicitly in the canonical-export tests (M5 T3).

### T2 — Streaming over `/medmesh/transfer/1.0.0` with bounded memory  ✅ done
- **Precondition:** T1.
- **Change:** discovered mid-implementation that `medmesh-transport`'s original single
  `request_response::Behaviour` registered with both protocol strings could never actually
  *address* a request to `TRANSFER_PROTOCOL` specifically (`send_request` offers every
  registered protocol and libp2p negotiates the same one every time) — fixed by splitting into
  `MedMeshBehaviour { control, transfer }`, two independent `request_response::Behaviour`
  sub-behaviours combined via `#[derive(NetworkBehaviour)]` (`swarm.rs`). `TransportPort` gained
  `send_chunk`/`TransportEvent::InboundChunk` for the transfer plane. `medmesh-
  transfer::engine::StreamingTransfer` reads/writes at most one negotiated chunk at a time via a
  fixed, reused buffer.
- **Acceptance:** `cargo test -p medmesh-transfer --test streaming` — a real two-swarm test over
  actual TCP+Noise+Yamux sockets transfers 5 MiB in 64 KiB chunks (80x the chunk size) and
  asserts a concurrent control-plane message completes in well under 2s while the transfer is
  mid-flight (QoS isolation, proven over the separate `control`/`transfer` sub-behaviours).
- **Risk / notes:** the real `Libp2pTransport`/`run_node` production bridge stays deferred to
  M8 T1 (ADR-0037) — this test drives a minimal, test-only `TransportPort` impl wired directly
  to live swarms instead, which is what actually proves the wire protocol works.

### T3 — Resume + retry + crash recovery  ✅ done (resume); ⬜ GC deferred to M8
- **Precondition:** T2.
- **Change:** `StreamingTransfer::send`/`receive` resume from `transfer_sessions.bytes_transferred`
  (persisted after every chunk) instead of restarting; `TransferSessionStorePort::list_in_progress`
  surfaces every non-terminal session for a restart to resume.
- **Acceptance:** `cargo test -p medmesh-transfer --test engine`
  (`send_resumes_from_bytes_transferred_instead_of_restarting`) simulates a resume from a
  non-zero `resume_from_byte` and asserts only the remaining bytes are re-sent.
- **Risk / notes:** retry-with-backoff and orphaned-spool-file GC are **not yet implemented** —
  deferred to M8 T1's full two-node wiring, where a real restart scenario (not just a resumed
  session row) can be exercised end-to-end.

### T4 — Integrity verification + receipt + completion / abort  ✅ done (engine-level); ⬜ ledger commit deferred to M7
- **Precondition:** T3.
- **Change:** `StreamingTransfer::receive` recomputes SHA-256 over the reassembled spool file and
  compares it to `transfer_sessions.integrity_hash` before marking `COMPLETED`; on mismatch it
  marks the session `FAILED` and returns `TransferError::IntegrityMismatch` — no partial success.
  The Transfer Receipt / `TransferCompleted` submission (needs a real or mock `LedgerPort` call)
  is **not yet wired** — that lands with M7/M8 once ledger submission is in scope for this
  engine.
- **Acceptance:** `cargo test -p medmesh-transfer --test engine`
  (`receive_rejects_a_corrupted_payload_marks_session_failed_and_completes_nothing`) proves the
  abort path: session `FAILED`, no completion.
- **Risk / notes:** the "no completion on mismatch" negative is as important as the happy path —
  covered; the *dual-signed ledger event* half of T4 is explicitly out of scope until M7.

### T5 — Push accept-gate (ADR-0025, protocol v2)  ✅ done (state machine + admin API); ⬜ auto-creation + streaming trigger deferred to M8
- **Precondition:** T4; `09_protocol-v2.md`'s FPID refactor (`inbound_shares` table exists).
- **Change:** new `InboundShareStorePort`/`SqliteInboundShareStore` over `inbound_shares`
  (`create`/`get`/`decide`/`list_overdue`/`list_pending`); new `InboundShareStatus` state enum
  (`PENDING_ACCEPT`/`ACCEPTED`/`REJECTED`/`EXPIRED`). Admin API gained
  `POST /inbound-shares/{grantOperationId}/accept` and `.../reject` (added to
  `admin_api.yaml` with the handler-conformance test in the same task, per the as-you-go
  discipline), reading the acting operator from `X-MedMesh-Acting-User` (ADR-0032).
  **Not yet wired:** automatically creating a `PENDING_ACCEPT` row when a grant-first
  `AccessGranted` arrives (needs ledger sync/P2P delivery, M7/M8 — there is no live mechanism
  today for a consumer to learn about a grant in real time) and triggering T1–T4's actual
  streaming flow on accept (needs a live peer connection the admin API's request/response
  lifecycle doesn't have). Both documented in code comments rather than guessed at.
- **Acceptance:** `cargo test -p medmesh-storage --test inbound_share` proves the state machine
  (create → accept, exactly once; a second decision is a typed `NotPending` error, not silently
  re-applied; `list_overdue`/`list_pending` reflect the derived pending set). `cargo test
  -p medmesh-node --test inbound_shares_api` proves the same through the real admin API + real
  SQLite: 401 (no token), 404 (unknown share), 200 (accept/reject), 409 (already decided).
  `patient_sharing_v2.vectors.json` (full accept→transfer / reject / TTL-expiry→auto-revoke
  vectors) deferred alongside the streaming-trigger wiring, same reasoning as M7 T1's
  `PatientMerged` vectors (handoff §2d "author as you implement" — these need the M8 wiring to
  be meaningful, not just the state machine in isolation).
- **Risk / notes:** pull must NOT gain an accept-gate by accident — confirmed by construction:
  `grant_access`/`post_grants` never create an `inbound_shares` row (nothing does yet), so pull's
  existing T1–T4 flow is untouched. TTL expiry (`list_overdue` → auto-revoke) is implemented as a
  read; the periodic sweep that calls it is M8 T1's job (needs a background task in the running
  node, which doesn't exist until then).

## Out of scope for this plan
Real Substrate commit (M7) — completion uses the mock `LedgerPort` here. Transfer engine never
interprets DICOM, submits ledger events, or executes workflows. Emergency auto-accept (that's
T5's accept-gate being *skipped*, which is M7/M8's emergency-flag wiring, not this plan's job to
implement — T5 only builds the gate itself). The grant→inbound_shares auto-creation trigger, the
accept→stream trigger, and the periodic TTL-expiry sweep — all three need live wiring (ledger
sync, peer connections, a running background task) that only exists once M8 T1 assembles the
full node; T5 ships the state machine and API surface they'll call into.
