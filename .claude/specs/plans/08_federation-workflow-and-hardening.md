# 08 — Full federation workflow + operational readiness + hardening

Linked intent: all of `.claude/specs/` — this milestone proves the ★ critical flows in
`01_use_cases.md` end-to-end on real wiring and prepares for publication.
Linked contracts: every file in `.claude/contracts/`; `03_runtime.md` (compose, smoke)
Milestone order: ADR-0006 (M8 of 8). Combines the original ops-readiness + hardening milestones.

## Tasks

### T1 — End-to-end two-node federation (all ★ flows on real wiring)
- **Precondition:** M7 complete.
- **Change:** stand up the two-node topology (`node-a`, `node-b`) from `03_runtime.md` with real
  transport, real transfer, real (or containerized) Orthanc, and the `--dev` Substrate node.
  Wire the complete referral workflow: register → (request/grant, both orderings) → transfer →
  verify → complete → revoke → deletion-ack. Protocol v2: also wire push-with-accept-gate,
  identified pull with matching, chain fan-out, federated merge, and emergency/break-glass.
- **Acceptance:** one integration test per ★ flow — UC-1..UC-9 **and** UC-14..UC-18 (protocol v2:
  push accept-gate, pull with matching, chain fan-out, merge, emergency) — drives it end-to-end
  through real wiring; both nodes derive identical history. These are the tests the verify gate's
  integration step runs.
- **Risk / notes:** this is the seam-catcher milestone — unit-green was never "done". UC-16/17
  need a **three-node** topology (a consumer plus two custodians) to actually exercise fan-out
  and merge, not just the two-node pair — extend `03_runtime.md`'s dev topology for this task if
  the two-node pair can't express it.

### T2 — Operational readiness: health, metrics, audit, diagnostics
- **Precondition:** T1.
- **Change:** complete `medmesh-api` read endpoints (`/transfers`, `/audit`, `/organizations`,
  `/health` with real mode + peer/orthanc/ledger status) per `openapi/admin_api.yaml`; expose
  metrics on the separate bound port; implement the Health Monitor background service.
- **Acceptance:** OpenAPI-conformance test for every endpoint (auth required on mutating paths,
  200 shapes match schemas); `/health` reflects real dependency status when a dep is toggled.
- **Risk / notes:** audit endpoint must expose no PHI — assert on the response shape.

### T3 — Containerization + one-command up + smoke (03_runtime)
- **Precondition:** T1.
- **Change:** author `app/docker-compose.yml` (dev) and `app/docker-compose.prod.yml` (prod
  parity: TLS/proxy, no debug ports, env secrets) and `app/.env.example` with every variable from
  `03_runtime.md`. Add the boot smoke check to the verify gate. Every `sharing.*` config field
  (protocol v2, `config.schema.json`) needs a documented `.env.example` entry with a safe dummy
  value, same as every other required field. `medmesh-node`'s admin API stays plain-HTTP
  internally in both files (ADR-0038) — the TLS-terminating proxy itself is T3a, below.
- **Acceptance:** from a clean checkout, `docker compose -f app/docker-compose.yml up --build`
  brings both nodes up; `curl -fsS localhost:8080/health` returns 200/READY and node-a lists
  node-b as a peer. Prod compose builds and boots. Placeholder scan finds nothing.
- **Risk / notes:** build success ≠ running app — the gate boots the stack, not just builds it.
  The future Console + Console API get their own service(s) added to **both** compose files
  under the parity rule (CLAUDE.md §5c) **when they're built** (ADR-0022) — not a placeholder
  service now.

### T3a — Admin API TLS/mTLS reverse-proxy sidecar (ADR-0038)
- **Precondition:** T3.
- **Change:** add a reverse-proxy service (nginx/caddy/envoy) in front of each node's admin API
  in **both** compose files (§5c parity — not prod-only): in `docker-compose.yml`, the proxy
  terminates TLS with locally-generated self-signed dev certs; in `docker-compose.prod.yml`, it
  terminates TLS with real certs from the environment/secrets manager and additionally verifies
  client certificates (mTLS) before forwarding to the node's plain-HTTP loopback admin listener
  — the mTLS half is what lets the future Console (ADR-0022) authenticate to the admin API from
  a different server without the node itself holding TLS material. `medmesh-node` is unchanged
  by this task (per ADR-0038 it never terminates TLS); this is purely a new compose service +
  proxy config.
- **Acceptance:** `curl -fsS --cacert <dev-ca> https://localhost:<proxy-port>/health` succeeds
  through the dev proxy; a request without a client certificate to a mutating endpoint is
  rejected by the proxy in the prod compose config (asserted in the boot smoke check alongside
  T3's). Both compose files pass the §5c parity check (proxy service present in both, differing
  only in cert source + mTLS enforcement).
- **Risk / notes:** this task exists so `security.tls_enabled`'s fail-fast guard (ADR-0038,
  landed pre-M8) has a real termination point to point operators at — until this task ships, the
  documented answer for "how do I expose the admin API" is "you can't yet, only loopback."

### T4 — Security review + key lifecycle checks
- **Precondition:** T1.
- **Change:** verify the three-key model end-to-end (ADR-0011): node key ≠ org key ≠ TLS; peer
  transport is Noise (no TLS); admin API requires the operator token. Add tests for org key
  rotation and suspension propagation (from M7). Run `cargo audit`/`cargo deny` in the gate.
  **Rate-limit + audit identified requests** (`CONSOLE_design.md` §10.11): a repeated P2P
  identified pull (UC-15, carrying `patient_matching_payload.schema.json`) to the same org is the
  P2P analog of a confirmation attack — probing whether a given patient's demographics/national
  ID resolve to a local record without ever completing a real transfer. Rate-limit outbound
  identified requests per counterparty and audit every inbound one (accepted or not) in
  `audit_log`, so repeated-probe patterns are visible to an auditor even when no grant results.
- **Acceptance:** tests prove: a forged peer is rejected; an unauthenticated admin mutation is
  401; a suspended org cannot transact; a rotated org key is accepted only after its on-ledger
  event; an inbound identified request beyond the configured rate limit is rejected and every
  inbound identified request (accepted or rejected) has a corresponding `audit_log` row.
  `cargo audit` clean (or documented waivers).
- **Risk / notes:** these are the review's security-critical majors (M2, M6, M7, M8) made
  executable — required before any non-test deployment.

### T5 — Hardening: docs, performance baseline, final gate
- **Precondition:** T1–T4.
- **Change:** finalize README + `.env.example` (no template text), document public interfaces,
  capture a performance baseline (transfer throughput, memory ceiling), remove any placeholder
  implementations, and confirm all architectural invariants (`04_architecture.md` §6) hold.
- **Acceptance:** full `./verify.sh` green including integration + placeholder scan; the DoD
  checklist in `CLAUDE.md §5b` is satisfied for every ★ flow; no known critical defects.
- **Risk / notes:** "ready for public release" = the whole DoD, not just passing tests.

## Out of scope for this plan
FHIR/RIS, AI workflows, alternative PACS adapters, multi-region HA, decentralized governance,
web admin UI — all future work per `00_overview.md` non-goals.
