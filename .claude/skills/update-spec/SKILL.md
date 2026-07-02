---
name: "update-spec"
description: "Fold a new or changed requirement into the specs and contracts before implementing it. Use when scope grows mid-build, a contract needs to change, or a real design decision is made. Keeps the source of truth in .claude/ instead of a chat thread."
---

New scope does not get bolted onto the current task (CLAUDE.md §5, §1.4). Update the source of
truth first, then plan it.

## Where it belongs
- **Behavior** (a protocol/ledger rule, a validation, a lifecycle change) → prose in
  `05_protocol_and_ledger.md` **and** an executable contract in `.claude/contracts/`
  (schema / test vector / OpenAPI / DDL). The contract is the authoritative form.
- **Code structure** (a crate, a dependency edge, a port) → `04_architecture.md` §2/§3.
- **Intent / goals / non-goals** → `00_overview.md`.
- **A user-facing flow** → `01_use_cases.md` (mark it ★ and require an integration test if it
  is critical).
- **Security / trust / keys / compliance** → `07_security.md`.

## Steps
1. **Record the decision.** If this is a choice between real alternatives, a trade-off, or a
   "we are NOT doing X" boundary, add a terse ADR to `decisions.md` (newest first; use the
   template at the bottom). This stops future sessions re-litigating it.
2. **Make checkable things executable.** Add or adjust the JSON Schema / vectors / OpenAPI /
   DDL in `.claude/contracts/`, including the negative and edge cases, and wire them into the
   verify gate (a test loads them) — otherwise it's just prose. Contracts sit at the top of
   the precedence order (ADR-0005): update them first, then the prose.
3. **Keep specs lean and current.** Edit in place; prune what's no longer true. Git holds the
   history — don't append changelog prose to living specs.
4. **Plan it as its own task.** Use `spec-first-feature`: a genuinely new feature gets the next
   plan file in `specs/plans/`; scope growth within an in-flight feature folds into that
   feature's existing plan file.

## Guardrail
Changing a contract is a **decision**, not an implementation detail — propose it explicitly and
wait for human sign-off before implementing against it (§5, §1.6).
