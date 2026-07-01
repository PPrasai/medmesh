# MedMesh

## Product Overview

**Version:** 1.0

---

# 1. Executive Summary

MedMesh is a reference implementation of a consortium-managed federation protocol for medical imaging systems.

It demonstrates how independent healthcare organizations can securely exchange DICOM studies while maintaining a shared, tamper-evident audit ledger for cross-organization events.

The project intentionally integrates with existing PACS software rather than replacing it. Existing systems continue to manage medical images, while MedMesh provides secure communication, distributed identity, access lifecycle management, and verifiable auditing.

The primary goal of this project is to demonstrate the practical use of Rust, libp2p, and Substrate in solving a real distributed systems problem.

---

# 2. Problem Statement

Healthcare organizations frequently exchange medical imaging studies.

Examples include:

* Patient referrals
* Multi-site hospital networks
* Teleradiology
* Specialist consultations
* Research collaborations

Although DICOM standardizes medical images, collaboration between organizations remains fragmented.

Current workflows commonly rely on:

* Manual DICOM export/import
* VPN connections
* Secure email
* Portable media
* Vendor-specific integrations

Once a study leaves the originating organization, it is often difficult to answer important operational questions:

* Was the transfer completed successfully?
* Which organization currently has authorized access?
* Has access been revoked?
* Did the receiving organization acknowledge deletion?
* Can both organizations independently verify the same sequence of events?

MedMesh focuses on answering these questions.

---

# 3. Project Scope

MedMesh is **not**:

* A PACS
* A DICOM viewer
* A Vendor Neutral Archive (VNA)
* A blockchain medical record
* A cloud storage platform
* An AI diagnostic system

Instead, MedMesh is a federation layer that sits alongside existing PACS installations.

The first implementation targets Orthanc, but the architecture allows additional adapters in the future.

---

# 4. Design Principles

## Reuse Mature Software

Existing software already solves many healthcare problems well.

Orthanc stores DICOM studies.

DICOM libraries parse medical images.

SQLite or PostgreSQL store local application state.

MedMesh focuses only on the federation problem.

---

## Clear Separation of Responsibilities

Every component has a single responsibility.

Orthanc stores medical images.

libp2p transfers data securely.

Substrate maintains the consortium ledger.

MedMesh coordinates these components.

---

## Keep Patient Data Local

Patient images remain inside local PACS systems unless explicitly shared.

The consortium ledger never stores:

* DICOM images
* Patient names
* Accession numbers
* Clinical reports
* Other protected health information

---

## Build Around a Protocol

The federation protocol defines how organizations interact.

Individual technologies may evolve over time, but the protocol remains the foundation of the system.

---

# 5. System Overview

Each participating organization runs a MedMesh Node alongside its existing PACS.

The node communicates with:

* Local Orthanc instance
* Trusted MedMesh nodes
* Consortium ledger

Medical images are transferred directly between organizations using encrypted peer-to-peer communication.

The consortium ledger records only significant federation events.

Large binary medical images are never transferred through the ledger.

---

# 6. Core Features

## 6.1 Organization Identity

Every participating organization has a cryptographic identity.

For the reference implementation, consortium members are defined in the Substrate genesis configuration.

Organizations explicitly establish trust before exchanging studies.

Future implementations may introduce dynamic membership and governance.

---

## 6.2 Secure Study Exchange

Authorized users may securely transfer studies between trusted organizations.

Transfers are:

* authenticated
* encrypted
* integrity verified

The transfer itself occurs entirely off-chain using libp2p.

The ledger records only the outcome of the transfer.

---

## 6.3 Consortium Ledger

The consortium ledger records significant cross-organization events.

Examples include:

* Study Registered
* Transfer Requested
* Transfer Accepted
* Transfer Completed
* Access Granted
* Access Revoked
* Deletion Requested
* Deletion Acknowledged

The ledger provides a shared, immutable history that participating organizations can independently verify.

---

## 6.4 Study Identity

Each study has two identifiers.

### Federation Study ID

A MedMesh-generated UUID that uniquely identifies the study within the federation.

This identifier remains stable throughout the study's lifecycle.

### Transfer Integrity Hash

A SHA-256 hash calculated over the transferred payload.

This hash is used solely to verify transfer integrity.

It is not the primary identifier for the study.

---

## 6.5 Access Lifecycle Management

The originating organization is the custodian of every registered study.

Recipient organizations receive managed access.

If the custodian revokes access:

* the receiving MedMesh node removes the managed study from its local PACS,
* records a signed deletion acknowledgement,
* submits the acknowledgement to the consortium ledger.

MedMesh cannot prove that an organization has not created unauthorized copies outside the managed workflow.

However, it can provide verifiable evidence that compliant MedMesh nodes executed the requested lifecycle operations.

---

## 6.6 Orthanc Integration

The initial implementation supports Orthanc.

The Orthanc adapter is responsible for:

* detecting newly registered studies
* exporting studies for transfer
* importing received studies
* removing managed studies when access is revoked

Future adapters may support additional PACS implementations without changing the federation protocol.

---

# 7. Example Workflow

A district hospital refers a patient to a specialist hospital.

1. The study is registered with MedMesh.
2. The specialist hospital requests access.
3. Access is approved.
4. The study is transferred over libp2p.
5. The receiving node verifies the transfer integrity hash.
6. The study is imported into Orthanc.
7. A "Transfer Completed" event is recorded in the consortium ledger.
8. Months later, the originating hospital revokes access.
9. The receiving MedMesh node removes the managed study.
10. A signed deletion acknowledgement is written to the consortium ledger.

Both organizations now possess an identical, verifiable history of the study's federation lifecycle.

---

# 8. Technology Stack

The reference implementation intentionally uses technologies from the Parity ecosystem.

Rust

Implements the MedMesh Node.

libp2p

Provides encrypted peer-to-peer networking and study transfer.

Substrate

Implements the consortium ledger for shared federation events.

parity-scale-codec

Serializes protocol messages exchanged between MedMesh components where appropriate.

Orthanc

Provides DICOM storage and networking.

SQLite or PostgreSQL

Stores local node configuration, transfer state, and detailed local audit logs.

---

# 9. Out of Scope

The reference implementation will not include:

* Custom PACS implementation
* Image viewer
* AI-assisted diagnosis
* Clinical reporting
* FHIR integration
* RIS integration
* VNA functionality
* Cloud storage
* Public blockchain deployment

These are intentionally excluded to keep the project focused on the federation protocol.

---

# 10. Potential Future Extensions

The architecture intentionally allows future plugins such as:

* AI-assisted reporting
* Automated study routing
* FHIR interoperability
* Workflow notifications
* Federated research tools
* Analytics dashboards

These capabilities build upon the federation protocol but are independent of its core responsibilities.

---

# 11. Implementation Roadmap

### Milestone 1

Build two Rust nodes that discover each other and exchange authenticated messages using libp2p.

### Milestone 2

Implement secure file transfer over libp2p with integrity verification.

### Milestone 3

Integrate Orthanc to export and import DICOM studies through the transfer protocol.

### Milestone 4

Implement the consortium ledger using Substrate and record federation events.

### Milestone 5

Implement access lifecycle management and deletion acknowledgements.

### Milestone 6

Publish the protocol specification and architecture documentation.

---

# 12. Success Criteria

The reference implementation is considered successful if two Orthanc installations can:

* Establish trust
* Exchange a DICOM study securely
* Verify transfer integrity
* Record shared federation events in the consortium ledger
* Revoke access
* Produce a verifiable deletion acknowledgement

without relying on a centralized server or modifying the underlying PACS implementation.

---

# 13. Conclusion

MedMesh is a reference implementation demonstrating how existing medical imaging systems can participate in a consortium-managed federation.

By combining Rust, libp2p, and Substrate with mature healthcare software such as Orthanc, the project explores how distributed systems techniques can improve interoperability, auditing, and lifecycle management without replacing established clinical infrastructure.

The project is intentionally narrow in scope. Its objective is not to build another PACS, but to demonstrate a practical and well-architected federation protocol that other healthcare systems could build upon.
