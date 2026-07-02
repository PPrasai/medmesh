---
name: "spec-first-feature"
description: "Start or continue build-lane implementation of a MedMesh milestone or feature. Turns a spec into a plan with acceptance checks, then implements test-first, smallest-correct-step, until the verify gate is green. Use when the user says to start/begin implementation, build the next milestone, or implement a feature. This is the entry point for writing app/ code."
---

The build lane (CLAUDE.md §5a). Follow it in order; if you are ever unsure which step you are
in, you are probably skipping one — stop and name it (§2).

## 0. Pick the target
- The build order is fixed by `decisions.md` ADR-0006. Implement the **lowest-numbered plan in
  `.claude/specs/plans/` whose Definition of Done is not yet met** — start at
  `01_foundation.md`. No milestone begins until the previous one's DoD (§5b) is green.
- For a genuinely new feature not covered by an existing plan, copy
  `.claude/templates/02_plan.template.md` to `.claude/specs/plans/<NN>_<slug>.md`, fill it in,
  and get human sign-off **before** writing code.

## 1. Load intent (read, don't skim)
Read the milestone plan plus the specs it links: `00_overview.md`, `01_use_cases.md`,
`04_architecture.md` (crate boundaries + the forbidden-dependency graph §3),
`05_protocol_and_ledger.md`, `07_security.md`, and the ADRs in `decisions.md` it cites.

## 2. Acceptance before code
Every task in the plan must name an acceptance check — an exact command that exits 0 or a
passing test/contract (§1.3). If a task has none, it is **not ready**: fix the plan/contract
first. Do not start a task you cannot prove.

## 3. Contracts first
Anything checkable lives in `.claude/contracts/`, not prose (§1.1). Confirm the milestone's
linked contracts (schemas, vectors, OpenAPI, DDL) exist and are wired into the gate. If a
contract is missing or ambiguous, **STOP and propose it** — never invent behavior and proceed
(§1.6). Changing a contract is a decision needing sign-off — use the `update-spec` skill.

## 4. Implement — smallest correct step, test-first
- Write the failing test from the acceptance check / contract vectors, then make it pass.
- All code under `app/` (the workspace). Respect the dependency direction in
  `04_architecture.md` §3 and the "things to never do" list in CLAUDE.md §4 (no
  unwrap/expect/panic on runtime paths; no PHI on the ledger/DB; no infra in the domain; no
  full study in memory — stream via spool/AsyncRead).
- Surgical changes only; don't implement future milestones (§1a).
- External service involved (Orthanc, Substrate, a peer)? Spike-probe its real shape first and
  save a real sample as a test vector before writing the adapter (CLAUDE.md §5; ledger is
  spike-first per ADR-0017).

## 5. Prove it — run the gate
Use the `verify-and-fix` skill: loop `./verify.sh` until it exits 0 (fmt → clippy → unit +
contract vectors → integration/smoke → placeholder scan). Unit-green is not done — each ★
critical flow in `01_use_cases.md` needs an integration/smoke test through real wiring (§3a).

## 6. Definition of Done (§5b) — the whole checklist, not a feeling
Gate green (named, not eyeballed) · every ★ flow proven end-to-end · derived values
(counts/statuses/access-state) pinned by state-transition tests · runs the documented way ·
README + `app/.env.example` current, no leftover `«…»` markers.

## 7. Commit immediately (§5)
One task = one commit; the message names the acceptance check that passed. A passing task
without a commit hasn't shipped. Then move to the next task, and when the milestone's DoD is
met, the next milestone.
