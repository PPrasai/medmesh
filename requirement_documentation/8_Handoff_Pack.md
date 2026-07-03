# MEDMESH CODEGEN HANDOFF PACK (FINAL v2)

---

# 1. Purpose

This document defines the **strict implementation contract** for generating the MedMesh Rust codebase.

It is the only authoritative source for:

- crate structure
- dependency rules
- module boundaries
- runtime constraints
- data flow rules
- AI code generation behavior

Any deviation is considered a **system design violation**.

---

# 2. Core Principle

The system MUST follow:

> Strict Hexagonal (Ports and Adapters) Architecture

Rules:
- All dependencies are unidirectional
- Core logic is isolated from infrastructure
- No crate may bypass defined ports

---

# 3. Workspace Structure

```
medmesh/
│
├── crates/
│   ├── medmesh-core
│   ├── medmesh-protocol
│   ├── medmesh-application
│   ├── medmesh-transport
│   ├── medmesh-transfer
│   ├── medmesh-pacs
│   ├── medmesh-ledger
│   ├── medmesh-storage
│   ├── medmesh-config
│   └── medmesh-node
│
├── Cargo.toml
└── README.md
```

---

# 4. Dependency Graph (STRICT)

```
medmesh-core
    ↑
medmesh-protocol
    ↑
medmesh-application
   ↑   ↑   ↑   ↑
transport pacs ledger storage config
    ↑
medmesh-node
```

---

## Forbidden Dependencies

- application → transport/pacs/ledger/storage ❌
- protocol → application ❌
- core → anything ❌
- ledger → storage ❌ (IMPORTANT FIX)

---

# 5. Crate Responsibilities

---

## 5.1 medmesh-core

### Contains:
- FederationStudyId
- OrganizationId
- PeerId
- TransferState
- AccessState
- Domain errors

### Rules:
- NO IO
- NO async
- NO networking

---

## 5.2 medmesh-protocol

### Contains:
- libp2p message envelopes
- serialization
- cryptographic signatures
- nonce / replay protection

### Depends on:
- medmesh-core only

---

## 5.3 medmesh-application

### Purpose:
Business orchestration layer (Sagas)

### Contains:
- workflow engines
- state machines
- ports (traits):

```
trait LedgerPort
trait PacsPort
trait TransferPort
trait StoragePort
```

### Rules:
- MUST NOT depend on infrastructure crates
- MUST only use traits

---

## 5.4 medmesh-transport

### Purpose:
libp2p control plane

### Rules:
- MUST isolate control vs transfer streams
- MUST NOT handle bulk DICOM payloads

---

## 5.5 medmesh-transfer

### Purpose:
Streaming engine for DICOM transfers

### Rules:
- MUST use stream or filesystem-based data flow
- MUST NOT load full files into memory
- MUST use:
  - tokio::io::AsyncRead
  - or spool directory references

---

## 5.6 medmesh-pacs

### Purpose:
Orthanc / PACS adapter

### Rules:
- Treat PACS as black box
- Export/import via staging directory or streams
- No domain logic inside adapter

---

## 5.7 medmesh-ledger

### Purpose:
Substrate / blockchain adapter

### RULE FIX (CRITICAL):

- MUST NOT access SQLite directly
- MUST NOT manage persistence

### Correct behavior:

- interacts via medmesh-application ports only
- cursor state is persisted via application → storage layer

---

## 5.8 medmesh-storage

### Purpose:
SQLite persistence layer (async)

### Contains:
- schema migrations
- repositories
- query layer (sqlx)

---

## 5.9 medmesh-config

### Purpose:
Runtime configuration system

### Contains:
- CLI + ENV + TOML resolution
- validation rules
- key loading abstraction

---

## 5.10 medmesh-node

### Purpose:
System composition root

### Contains:
- dependency injection
- runtime bootstrap
- lifecycle orchestration

### Rules:
- depends on ALL crates
- contains NO business logic

---

# 6. Data Flow Rules

## Allowed:

```
PACS → application → transfer → storage
Transport → application → workflows
Ledger → application → storage (via ports only)
```

## Forbidden:

- storage → application ❌
- ledger → storage ❌
- protocol → database ❌
- transfer → application internal logic ❌

---

# 7. Memory & Streaming Rules (CRITICAL)

## HARD CONSTRAINT:

```
MUST NOT load full DICOM studies into memory
```

### Allowed:
- filesystem paths (spool directory)
- streaming interfaces (AsyncRead / AsyncWrite)

### Forbidden:
- Vec<u8> full file buffering
- fs::read for large studies

---

# 8. Async Runtime Rules

- MUST use Tokio
- MUST NOT block async threads
- DB operations MUST be async (sqlx)
- transfer engine MUST run isolated tasks

---

# 9. Error Handling Rules

## Library crates:
- MUST use `thiserror`

## medmesh-node:
- MAY use `anyhow`

---

# 10. Serialization Rules

- MUST use Serde
- All protocol messages MUST include:
  - message_id
  - timestamp
  - nonce
  - signature
  - protocol_version

---

# 11. Testing Requirements

- unit tests (core)
- protocol encoding tests
- mocked PACS tests
- ledger simulation tests
- full node integration tests

---

# 12. Milestone Order

1. workspace + core types
2. libp2p bootstrap
3. protocol layer
4. application workflows
5. transfer engine
6. PACS adapter
7. ledger integration
8. full system integration

---

# 13. Code Generation Rules

When generating code:

- DO NOT infer missing architecture
- DO NOT merge crates
- DO NOT violate dependency graph
- DO NOT introduce hidden cross-layer coupling

If uncertain:

> STOP and request clarification

---

# 14. Final System Guarantee

This document guarantees:

- deterministic architecture
- strict hexagonal boundaries
- safe distributed execution
- AI-resistant structure drift prevention
- production-safe streaming constraints

---

# 15. Final Statement

This is the **complete implementation contract** for MedMesh.

It defines the only valid interpretation of the system during code generation.