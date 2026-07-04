# MedMesh Console — design working notes

> **Status:** design notes for the **deferred** per-org Console (SPA) + Console API (TS/Node BFF)
> track (ADR-0022). Not a build spec; not to be implemented during node milestones M5–M9. This
> file accumulates the Console design discussion so decisions aren't lost (the "recorded" half of
> ADR-0022). When the Console track starts, this becomes the seed for its specs/contracts.

---

## 1. Locked decisions

- **Roles are additive** (§8): Clinician, Operator, Auditor. A person may hold several; the UI gates
  **controls**, not whole pages — a combined-role user sees the union. Governance is a separate
  future app, not the Console (ADR-0031).
- **"Clinician proposes / operator commits"** is the core workflow. A clinician's proposal becomes a
  task in an operator's queue; the operator sees who proposed it, the reason, and commits or rejects.
  This hand-off (not two isolated features) is the Console's reason to exist over curl.
- **User administration is foundational** (Operator-owned, incl. first-admin bootstrap) — you can't
  log anyone in without it, so it ships with everything else (no MVP carve-out; full build).
- **No in-app emergency-policy toggle.** `sharing.emergency_auto_release` is immutable runtime config
  (ADR-0013, restart-to-change). The Console **displays** its state; it never changes it.
- **Operator owns the emergency post-hoc review** (OP-8); Auditor gets visibility (AU-3).
- **Notifications are poll-first** (§8); SSE deferred. Trust direction stays one-way: the node is a
  pure server to the Console API; the node never initiates a connection toward the Console.

## 2. Data-model facts that shape the UI

- **No standalone "patient registered" event.** The on-ledger event set is closed
  (`StudyRegistered, TransferRequested, AccessGranted, TransferCompleted, AccessRevoked,
  DeletionAcknowledged, PatientMerged`). A patient's FPID reaches the ledger **only** as the
  `federation_patient_id` field inside `StudyRegistered` (ADR-0023/0034).
- **`StudyRegistered` is proactive, at registration time** (UC-1), and gates any later request/grant
  (ADR-0002) — it is **not** triggered by a request.
- **The ledger is not searchable by patient identity.** You can pivot FPID → custodians (chain
  discovery, ADR-0026), but never name/DOB/national-ID → FPID on the ledger — that would put PHI on
  the shared ledger (forbidden, ADR-0024). Identity → FPID resolution is always **peer-to-peer** at a
  specific custodian.
- Consequence for the UI: there is **no global "search all orgs by patient name" screen** — it cannot
  exist without breaking the PHI firewall. Federation search is FPID-first (for a patient you can
  already resolve to an FPID) or a targeted P2P identified request to a known counterparty.

## 3. Transport / trust model (see also topology diagram + ADR-0037)

- Console API is a BFF: it talks to (a) the **node admin API** for federation actions/monitoring
  (opaque, no PHI) and (b) the **PACS via DICOMweb** for worklist/PHI. The browser holds neither
  credential.
- All three services live inside **one org's trust boundary**, potentially on different servers →
  private encrypted **overlay (WireGuard) + mutual TLS on every leg**; only the Console API's HTTPS
  entrypoint is user-facing. TLS/mTLS terminates at an edge reverse proxy, not in the node (ADR-0037).
- The Console/Console API sit **inside the PHI trust boundary** (unlike the ledger): they handle
  demographics (match confirmation) and merge evidence. This is a distinct data classification from
  everything the node puts on the ledger.

## 4. Known limitations (accepted boundaries)

- **L1 — No priors without a lead.** If the receiving org has neither a patient-provided pointer
  ("my priors are at org A") nor a national/regional identifier it can send P2P, it will **not**
  discover or receive priors. MedMesh deliberately has **no shared record-locator / MPI directory**
  (that would be a PHI-searchable index, forbidden by ADR-0024), so there is nothing to consult to
  find unknown custodians. This is stricter than real-world HIEs (IHE XCPD / TEFCA use record-locator
  services); the privacy gain is paid for with best-effort, not guaranteed, discovery.
- **L2 — No matching for an unidentified, non-communicative patient.** With no identifier and no
  patient input, there is no safe automated match (guessing risks returning the wrong patient's
  imaging). Falls back to human process (John/Jane Doe records, reconcile later) — out of scope.
- **L3 — Discovery completeness depends on proactive registration.** Chain discovery only finds
  studies a custodian has actually registered on the ledger. Unregistered studies are invisible even
  to a holder of the correct FPID. The Console should surface a study's registered/shareable state so
  this is visible, not silent.

## 5. Emergency discovery seed (open — needs an ADR)

The emergency/break-glass path where the receiving org holds **only a national ID** (no FPID, no prior
relationship) is **national-ID-seeded**, which ADR-0026 (FPID-seeded fan-out) does not cover. Proposed
behavior to record: an emergency pull may be seeded by a national ID sent **P2P to a bounded,
operator-selected set of custodians** (never the ledger, never the full consortium); each recipient
resolves it against its **local** `patients` table and auto-releases only if opted in
(`emergency_auto_release`), else queues URGENT. Same non-transitive, partial-fulfillment semantics as
ADR-0026. Affects Console pages CL-5 (initiate) and OP-7 (URGENT queue). *Draft ADR pending.*

**Rejected alternative — hashed / "self-encrypted" national ID on the ledger.** Proposal: store
`H(national_id)` (equivalently, the ID symmetric-encrypted under itself) on the ledger so any holder
of the ID can recompute the token and discover custodians, without plaintext on-ledger. **Rejected —
false privacy.** It is an unsalted deterministic hash of a *low-entropy, non-secret* identifier on a
*globally replicated* ledger, which enables (1) **offline brute force**: any member precomputes `H(x)`
over the small/structured national-ID space and reverses every token to plaintext (≈10⁹ for a 9-digit
ID, seconds on a GPU); and (2) a **single-guess confirmation oracle**: anyone who knows/suspects a
person's ID computes one hash and learns that person is federated *and which orgs hold their records*.
Salting or a slow KDF would stop the brute force but breaks cross-org recomputability (the feature) and
doesn't stop the single-guess attack. This is exactly why ADR-0023 uses a *random* FPID (not a function
of identity) and ADR-0024 keeps identity strictly P2P. If a global national-ID→custodians lookup ever
becomes a hard requirement, the sound primitive is an **Oblivious PRF / blind index** with a *secret*
key held by a trusted/MPC party (defeats offline brute force; needs rate-limiting for the confirmation
attack) — a separate subsystem with its own trust anchor and ADR, never a plaintext-derived hash on the
shared ledger.

---

## 6. Role × use-case matrix (reference)

Tags: **propose** (clinician), **commit** (operator), **read** (any/auditor), **admin**.

### Shared (all authenticated)
- SH-1 Log in / session · SH-2 Log out · SH-3 View node health + operating mode (UC-9) ·
  SH-4 View trusted orgs (read-only, UC-11) · SH-5 View own roles/permissions.

### Clinician (propose / confirm; never commits ledger state)
- CL-1 Browse local PACS worklist (DICOMweb, PHI) · CL-2 Federation search by FPID / follow-the-chain
  (UC-16) · CL-3 Propose a pull + reason-for-access (UC-2/15) · CL-4 Supply matching data with a pull
  (PHI, UC-15) · CL-5 Initiate emergency pull + justification (UC-18) · CL-6 Track own request status ·
  CL-7 Confirm received study in local PACS (PHI) · CL-8 Flag suspected duplicate patient → propose
  merge (UC-17) · CL-9 Confirm/deny an inbound patient-match routed to them (UC-15).

### Operator (commits federation state)
- **Custodian:** OP-1 Register study / mint FPID (UC-1) · OP-2 Grant access, push or commit a proposal
  (UC-3) · OP-3 Match inbound pull to local patient, or route to clinician (UC-15) · OP-4 Review
  reason-for-access before granting (UC-2/15) · OP-5 Revoke a grant (UC-4) · OP-6 Consent withdrawal:
  revoke all grants for an FPID (UC-19) · OP-7 Handle URGENT queued emergency request (UC-18) ·
  OP-8 Record emergency post-hoc review (UC-18) · OP-9 Initiate merge (RequestMerge, UC-17) ·
  OP-10 Respond to inbound merge (Accept/Reject, dual-sign, UC-17).
- **Consumer:** OP-11 Accept/reject pending inbound push (accept-gate, UC-14) · OP-12 Commit a proposed
  pull → RequestTransfer (UC-2) · OP-13 Fan out chain-discovery pulls; per-org partial fulfillment
  (UC-16) · OP-14 Monitor inbound transfers + integrity; abort/retry (UC-2/6).
- **System:** OP-15 Monitor mode / pending_operations / LOCAL_ONLY drain (UC-9) · OP-16 Monitor ledger
  sync + transfer history (UC-8/10) · OP-17 Administer Console users + roles (incl. first-admin).

### Auditor (read-only oversight)
- AU-1 Browse audit log (attributed by acting user, UC-10) · AU-2 Access lifecycle per study/patient/org
  (UC-4/10) · AU-3 Review emergency releases + post-hoc status (UC-18) · AU-4 Reconcile ledger-derived
  vs local state (UC-8) · AU-5 View reason-for-access records (PHI, UC-15/19) · AU-6 Export
  audit/compliance reports · AU-7 Inspect PHI firewall (opaque-on-ledger vs local).

---

## 7. Page inventory & interactions

Legend — **Role**: who the page is primary for (controls are gated per §1, additive). **Data**:
`admin` = existing node admin API; `admin+` = new node admin endpoint (authored as-you-go, M6/M7);
`dicomweb` = PACS QIDO/WADO/STOW; `console` = Console-API-native (session/users). **PHI**: page
handles patient-identifying data. **★badge**: a derived count that MUST be pinned by a
state-transition test (CLAUDE.md §1a) before it's trusted.

Top-level nav pages are numbered; `↳` marks a drill-down/detail context reached from a parent.

### Area A — Access & shell

**1. Login / session** · Role: all · Data: `console` · PHI: no
- Interactions: sign in (username + password → session); first-admin **bootstrap** flow when no
  users exist (create the first Operator); sign out; session-expiry redirect. MFA is a deferred
  slot behind this page — does not change the page.
- States: unauthenticated, bootstrap-required (no users yet), authenticating, error (bad creds /
  locked), expired-session.

**App shell** (frame, not a page — see components): role-gated nav, global **notification bell**
aggregating all queues, persistent **LOCAL_ONLY banner** when the node is degraded, acting-user menu.

**2. Dashboard** · Role: all (widgets gated) · Data: `admin`, `admin+` · PHI: no
- Interactions: at-a-glance node **operating mode** (READY / LOCAL_ONLY) + `pending_operations`
  depth; **action queues** as cards, each linking to its page — pending inbound pushes ★, URGENT
  emergencies ★, inbound requests awaiting match/grant ★, pending merges ★, post-hoc reviews due ★,
  match-confirmations routed to me (clinician) ★. Auditor sees an oversight summary instead of
  action queues.
- States: healthy, LOCAL_ONLY (banner + "queued, will drain on reconnect"), reconciling-after-restart.

### Area B — Clinical & discovery (clinician-primary, PHI)

**3. Worklist** · Role: Clinician (Operator read) · Data: `dicomweb` · PHI: **yes**
- Interactions: browse/search **local PACS** worklist (QIDO metadata only — patient, study desc,
  modality, date); open a study's metadata; **hand off to the existing PACS viewer** (link, no
  in-Console pixel rendering); see arrived priors (managed studies now local, CL-7); entry point to
  "propose a pull" and "search the federation" for the selected patient.
- States: loading, empty, PACS-unreachable (degraded, retry).

**4. Federation search** · Role: Clinician · Data: `admin+` · PHI: no (FPID-only)
- Interactions: for a patient the org can already resolve to an **FPID** (from Worklist / local
  `patients`), query the ledger for **other custodians** of that FPID (chain discovery, UC-16);
  results = per-custodian rows (org, study count, registered state). **No global name search** (L1/§2).
  Actions: select custodians → **propose pull** (→ Outbound requests); flag a suspected duplicate →
  **propose merge** (→ Merge).
- States: no FPID resolvable (guidance: needs a local match or a P2P identified request first),
  no other custodians found, partial (some orgs unreachable).

**↳ Patient detail** · Role: Clinician + Operator · Data: `admin+`, `dicomweb` · PHI: **yes**
- One FPID as the organizing context: local studies under it, federated custodians, **active grants
  in/out**, alias/merge status (`patient_aliases`). Actions: **consent withdrawal** — "revoke all
  active grants for this FPID" (Operator commit, OP-6/UC-19, with `active_grant_count` ★ → 0
  assertion); initiate merge (Operator); propose pull to a custodian (Clinician).

### Area C — Sharing, custodian side (operator-primary)

**5. Studies** · Role: Operator · Data: `admin`, `admin+` · PHI: partial (local metadata)
- Interactions: list local **registered** studies (metadata, no PHI on-ledger); **register** a study
  (manual, or view PACS-discovered auto-registrations) → mints FPID + `StudyRegistered` (OP-1/UC-1);
  filter by registered/**shareable** state (L3 visibility); drill to Study detail.
- States: loading, empty, registering (optimistic → confirmed on-ledger), local-only (queued).

**↳ Study detail** · Role: Operator · Data: `admin`, `admin+` · PHI: partial
- Per-study: FPID, `federation_study_id`, registration/on-ledger state, **grants** on this study
  (grant-first push here, OP-2/UC-3), transfer history, integrity results. Actions: grant to a
  consumer org (commit, with confirm dialog); jump to revoke.

**6. Inbound requests** · Role: Operator (route to Clinician) · Data: `admin+` · PHI: **yes**
- Interactions: pull requests **from other orgs** needing action. Per request: counterparty org,
  **reason-for-access** (OP-4), **patient match** panel — deterministic when a national ID is present,
  else side-by-side demographics compare (P2P payload vs local `patients`) for operator confirm, or
  **route to a clinician** (CL-9) for clinical judgment. Actions: match → **grant** (commit, UC-15);
  deny; route-to-clinician; (emergency-flagged requests deep-link to the Emergency page).
- Derived: inbound-request queue count ★. States: pending, matched, granted, denied, routed.

**7. Grants & access** · Role: Operator (Auditor read) · Data: `admin`, `admin+` · PHI: partial
- Interactions: all **active grants** this org issued (custodian) — study, consumer org, state
  (ACTIVE / REVOKED / **DELETED** once ack received, UC-4 closure), emergency flag, expiry if set.
  Actions: **revoke** a grant (commit, confirm dialog, UC-4); **consent withdrawal** shortcut
  (revoke-all-for-FPID, OP-6). Shows the returned `DeletionAcknowledged` as the closing state.
- Derived: `active_grant_count` per FPID ★ (drives consent-withdrawal assertion). States per grant:
  ACTIVE, REVOKED (awaiting ack), DELETED, EXPIRED.

### Area D — Sharing, consumer side (operator-primary)

**8. Outbound requests** · Role: Clinician proposes / Operator commits · Data: `admin+` · PHI: **yes**
- Interactions: a clinician's **proposed pull** — study/FPID, **reason-for-access + attestation**
  (CL-3), optional matching data (national ID/demographics, CL-4). Operator reviews and **commits**
  → `RequestTransfer` (OP-12), or rejects the proposal. Track status (CL-6). Chain fan-out (OP-13):
  one proposal → independent requests to N custodians with **per-org fulfillment** ★.
- The canonical **propose→commit hand-off**: proposal shows proposer identity + reason; commit is a
  distinct operator action recorded with acting-user. States: proposed, committed, granted, streaming,
  received, denied, partial (fan-out).

**9. Inbound shares (accept-gate)** · Role: Operator · Data: `admin+` · PHI: partial · UC-14
- Interactions: pending **inbound pushes** (`inbound_shares`, PENDING_ACCEPT) a custodian offered.
  Per share: from-org, study, **TTL countdown** to auto-revoke. Actions: **accept** (→ streams &
  imports) or **reject** (nothing transfers). Emergency auto-accepted pushes appear here as already
  accepted (informational).
- Derived: pending-inbound count ★; state transitions PENDING_ACCEPT → ACCEPTED / REJECTED / EXPIRED
  (each pinned). States incl. TTL-expired (auto-revoked).

**10. Transfers** · Role: Operator (Clinician sees own) · Data: `admin` · PHI: partial
- Interactions: transfer **sessions** — direction, peer, bytes/percent ★, status (NEGOTIATING /
  STREAMING / COMPLETED / **FAILED** with integrity-mismatch reason, UC-6), integrity hash result.
  Actions: abort in-flight; retry a failed session (OP-14). Shows auto-removal of a managed study on
  revoke (consumer-side transparency).
- States: active, completed, failed (integrity / transport), aborted, resuming-after-restart (UC-8).

### Area E — High-stakes flows (operator commit, clinician initiation)

**11. Emergency / break-glass** · Role: Clinician initiates / Operator acts · Data: `admin+` · PHI: **yes** · UC-18
- Interactions (consumer side): clinician **initiates emergency pull** with mandatory structured
  justification (CL-5); national-ID-seeded fan-out to an operator-selected bounded set (§5 — pending
  ADR). Interactions (custodian side): **URGENT queue** when not opted into auto-release — operator
  grants/denies manually (OP-7); **post-hoc review** record for every release, auto or manual
  (Operator, OP-8). **Displays** `emergency_auto_release` config state read-only (no toggle, §1).
- Derived: URGENT queue count ★, post-hoc-reviews-due count ★. States: initiated, auto-released
  (time-boxed, shows auto-revoke countdown), queued-urgent, granted, denied, review-pending, reviewed.

**12. Merge** · Role: Operator · Data: `admin+` · PHI: **yes** · UC-17
- Interactions: **initiate** `RequestMerge` to a counterpart org with PHI evidence (P2P, OP-9);
  **respond** to inbound merge requests — review evidence, **Accept** (dual-sign) or **Reject**
  (OP-10); view merge history (`PatientMerged`, alias→canonical). Confirm dialog emphasizes
  irreversibility (no auto-unmerge in v1).
- Derived: pending-merge count ★. States: proposed (outbound), awaiting-my-response (inbound),
  accepted (committed on-ledger), rejected.

### Area F — Oversight (auditor-primary, operator read)

**13. Audit** · Role: Auditor (Operator read) · Data: `admin` · PHI: partial (reason text)
- Interactions: the local **audit log**, every entry **attributed by acting user** (ADR-0032);
  filter by actor/action/time/study/patient; view **access lifecycle** per study/patient/org
  (AU-2); **reason-for-access** records (AU-5); **security events** — replay/stale/duplicate
  rejections (UC-7), version-incompatible handshakes (UC-13); **export** report (AU-6).
- States: loading, filtered, empty, export-in-progress.

**14. Compliance / reconciliation** · Role: Auditor · Data: `admin`, `admin+` · PHI: no
- Interactions: **emergency releases** + post-hoc review status (AU-3); **ledger↔local
  reconciliation** — assert derived state matches ledger history (AU-4, deterministic-derivation
  check); **PHI-firewall inspector** — show what's opaque on-ledger vs. what's local (AU-7).
- States: reconciled, drift-detected (flag), reviews-outstanding.

### Area G — Admin & reference

**15. Organizations & peers** · Role: all (manage = none — governance is separate) · Data: `admin`, `admin+` · PHI: no
- Interactions: **trusted-org membership** (read-only, ledger-derived cache, SH-4/UC-11); **live peer
  connectivity** — connected/disconnected, last handshake, **rejected/incompatible** peers (UC-5/13,
  reachability diagnosis per ADR-0038). No admit/suspend/remove (ADR-0031). 
- States: connected, disconnected, rejected (reason), suspended-in-ledger.

**16. Users & roles** · Role: Operator (admin) · Data: `console` · PHI: no
- Interactions: Console **user CRUD**, **role assignment** (Clinician/Operator/Auditor, additive),
  first-admin bootstrap linkage, deactivate. Each user maps to the `X-MedMesh-Acting-User` value the
  node records (ADR-0032).
- States: list, create, edit-roles, deactivated, bootstrap.

**↳ Node & config** · Role: Operator (Auditor read) · Data: `admin`, `admin+` · PHI: no
- Read-only view of **immutable config** relevant to operators: `emergency_auto_release`, sharing
  TTLs, `network_id`, node/org identity, backend types. Restart-to-change (ADR-0013) — display only.

---

## 8. Reusable components

Cross-page building blocks (build once, reuse). Bracketed = pages that consume it.

- **App shell** — role-gated nav + acting-user menu + LOCAL_ONLY banner. [all]
- **Notification bell / activity feed** — aggregates all queues; poll-driven; badge counts are ★
  derived values. [shell → all]
- **Data table** — sortable/filterable/paginated list with per-row actions. [Studies, Inbound/Outbound
  requests, Inbound shares, Transfers, Grants, Audit, Orgs, Users]
- **Status pill** — one component, a central **state→label→color** map covering grant
  (ACTIVE/REVOKED/DELETED/EXPIRED), transfer (NEGOTIATING/STREAMING/COMPLETED/FAILED), share
  (PENDING_ACCEPT/ACCEPTED/REJECTED/EXPIRED), request, merge, peer states. [everywhere]
- **TTL countdown** — live timer to an `expires_at`. [Inbound shares, Emergency]
- **Propose→commit action card** — proposer identity + reason + commit/reject, records acting-user.
  [Outbound requests, Inbound requests, Emergency, Merge]
- **Reason-for-access form** — justification textarea + attestation checkbox + acting-user binding.
  [Outbound requests, Emergency]
- **Patient-match panel** — side-by-side demographics compare (P2P payload vs local), deterministic-ID
  short-circuit, confirm / deny / route-to-clinician. [Inbound requests, Emergency]
- **FPID / patient chip** — opaque FPID display; resolves to local demographics only when the viewer is
  authorized + data is local. [Patient detail, Worklist, Merge, Grants]
- **Confirmation dialog** — for irreversible commits; typed-confirmation variant for the highest-stakes
  (revoke-all, merge, emergency release). [Grants, Merge, Emergency, Study detail]
- **Org chip / selector** — trusted-org identity + connectivity dot. [Grants, requests, Orgs]
- **DICOM study summary card** — QIDO/WADO metadata + link-out to the PACS viewer (never renders pixels).
  [Worklist, Patient detail]
- **Dual-signature indicator** — shows both signatures present for `TransferCompleted` / `PatientMerged`.
  [Transfers, Merge, Audit]
- **Audit event row / lifecycle timeline** — attributed event with actor. [Audit, Patient/Study detail]
- **Role-gate wrapper** — renders a control only if the user's role union permits it. [everywhere]
- **Empty / loading / degraded states** — shared skeletons + a "PACS/node/ledger unreachable" degraded
  pattern (poll-driven). [everywhere]

## 9. Open interaction-level questions (not blockers)

- **PHI visibility per role.** Does an Auditor see demographics, or only FPID + reason text + opaque
  history (data minimization)? Leaning: Auditor sees reason text + attributed history, not raw
  demographics/imaging.
- **Notifications center vs. per-page queues only.** A global activity feed page, or just the bell +
  Dashboard cards? (Interacts with poll cadence.)
- **Bulk actions** beyond consent-withdrawal (e.g. multi-grant, multi-revoke) — needed, or single-item
  only for v1?
- **Match-panel UX** — how much demographic detail to show for confirmation without over-exposing PHI.
- **Session mechanics** — cookie sessions vs. bearer; first-admin bootstrap trigger. (Behind Login/Users;
  doesn't move pages.)

---

## 10. Edge cases, implied workflows & state-machine completeness

Adversarial review pass. Impact tags: **[STATE]** new state/transition · **[TYPE]** schema/type impact ·
**[ENDPOINT]** new/changed endpoint · **[SAFETY]** clinical-safety-critical · **[CONCURRENCY]** ·
**[SECURITY]** · **[WORKFLOW]** missing workflow · **[UX]** interaction detail. These feed future
contracts/specs/use-cases/types/endpoints.

### 10.1 The two-stage commit (pervasive) [STATE][UX][ENDPOINT]
Nearly every operator mutation (register, grant, revoke, merge, deletion) is **issued → PENDING_LEDGER →
committed**, and can also **fail to commit** or **queue** in LOCAL_ONLY. The pages currently show only end
states. Implications: a `pending / confirmed / failed` sub-state on every mutation; a "commit failed —
retry / discard" interaction; optimistic-UI rollback on commit failure; a way to see the pending queue
(`pending_operations`) and its drain. This shapes most mutation endpoints (they return a pending handle,
not a final result) and most status pills (add a pending/among-flight variant).

### 10.2 Degraded / LOCAL_ONLY per-action behavior (matrix) [WORKFLOW][UX]
LOCAL_ONLY is not uniform — classify every action:
- **Queues (drains on reconnect):** register study, grant, revoke, consent-withdrawal, merge-commit
  (ledger writes).
- **Impossible (needs live peer/PACS):** commit a pull/`RequestTransfer`, accept a push (streams),
  emergency pull, `RequestMerge` P2P evidence exchange, chain fan-out, worklist (PACS down).
- **Degraded-read:** audit, grants, studies, org membership (served from local state).
Each page needs an explicit banner + disabled/queued affordance per action. Also define behavior when a
dependency (PACS vs ledger vs peers) is down **independently** — they fail separately.

### 10.3 State-machine gaps (missing states) [STATE][TYPE]
- `inbound_shares`: add **WITHDRAWN** (custodian revoked the offered push while still PENDING_ACCEPT).
- Grant: add **REVOKED_UNACKED** (revoked, `DeletionAcknowledged` not yet received — possibly permanent,
  §10.5) distinct from **DELETED** (ack received).
- Transfer: add **ABORTED** (revoke/suspension cancelled an in-flight stream; partial spool GC'd, never
  imported — handoff §5 "suspension-cancels-in-flight").
- Re-grant loop: ACTIVE → REVOKED → DELETED → **ACTIVE again** (re-grant after deletion) must be legal.
- Request: define terminal set incl. **EXPIRED** and **SUPERSEDED** (a later grant/emergency covering the
  same study).

### 10.4 Concurrency & multi-operator [CONCURRENCY][ENDPOINT][UX]
Two operators can action the same inbound request / push / merge simultaneously. Node idempotency (UC-7)
protects the ledger, but the Console has no claim model. Need: optimistic-lock (version/etag) on queue
items, "**being handled by \<user\>**" indicator, and a defined resolution when two commits race (first
wins; second sees "already actioned"). Also: an operator's **role revoked mid-session** — permissions must
re-validate server-side per action, not just at login.

### 10.5 Clinical-safety-critical [SAFETY]
- **Wrong-match release.** An incorrect non-deterministic demographic match releases the **wrong patient's**
  imaging — the system's worst failure. Safeguards: mandatory audit; consider **two-person review** for
  non-deterministic matches; never auto-confirm; show a strong "you are releasing PATIENT X to ORG Y"
  confirmation with the resolved identity.
- **Emergency time-box firing mid-care.** Auto-revoke hard-removing a study from PACS during an active
  episode is dangerous. Prefer **flag-for-removal + review** over silent delete; or a grace/extension path.
- **National-ID match with demographic mismatch.** ID matches but name/DOB differ (data-entry error, or
  ID recycling in some jurisdictions). Do **not** silently trust the ID — flag for operator review.
- **Deletion-ack never arrives** (see §10.8) must never be shown as "done."

### 10.6 Merge edge cases [STATE][WORKFLOW][SECURITY]
- **Alias resolution is system-wide:** on `PatientMerged`, all studies/grants/requests/consent-withdrawal
  under the alias FPID must resolve to canonical. Patient detail must show merged aliases; consent-withdrawal
  for the canonical must cover alias-held grants. [TYPE on lookups]
- **Simultaneous cross-merge:** both orgs send `RequestMerge` for the same pair → both UIs show "proposed by
  me" + "awaiting my response." Define deterministic initiator/canonical resolution and collapse to one
  event.
- **Merge-evidence retention after REJECT.** PHI evidence was shared P2P for a merge that's rejected — define
  retention/cleanup of that evidence at the rejecting org. [SECURITY]
- **Re-propose after reject** — allow, with loop/abuse guard.
- **No auto-unmerge (v1, ADR-0027)** — a mistaken merge is a manual, out-of-band correction; surface that
  limitation in the merge UI.

### 10.7 Emergency edge cases [STATE][SAFETY][WORKFLOW]
- **URGENT queued but no operator online** (opted-out custodian) → care blocked. Define escalation / on-call
  routing / timeout behavior.
- **Post-hoc review never completed** → escalation; consider blocking further auto-release until cleared.
- **Emergency grant + later normal grant** for same study → normal grant should supersede the time-box so the
  study isn't yanked. Define precedence.
- **Emergency across chain fan-out** (ADR-0028) with mixed opt-in — partial auto-release, partial URGENT-queue;
  the initiating clinician sees a mixed-status result.

### 10.8 Deletion / revocation [STATE][SAFETY]
- **Ack never arrives** → REVOKED_UNACKED, possibly permanent; show honestly (ties to 00_overview limitation).
- **Custodian's own study deleted from PACS while grants active** → dangling grants; define cascade.
- **Consumer-side auto-removal transparency** — the consumer operator/auditor should *see* that a managed
  study was auto-removed on revoke (not a silent disappearance).

### 10.9 Study mutability & consumer-side linking [TYPE][WORKFLOW]
- **Studies mutate** (series added in Orthanc after registration). Integrity hash is at transfer time, so
  content differs across registration and successive transfers. Define: is a changed study a new version, an
  update, or just "latest at transfer"? Does the FPID/`federation_study_id` stay stable across content change?
- **Receive-and-link workflow (consumer):** a study arrives for an FPID with **no local patient**. Define
  whether the consumer mints a local `patients` row (FPID-only until an operator links a `local_patient_id`),
  and how it appears in Worklist/Patient detail before linking.

### 10.10 Identity / matching type gaps [TYPE][ENDPOINT]
- **National ID is `(assigning_authority, value)`**, not a scalar (multi-scheme/cross-border) — mirrors IHE
  XCPD identifier+authority. `patients.national_patient_id TEXT` needs the authority qualifier.
- **Local duplicate FPIDs** (same patient minted twice locally before any merge) — local-dedup workflow,
  distinct from cross-org merge.
- **Demographics carried P2P** need a defined minimal set (name, DOB, sex, national id + authority) — a typed
  P2P payload, never on-ledger (ADR-0024).

### 10.11 Abuse / rate-limiting surfaces [SECURITY]
- **Identified-request "fishing":** repeated P2P identified requests to an org probe patient existence (the
  P2P analog of the confirmation attack). Rate-limit + audit outbound identified requests; custodians audit
  inbound probes.
- **Emergency overuse** as routine bypass — auditor pattern-detection view (same clinician, many break-glass).
- **Reason-for-access free text** may contain PHI — keep local; if `reason_for_access_ledger_hash` is on, the
  hash is over free text (higher entropy than a national ID, but document that PHI in reason is
  discouraged/at-operator-risk).

### 10.12 Notifications under polling [ENDPOINT][UX]
Poll-first needs durable, catch-up-able delivery: a **`since`/cursor** parameter so nothing is missed between
polls; server-side event durability; read/unread + dismiss state (Console-native); and a defined poll cadence
(and the SSE upgrade trigger). Badge counts are ★ derived values — pin with state-transition tests.

### 10.13 Cross-cutting [TYPE][ENDPOINT][UX]
- **Clock skew across orgs** affects TTL countdowns (accept, emergency, grant) — define whose clock is
  authoritative (issuing node) and how the UI renders skew.
- **Pagination:** audit/studies/transfers can be large — server-side cursor pagination + filtering on those
  endpoints.
- **Ledger commit failure / reorg** — rare, but the node's derivation and the UI must reconcile a submitted
  event that fails to finalize; surface as "commit failed, retrying/failed."

### 10.14 Console-native lifecycle [SECURITY][TYPE][WORKFLOW]
- **First-admin bootstrap window** is a vulnerability — protect with a one-time bootstrap token/secret, not an
  open "create first admin" page.
- **Acting-user convention for non-human triggers** — PACS auto-discovery, emergency auto-release, scheduled
  jobs need defined `acting_user` values (e.g. `system:pacs-discovery`, remote-clinician attribution).
- **Never hard-delete users** referenced in audit — deactivate + retain attribution (ADR-0032 integrity).
