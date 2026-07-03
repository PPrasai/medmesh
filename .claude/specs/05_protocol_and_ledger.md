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
