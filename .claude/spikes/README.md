# spikes/ — throwaway exploration code

This is where spike-lane code lives (CLAUDE.md §5a): quick, scrappy scripts to answer
"will this even work" or probe an unfamiliar API/library's real shape before committing to
a contract.

**Rules:**
- Nothing in here is ever merged as-is, and nothing in here is ever part of `app/`.
- Everything except this README is gitignored — spike code is disposable by design.
- Before deleting a spike, record what you *learned* as a dated entry in
  `.claude/specs/decisions.md`. The code is throwaway; the knowledge is not.
- If a spike proves an idea worth keeping, rebuild it properly through the build lane
  (contracts → plan with acceptance → test-first → verify), informed by the recorded
  finding — don't promote the spike script itself.

This directory is empty (other than this README) in a fresh copy of the template — that's
expected.
