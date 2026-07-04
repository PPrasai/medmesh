# 07 — Security, trust & compliance

> Added to close review majors M2, M6, M7, M8. Prose intent; the checkable parts (key config,
> API auth scheme, PHI-absence) are pinned in `contracts/`.

## 1. Threat model (summary)

- **Assumed adversary:** an active network attacker (intercept, replay, forge, reorder) on the
  peer network, and a curious-but-permissioned consortium member. Nodes assume an **untrusted
  network** (Node Reference Architecture §16).
- **In scope:** peer impersonation, message replay/forgery, unauthorized study access,
  unauthorized ledger writes, PHI leakage onto the ledger, transfer tampering, stolen admin
  API access, and the P2P "identified-request fishing" confirmation attack — repeated identified
  pulls (UC-15) to the same org probing whether a patient's demographics/national ID resolve
  locally, without ever completing a transfer (`CONSOLE_design.md` §10.11; mitigation — rate-limit
  + audit every inbound identified request — is M8 T4, `plans/08_federation-workflow-and-
  hardening.md`).
- **Out of scope (stated honestly):** a compliant recipient copying a study out-of-band after a
  legitimate transfer (MedMesh proves *compliant nodes executed* lifecycle ops, not the absence
  of copies — Product Overview §6.5); a fully malicious member with a valid key (mitigated by
  ledger-based suspension, not prevented); host/OS compromise.

## 2. The three-key model (ADR-0011)

| Key | Algorithm | Used for | Never used for |
|-----|-----------|----------|----------------|
| Node identity keypair | Ed25519 | libp2p `PeerId` + signing protocol message envelopes | ledger event authority |
| Organization keypair | Ed25519 | signing on-ledger events + transfer receipts (the org's authority) | transport/peer auth |
| TLS certificate(s) | X.509 | admin REST API + outbound RPC/WS to Orthanc & Substrate | libp2p peer transport (Noise handles that) |

A node signs org-authored ledger events under the org key, or under a node key that the org has
**delegated on-ledger**. Peer transport confidentiality + mutual auth is libp2p **Noise** — TLS
is never layered on the peer transport.

## 3. Trust anchor & membership lifecycle (ADR-0007)

The **consortium ledger is the single source of truth** for who is a member and their status.
Genesis seeds founding members. Membership changes — admit, **suspend**, remove, key rotation —
are on-ledger events. Each node keeps a **read-through cache** (`organizations.trust_status`,
via `MembershipPort`) refreshed by the ledger-sync task; it is never authoritative. Rules:

- A node MUST reject handshakes and federation operations with an org that is not an **active**
  member at the current ledger height.
- Suspension/removal propagates to every node as a normal ledger event; no out-of-band trust
  edits.
- **Key rotation:** an org rotates its key via an on-ledger event signed by the current key;
  peers accept the new key only after seeing that event. (Compromised-key recovery uses
  consortium governance to suspend, then admit a new key — a governance action, deliberately not
  automated in v1.0.)

## 4. Admin API authentication (ADR-0012)

The REST admin/ops API can register studies and grant/revoke access, so:

- All mutating endpoints require a bearer **operator token** (`admin_api_token`, from env/secret,
  never committed).
- The API binds to **loopback by default**; exposure beyond loopback requires TLS. TLS
  termination is a reverse proxy in front of the node (M8 T3a, ADR-0038) — `security.tls_enabled`
  is validated by `config.schema.json` but has no runtime effect inside `medmesh-node` itself;
  until the M8 reverse-proxy service exists, non-loopback exposure without an operator-supplied
  proxy is an explicit, named gap, not an assumed-safe default.
- `/health` and `/metrics` may be unauthenticated but are bound separately from the mutating API.
- The admin token is distinct from all signing keys; API callers never hold node/org keys.
- OpenAPI declares a `bearerAuth` security scheme on every mutating path
  (`contracts/openapi/admin_api.yaml`).

## 5. PHI & privacy controls (compliance posture)

- **Firewall:** no DICOM pixel data, patient identifiers, accession numbers, reports, or PHI on
  the ledger or in the local DB. Enforced by schema shape and asserted by tests
  (`db_schema.sql`, `events.schema.json`). This is the core HIPAA/GDPR data-minimization control.
- **What may be shared:** `federation_study_id`, org ids, timestamps, protocol version,
  signatures, Transfer Integrity Hash.
- **Hash-as-oracle:** the integrity hash is over PHI-bearing bytes; in a permissioned consortium
  the confirmation-oracle risk is low and accepted. Revisit if membership opens up.
- **Local identifiers:** `local_pacs_reference` (Study Instance UID) stays local and never
  federates; identity mapping keeps federation and PACS domains separable.
- **Compliance mapping:** data minimization (ledger firewall), auditability (append-only
  `audit_log` + on-ledger events), access lifecycle with revocation + deletion acknowledgement,
  and least privilege (admin token, per-key roles). A formal HIPAA/GDPR control matrix is a
  pre-production deliverable, not part of the reference build's core.

## 6. Protocol v2: patient identity, merge, and emergency access (ADR-0022–0034)

- **PHI routing invariant (ADR-0024):** the DICOM payload and any patient-matching data
  (demographics, national ID) travel peer-to-peer only, never in an on-ledger event. The ledger
  carries opaque values only — FPID, `federation_study_id`, org ids, timestamps, hashes,
  signatures, and merge mappings. This is the existing §5 PHI firewall, restated: FPID and merge
  do not create a new PHI-on-ledger exception.
- **Acknowledged cross-org linkage from FPID-on-ledger (ADR-0023):** placing the opaque FPID on
  `StudyRegistered` lets any member who learns an FPID discover *that* the same patient has
  studies at other custodians (chain discovery), even without learning who the patient is. This
  is a deliberate, accepted trade-off — it's what makes "follow the chain" possible — not an
  oversight; it's a strictly weaker disclosure than a raw MRN/national ID would be, and it's
  scoped to permissioned consortium members only (the same threat-model boundary as §1).
- **Merge is dual-signed, evidence-off-ledger (ADR-0027):** `PatientMerged` requires both orgs'
  signatures (the same non-repudiation pattern as `TransferCompleted`, §2), so neither org can
  force a merge unilaterally; the PHI evidence behind the merge decision stays peer-to-peer,
  never touching the ledger.
- **Emergency/break-glass safeguards (ADR-0028):** auto-release is **opt-in per custodian node**
  (`sharing.emergency_auto_release`), never a federation-wide default. Every auto-release is:
  recorded with the requesting user's identity (ADR-0032), flagged on-ledger
  (`AccessGranted.emergency = true`, so it's visible in every member's derived history, not
  hidden), time-boxed (`sharing.emergency_access_ttl_ms` auto-revoke), and subject to a mandatory
  post-hoc review. A custodian that has not opted in never auto-releases, regardless of how the
  request arrives (direct or chain fan-out).
- **User attribution without node-side accounts (ADR-0032):** the node authenticates one operator
  token per node (§4); it deliberately does not implement its own user/session model. The acting
  individual's identity is passed by the caller (`X-MedMesh-Acting-User`) and recorded only in
  the node's local `audit_log.acting_user` — never on-ledger, never treated as an authentication
  credential. Actions with no direct human caller (PACS auto-discovery, an opted-in custodian's
  emergency auto-release, a future scheduled sweep) use the `system:<component>` /
  `remote:<org_id>[:<clinician_id>]` convention (ADR-0042) instead of a `NULL` acting_user.
- **Governance narrowed, not weakened (ADR-0031):** admit/suspend/remove/key-rotation still
  happen only via the ledger (§3 is unchanged); the node's `MembershipPort` is now explicitly
  read-only, so no node or future Console code path can originate a governance action.

## 7. Cryptographic guarantees

- All peer communication is authenticated + encrypted (libp2p Noise).
- Every protocol message and every ledger event is digitally signed; invalid signatures
  terminate the request/reject the event.
- Replay attacks are rejected (§Envelope, ADR-0004).
- `TransferCompleted` is **dual-signed** (Consumer receipt + Custodian acceptance) for
  non-repudiation.
- Committed ledger events are immutable; integrity is provided by the underlying ledger.
