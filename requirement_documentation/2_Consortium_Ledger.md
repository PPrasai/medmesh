# MedMesh Consortium Ledger

**Version 1.0**

---

# 1. Purpose

The MedMesh Consortium Ledger provides a shared, tamper-evident record of significant cross-organization events occurring within the MedMesh Federation.

The ledger enables participating healthcare organizations to independently verify the history of shared imaging studies without relying on a centralized authority.

The ledger is **not** a medical record database, PACS, or document archive. Medical images remain under the control of each organization's local PACS.

Its sole responsibility is maintaining a verifiable, immutable history of federation activity.

---

# 2. Design Goals

The ledger is designed to:

* Establish a shared source of truth between participating organizations.
* Provide cryptographic proof of federation events.
* Support independent verification by every consortium member.
* Minimize shared information.
* Preserve patient privacy.
* Enable deterministic state reconstruction.
* Remain independent of any specific blockchain implementation.

The reference implementation uses Substrate, but the ledger model is intentionally technology-agnostic.

---

# 3. Design Principles

## Event-Sourced

The ledger is an append-only sequence of immutable events.

Existing events are never modified or deleted.

Current federation state is derived from the ordered event history.

---

## Minimal Shared State

Only information required for federation coordination is shared.

Medical images remain within local PACS systems.

---

## Privacy First

The ledger MUST NEVER contain:

* Patient names
* Patient identifiers
* Medical images
* Clinical reports
* Accession numbers
* Protected Health Information (PHI)

---

## Distributed Trust

Every consortium member maintains a complete copy of the ledger.

Every participant independently verifies ledger integrity.

No individual organization owns or controls federation history.

---

# 4. Ledger Model

The ledger records immutable federation events.

Example:

```text
StudyRegistered
        ↓
AccessGranted
        ↓
TransferRequested
        ↓
TransferCompleted
        ↓
AccessRevoked
        ↓
DeletionAcknowledged
```

The ledger does not store mutable study objects.

Instead, federation state is reconstructed from the ordered event stream.

---

# 5. Core Entities

## Organization

Represents a healthcare institution participating in the federation.

Attributes:

* Organization ID
* Public Key
* Membership Status
* Registration Timestamp

Organizations are immutable once registered.

---

## Node

Represents a MedMesh node operated by an organization.

Attributes:

* Node ID
* Organization ID
* Public Key
* Advertised Network Endpoint
* Status

Nodes authenticate protocol messages but do not own studies.

---

## Study Registration

Represents a study's federation identity.

Attributes:

* Federation Study ID
* Custodian Organization ID
* Registration Timestamp

The ledger stores no DICOM metadata or patient information.

---

# 6. Ledger Events

Only significant cross-organization events are committed.

## StudyRegistered

Creates a federation identity for a study.

Ledger Writer:

Custodian

---

## TransferRequested

Records that a Consumer requested access to a study.

Ledger Writer:

Consumer

---

## AccessGranted

Records that the Custodian granted access.

Ledger Writer:

Custodian

---

## TransferCompleted

Records successful completion of a study transfer.

The event contains:

* Federation Study ID
* Transfer Integrity Hash
* Consumer Transfer Receipt
* Consumer Digital Signature
* Custodian Digital Signature
* Completion Timestamp

The Consumer signs the Transfer Receipt after successfully verifying the transferred study.

The Custodian verifies the receipt before committing the event to the ledger.

This dual-signature model provides non-repudiation.

Ledger Writer:

Custodian

---

## AccessRevoked

Records that the Custodian revoked access.

Ledger Writer:

Custodian

---

## DeletionAcknowledged

Records that the Consumer deleted the managed copy after receiving a revocation request.

Ledger Writer:

Consumer

---

# 7. Ownership Rules

Every ledger event has exactly one submitting organization.

Events may reference signatures from multiple organizations, but only one organization commits the event.

This establishes clear ownership while preventing conflicting ledger history.

---

# 8. State Derivation

The ledger stores immutable events rather than mutable objects.

Every consortium member derives the current federation state by processing events in chronological order.

Example:

```text
StudyRegistered
        ↓
AccessGranted
        ↓
TransferCompleted
        ↓
AccessRevoked
        ↓
DeletionAcknowledged
```

Derived State:

* Study exists
* Consumer previously received access
* Access has been revoked
* Consumer acknowledged deletion

Every compliant implementation MUST derive the same state from the same event history.

---

# 9. Ledger Validation Rules

The ledger implementation MUST reject invalid state transitions.

The following invariants apply:

* A StudyRegistered event MUST exist before any other event references a Federation Study ID.
* A TransferRequested event MUST reference a registered study.
* An AccessGranted event MUST reference an existing TransferRequested event.
* A TransferCompleted event MUST reference a previously granted transfer.
* A valid Consumer Transfer Receipt MUST accompany every TransferCompleted event.
* An AccessRevoked event MUST reference an active access grant.
* A DeletionAcknowledged event MUST reference a previous AccessRevoked event.
* Duplicate events referencing the same operation MUST be rejected.

Implementations MAY maintain derived state or materialized views to efficiently validate these invariants, provided such optimizations do not alter the canonical event history.

---

# 10. Cryptographic Guarantees

Every ledger event MUST be digitally signed.

Where multiple organizations participate in a workflow, the ledger MAY require signatures from multiple parties.

TransferCompleted requires:

* Consumer signature proving successful receipt.
* Custodian signature proving acceptance of that receipt.

Every committed event is immutable.

Integrity is provided by the underlying ledger implementation.

---

# 11. Privacy Model

Medical data remains entirely outside the ledger.

The ledger MUST NOT store:

* DICOM files
* Image previews
* Reports
* Patient names
* Birth dates
* Accession numbers
* Study descriptions
* Protected Health Information

The ledger MAY store:

* Federation Study ID
* Organization IDs
* Event timestamps
* Protocol version
* Digital signatures
* Transfer Integrity Hash

These fields are sufficient to verify federation activity without exposing clinical information.

---

# 12. Failure Recovery

Every consortium member possesses the complete ledger history.

A recovering node reconstructs federation state by processing ledger events.

No centralized recovery service is required.

---

# 13. Consortium Membership

The reference implementation assumes a permissioned consortium.

Organizations are explicitly admitted by consortium governance.

Only trusted organizations may validate or participate in federation operations.

Future versions may define decentralized governance mechanisms.

---

# 14. Reference Implementation Mapping

The reference implementation maps this ledger model onto Substrate.

Substrate provides:

* Consensus
* Immutable storage
* Event ordering
* Signature verification
* Transaction validation

Implementation-specific optimizations, including cached derived state and runtime storage structures, are outside the scope of this specification.

---

# 15. System Invariants

Every conforming implementation MUST satisfy the following:

* Every study has exactly one Custodian.
* Every event has exactly one submitting organization.
* Every committed event is immutable.
* Every event is digitally signed.
* Federation Study IDs are globally unique.
* Protected Health Information never appears on the ledger.
* Federation state is deterministically derived from the event history.
* Invalid state transitions are rejected.
* All participating organizations derive identical federation state from identical ledger history.

---

# 16. Summary

The MedMesh Consortium Ledger serves as the federation's shared source of truth.

Rather than storing medical data, it records immutable, cryptographically verifiable events describing ownership, permissions, transfers, and lifecycle operations.

By combining an event-sourced model with deterministic state derivation and strong validation rules, the ledger provides a trustworthy audit history while preserving patient privacy and organizational autonomy.

The reference implementation uses Substrate to realize this design, but the ledger model itself remains independent of any specific blockchain technology.
