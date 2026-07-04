# 09 — Protocol v2: FPID bounded refactor

> Produced from the protocol-v2 handoff (decisions.md ADR-0022–0035). This plan implements the
> **foundation** protocol v2 needs — patient identity, the new local tables, and the widened
> config contract — in `medmesh-core`/`medmesh-storage`/`medmesh-config` before M6 (accept-gate)
> and M7 (`PatientMerged`, read-only membership) build on it. **M5 does not depend on this plan**
> and is unaffected (ADR-0035) — this plan's tasks are sequenced after M5 completes, before M6
> starts.

Linked intent: `.claude/specs/00_overview.md` (protocol v2 additions);
`01_use_cases.md` UC-14..UC-19; `05_protocol_and_ledger.md` §13–§22; `07_security.md` §6
Linked contracts: `contracts/schemas/events.schema.json` (`Command`/`OnLedgerEvent` enums,
`StudyRegistered.federation_patient_id`, `AccessGranted.emergency`/`reason_for_access_hash`,
`PatientMerged`), `contracts/schemas/message_envelope.schema.json`,
`contracts/schemas/merge_session.schema.json`, `contracts/schemas/db_schema.sql` (`patients`,
`patient_aliases`, `access_requests`, `inbound_shares`, plus the `studies`/`access_grants`/
`audit_log` column additions), `contracts/schemas/config.schema.json` (`sharing`,
`pacs.backend_type: dicomweb`)
Milestone order: inserted between M5 and M6 (ADR-0035, amending ADR-0006's fixed order).

## Tasks

### T1 — `medmesh-core`: protocol-v2 vocabulary + FPID type
- **Precondition:** M5 complete.
- **Change:** add `RequestMerge`/`AcceptMerge`/`RejectMerge` to the `Command` enum and
  `PatientMerged` to the `OnLedgerEvent` enum (`medmesh-core::vocabulary`), matching
  `events.schema.json` exactly. Add a `FederationPatientId` UUID newtype (same pattern as the
  existing `MessageId`/`WorkflowId`). Add `federation_patient_id` to the `StudyRegistered` event
  payload struct, `emergency`/`reason_for_access_hash` to `AccessGranted`'s, and a new
  `PatientMerged` payload struct (`event_payloads.rs`) — mirroring the schema's note that it does
  **not** extend the common ledger-event base (it's patient-scoped, not study-scoped).
- **Acceptance:** `cargo test -p medmesh-core` — specifically
  `events_vocabulary::command_matches_schema` and `::on_ledger_event_matches_schema` (currently
  red after the protocol-v2 spec/contract update landed; this task is what turns them green
  again, since contracts are updated before code per ADR-0005's precedence order).
- **Risk / notes:** this is the task that resolves the temporary, expected mismatch between
  `events.schema.json` (already updated) and `medmesh-core`'s enums (not yet) — see the
  protocol-v2 handoff application notes for why that gap was left open rather than guessed shut.

### T2 — `medmesh-storage`: patient identity + accept-gate + emergency tables
- **Precondition:** T1.
- **Change:** apply `db_schema.sql`'s new tables (`patients`, `patient_aliases`,
  `access_requests`, `inbound_shares`) and column additions (`studies.federation_patient_id`,
  `access_grants.expires_at`/`emergency`, `audit_log.acting_user`) via `medmesh-storage`'s
  migration mechanism (`src/migrate.rs`). **Decide explicitly, as part of this task, whether to
  extend `MIGRATIONS` with a real version-2 script or re-baseline version 1** — nothing has been
  deployed yet, so either is technically safe, but the choice should match whatever precedent
  this task sets for all future schema changes; record the choice in `decisions.md` if it's not
  already obvious from the existing `migrate.rs` comments. Add repository methods only for what
  a later milestone's acceptance check actually needs (don't build unused CRUD surface — CLAUDE.md
  "simplicity first").
- **Acceptance:** `cargo test -p medmesh-storage` — migration runs clean on a fresh DB, round-trips
  each new table, and the existing integrity-rule tests (`db_schema.sql`'s asserted invariants)
  are extended to cover the three new ones (`inbound_shares` TTL, alias-never-live-elsewhere,
  no-PHI-beyond-documented-columns).
- **Risk / notes:** `studies.federation_patient_id` has no FK constraint by design (a consumer
  may learn an FPID via chain discovery before it has a local `patients` row) — don't add one.

### T3 — `medmesh-config`: `sharing` section validation
- **Precondition:** T1 (no hard dependency, but keeps the refactor's contract surface together).
- **Change:** implement validation for the new required `sharing` config object, including the
  cross-field rule `emergency_auto_release=true ⇒ emergency_access_ttl_ms required` (already
  expressed in `config.schema.json`'s conditional). Add `"dicomweb"` as an accepted
  `pacs.backend_type` (schema already updated; M5 T5 is what actually implements the backend).
  Update `medmesh-config`'s `baseline_config()` test fixture
  (`tests/config_validation.rs`) to include a valid `sharing` object — it currently doesn't, so
  every case in that test is red until this lands (same "contract-before-code" gap as T1's).
  Extend `config_validation.vectors.json` with cases for: missing `sharing` (fails fast), and the
  `emergency_auto_release` cross-field rule (both directions).
- **Acceptance:** `cargo test -p medmesh-config` green, covering the new vectors.
- **Risk / notes:** `app/.env.example` also needs entries for any `sharing.*` field exposed as an
  env var — cross-check against M8 T3's env-var completeness check so it isn't missed twice.

### T4 — Close the gate
- **Precondition:** T1–T3.
- **Change:** nothing new — this task is the checkpoint. Confirm no other test was silently
  broken by the contract-first changes (search for other hand-rolled schema/vector loaders the
  same way `events_vocabulary.rs` and `config_validation.rs` were found).
- **Acceptance:** full `./verify.sh` green. Commit message names this as the FPID-bounded-refactor
  completion; M6 may start after this.
- **Risk / notes:** if fixing T1–T3 surfaces a *fourth* red test not anticipated here, fix it in
  this task rather than silently expanding T1–T3's scope after the fact.

## Out of scope for this plan
The accept-gate state machine itself (M6 T5), `PatientMerged` ledger validation (M7 T1),
DICOMweb backend (M5 T5), any admin API endpoint for accept/reject/merge/emergency (authored
per-endpoint in the milestone that implements the behavior it serves, per the handoff's
as-you-go discipline — not designed speculatively here). The Console / Console API (ADR-0022,
deferred indefinitely, not part of any milestone in this plan set).
