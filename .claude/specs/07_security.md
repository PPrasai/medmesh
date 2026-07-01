# 07 — Security, trust & compliance

> Added to close review majors M2, M6, M7, M8. Prose intent; the checkable parts (key config,
> API auth scheme, PHI-absence) are pinned in `contracts/`.

## 1. Threat model (summary)

- **Assumed adversary:** an active network attacker (intercept, replay, forge, reorder) on the
  peer network, and a curious-but-permissioned consortium member. Nodes assume an **untrusted
  network** (Node Reference Architecture §16).
- **In scope:** peer impersonation, message replay/forgery, unauthorized study access,
  unauthorized ledger writes, PHI leakage onto the ledger, transfer tampering, and stolen admin
  API access.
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
- The API binds to **loopback by default**; exposure beyond loopback requires TLS.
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

## 6. Cryptographic guarantees

- All peer communication is authenticated + encrypted (libp2p Noise).
- Every protocol message and every ledger event is digitally signed; invalid signatures
  terminate the request/reject the event.
- Replay attacks are rejected (§Envelope, ADR-0004).
- `TransferCompleted` is **dual-signed** (Consumer receipt + Custodian acceptance) for
  non-repudiation.
- Committed ledger events are immutable; integrity is provided by the underlying ledger.
