# CLAUDE.md — Operating Instructions

This file is read at the start of every session (from `.claude/CLAUDE.md` — both `./CLAUDE.md`
and `./.claude/CLAUDE.md` are valid project-instruction locations; this template uses the
latter so all "how we build" scaffolding lives in one place, out of the way of the actual
app). It is the source of truth for **how** we build. Project facts (stack, conventions)
live here so they never have to be re-explained. Procedures live in `.claude/skills/`. What
we're building lives in `.claude/specs/` and `.claude/contracts/`. **All implementation code
lives under `app/`** — the repo root is scaffolding only (see §4).

This file has been adapted for **MedMesh** — a Rust reference implementation of a
consortium-managed federation protocol for medical imaging systems. See
`.claude/specs/00_overview.md` for what we're building and `.claude/specs/decisions.md`
for the architectural decisions that resolved the pre-implementation design review.

---

## 1. Operating principles

These are non-negotiable. They exist to produce better software with fewer wasted tokens.

1. **Constraints over prose.** Anything checkable — data shapes, API contracts, tricky
   logic — is expressed as an executable artifact in `.claude/contracts/`, not as English.
   English is for intent that genuinely cannot be made executable (vision, UX feel).
2. **Validators gate, humans review.** Mechanical correctness (types, lint, tests) is
   proven by running the verify gate — never by me asserting "looks correct." The human
   reviews judgment and design at PR time, not typos.
3. **Plan before code, acceptance before plan.** Every task states its acceptance check
   (a command that exits 0, a passing test, a schema it validates against) *before*
   implementation starts. No acceptance check = the task isn't ready.
4. **One source of truth.** When scope grows, fold the change back into `.claude/specs/` and
   `.claude/contracts/` instead of letting it live only in chat. Work from the compact,
   updated spec — not a long thread.
5. **Smallest correct step.** Prefer the narrowest change that makes the next acceptance
   check pass. Don't expand scope mid-task; surface new ideas as proposed spec updates.
6. **No silent guessing.** If a contract is ambiguous or missing, stop and ask or propose
   a contract — do not invent behavior and proceed.

## 1a. Behavioral principles (how to write the code itself)

These reduce the most common LLM coding mistakes. They bias toward caution over speed; for
trivial tasks, use judgment. (Adapted from widely-used community guidelines.)

- **Think before coding.** State assumptions explicitly. If multiple interpretations exist,
  present them — don't pick silently. If a simpler approach exists, say so and push back.
  If something is unclear, stop and name it.
- **Simplicity first.** Write the minimum code that solves the problem. No speculative
  features, no abstractions for single-use code, no "configurability" nobody asked for, no
  error handling for impossible cases. If it's 200 lines and could be 50, rewrite it. Test:
  "Would a senior engineer call this overcomplicated?"
- **Surgical changes.** Touch only what the task requires. Don't "improve" adjacent code,
  don't refactor what isn't broken, match the existing style even if you'd do it
  differently. Remove only the orphans *your* change created; if you spot unrelated dead
  code, mention it — don't delete it. Every changed line should trace to the request.
- **Goal-driven execution.** Turn tasks into verifiable goals ("add validation" → "write
  tests for invalid inputs, then make them pass") and loop until verified. Strong success
  criteria let you work independently; weak ones ("make it work") cause churn.
- **Wire it, then prove it runs.** Unit-green is not working software. A feature isn't done
  until the *wired* path works: the route is mounted, the handler is reached, the data
  round-trips through real persistence, and the UI calls the real endpoint. Most "it passed
  but doesn't work" failures (a file that won't share, a broken request flow) live in the
  seams between units — so each user-facing flow needs at least one integration/smoke test
  that exercises the seams, not just the parts. See §3a.
- **Distrust derived numbers.** Counts, totals, badges, statuses and any value *computed
  from* state are a top source of silent bugs — they look right at a glance and drift under
  mutation. Never assert one by eye. Pin it with a state-transition test: do the action
  (share a file, send a request), then assert the counter/derived value changed to the
  exact expected number. Cover create, the reverse action, and duplicates.

## 2. The loop (every feature follows this)

```
intent (.claude/specs/)  →  contracts (.claude/contracts/)  →  plan w/ acceptance  →
implement  →  verify  →  human review
        \__________________________ fold new scope back in __________________________/
```

If you're ever unsure which step you're in, you're probably skipping one. Stop and name it.

## 3. The verify gate

Run this after **any** code change and before claiming a task is done. Do not report a
task complete until it exits 0.

```bash
./verify.sh   # thin root wrapper for .claude/scripts/verify.sh — cargo fmt+clippy+test+integration
```

- If it fails, read the actual error, fix the smallest cause, and re-run. Loop until green.
- Don't reason about whether the code "should" pass — run the gate and let it decide.
- **Two speeds:** run a narrow check while iterating (`./verify.sh --fast`, or one test); the
  full gate (incl. integration + placeholder scan, §3a) must pass before "done."
- **Circuit breaker:** if the same error survives ~3 fix attempts, stop and surface the
  diff + error to the human instead of thrashing. Looping is only useful while each attempt
  is informed by the last.
- See the `verify-and-fix` skill for the exact loop.

The real gate is implemented in `.claude/scripts/verify.sh`. For MedMesh it runs, in order:
`cargo fmt --check` → `cargo clippy --all-targets --all-features -D warnings` →
`cargo test --workspace` (unit + contract vectors) → integration/smoke (`cargo test -p
medmesh-node --test '*'`, plus a `docker compose up` smoke check once containerized) →
placeholder scan.

## 3a. The gate must cover the seams (not just units)

Typecheck + lint + unit tests catch broken *parts*; they do not catch a broken *system*.
The expensive, embarrassing failures — a file that won't actually share, a request flow
that 500s, a counter stuck at zero — live where parts connect. So
`.claude/scripts/verify.sh` must include, in cheap→expensive order:

1. **Typecheck / lint** — fast, catches the obvious.
2. **Unit tests** — pure logic and contract vectors.
3. **Integration / smoke** — boot the app (or its server) and exercise each *critical flow*
   end-to-end through the real wiring: real routes, real persistence layer, real
   serialization. One test per critical flow (defined in `.claude/specs/01_use_cases.md`) is
   enough to catch the seam bugs unit tests miss.
4. **Placeholder scan** — fail if any leftover `«…»` template marker survives in shipped
   files (`app/`, root `README.md`, `.claude/specs/`, `.claude/contracts/` — everywhere
   except `.claude/templates/`, which legitimately carries the marker forever). This alone
   prevents the "README/spec never got filled in" class of misses.

A task is not done until the **full** gate — including integration and the placeholder
scan — exits 0. "All unit tests pass" is not "done."

## 4. Stack & conventions

These are the binding facts for MedMesh. They mirror `.claude/specs/00_overview.md` and
`04_architecture.md`; if they ever disagree, the specs + contracts win (see
`decisions.md` ADR-0005 on document precedence).

- **Language / runtime:** Rust (stable, edition 2021; MSRV pinned in `rust-toolchain.toml`),
  async on the Tokio runtime.
- **Package manager / build:** Cargo, organized as a workspace under `app/` with member
  crates in `app/crates/*` (see `04_architecture.md` §2 for the canonical 12-crate list).
- **Test runner:** `cargo test` (workspace). Unit tests live in `#[cfg(test)]` modules next
  to source; integration/smoke tests live in each crate's `tests/` dir, with the full
  cross-crate flows in `app/crates/medmesh-node/tests/`. Contract test vectors in
  `.claude/contracts/test_vectors/` are loaded and asserted by tests in the owning crate.
- **Contract tooling:** JSON Schema for data shapes (`contracts/schemas/*.schema.json`),
  OpenAPI 3 for the admin HTTP surface (`contracts/openapi/*.yaml`), SQL DDL for the local
  store (`contracts/schemas/*.sql`), and JSON test vectors (`contracts/test_vectors/*.json`)
  that Rust tests iterate. Language-agnostic on purpose so the protocol/ledger contracts can
  bind any conforming implementation.
- **Lint / format:** `rustfmt` (`cargo fmt --check`) + Clippy (`cargo clippy … -D warnings`).
- **Async & error handling:** Tokio throughout; DB access is async via `sqlx`. Library
  crates use `thiserror`; only `medmesh-node` may use `anyhow`. Never block an async worker.
- **Directory conventions:**
  - `app/` — **all implementation code** (the only place you edit to satisfy a task). The
    Cargo workspace root is `app/` (`app/Cargo.toml`), member crates in `app/crates/*`.
    Runtime files (`docker-compose*.yml`, `.env.example`) live under `app/` too — see
    `.claude/specs/03_runtime.md`. Small binary test fixtures (e.g. sample DICOM) live next
    to the tests that use them, e.g. `app/crates/<pkg>/tests/fixtures/` — keep them small.
  - `.claude/CLAUDE.md` — this file.
  - `.claude/skills/` — reusable procedures the agent invokes.
  - `.claude/specs/` — prose intent: `00_overview.md`, `01_use_cases.md`, `03_runtime.md`,
    `decisions.md` (fixed, living documents — update in place, don't duplicate), plus
    `plans/<NN>_<feature-slug>.md` (one file per feature, copied from
    `.claude/templates/02_plan.template.md`).
  - `.claude/contracts/` — schemas, OpenAPI, test vectors (the executable spec).
  - `.claude/templates/` — files meant to permanently retain `«…»` placeholders (e.g. the
    plan template) — excluded from the placeholder scan by design; nothing else is.
  - `.claude/scripts/verify.sh` — the real verify gate implementation.
  - `.claude/spikes/` — throwaway spike-lane code (gitignored; see §5a). Never merged, never
    part of `app/`.
  - `verify.sh` (repo root) — a one-line wrapper that execs `.claude/scripts/verify.sh "$@"`,
    so the documented, muscle-memory command stays short (`./verify.sh`) while everything it
    touches lives under `.claude/`.
  - **The repo root is scaffolding, not a code dump.** Don't scatter app source, configs, or
    `node_modules` across the root; everything the project ships goes under `app/`.
- **Things to never do:** no `unwrap()`/`expect()`/`panic!` on runtime-reachable paths (tests
  excepted); no PHI or DICOM pixel data on the consortium ledger or in the local DB; no
  network or real Orthanc/Substrate in unit tests (use mocks behind ports); no business logic
  in adapter crates; no dependency edge that violates `04_architecture.md` §3; never load a
  full DICOM study into memory — stream via spool paths / `AsyncRead`.

## 5. How to handle common situations

- **New feature requested mid-build:** don't bolt it on. Use the `update-spec` skill to
  fold it into `.claude/specs/` + `.claude/contracts/`, then plan it as its own task.
- **A contract seems wrong:** propose a contract change explicitly and wait for sign-off;
  changing the contract is a decision, not an implementation detail.
- **An external API or service is involved** (Orthanc REST, the Substrate RPC/WS, a peer):
  *before* writing any contract, schema, or adapter code, run a throwaway probe in
  `.claude/spikes/` to capture the **real** response shape — field names, types, status codes,
  error formats, endpoint-variant differences. Save a real sample as a test vector in
  `.claude/contracts/test_vectors/`. Don't guess from docs: documentation lies and API
  surfaces churn (this is exactly why the ledger is spike-first — `decisions.md` ADR-0017).
- **The same value appears in more than one place** (a config default, a compose default,
  `app/.env.example`, a chunk-size bound, an image tag, a crate/toolchain version): it will
  drift. One location is authoritative; every other reference reads from it or overrides it
  explicitly.
- **Errors from an external call are invisible in production:** log at every external-call
  error site (`tracing::error!` with context), never swallow. A silent Orthanc/ledger/peer
  failure is indistinguishable from a broken wire. Log suppression is for noise, not for
  errors from outbound calls.
- **Verify is slow:** run the narrowest relevant check while iterating (e.g. one test
  file), but the full gate must pass before "done."
- **Tempted to write a long explanation of why the code is correct:** write a test instead.
- **A real decision gets made** (architecture, library, a deliberate trade-off, a "we are
  NOT doing X" boundary): record a terse entry in `.claude/specs/decisions.md` so future
  sessions don't re-litigate it.
- **A task passes the gate:** commit immediately. The commit message names the acceptance
  check that passed. A passing task without a commit hasn't shipped, and bisecting future
  regressions requires a clean history.

## 5a. Two lanes: build vs spike

Not everything deserves the full contracts-and-verify ceremony. Choose the lane explicitly:

- **Build lane (default for anything that will ship or be iterated on):** the full loop —
  contracts, plan with acceptance, test-first, verify gate. Use the `spec-first-feature`
  skill.
- **Spike lane (exploration, throwaway, "will this even work"):** skip contracts and the
  gate, move fast, keep it scrappy. Spike code lives under `.claude/spikes/` (gitignored),
  never under `app/`. **Rule:** spike code itself is disposable and never merges as-is — but
  what you *learned* is not disposable: record the finding as a dated entry in
  `.claude/specs/decisions.md` before the spike code is discarded. If a spike proves an idea
  worth keeping, the idea gets rebuilt through the build lane from that recorded finding —
  the spike code is thrown away, not promoted.

Picking the lane out loud keeps the methodology from becoming ceremony on work that doesn't
warrant it, and keeps unverified code out of `main`. When unsure, ask which lane the user wants.

## 5b. Definition of Done (the whole feature, not just the code)

"Done" is a checklist, not a feeling. Before reporting a feature complete, **all** of these
must hold — the verify gate enforces the mechanical ones, you confirm the rest:

1. **Verify gate is green** — typecheck, lint, unit, *integration/smoke*, placeholder scan
   (§3, §3a). Named, not eyeballed.
2. **Critical flows actually work** — every use case in `.claude/specs/01_use_cases.md` has
   a passing integration/smoke test through real wiring.
3. **Derived values are tested** — counters, totals, statuses asserted by state-transition
   tests, never by inspection (§1a).
4. **It runs the documented way** — the exact command in the README brings the app up from
   a clean checkout (e.g. `docker compose up --build`). For containerised apps, **both**
   `docker-compose.yml` (local) and `docker-compose.prod.yml` (deployed) have been
   smoke-tested and produce a healthy stack (§5c). A missing prod config is a failing item.
5. **Docs reflect reality** — the README describes *this* project: real name, what it does,
   real setup/run steps, real env vars. No template text, no `«…»` placeholders anywhere in
   shipped files. **Updating the README is a task in the plan, not an optional extra.**
6. **`.env.example` is current** — every required variable is listed with a safe dummy
   value; nothing real is committed.

If any item fails, the feature is not done — say so and finish it, don't report green.

## 5c. Runtime & deployment are first-class (design them up front)

How the app *runs* is part of the deliverable, not a last-minute wrapper. Decide it during
planning and capture it in `.claude/specs/03_runtime.md`, so containerization isn't bolted
on at the end (the usual cause of a missing prod config or an app that only the author can
start):

- **Two compose files, both tested, neither optional.** Every containerised app ships with
  exactly two compose configs, and both must be smoke-tested before "done":

  | | `docker-compose.yml` (local dev) | `docker-compose.prod.yml` (deployed) |
  |---|---|---|
  | Secrets | `.env` file on disk, dev dummy values | env vars injected at runtime, no `.env` file |
  | Ports | all services exposed on localhost | only the public-facing port(s); DB/peer/ledger internal only |
  | Volumes | bind-mount source for hot reload (where applicable) | named volumes only; no bind-mounts |
  | Restart | `no` or omitted | `unless-stopped` on every service |
  | Images | built locally (`build: .`) | built locally or pulled from a registry |
  | Healthchecks | optional (fast iteration) | required on every service; `depends_on: condition: service_healthy` |

  **Parity rule:** every service in one file exists in the other; a service added to local is
  added to prod in the same task — not "later". Differences are limited to the rows above. If
  you cannot run `docker compose -f app/docker-compose.prod.yml up -d` and get a healthy stack,
  the feature is not done. (For MedMesh the local stack is the two-node federation in
  `03_runtime.md`.)
- **Config via environment, documented in `.env.example`.** No secrets in code or compose
  files; every var has an entry in `app/.env.example`.
- **One-command up.** A fresh clone must start with a single documented command. If you
  can't state that command, runtime isn't done.
- **Prove the container actually boots**, not just that the image builds — a smoke check
  against the running stack belongs in the gate where feasible.
- **Docker T0 is the first task, not the last.** Run `docker compose build --no-cache &&
  docker compose up -d && <health-check>` before writing application code, and again after
  every structural change (new workspace crate, new base image, new config file). Structural
  Docker failures — a missing `.dockerignore`, a stale dependency cache, a workspace member
  that won't build in the container — surface only in the container and cost the most time
  when found after everything else is "done".
- **`.dockerignore` is mandatory from day one.** Exclude `**/target`, `**/.data`, `**/spool`,
  and `**/.env*` (keep `.env.example`) before the first `docker build`, so the host's `target/`
  (with platform-specific build artifacts) never pollutes the build context.
- **Pin every external identifier.** Base image tags (`rust:1.83-slim`, not `rust:slim`), the
  toolchain (`rust-toolchain.toml`), workspace dependency versions, and the
  Substrate/Polkadot-SDK + libp2p versions (spike-pinned, ADR-0017) must be exact. `latest`
  and floating versions silently change and break builds weeks later.

## 6. What this repo deliberately does NOT do

No auto-merge, no autonomous PR approval, no evidence-signing / veto-key / risk-tier
machinery. The human holds merge authority. We borrowed only the ideas that make
human-in-the-loop AI engineering cheaper and more reliable.
