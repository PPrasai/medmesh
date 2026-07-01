# 01 — Use cases

> Concrete scenarios the system must support. Each should be specific enough to point at the
> contract or test that proves it. Vague use cases produce vague code.

## Critical flows (★)

The ★ flows below are MedMesh's reason to exist. Each gets an end-to-end integration/smoke test
through real wiring (real routes, real persistence, real serialization; adapters mocked only
where an external service can't run in CI), not just unit coverage. The verify gate's
integration step runs one test per ★ flow. A ★ flow with only unit tests is **not** done.

Vocabulary (commands/events) is the canonical set from `decisions.md` ADR-0001 and
`contracts/schemas/events.schema.json`. Access/transfer ordering follows ADR-0002 (both
orderings supported; transfer gated on an active grant).

---

## UC-1 — Register a study  ★
- **Actor:** Custodian operator (via admin API) / Orthanc study discovery.
- **Trigger:** A new study is registered with MedMesh (admin `POST /studies` or PACS discovery).
- **Flow:** Node mints a `federation_study_id` (UUID), maps it to the local PACS reference,
  persists a `studies` row, and submits a signed `StudyRegistered` on-ledger event (writer:
  Custodian).
- **Expected result:** A `studies` row exists with distinct `federation_study_id` and
  `local_pacs_reference`; ledger holds exactly one `StudyRegistered` for that id; **no PHI** in
  the event.
- **Proven by:** `contracts/schemas/db_schema.sql` (identity mapping), `events.schema.json`,
  and an integration test that registers a study and asserts the ledger event + row.

## UC-2 — Consumer requests, Custodian grants, study transfers, receipt recorded  ★
- **Actor:** Consumer operator (request-f