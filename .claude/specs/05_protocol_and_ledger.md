# 05 — Federation protocol & consortium ledger (behavior)

> Governs **behavior**. The executable form of everything here lives in `contracts/` (schemas +
> vectors) and wins on any conflict. This consolidates the original Federation Protocol and
> Consortium Ledger docs with the review fixes applied (`decisions.md` ADR-0001, 0002, 0004,
> 0007, 0008, 0009, 0010).

## 1. Vocabulary (canonical — ADR-0001)

**Commands** (request an action): `Handshake, Heartbeat, Disconnect, RegisterStudy,
RequestTransfer, GrantAccess, AcceptTransfer, RejectTransfer, RevokeAccess, RequestDeletion`.

**On-ledger events** (committed, signed, validated): `StudyRegistered, TransferRequested,
AccessGranted, TransferCompleted, AccessRevoked, DeletionAcknowledged`.

**Local audit events** (node `audit_log` only, never on-ledger): `TransferStarted,
TransferProgress, TransferFailed, ConnectionEstablished, ConnectionLost`.

Commands and events are disjoint. `LedgerCommitted` is **not** an event — commit is a
`LedgerPort` confirmation (ADR-0010). Encoded in `contracts/schemas/events.schema.json`.

## 2. Connection lifecycle & handshake

`DISCONNECTED → CONNECTING → HANDSHAKE → AUTHENTICATED → READY → DISCONNECTED`. Only `READY`
peers exchange protocol messages. The handshake is a `Handshake` command carried in the standard
message envelope; its payload adds only `organization_id`, `public_key`, and `network_id` —
`node_id`, `protocol_version`, `timestamp`, and `signature` are the envelope's own fields, not
duplicated in the payload (`events.schema.json#/$defs/HandshakePayload`, ADR-0019). Validation
requires, in order: valid signature (node identity key, ADR-0011), **compatible major protocol
version**, matching `network_id` (config `networking.network_id`; mismatch ⇒
`network_id_mismatch`), and **ledger-derived active membership** for the org (ADR-0007). Any
failure terminates the connection.

## 3. Message envelope & replay protection

Every message carries: protocol version, message type, message id (UUID), operation id (UUID),
sequence number, sender node id, timestamp, payload, signature. A message is rejected if the
signature is invalid, the message id is a duplicate, or the sequence number is stale/non-
monotonic for that peer. `medmesh-protocol` performs these as **pure checks** against state it
is handed; the state (last sequence per peer, seen message ids) lives in `medmesh-storage`
behind `ReplayGuardPort` and is advanced atomically by `medmesh-application` (ADR-0004). Shapes
+ cases: `contracts/schemas/message_envelope.schema.json`,
`contracts/test_vectors/envelope_validation.vectors.json`. The `signature` is Ed25519 over the
**SCALE encoding of the envelope with the `signature` field omitted** (ADR-0016); field order is
the `medmesh-core` struct declaration order, so both peers encode identically and verification is
deterministic. JSON is used only for the admin API, config, and the JSON-Schema contracts.

## 4. Idempotency (ADR-0004)

Every command carries an Operation ID. If a command with a seen Operation ID arrives again, the
node returns the **original** result and performs **no** new side effect. The result cache lives
in `medmesh-storage` behind `IdempotencyStorePort`; `medmesh-application` checks it before
executing and records the result within the same transaction as the effect. Commands are thereby
idempotent and safe under retries, duplicates, and restarts.

## 5. Study registration

The Custodian mints a `federation_study_id` (UUID, stable for life), maps it to the local PACS
reference locally (never on-ledger), and commits `StudyRegistered` (writer: Custodian). No study
bytes move during registration. The `federation_study_id` and `local_pacs_reference` are
distinct and never conflated (identity-mapping invariant, `db_schema.sql`).

## 6. Access & transfer (both orderings — ADR-0002)

Authorization (a grant) and movement (a transfer) are separate. A grant may originate from a
Consumer `RequestTransfer` (request-first) or a Custodian `GrantAccess` (grant-first). The
single gating rule: **a `TransferCompleted` references an active `AccessGranted` for that
(study, consumer).** Transfer workflow:

1. (request-first) Consumer commits `TransferRequested`; or (grant-first) skip to 2.
2. Custodian validates membership + permission and commits `AccessGranted`.
3. The Custodian exports the study to the **canonical payload** (ADR-0008) and computes its
   SHA-256. It then sends a `TransferSessionProposal` carrying the **expected integrity hash**,
   `total_bytes`, and a proposed chunk size. The Consumer replies `TransferSessionAccept` with a
   chunk size within **both** nodes' `[min,max]` (ADR-0009), or rejects. Message shapes:
   `contracts/schemas/transfer_session.schema.json`. (Delivering the expected hash here — before
   the bytes — is what lets the Consumer verify at the end.)
4. The `transfer` engine streams the canonical payload over `/medmesh/transfer/1.0.0` through the
   spool dir (bounded memory, resumable).
5. The Consumer recomputes `SHA-256` over the reassembled canonical payload and compares it to
   the `expected_integrity_hash` from the proposal.
6. On match: import into Orthanc, sign a Transfer Receipt.
7. Custodian verifies the receipt and commits dual-signed `TransferCompleted` (Consumer receipt
   + Custodian acceptance = non-repudiation).

On mismatch (step 5): import aborts, a local `TransferFailed` is recorded, the Custodian is
notified, the session is `FAILED`, and **no** `TransferCompleted` is committed.

### Canonical payload & integrity hash (ADR-0008)
The payload is a deterministic POSIX `ustar` archive of the study's DICOM Part-10 instances,
sorted ascending by `SOPInstanceUID`, uncompressed, with normalized headers (mtime=0, uid=gid=0,
mode=0644, empty owner/group). The Transfer Integrity Hash is `SHA-256` over that byte stream.
Compression, if used, wraps the transport *outside* the hashed bytes. Pinned by
`contracts/test_vectors/integrity_hash.vectors.json`.

## 7. Access lifecycle & deletion

Custodian view: `NOT_SHARED → GRANTED → ACTIVE → REVOKED → DELETED`. Consumer view: `NO_ACCESS →
PENDING_TRANSFER → AVAILABLE → DELETE_PENDING → DELETED`. On `RevokeAccess` the Custodian commits
`AccessRevoked` (references an active grant); the Consumer removes the managed study from Orthanc,
commits a signed `DeletionAcknowledged` (writer: Consumer, references the revocation), and
notifies the Custodian. Transitions pinned by `contracts/test_vectors/access_lifecycle.vectors.json`.

## 8. Ledger ownership (writers)

| Event | Writer |
|-------|--------|
| `StudyRegistered` | Custodian |
| `TransferRequested` | Consumer |
| `AccessGranted` | Custodian |
| `TransferCompleted` | Custodian (after verifying Consumer receipt; dual-signed) |
| `AccessRevoked` | Custodian |
| `DeletionAcknowledged` | Consumer |

Exactly one submitting org per event; an event may carry multiple signatures but one writer.

## 9. Ledger validation invariants (deterministic derivation)

Every conforming implementation MUST accept/reject identically. Rules (executable in
`contracts/test_vectors/ledger_invariants.vectors.json`):

1. `StudyRegistered` must exist before any event references its `federation_study_id`.
2. `TransferRequested` (optional) references a registered study.
3. `AccessGranted` references a registered study; if it cites a `TransferRequested`, that
   request must exist. It does **not** require a prior request (grant-first allowed).
4. `TransferCompleted` references an **active** `AccessGranted` for the consumer **and** carries
   a valid dual signature.
5. `AccessRevoked` references an active `AccessGranted`.
6. `DeletionAcknowledged` references a prior `AccessRevoked`.
7. Duplicate events for the same `operation_id` are rejected.
8. Every event is signed by its writer; the writer must be an active member at commit height.

Derived state (study exists / consumer has active access / access revoked / deletion
acknowledged) is a fold over the ordered, validated event history. Implementations MAY cache
derived state but the event history is canonical.

## 10. Privacy (PHI firewall)

The ledger MUST NOT contain DICOM files, image previews, reports, patient names, birth dates,
accession numbers, study descriptions, or any PHI. The ledger MAY contain: `federation_study_id`,
organization ids, event timestamps, protocol version, digital signatures, and the Transfer
Integrity Hash. (Hash-as-oracle risk is acknowledged and low in a permissioned consortium — see
`07_security.md`.)

## 11. Failure handling & versioning

Nodes tolerate interrupted connections, duplicate requests, node restarts, temporary network
failures, and peer unavailability (idempotency + `pending_operations` + resumable transfers).
Every node advertises its protocol version at handshake; incompatible **major** versions reject
the connection; **minor** versions stay backward compatible; unknown optional message types are
ignored. Extensions MUST NOT break v1.0 compatibility.

## 12. Conformance

An implementation conforms if it: implements the connection lifecycle; authenticates orgs against
ledger-derived membership; implements all commands in §1; emits all on-ledger events with correct
writers; verifies transfer integrity over the canonical payload; enforces every §9 invariant;
implements revocation + deletion acknowledgement; executes commands idempotently; and rejects
replays. Conformance is measured against the `contracts/` vectors, not this prose.

---

## Protocol v2 (patient identity, accept-gate, merge, emergency — decisions.md ADR-0022–0034)

> Extends §1–§12 above; does not replace any v1 invariant (PHI-off-ledger, deterministic
> derivation, bounded-memory streaming, idempotency, hexagonal boundaries all still hold).
> Vocabulary additions: ADR-0034. Sequenced into the build per `plans/09_protocol-v2.md`.

### 13. Push accept-gate (ADR-0025)

Access and movement are still separate (§6, ADR-0002), but a **push** (grant-first) grant no
longer authorizes streaming by itself. Push flow:
`GrantAccess → AccessGranted (on-ledger, authorizes only) → inbound_shares row (PENDING_ACCEPT)
→ recipient operator issues AcceptTransfer or RejectTransfer (peer-to-peer, not on-ledger) →
(if accepted) stream as in §6 steps 3–7 → TransferCompleted`. An unaccepted push auto-revokes
after `sharing.push_accept_ttl_ms`. **Pull** (request-first) is unchanged: the `RequestTransfer`
itself is the recipient's acceptance, so a subsequent `AccessGranted` streams directly — no
accept step. `TransferCompleted` remains the only on-ledger record of a successful transfer
either way; Accept/Reject are never on-ledger.

### 14. Federation Patient ID (FPID) (ADR-0023)

The custodian mints an opaque per-patient UUID (the FPID) the first time a patient is federated,
and places it on-ledger as a **required** field of `StudyRegistered`
(`events.schema.json#/$defs/StudyRegistered.federation_patient_id`). Each org keeps a **local**
`local_patient_id ↔ FPID` mapping (`db_schema.sql` `patients` table; may hold a national ID) that
never leaves the org. Matching an inbound FPID/demographics to a local patient record is
**deterministic** when a national/regional patient ID is present; absent that, the **recipient
operator confirms** the match from demographics carried peer-to-peer (§15) — never silent or
automatic.

> **Open design question (`CONSOLE_design.md` §10.9, not yet decided):** a study can arrive for
> an FPID the consumer has **no local `patients` row for at all** (first time this org has ever
> received anything for this patient). Whether the consumer mints an FPID-only `patients` row
> immediately (with `local_patient_id` unlinked until an operator confirms it, UC-15) or holds
> the incoming study unlinked until a match happens is undecided. Resolve when M6/M7 implements
> the consumer-side receive-and-link path for real — not guessed at here.

### 15. PHI routing invariant (ADR-0024)

The DICOM payload and any patient-matching data (demographics, national ID) travel
**peer-to-peer only** — in transfer-session/pull-request payloads, never in an on-ledger event.
The ledger carries **opaque** values only: FPID, `federation_study_id`, org ids, event types,
timestamps, hashes, signatures, and merge mappings (`alias_patient_id → canonical_patient_id`).
This is §10's PHI firewall, restated for the patient-identity/merge additions: nothing in §14, §16,
or §17 below weakens it. An identified pull's matching demographics are a typed contract,
`contracts/schemas/patient_matching_payload.schema.json` (name, date of birth, sex, and an
optional `(assigning_authority, value)` national ID pair, ADR-0041) — one of exactly two
documented exceptions to the envelope's blanket PHI prohibition (the other being merge evidence,
§17), both peer-to-peer only and never mirrored on-ledger.

### 16. Chain discovery (ADR-0026)

A consumer holding an FPID queries the ledger for every custodian with a `StudyRegistered`
carrying that `federation_patient_id`, and sends **independent** pull requests to each — a flat
fan-out, never a relay of an already-received managed copy. Each custodian authorizes
independently (non-transitive trust: ADR-0007's per-org trust decisions are not transitively
extended by chain discovery); partial fulfillment across custodians is the expected outcome, not
an error. Emergency requests (§18) are honored across every custodian found this way.

### 17. Federated patient merge (ADR-0027)

`RequestMerge` (initiator → counterpart, peer-to-peer, carries PHI evidence — never on-ledger)
proposes that `alias_patient_id` and `canonical_patient_id_candidate` are the same person. The
counterpart responds `AcceptMerge` (co-signs) or `RejectMerge`. On acceptance, the initiator
commits a **dual-signed** `PatientMerged` event (`events.schema.json#/$defs/PatientMerged` — a
patient-level event; it does **not** extend `LedgerEventBase`, since a merge is not scoped to one
`federation_study_id`): `writer_org_id` is the initiator, `counterparty_org_id`/
`counterparty_signature` is the confirming org. Every member reconciles `patient_aliases`
(`alias_patient_id → canonical_patient_id`) from this event. v1: pairwise (one alias, one
canonical per event), operator-confirmed both sides, no automatic un-merge or split.

### 18. Emergency / break-glass access (ADR-0028)

A consumer-initiated **emergency pull** carries a mandatory structured justification. If the
custodian node has **`sharing.emergency_auto_release`** enabled (an explicit per-node opt-in —
never a federation-wide default), it auto-grants, auto-accepts (skipping §13's accept-gate), and
streams immediately: `AccessGranted.emergency = true` (on-ledger, always visible in history),
the requesting user recorded locally (§19, ADR-0032), the custodian operator notified
immediately, and access auto-revoked after `sharing.emergency_access_ttl_ms`. If not opted in,
the request queues flagged URGENT for manual operator action. Every emergency release — opted-in
or not — requires a mandatory post-hoc review record. Emergency requests are honored across
chain fan-out (§16): a custodian reached via chain discovery does not get to ignore the
emergency flag.

### 19. Reason-for-access, consent withdrawal, and user attribution (ADR-0029, ADR-0032)

Every identified request carries a reason-for-access + attestation, stored **locally** in
`access_requests.reason_for_access` / the local `audit_log` — never as PHI-bearing text on the
ledger. A node MAY additionally commit a **hash** of that reason on-ledger
(`AccessGranted.reason_for_access_hash`), gated by the config toggle
`sharing.reason_for_access_ledger_hash` (**default off**). Consent withdrawal is a single
operator action — "revoke all active grants for this FPID" — implemented as a batch of ordinary
per-grant `RevokeAccess` commands (§7), not a new ledger primitive. Because the admin API sees
one operator token per node (ADR-0012), the acting individual's identity is passed by the caller
via the `X-MedMesh-Acting-User` header and recorded in the node's **local** `audit_log.acting_user`
column (never on-ledger); reason-for-access and break-glass records reference this actor. A
patient-facing self-service data-management app is future/separate work.

### 20. Ledger ownership table (refresh of §8)

| Event | Writer |
|-------|--------|
| `StudyRegistered` | Custodian |
| `TransferRequested` | Consumer |
| `AccessGranted` | Custodian |
| `TransferCompleted` | Custodian (after verifying Consumer receipt; dual-signed) |
| `AccessRevoked` | Custodian |
| `DeletionAcknowledged` | Consumer |
| `PatientMerged` | Initiator (Custodian **or** Consumer role at the patient level); counterparty co-signs (ADR-0027) — the one exception to "exactly one writer," since a merge is a joint claim about two orgs' own local records. |

### 21. Ledger validation invariants (refresh of §9)

Protocol v2 adds to §9's numbered rules (executable once authored into
`ledger_invariants.vectors.json` at implementation time, per `plans/09_protocol-v2.md`):

9. `StudyRegistered` MUST carry a `federation_patient_id`.
10. `PatientMerged` is accepted only when: both `alias_patient_id` and `canonical_patient_id`
    have appeared in a prior `StudyRegistered.federation_patient_id`, and the event carries a
    valid **dual signature** (`writer_signature` + `counterparty_signature`).
11. After a `PatientMerged` event, any subsequent event referencing `alias_patient_id` derives
    state under `canonical_patient_id` (alias resolution is transparent to every other rule).
12. Governance actions (member admit/suspend/remove/key-rotation, ADR-0031) are **not** node- or
    console-initiated commands; the node's derivation only ever *reads* their ledger-recorded
    effect on membership — it never originates them.

### 22. PACS backend independence (ADR-0033)

§5's export/import canonical-payload path (ADR-0008) is unchanged regardless of PACS backend.
`pacs.backend_type` selects `orthanc` or `dicomweb` (QIDO-RS/WADO-RS/STOW-RS); `medmesh-pacs`'s
`PacsPort` stays PACS-agnostic either way (`04_architecture.md`).
