# MedMesh Federation Protocol

## Version 1.0

---

# 1. Purpose

The MedMesh Federation Protocol defines how participating healthcare organizations securely communicate, exchange medical imaging studies, and maintain a shared audit history.

The protocol is implementation-independent. Any conforming implementation should interoperate regardless of programming language, operating system, or networking implementation.

The protocol intentionally separates communication rules from implementation details such as libp2p, Substrate, or Orthanc.

---

# 2. Design Goals

The protocol is designed to:

* Securely exchange DICOM studies between trusted organizations.
* Keep medical images off the consortium ledger.
* Maintain verifiable cross-organization audit events.
* Support resumable peer-to-peer transfers.
* Tolerate network failures and duplicate messages.
* Support protocol evolution without breaking compatibility.

---

# 3. Terminology

## Organization

A healthcare institution participating in the MedMesh federation.

---

## Node

A MedMesh server operated by an organization.

An organization may operate multiple nodes.

---

## Custodian

The organization that originally registers a study with the federation.

The custodian owns the study lifecycle.

---

## Consumer

An organization granted access to a study owned by another organization.

---

## Federation Study ID

A globally unique UUID assigned when a study is first registered.

This identifier never changes.

---

## Transfer Integrity Hash

A SHA-256 hash of the transferred payload.

Used exclusively to verify transfer integrity.

It is not the study identifier.

---

## Consortium Ledger

The shared audit ledger implemented using Substrate.

The ledger records federation events only.

It never stores DICOM images or protected health information.

---

# 4. Protocol Principles

A MedMesh Node MUST authenticate every peer before processing protocol messages.

A Node MUST reject requests from untrusted organizations.

Medical images MUST NEVER be transmitted through the consortium ledger.

Patient-identifying information MUST NEVER be written to the consortium ledger.

Every protocol command MUST be authenticated and digitally signed.

Every protocol event MUST have a clearly defined owning organization.

Operations MUST be idempotent whenever possible.

---

# 5. Connection Lifecycle

Every connection progresses through the following states.

```text
DISCONNECTED

↓

CONNECTING

↓

HANDSHAKE

↓

AUTHENTICATED

↓

READY

↓

DISCONNECTED
```

Only nodes in the READY state may exchange protocol messages.

---

# 6. Handshake

The handshake establishes mutual trust.

Each node exchanges:

* Organization ID
* Node ID
* Public Key
* Supported Protocol Version
* Network Identifier
* Timestamp
* Digital Signature

If validation succeeds:

Connection enters READY.

Otherwise:

Connection MUST be terminated.

---

# 7. Message Envelope

Every protocol message shares the same envelope.

Fields:

* Protocol Version
* Message Type
* Message ID (UUID)
* Operation ID (UUID)
* Sequence Number
* Sender Node ID
* Timestamp
* Payload
* Digital Signature

### Replay Protection

Replay protection is achieved using:

* monotonically increasing sequence numbers,
* unique Message IDs,
* unique Operation IDs.

Messages with invalid signatures, duplicate Message IDs, or stale sequence numbers MUST be rejected.

---

# 8. Protocol Categories

The protocol distinguishes between Commands and Events.

Commands request an action.

Events record something that has already occurred.

---

## Commands

Handshake

Heartbeat

Disconnect

RegisterStudy

RequestTransfer

AcceptTransfer

RejectTransfer

GrantAccess

RevokeAccess

DeleteRequest

---

## Events

StudyRegistered

TransferStarted

TransferCompleted

TransferFailed

AccessGranted

AccessRevoked

DeletionAcknowledged

LedgerCommitted

---

# 9. Study Registration

The Custodian registers a study.

Registration creates:

* Federation Study ID
* Custodian Organization
* Registration Timestamp

No study data is transferred during registration.

Ledger Writer:

Custodian

Generated Event:

StudyRegistered

---

# 10. Study Transfer

The federation protocol coordinates transfers.

The transfer engine performs the actual file transfer.

Workflow:

1. Consumer sends RequestTransfer.
2. Custodian validates permissions.
3. Custodian replies AcceptTransfer or RejectTransfer.
4. Protocol establishes a Transfer Session.
5. Transfer Engine opens a dedicated encrypted libp2p stream.
6. Transfer Engine performs chunking, retries, resume, and flow control.
7. Consumer verifies the Transfer Integrity Hash.
8. Consumer imports the study into Orthanc.
9. Consumer signs a Transfer Receipt.
10. Custodian verifies the receipt.
11. Custodian commits TransferCompleted to the consortium ledger.

Large binary payloads are never transmitted through the consortium ledger.

The protocol does not define chunk size, retransmission strategy, or stream management. Those responsibilities belong to the Transfer Engine.

---

# 11. Access Lifecycle

The following lifecycle represents the Custodian's view of the Consumer's permissions.

```text
NOT_SHARED

↓

GRANTED

↓

ACTIVE

↓

REVOKED

↓

DELETED
```

The Consumer maintains its own local state.

For example:

```text
NO_ACCESS

↓

PENDING_TRANSFER

↓

AVAILABLE

↓

DELETE_PENDING

↓

DELETED
```

If access is revoked:

The Consumer MUST remove the managed study.

The Consumer MUST generate a signed DeletionAcknowledged event.

The Consumer MUST notify the Custodian.

---

# 12. Ledger Ownership

Every ledger event has a single owning writer.

| Event                | Ledger Writer                                |
| -------------------- | -------------------------------------------- |
| StudyRegistered      | Custodian                                    |
| TransferRequested    | Consumer                                     |
| TransferAccepted     | Custodian                                    |
| TransferCompleted    | Custodian (after verifying Consumer receipt) |
| AccessGranted        | Custodian                                    |
| AccessRevoked        | Custodian                                    |
| DeletionAcknowledged | Consumer                                     |

This ownership model prevents conflicting ledger entries and establishes clear accountability.

---

# 13. Failure Handling

The protocol MUST tolerate:

* interrupted connections
* duplicate requests
* node restarts
* temporary network failures
* peer unavailability

Every command includes an Operation ID.

If a command with the same Operation ID is received multiple times, the receiver MUST return the original result without executing the operation again.

Commands MUST therefore be idempotent.

---

# 14. Integrity Verification

Every transfer includes:

* Federation Study ID
* Transfer Integrity Hash

The Consumer MUST calculate the SHA-256 hash after transfer.

If verification fails:

* import MUST be aborted,
* TransferFailed event MUST be generated,
* Custodian MUST be notified.

---

# 15. Consortium Ledger

The ledger records only federation events.

Examples include:

* StudyRegistered
* TransferCompleted
* AccessGranted
* AccessRevoked
* DeletionAcknowledged

The ledger MUST NOT contain:

* DICOM images
* Clinical reports
* Patient names
* Accession numbers
* Binary payloads
* Protected Health Information (PHI)

---

# 16. Security Requirements

Nodes MUST authenticate every peer.

All communication MUST be encrypted.

Every protocol message MUST be digitally signed.

Invalid signatures MUST terminate the request.

Replay attacks MUST be rejected.

Only trusted organizations MAY participate in the federation.

---

# 17. Protocol Versioning

Every node advertises its supported protocol version during the handshake.

Nodes with incompatible major versions MUST reject the connection.

Minor versions SHOULD remain backwards compatible.

Unknown optional message types SHOULD be ignored.

---

# 18. Future Extensions

The protocol intentionally reserves space for future capabilities.

Possible extensions include:

* Federated search
* FHIR interoperability
* AI workflow plugins
* Research collaboration
* Workflow notifications

Extensions MUST NOT break compatibility with Version 1.0.

---

# 19. Conformance

A MedMesh implementation conforms to this specification if it:

* Implements the defined connection lifecycle.
* Authenticates participating organizations.
* Implements all mandatory protocol commands.
* Generates all required protocol events.
* Verifies transfer integrity.
* Correctly records consortium ledger events.
* Implements access revocation and deletion acknowledgement.
* Supports idempotent command execution.
* Protects against replay attacks.

---

# 20. Summary

The MedMesh Federation Protocol defines a secure, implementation-independent contract for exchanging medical imaging studies between trusted healthcare organizations.

The protocol intentionally separates:

* Federation rules from implementation details.
* Commands from events.
* Communication from file transfer.
* Study storage from auditing.

By maintaining these boundaries, the protocol can evolve independently of the underlying technologies while remaining interoperable across all compliant MedMesh implementations.
