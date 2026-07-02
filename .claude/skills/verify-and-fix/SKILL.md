---
name: "verify-and-fix"
description: "Run the MedMesh verify gate and fix failures in a tight, informed loop. Use after any code change and before claiming a task is done. Handles fmt, clippy, unit+contract-vector, integration/smoke, and placeholder-scan failures."
---

The gate is the deterministic done/not-done signal (CLAUDE.md §3). Never assert "looks
correct" — run it and let it decide.

## The loop
1. Run `./verify.sh` from the repo root. (While iterating, `./verify.sh --fast` runs
   fmt+clippy+unit only; the **full** gate must pass before "done".)
2. Exit 0 → done. Otherwise:
   - Read the **actual** top-most error, not a guess.
   - Fix the **smallest** cause.
   - Re-run. Loop.

## Fix in cheap→expensive order (the gate's own order)
1. **fmt** — `cargo fmt --all` and re-run.
2. **clippy** — warnings are errors (`-D warnings`). Fix the lint; don't `#[allow]` it away
   unless justified.
3. **unit + contract vectors** — a failing vector test means the code disagrees with the
   contract. The contract wins (ADR-0005): fix the code, not the vector. If the contract is
   genuinely wrong, stop and use `update-spec` to change it with sign-off — never silently
   edit a vector to make a test pass.
4. **integration / smoke** — the seam-catchers. A ★ flow that unit-passes but fails here means
   the wiring is broken (a route not mounted, persistence not round-tripping, a stuck derived
   counter). Fix the seam.
5. **placeholder scan** — a leftover `«…»` marker survives in a shipped file (`app/`,
   `README.md`, `.claude/specs`, `.claude/contracts`). Replace it with real content.

## Circuit breaker
If the same error survives ~3 informed attempts, **stop and surface the diff + error to the
human** instead of thrashing. Looping only helps while each attempt is informed by the last.

## Done
Do not report a task complete until the full gate exits 0 (§3a). "All unit tests pass" is not
"done".
