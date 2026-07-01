# MedMesh Reference Implementation Plan

## Version 1.0

---

# 1. Purpose

This document defines the implementation roadmap for the MedMesh Reference Implementation.

Its purpose is to transform the architectural specifications into a working, incrementally developed Rust codebase while continuously validating the architecture through executable software.

The implementation follows the specifications defined in:

* 00 Product Overview
* 01 Federation Protocol
* 02 Consortium Ledger
* 03 Node Reference Architecture

These documents remain the authoritative source of architectural truth.

---

# 2. Implementation Principles

The implementation follows these principles:

* Every milestone produces working software.
* Development progresses through vertical, end-to-end capabilities.
* Architectural boundaries are preserved throughout implementation.
* External dependencies are introduced only when required.
* Every completed capability is independently testable.
* New functionality must not require redesigning previously completed milestones.

---

# 3. Development Milestones

---

## Milestone 1 — Project Foundation

### Objective

Establish the development foundation for the MedMesh node.

### Scope

* Cargo workspace
* Repository structure
* Rust crate organization
* Configuration loading
* Structured logging
* SQLite initialization
* REST health endpoint

### Deliverables

* Multi-crate Cargo workspace
* Build system
* Configuration loader
* SQLite initialization
* Health endpoint
* Logging framework
* Development tooling

### Design Notes

The workspace should reflect the architectural boundaries defined in the Node Reference Architecture.

Local persistence should assume crash recovery from the beginning. Tables supporting pending operations should be designed for resumable workflows rather than one-shot execution.

### Acceptance Criteria

* Project builds successfully.
* Node starts successfully.
* SQLite initializes automatically.
* Configuration validation succeeds.
* Health endpoint reports READY.
* Workspace supports adding additional crates without restructuring.

### Out of Scope

* Networking
* Protocol
* Orthanc
* Consortium Ledger

---

## Milestone 2 — Peer Networking

### Objective

Enable authenticated communication between MedMesh nodes.

### Scope

* libp2p integration
* Peer discovery
* Secure identity
* Connection lifecycle
* Transport abstraction

### Deliverables

* Transport layer
* Peer discovery
* Authenticated handshake
* Connection management

### Design Notes

Reserve dedicated libp2p protocols for different traffic classes.

Control protocol:

`/medmesh/protocol/1.0.0`

Future binary transfer protocol:

`/medmesh/transfer/1.0.0`

Although only the control protocol is implemented during this milestone, the transport architecture should anticipate the future separation.

### Acceptance Criteria

* Two nodes discover each other.
* Secure connections established.
* Reconnection succeeds after temporary interruption.
* Peer lifecycle events handled correctly.

---

## Milestone 3 — Federation Protocol

### Objective

Implement the MedMesh Federation Protocol.

### Scope

* Protocol messages
* Message envelope
* Serialization
* Authentication
* Validation
* Replay protection
* Protocol state machine

### Deliverables

* Protocol library
* Message handlers
* Serialization layer
* Protocol tests

### Acceptance Criteria

* Authenticated messages exchanged successfully.
* Invalid messages rejected.
* Replay attacks prevented.
* Protocol version negotiation implemented.

---

## Milestone 4 — Orthanc Integration

### Objective

Integrate the node with Orthanc while maintaining complete isolation from business logic.

### Scope

* Orthanc Adapter
* Study discovery
* Export
* Import
* Managed deletion
* Metadata queries

### Deliverables

* Orthanc Adapter
* PACS abstraction trait
* Mock PACS implementation
* Integration tests

### Design Notes

Business logic must depend only on the PACS abstraction.

The Orthanc implementation remains replaceable.

The mock implementation should enable testing without requiring a running Orthanc instance.

### Acceptance Criteria

* Study discovery succeeds.
* Export succeeds.
* Import succeeds.
* Mock implementation passes integration tests.

---

## Milestone 5 — Study Transfer

### Objective

Transfer imaging studies securely between organizations.

### Scope

* Transfer Engine
* Spool directory
* Streaming
* Resume support
* Integrity verification

### Deliverables

* Transfer Engine
* Streaming implementation
* Progress tracking
* Resume logic
* Integrity verification

### Design Notes

Large studies must never be fully loaded into memory.

Transfers operate through a local spool directory.

Binary transfer occurs exclusively over:

`/medmesh/transfer/1.0.0`

The control protocol remains responsive throughout large transfers.

### Acceptance Criteria

* Large studies transfer successfully.
* Interrupted transfers resume.
* Hash verification succeeds.
* Memory usage remains bounded.

---

## Milestone 6 — Consortium Ledger

### Objective

Record federation events on the consortium ledger.

### Scope

* Substrate integration
* Ledger Adapter
* Event submission
* Event validation
* Synchronization

### Deliverables

* Ledger client
* Event publishing
* Event synchronization

### Acceptance Criteria

* Events committed successfully.
* Invalid events rejected.
* Pending operations synchronize automatically after recovery.
* Ledger history remains consistent.

---

## Milestone 7 — Federation Workflow

### Objective

Implement complete federation workflows.

### Scope

* Register Study
* Request Access
* Grant Access
* Transfer Study
* Revoke Access
* Deletion Acknowledgement

### Deliverables

* End-to-end workflow
* Workflow recovery
* Audit validation

### Acceptance Criteria

* Complete workflow succeeds.
* Workflow survives node restart.
* Ledger history matches workflow execution.
* Deletion acknowledgements processed correctly.

---

## Milestone 8 — Operational Readiness

### Objective

Improve resilience and observability.

### Scope

* Health monitoring
* Metrics
* Administrative API
* Audit history
* Operational diagnostics

### Deliverables

* Monitoring endpoints
* Audit API
* Diagnostic reporting

### Acceptance Criteria

* Operational status visible.
* Audit history accessible.
* Failures reported clearly.

---

## Milestone 9 — Hardening

### Objective

Prepare the reference implementation for publication.

### Scope

* Refactoring
* Documentation
* Performance
* Testing
* Security review

### Deliverables

* Stable release
* Updated documentation
* Performance baseline
* Test reports

### Acceptance Criteria

* All automated tests pass.
* Documentation complete.
* No known critical defects.
* Reference implementation ready for public release.

---

# 4. Architecture Preservation

Implementation must preserve the architectural boundaries defined by the design documents.

In particular:

* Business logic must not depend directly on Orthanc.
* Business logic must not depend directly on Substrate.
* Business logic must not depend directly on libp2p.
* External technologies communicate only through adapters.
* Module responsibilities remain unchanged throughout implementation.

Architectural improvements discovered during implementation should be documented separately before being adopted.

---

# 5. Definition of Done

A milestone is complete only when:

* All acceptance criteria are satisfied.
* Code builds successfully.
* Automated tests pass.
* Documentation is updated.
* Public interfaces are documented.
* No placeholder implementations remain.
* Architectural boundaries remain intact.

---

# 6. AI-Assisted Development

Implementation will be performed using AI-assisted engineering.

Each implementation task should:

* Focus exclusively on the current milestone.
* Respect architectural boundaries.
* Avoid implementing future milestones.
* Generate appropriate tests.
* Preserve module independence.

If architectural ambiguity is encountered, implementation should pause until the ambiguity is resolved rather than introducing undocumented behavior.

---

# 7. Development Workflow

Each milestone follows the same process:

1. Review the architecture documents.
2. Review module contracts.
3. Implement only the approved scope.
4. Write unit and integration tests.
5. Validate against acceptance criteria.
6. Refactor where necessary.
7. Update documentation.
8. Commit a stable checkpoint.

No subsequent milestone begins until the current milestone satisfies its Definition of Done.

---

# 8. Future Work

The reference implementation intentionally excludes:

* Production deployment tooling
* High-availability clustering
* Multi-region federation
* FHIR interoperability
* AI-assisted clinical workflows
* Alternative PACS implementations
* Advanced governance
* Web administration interface

These capabilities may be explored after the reference implementation reaches maturity.

---

# 9. Summary

The MedMesh Reference Implementation is built as a sequence of independently verifiable capabilities.

Each milestone strengthens the implementation while validating the architectural assumptions established by the Product Overview, Federation Protocol, Consortium Ledger, and Node Reference Architecture.

This incremental approach minimizes implementation risk, supports AI-assisted engineering, and ensures that architectural correctness is continuously demonstrated through working software.
