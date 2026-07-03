# MedMesh Module Contracts

## Version 2.0 (Final)

---

# 1. Purpose

This document defines the architectural contracts between the major modules of the MedMesh Reference Implementation.

Its purpose is to establish explicit ownership boundaries, dependency rules, and responsibilities before implementation begins.

This document intentionally avoids implementation-specific details such as Rust method signatures, concrete data structures, or database schemas. Those artifacts will be derived during implementation.

The contracts defined here are considered architectural invariants.

---

# 2. Architectural Principles

Every module MUST adhere to the following principles.

## Single Responsibility

Each module owns one clearly defined responsibility.

Business logic and infrastructure concerns must remain separated.

---

## Dependency Inversion

Business logic owns the abstractions.

Infrastructure modules implement those abstractions.

The domain must never depend directly on infrastructure implementations.

---

## Replaceable Infrastructure

The following technologies are implementation choices, not architectural requirements:

* Orthanc
* libp2p
* Substrate
* SQLite

Each must remain replaceable without modifying business logic.

---

## Explicit Boundaries

Communication between modules occurs only through documented contracts.

Modules must not access another module's internal implementation.

---

# 3. Cargo Workspace

The reference implementation SHOULD be organized as a Cargo workspace.

Suggested crates:

* medmesh-core
* medmesh-application
* medmesh-protocol
* medmesh-transport
* medmesh-transfer
* medmesh-pacs
* medmesh-ledger
* medmesh-storage
* medmesh-api
* medmesh-config
* medmesh-node

Additional crates MAY be introduced where justified, provided architectural responsibilities remain unchanged.

---

# 4. medmesh-core

## Purpose

Provide shared domain concepts used throughout the system.

## Responsibilities

* Domain identifiers
* Shared value objects
* Common protocol types
* Shared error categories
* Domain events
* Common result types

## Dependencies

None.

## Must Not

* Perform networking
* Access storage
* Know about Orthanc
* Know about Substrate
* Know about libp2p

## Guarantees

Provides a stable foundation shared by all other modules.

---

# 5. medmesh-application

## Purpose

Implement MedMesh business logic.

This crate coordinates federation workflows and owns the abstract interfaces used by infrastructure.

## Responsibilities

* Federation workflows
* Business rules
* Workflow recovery
* Validation
* Coordination
* Adapter interfaces

## Consumes

* REST commands
* Protocol events
* Ledger confirmations
* Local state

## Produces

* Workflow commands
* Transfer requests
* Ledger events
* Audit events

## Dependencies

May depend only on:

* medmesh-core

Infrastructure implementations are injected through interfaces.

## Must Not

* Use HTTP directly
* Use libp2p directly
* Access SQLite directly
* Access Orthanc directly
* Access Substrate directly

## Guarantees

Business logic remains independent from infrastructure.

---

# 6. medmesh-protocol

## Purpose

Implement the MedMesh Federation Protocol.

## Responsibilities

* Serialization
* Envelope validation
* Message authentication
* Replay protection
* Protocol version negotiation

## Consumes

* Domain commands
* Incoming transport payloads

## Produces

* Protocol messages
* Domain events

## Dependencies

May depend only on:

* medmesh-core

## Must Not

* Perform networking
* Access storage
* Execute workflows

## Guarantees

Protocol behavior remains deterministic and stateless.

---

# 7. medmesh-transport

## Purpose

Provide secure peer-to-peer communication.

## Responsibilities

* Peer discovery
* Authentication
* Connection lifecycle
* Secure channels
* Protocol multiplexing

## Consumes

* Outgoing protocol traffic
* Outgoing transfer traffic

## Produces

* Incoming protocol traffic
* Incoming transfer streams
* Peer lifecycle events

## Dependencies

May depend on:

* libp2p
* medmesh-core

## Must Not

* Interpret protocol semantics
* Understand DICOM
* Access SQLite
* Execute workflows

## Guarantees

* Secure authenticated communication
* Independent control and transfer channels
* Graceful reconnection
* Quality-of-Service isolation ensuring large study transfers cannot interfere with federation control traffic

---

# 8. medmesh-transfer

## Purpose

Transfer imaging studies between trusted organizations.

## Responsibilities

* Binary streaming
* Resume support
* Integrity verification
* Progress reporting

## Consumes

Staging artifacts supplied through the Application layer.

## Produces

* Verified study payloads
* Transfer completion events
* Transfer progress events

## Dependencies

May depend on:

* medmesh-core
* Transport abstractions

## Must Not

* Access Orthanc directly
* Interpret DICOM
* Submit ledger events
* Execute workflows

## Guarantees

* Bounded memory usage
* Recoverable transfers
* Verified payload integrity

---

# 9. medmesh-pacs

## Purpose

Provide an implementation of the PACS abstraction.

## Responsibilities

* Study discovery
* Export
* Import
* Deletion
* Metadata retrieval

## Consumes

Application service requests.

## Produces

Validated staging artifacts representing exported studies.

## Dependencies

May depend on:

* Orthanc
* medmesh-core
* Application interfaces

## Must Not

* Execute federation workflows
* Know about ledger operations
* Know about protocol semantics

## Guarantees

* Replaceable PACS implementation
* Mockable implementation
* Consistent staging artifacts

---

# 10. medmesh-ledger

## Purpose

Provide an implementation of the consortium ledger abstraction.

## Responsibilities

* Submit ledger events
* Query ledger state
* Monitor confirmations
* Synchronize local state

## Consumes

Ledger commands issued by the Application Service.

## Produces

Ledger confirmations and synchronization events.

## Dependencies

May depend on:

* Substrate
* medmesh-core
* Application interfaces

## Must Not

* Execute workflows
* Access Orthanc
* Interpret DICOM

## Guarantees

Ledger implementation remains replaceable.

---

# 11. medmesh-storage

## Purpose

Persist local operational state.

## Responsibilities

* Pending operations
* Workflow state
* Transfer state
* Audit cache
* Local metadata

## Consumes

Persistence requests from the Application Service.

## Produces

Recovered operational state.

## Dependencies

May depend on:

* SQLite
* medmesh-core
* Application interfaces

## Must Not

* Execute workflows
* Perform networking
* Access Orthanc
* Access the ledger

## Guarantees

Durable persistence supporting crash recovery.

---

# 12. medmesh-config

## Purpose

Load and validate runtime configuration.

## Responsibilities

* Configuration loading
* Validation
* Runtime settings

## Dependencies

None.

## Must Not

* Contact external systems
* Execute business logic

## Guarantees

Configuration is validated before node startup and remains immutable during runtime.

---

# 13. medmesh-api

## Purpose

Expose administrative and operational interfaces.

## Responsibilities

* HTTP endpoints
* Input validation
* Response generation
* Health reporting
* Audit access

## Dependencies

May depend on:

* medmesh-application

## Must Not

* Execute workflows
* Access infrastructure directly

## Guarantees

Thin transport layer with no business logic.

---

# 14. medmesh-node

## Purpose

Compose the complete MedMesh application.

## Responsibilities

* Dependency injection
* Startup sequencing
* Runtime supervision
* Graceful shutdown
* Background task management

## Dependencies

May depend on all workspace crates.

## Must Not

* Implement business rules
* Process protocol semantics
* Execute federation workflows

## Guarantees

Predictable lifecycle management and component composition.

---

# 15. Dependency Rules

The dependency direction MUST remain:

medmesh-core

↓

medmesh-application

↓

Application Interfaces

↑

Infrastructure Implementations

* medmesh-pacs
* medmesh-ledger
* medmesh-storage
* medmesh-transport

↓

medmesh-node

No dependency may violate this direction.

---

# 16. Cross-Cutting Requirements

Every module MUST support:

* Structured logging
* Consistent error handling
* Metrics
* Configuration validation
* Testing
* Auditability

These concerns should remain consistent across the workspace.

---

# 17. Architectural Invariants

The following invariants MUST always hold:

* Medical images never enter the consortium ledger.
* Protected Health Information never enters the consortium ledger.
* Business logic remains infrastructure-independent.
* Orthanc is replaceable.
* Substrate is replaceable.
* libp2p is replaceable.
* SQLite is replaceable.
* Large study transfers never interfere with federation protocol traffic.
* Every federation workflow is recoverable after node restart.
* Every infrastructure implementation communicates with the domain only through documented interfaces.

Violation of these invariants constitutes an architectural defect.

---

# 18. Summary

These module contracts define the responsibilities, ownership boundaries, dependency rules, and architectural guarantees for every major component of the MedMesh Reference Implementation.

Together with the Product Overview, Federation Protocol, Consortium Ledger, Node Reference Architecture, and Implementation Plan, they establish a complete architectural foundation from which implementation-specific Rust traits, repository layouts, database schemas, and API contracts can be derived.

Their purpose is to preserve architectural integrity throughout the lifetime of the project while allowing implementation details to evolve independently within well-defined module boundaries.
