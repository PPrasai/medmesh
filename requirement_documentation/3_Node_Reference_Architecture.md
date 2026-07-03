# MedMesh Node Reference Architecture

## Version 1.0

---

# 1. Purpose

This document defines the reference architecture for a MedMesh Node.

A MedMesh Node implements the MedMesh Federation Protocol, integrates with a local PACS, participates in the consortium ledger, and securely exchanges medical imaging studies with trusted organizations.

The architecture emphasizes modularity, resilience, and separation of concerns. It intentionally remains independent of any specific programming language, although the reference implementation is written in Rust.

---

# 2. Design Goals

The architecture is designed to:

* Implement the MedMesh Federation Protocol.
* Integrate with existing PACS systems without modifying them.
* Keep medical images under local organizational control unless explicitly shared.
* Separate business logic from infrastructure concerns.
* Support isolated testing of every subsystem.
* Remain operational during temporary network failures.
* Allow individual infrastructure components to be replaced independently.

---

# 3. Architectural Principles

## Single Responsibility

Each subsystem owns one responsibility.

Examples:

* Federation Protocol coordinates communication.
* Transfer Engine moves study data.
* Orthanc Adapter communicates with the PACS.
* Ledger Adapter communicates with the consortium ledger.

Subsystems do not duplicate responsibilities.

---

## Adapter-Based Architecture

Every external dependency is accessed through an adapter.

Examples include:

* Orthanc Adapter
* Ledger Adapter
* Transport Adapter
* Storage Adapter

This isolates business logic from implementation-specific technologies.

---

## Protocol-Driven Design

The Federation Protocol defines node behavior.

Internal modules implement the protocol rather than introducing alternative communication semantics.

---

## Local-First Operation

The node prioritizes uninterrupted local clinical workflows.

Temporary failures affecting federation connectivity MUST NOT interrupt local PACS operation.

Federation synchronization resumes automatically once connectivity is restored.

---

# 4. Node Operating Modes

A node may operate in one of the following modes.

## STARTING

The node is initializing internal components and verifying dependencies.

---

## LOCAL_ONLY

Local services are operational.

Available:

* Orthanc integration
* SQLite
* REST API
* Local audit history

Unavailable:

* Federation communication
* Consortium ledger synchronization
* New federation operations

The node automatically transitions to READY when federation connectivity is restored.

---

## READY

All required services are operational.

The node may participate fully in federation operations.

---

# 5. High-Level Architecture

```text
                         REST API
                            │
                            ▼
                Application Service Layer
                            │
      ┌─────────────────────┼─────────────────────┐
      ▼                     ▼                     ▼
 Federation Protocol   Transfer Engine     Ledger Adapter
      │                     │                     │
      ▼                     ▼                     ▼
 Transport Layer      Orthanc Adapter     Consortium Ledger
   (libp2p)                 │              (Substrate)
                             ▼
                        Local Orthanc
```

Business logic exists only within the Application Service Layer.

Infrastructure-specific behavior remains isolated behind adapters.

---

# 6. Core Components

## Application Service Layer

Coordinates all business workflows.

Responsibilities include:

* Processing local requests.
* Validating business rules.
* Coordinating protocol operations.
* Managing operation state.
* Scheduling federation activities.

---

## Federation Protocol

Implements the MedMesh Federation Protocol.

Responsibilities:

* Peer authentication.
* Session management.
* Command processing.
* Event generation.
* Protocol state management.

The protocol layer never communicates directly with Orthanc or the ledger.

---

## Transfer Engine

Responsible for secure peer-to-peer study transfer.

Responsibilities:

* Transfer session management.
* Streaming study data.
* Integrity verification.
* Transfer resumption.
* Retry handling.
* Progress reporting.

The Transfer Engine treats study data as opaque binary content and performs no DICOM-specific processing.

---

## Orthanc Adapter

Provides the exclusive interface to the local Orthanc instance.

Responsibilities:

* Study discovery.
* Exporting studies.
* Importing received studies.
* Deleting managed studies.
* Querying study metadata.

Orthanc remains the authoritative local repository for all medical images.

---

## Ledger Adapter

Communicates with the consortium ledger.

Responsibilities:

* Submit federation events.
* Verify ledger responses.
* Synchronize consortium state.
* Monitor ledger health.

Business rules remain outside the adapter.

---

## Transport Layer

Provides secure peer-to-peer communication.

Reference implementation:

libp2p.

Responsibilities:

* Peer discovery.
* Secure connections.
* Encrypted communication.
* Reliable message delivery.

Transport remains independent of healthcare concepts.

---

# 7. Study Transfer Pipeline

Large imaging studies are transferred using a local staging area.

Outbound transfer:

```text
Orthanc
    ↓
Local Spool Directory
    ↓
Transfer Engine
    ↓
Encrypted libp2p Stream
```

Inbound transfer:

```text
Encrypted libp2p Stream
    ↓
Transfer Engine
    ↓
Local Spool Directory
    ↓
Integrity Verification
    ↓
Orthanc Import
```

Using a local spool directory provides:

* Constant memory usage.
* Transfer resume capability.
* Crash recovery.
* Incremental integrity verification.
* Simplified cleanup.

---

# 8. Local Storage

Each node maintains local state independent of the consortium ledger.

Typical local data includes:

* Configuration
* Transfer sessions
* Pending federation operations
* Trusted peer cache
* Local audit cache
* Protocol state

Medical images remain stored exclusively within Orthanc.

The reference implementation uses SQLite for lightweight persistence.

---

# 9. Federation Operations

Federation operations are coordinated locally before being committed to the consortium ledger.

Typical lifecycle:

```text
NEW
    ↓
VALIDATED
    ↓
PENDING_LEDGER
    ↓
COMMITTED
    ↓
COMPLETED
```

Operations remain in the PENDING_LEDGER state whenever the ledger is temporarily unavailable.

No federation state change is considered complete until successfully committed to the consortium ledger.

---

# 10. External Systems

The node communicates with four external systems.

## Orthanc

Stores and manages DICOM studies.

---

## Consortium Ledger

Provides immutable federation history.

Reference implementation:

Substrate.

---

## Remote MedMesh Nodes

Participate in secure federation communication.

Communication occurs exclusively through the Federation Protocol.

---

## Local Administrator

Responsible for:

* Initial configuration.
* Certificate management.
* Consortium membership.
* Operational monitoring.

---

# 11. Public Interfaces

The node exposes a REST API for local administration and system integration.

Typical capabilities include:

* Register Study
* Grant Access
* Revoke Access
* View Transfer Status
* View Audit History
* Manage Trusted Organizations
* View Node Health

The REST API is not part of the federation protocol.

---

# 12. Background Services

Several services execute continuously.

## Peer Discovery

Maintains awareness of trusted federation peers.

---

## Ledger Synchronization

Maintains consistency with the consortium ledger.

---

## Transfer Manager

Supervises active transfer sessions.

Automatically resumes interrupted transfers where appropriate.

---

## Health Monitor

Continuously monitors:

* Orthanc connectivity.
* Ledger connectivity.
* Peer connectivity.
* Local storage.
* Background services.

---

# 13. Startup Sequence

```text
Load Configuration
        ↓
Initialize SQLite
        ↓
Connect to Orthanc
        ↓
Initialize Transport
        ↓
Attempt Ledger Connection
        ↓
Start Background Services
        ↓
Determine Operating Mode
        ↓
LOCAL_ONLY or READY
```

If federation dependencies are unavailable, the node enters LOCAL_ONLY mode rather than failing startup.

---

# 14. Shutdown Sequence

Graceful shutdown performs the following:

* Stop accepting new requests.
* Persist transfer state.
* Persist pending federation operations.
* Flush local caches.
* Disconnect peers.
* Close external connections.

The node MUST recover safely following unexpected termination.

---

# 15. Error Handling

Subsystem failures remain isolated wherever possible.

Examples:

* Orthanc unavailable → federation services continue where possible.
* Peer unavailable → local PACS continues operating.
* Ledger unavailable → federation operations enter PENDING_LEDGER until synchronization resumes.

Unexpected failures MUST NOT compromise study integrity or ledger consistency.

---

# 16. Security Model

The node assumes operation on an untrusted network.

Security principles include:

* Mutual authentication.
* End-to-end encryption.
* Digital signatures.
* Least privilege.
* Explicit trust relationships.
* Immutable audit history.

Unauthenticated peers MUST NOT participate in federation operations.

---

# 17. Extensibility

The architecture supports future extensions without modifying core business logic.

Examples include:

* Alternative PACS adapters.
* Alternative transport implementations.
* Alternative ledger implementations.
* FHIR interoperability.
* AI-assisted workflow plugins.
* Web administration interfaces.

New capabilities should be introduced through adapters.

---

# 18. Summary

The MedMesh Node Reference Architecture defines a modular implementation of the MedMesh Federation Protocol and Consortium Ledger.

By separating business logic, protocol behavior, data transfer, ledger interaction, and PACS integration into independent components, the architecture remains maintainable, testable, and resilient.

This layered, adapter-based design allows technologies such as Orthanc, libp2p, SQLite, and Substrate to evolve independently while preserving the behavior defined by the MedMesh specifications.

Together with the Product Overview, Federation Protocol, and Consortium Ledger specifications, this document completes the architectural foundation for the MedMesh reference implementation.
