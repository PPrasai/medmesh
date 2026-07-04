# 05 — PACS integration (Orthanc)

Linked intent: `.claude/specs/04_architecture.md` (`medmesh-pacs`, `PacsPort`);
`05_protocol_and_ledger.md` §5–§6, §22; `01_use_cases.md` UC-1
Linked contracts: `contracts/schemas/db_schema.sql` (identity mapping),
`contracts/schemas/config.schema.json` (`pacs.backend_type`),
`contracts/test_vectors/integrity_hash.vectors.json` (canonical export)
Milestone order: ADR-0006 (M5 of 8). PACS precedes transfer because the transfer engine moves
PACS-produced staging artifacts. **T5 (DICOMweb backend, ADR-0033) added by the protocol-v2
handoff** — see `09_protocol-v2.md` for why the FPID refactor is sequenced *after* this milestone
(ADR-0035), not before: nothing here touches patient identity.

## Tasks

### T1 — `PacsPort` + mock PACS
- **Precondition:** M4 complete.
- **Change:** finalize `PacsPort` (discover, export→staging artifact, import←staging artifact,
  delete, metadata). Provide a mock PACS backed by fixture DICOM so all PACS-dependent tests run
  without a live Orthanc (`pacs.backend_type = mock`).
- **Acceptance:** `cargo test -p medmesh-pacs` runs the full port surface against the mock.
- **Risk / notes:** the mock is the CI default; the real adapter is exercised in the compose
  smoke (M8) and an opt-in test.

### T2 — Orthanc adapter: discovery + metadata + identity mapping
- **Precondition:** T1.
- **Change:** implement the Orthanc REST adapter for study discovery and metadata; on register,
  create the `studies` row mapping `federation_study_id` ↔ `local_pacs_reference` (never
  conflated). Externalized auth (config), Orthanc treated as a black box.
- **Acceptance:** integration test (against a containerized Orthanc, gated/opt-in): discover a
  study, register it, assert the mapping row and that UC-1's `StudyRegistered` (mock ledger)
  carries no PHI.
- **Risk / notes:** Study Instance UID stays local — assert it never appears in an event.

### T3 — Canonical export (ADR-0008)
- **Precondition:** T2.
- **Change:** implement export producing the **canonical payload** — deterministic ustar of
  Part-10 instances sorted by SOPInstanceUID, normalized headers, uncompressed — as a staging
  artifact (a spool file, streamed, never fully buffered).
- **Acceptance:** `cargo test -p medmesh-pacs` (with `medmesh-transfer` hash util) proves the
  export matches `integrity_hash.vectors.json`: order/mtime/permission-independent, byte-diff
  sensitive.
- **Risk / notes:** this is the interop linchpin — two implementations must hash-match. Keep the
  canonicalization here, not in the transfer engine.

### T4 — Import + managed deletion
- **Precondition:** T2.
- **Change:** implement import (staging artifact → Orthanc) and managed deletion (remove a
  managed study on revocation), both via streaming.
- **Acceptance:** integration test: import a study then delete it; assert Orthanc contents before/
  after (present → absent). Full `./verify.sh` green.
- **Risk / notes:** managed deletion is what makes UC-4's deletion-ack truthful — prove the study
  is actually gone.

### T5 — DICOMweb backend (ADR-0033)
- **Precondition:** T2 (Orthanc adapter establishes the `PacsPort` implementation pattern).
- **Change:** add a `dicomweb` backend (QIDO-RS discovery/metadata, WADO-RS export, STOW-RS
  import) selected by `pacs.backend_type = "dicomweb"`, implementing the same `PacsPort` trait
  as the Orthanc adapter. `PacsPort` itself does not change; the canonical-export path (T3,
  ADR-0008) is shared code, not duplicated per backend.
- **Acceptance:** `cargo test -p medmesh-pacs` runs the same port-surface test suite as T1/T2
  parameterized over both backends (mock always; a gated/opt-in integration test against a real
  DICOMweb-capable Orthanc for `dicomweb`, mirroring T2's gating).
- **Risk / notes:** per CLAUDE.md's external-API rule, spike-probe a real DICOMweb server's QIDO/
  WADO/STOW response shapes in `.claude/spikes/` before writing the adapter — don't guess from
  the standard's docs.

## Out of scope for this plan
The transfer engine / libp2p streaming (M6), ledger (M7). No domain logic in the adapter; no
federation-workflow knowledge inside `medmesh-pacs`. Patient identity / FPID (that's
`09_protocol-v2.md`, sequenced after this milestone per ADR-0035).
