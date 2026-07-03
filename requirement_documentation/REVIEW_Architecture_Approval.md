# MedMesh — Architecture Review for Approval Gate

**Reviewer role:** Senior System Architect / Engineer
**Scope:** Design specification suite, documents 0–8
**Date:** 2026-07-01
**Review standard:** Approval-gate rigor — any issue that would cause rework, ambiguity, or interoperability failure during implementation is treated as a blocker or a condition of approval.

---

## 1. Verdict

**Recommendation: Approve with conditions (conditional / not yet cleared to build).**

The design is well-conceived and, in intent, genuinely good: a clean hexagonal architecture, an honest privacy stance, an event-sourced ledger, and a local-first resilience model. The *ideas* are approvable. The *document set* is not yet internally consistent enough to hand to implementation — including AI-assisted implementation, which the plan explicitly relies on (doc 4 §6, doc 8 §13). The specs contradict each other on several load-bearing points (the event vocabulary, the crate dependency graph, the workspace crate list, and the build order), and three separate documents each claim to be the single authoritative source without a precedence rule.

None of the blockers are architectural dead-ends. They are reconciliation and specification-completeness issues. With the six blocking items below closed and the eight major items scheduled, this suite is approvable for build.

**Bottom line:** the architecture is sound; the specification is not yet self-consistent. Close the blockers, then proceed.

---

## 2. What is strong (and should be preserved)

These are deliberate, correct decisions. I call them out so they are not "reconciled away" while fixing the inconsistencies.

- **Strict ports-and-adapters separation.** Business logic depends only on abstractions; infrastructure (Orthanc, libp2p, Substrate, SQLite) is injected and declared replaceable (doc 5 §2, §17; doc 8 §2). This is the right backbone and the invariant list in doc 5 §17 is a good enforcement artifact.
- **PHI stays off the ledger.** Consistent, repeated, and specific about what may and may not appear (doc 1 §15, doc 2 §11, doc 6 §2.2). Correct for a healthcare federation.
- **Honest about limits.** Doc 0 §6.5 openly states MedMesh cannot prove a recipient made no out-of-band copies; it only proves compliant nodes executed lifecycle operations. Stating this plainly is a sign of a trustworthy spec.
- **Local-first / degraded operation.** LOCAL_ONLY mode, PENDING_LEDGER operation state, and automatic resync (doc 3 §4, §9, §15) keep clinical workflows alive during federation outages. Good instinct for hospital environments.
- **Saga + outbox persistence model.** Separating `workflow_instances` (orchestration) from `pending_operations` (execution queue) is a textbook-correct pattern for recoverable distributed workflows (doc 6 §3.6, §3.7).
- **Bounded-memory streaming.** Spool-directory + `AsyncRead`/`AsyncWrite`, no full-file buffering (doc 3 §7, doc 8 §7). Essential for large imaging studies.
- **Dual-signature non-repudiation** on `TransferCompleted` (doc 2 §6, §10). Well specified.
- **Idempotency via Operation IDs** (doc 1 §13). The right primitive — see B4/M for where it is under-specified.

---

## 3. Blocking findings — must be resolved before approval

### B1 — The ledger event vocabulary is inconsistent across four documents
An event-sourced ledger with "deterministic state derivation" (doc 2 §8) depends on a single, fixed event enum. There isn't one.

- Doc 1 §8 Events: `StudyRegistered, TransferStarted, TransferCompleted, TransferFailed, AccessGranted, AccessRevoked, DeletionAcknowledged, LedgerCommitted`.
- Doc 1 §12 Ledger-ownership table: `StudyRegistered, TransferRequested, TransferAccepted, TransferCompleted, AccessGranted, AccessRevoked, DeletionAcknowledged`.
- Doc 2 §6 Ledger events: `StudyRegistered, TransferRequested, AccessGranted, TransferCompleted, AccessRevoked, DeletionAcknowledged`.
- Doc 0 §6.3: `Study Registered, Transfer Requested, Transfer Accepted, Transfer Completed, Access Granted, Access Revoked, Deletion Requested, Deletion Acknowledged`.

`TransferStarted`, `TransferFailed`, and `LedgerCommitted` appear only in doc 1 §8 and are never defined, given a ledger writer, or given a validation rule. `TransferRequested`/`TransferAccepted` are called Events in doc 1 §12 but Commands (`RequestTransfer`/`AcceptTransfer`) in doc 1 §8. **Action:** publish one canonical event/command enum in `medmesh-core` and make every other document reference it. This must exist before any codegen touches the protocol or ledger crates.

### B2 — Contradictory ordering of `AccessGranted` vs `TransferRequested`
This is a self-contradiction inside the ledger spec, and it breaks the stated validation invariants.

- Doc 2 §4 diagram: `StudyRegistered → AccessGranted → TransferRequested → TransferCompleted` (grant *before* request).
- Doc 2 §9 invariant: "An `AccessGranted` event MUST reference an existing `TransferRequested` event" (request *before* grant).
- Doc 2 §8 example derivation omits `TransferRequested` entirely (`StudyRegistered → AccessGranted → TransferCompleted`).
- Doc 0 §7 workflow: register → request access → approve → transfer (request before grant).
- Doc 1 §11 custodian state machine (`NOT_SHARED → GRANTED → ACTIVE → REVOKED → DELETED`) never mentions a request step at all.

Because ledger validation *rejects* invalid state transitions (doc 2 §9), this ambiguity is not cosmetic — two compliant implementations will derive different states or reject each other's valid histories, defeating the entire purpose of the shared ledger. **Action:** define one authoritative event sequence (including whether `GrantAccess` can occur before or independently of `RequestTransfer`) and align §4, §8, §9, doc 0 §7, and doc 1 §11 to it.

### B3 — The dependency graph and workspace crate list disagree between doc 5 and doc 8
Doc 8 §1 declares itself "the only authoritative source" for crate structure and the dependency graph, yet it conflicts with the Module Contracts (doc 5), which declares its contracts "architectural invariants."

- **Application's dependencies conflict.** Doc 5 §5 states `medmesh-application` "may depend only on `medmesh-core`." Doc 8 §4's graph places `medmesh-application` above `medmesh-protocol` (i.e. application depends on protocol). Does application depend on protocol or not? Undefined.
- **The workspace crate lists differ.** Doc 5 §3 lists 11 crates including `medmesh-api`. Doc 8 §3 lists 10 crates and **omits `medmesh-api` entirely**, even though the REST/admin API is specified in doc 3 §11, doc 5 §13, and is listed as a config consumer in doc 7 §7.
- **The graph omits crates.** Doc 8 §4's graph shows neither `medmesh-transfer` nor `medmesh-api`, so the position of the transfer engine in the dependency order is unspecified in the document that claims to be authoritative for it.
- **Arrow semantics are ambiguous.** Doc 8 §4 uses `↑` without stating whether it means "depends on" or "is depended on by." For an AI-generated codebase with a hard "do not violate the dependency graph" rule (doc 8 §13), this ambiguity is dangerous.

**Action:** produce a single dependency diagram with explicit arrow semantics and a single crate list, and delete the graph from whichever document is not authoritative.

### B4 — Replay/sequence/idempotency state has no owner, and contradicts "stateless protocol"
Doc 5 §6 guarantees `medmesh-protocol` is "deterministic and stateless" and "Must Not access storage." But the protocol's own requirements are inherently stateful:

- Replay protection requires tracking monotonically increasing sequence numbers and rejecting duplicate Message IDs (doc 1 §7).
- Idempotency requires returning the *original result* for a repeated Operation ID without re-executing (doc 1 §13) — which requires a durable, crash-safe result store.

A stateless crate that cannot touch storage cannot enforce either. **Action:** decide explicitly where replay windows, seen-Message-ID sets, and the idempotency/result cache live (most likely `medmesh-storage`, coordinated by `medmesh-application` through a port), and reconcile the "stateless" guarantee in doc 5 §6. Without this, crash-safe idempotency will be implemented ad hoc and inconsistently.

### B5 — Three documents each claim final authority, with no precedence rule
- Doc 4 §1: the four architecture docs "remain the authoritative source of architectural truth."
- Doc 5 §1 / §17: contracts are "architectural invariants."
- Doc 8 §1: "the only authoritative source" and "the only valid interpretation of the system during code generation."

Since these documents already contradict each other (B1–B3), "each is authoritative" is unworkable. **Action:** establish an explicit precedence order (e.g. Protocol/Ledger specs govern behavior; Handoff Pack governs code structure) and a change-control rule so a fix in one propagates. This is a governance blocker, not a nitpick — it determines which document an implementer obeys when they conflict.

### B6 — Milestone / build order contradicts across three documents
- Doc 0 §11: 6 milestones.
- Doc 4 §3: 9 milestones; order is core → networking → protocol → **Orthanc → transfer** → ledger → workflow → ops → hardening.
- Doc 8 §12: 8 steps; order is workspace/core → libp2p → protocol → **application workflows → transfer → PACS** → ledger → integration.

The two detailed plans disagree on whether PACS integration precedes the transfer engine, and on whether application workflows are built early (doc 8, step 4) or late (doc 4, milestone 7). For a plan that forbids implementing future milestones early (doc 4 §6), an inconsistent order guarantees churn. **Action:** publish one milestone sequence.

---

## 4. Major findings — conditions of approval (resolve before or early in build)

### M1 — "Immutable configuration" conflicts with a mutable ledger-sync cursor in the `configuration` table
Doc 7 §2.2 / §6.1 states configuration is immutable after startup ("changes require a full restart"). But doc 6 §3.9 puts `last_processed_block_hash`, `last_processed_event_id`, `last_synced_at`, and an `updated_at` column into the table named `configuration` — values that are written continuously at runtime during ledger reconciliation. Runtime sync state is being conflated with immutable config. **Action:** move ledger-sync cursor state into its own table (e.g. `ledger_sync_state`) and reserve `configuration` for genuinely immutable values, or explicitly carve out the mutable subset.

### M2 — The trust anchor for membership is specified three different ways
- Doc 0 §6.1 / doc 2 §13: members are defined in the Substrate genesis configuration (static, permissioned).
- Doc 6 §3.1: `organizations.trust_status` is `PENDING | TRUSTED | SUSPENDED` (dynamic, local).
- Doc 3 §10 / doc 5: trust also flows from the ledger and handshake.

Where is the source of truth for "is org X a trusted member right now"? Genesis, the ledger, or the local DB? And how does a `SUSPENDED` status propagate across the federation? Undefined. For a security-critical trust decision this must be single-sourced. **Action:** define the authoritative membership store and the suspension/removal propagation path.

### M3 — The canonical transfer payload and hash coverage are undefined
Doc 1 §1 claims any conforming implementation should interoperate, and integrity rests on a SHA-256 "over the transferred payload" (doc 1 §6.4, §14). But no document defines what the payload *is* on the wire — individual DICOM instances, a tar, compressed or not, in what order. Without a canonical serialization, two implementations will compute different hashes for the same study and fail verification. **Action:** specify the exact byte-level payload the hash covers.

### M4 — Federation-wide `chunk_size` consistency is asserted but has no mechanism, and crosses a layer boundary
Doc 7 §4.3 requires `chunk_size` to be "consistent across federation," yet it is a per-node, immutable, no-hidden-defaults local config with no distribution or negotiation mechanism. It also sits awkwardly against doc 1 §10, which says the protocol deliberately does *not* define chunk size (it belongs to the Transfer Engine). If chunk size must be federation-consistent it is a protocol/negotiation concern, not a purely local one. **Action:** either negotiate chunk size during the transfer handshake or make the transfer engine chunk-size-agnostic (so consistency is not required).

### M5 — On-ledger vs local-only transfer events are not delineated
`TransferStarted`, `TransferFailed`, and `LedgerCommitted` (doc 1 §8) have no ledger writer (doc 1 §12), no entry in the ledger event catalogue (doc 2 §6), and no validation rule (doc 2 §9). Doc 1 §14 says a `TransferFailed` event "MUST be generated" but not whether it is committed to the ledger or is a local audit event only. **Action:** classify every event as on-ledger or local, and delete or define `LedgerCommitted`.

### M6 — No threat model and no compliance mapping
For a system moving medical imaging between institutions, the suite has no threat model, no HIPAA/GDPR mapping, no key-rotation procedure (the `peers` table mentions key rotation in doc 6 §3.2 but no protocol defines it), no compromised-org-key revocation flow, and no member-removal procedure beyond a `SUSPENDED` enum value. **Action:** add a security/compliance annex before production consideration; at minimum a threat model and a key-lifecycle spec should be a condition of approval.

### M7 — REST / admin API authentication is unspecified
Doc 3 §11 exposes an administrative REST API that can register studies, grant/revoke access, and manage trusted organizations — high-privilege operations. Doc 7's security section (§4.8) covers TLS and PACS auth but specifies no authn/authz for the admin API itself. An unauthenticated admin surface that can grant federation access is a serious gap. **Action:** specify admin API authentication and authorization.

### M8 — Three distinct key concepts are conflated under "security"
Doc 7 §4.1 defines a node identity private key; §4.8 defines TLS `certificate_path` / `private_key_path` / `trusted_root_certs_path` (an X.509 model); and the transport is libp2p (doc 3 §6), which typically authenticates peers with Noise and its own peer keypair, not X.509 TLS. The relationship among the node identity key, the libp2p peer key, and the TLS certs is undefined, and mixing X.509 trust roots with libp2p peer identity is a likely source of implementation confusion. **Action:** state which keys authenticate what, and whether TLS is used at all given libp2p's built-in transport security.

---

## 5. Minor findings — cleanup, not blocking

- **m1 — Version skew.** Module Contracts is "v2.0 (Final)" and the Handoff Pack "v2," but they sit on top of v1.0 architecture docs (0–3). A "final" contract built over unversioned-forward upstreams risks drift. Align versions and add a dependency/version header to each doc.
- **m2 — Integrity verification granularity mismatch.** Doc 3 §7 lists "incremental integrity verification," but doc 1 §14 defines a single SHA-256 over the whole payload. Incremental verification needs per-chunk hashes or a Merkle structure, which isn't specified. Pick one.
- **m3 — Hash-as-oracle (low risk).** The transfer integrity hash is computed over the (PHI-bearing) payload and stored on the ledger (doc 2 §11 permits it). In a permissioned consortium this is low risk, but a hash of a known image is a confirmation oracle. Worth a sentence in the privacy model acknowledging it.
- **m4 — `medmesh-config` placement.** Doc 5 §15's dependency diagram omits `config` from the infrastructure layer though it is a listed crate; doc 8 §4 includes it. Harmonize.
- **m5 — Make the ledger→storage port explicit.** Doc 8 §4/§5.7 correctly forbid `ledger → storage` and route cursor persistence through `application → storage`. This is right, but the port that carries sync-cursor persistence should be named in doc 5 (alongside `LedgerPort`/`StoragePort`) so the indirection is designed, not improvised.
- **m6 — Doc numbering.** Files are `0_…8_` but internal cross-references use `00`/`01` (doc 4 §1) and titles vary (`06_DATABASE_SCHEMA.md`). Standardize for traceability.

---

## 6. Conditions to clear the approval gate

**Must close before build starts (blockers):**

1. Publish one canonical command/event enum in `medmesh-core`; align docs 0, 1, 2 (B1).
2. Define one authoritative access/transfer event ordering; align doc 2 §4/§8/§9, doc 0 §7, doc 1 §11 (B2).
3. Publish one dependency diagram (explicit arrow semantics) and one crate list including `medmesh-api`, `medmesh-transfer`; reconcile docs 5 and 8 (B3).
4. Assign an owner and durable home for replay/sequence/idempotency state; reconcile the "stateless protocol" guarantee (B4).
5. Establish document precedence and change control (B5).
6. Publish one milestone/build order (B6).

**Must be scheduled as conditions of approval (majors):** M1–M8, with M2 (trust anchor), M3 (canonical payload), M6 (threat model/key lifecycle), and M7 (admin API auth) treated as security-critical and required before any non-test deployment.

**Recommended:** clear m1–m6 during Milestone 1 (foundation), when the workspace and doc set are being stood up anyway.

---

## 7. Reviewer's note

I want to be clear that this is a conditional approval, not a rejection. The conceptual architecture is good and, in several places, better than typical for a project at this stage — the ports-and-adapters discipline, the outbox/saga persistence model, and the disciplined PHI boundary are all things I would otherwise be asking the team to add. The gap is between the quality of the ideas and the internal consistency of the documents that encode them. Because implementation is planned to be AI-assisted and the specs are meant to be executable-as-written, that consistency gap matters more here than it would with a human team that can paper over contradictions with judgment. Close the six blockers and the four security-critical majors, and I would sign off.
