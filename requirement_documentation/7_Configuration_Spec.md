# 07_CONFIGURATION_SPEC.md (Final v2)

---

# 1. Purpose

This document defines all runtime configuration parameters required by a MedMesh node.

It ensures:

- Fully explicit system behavior
- No hidden defaults
- No environment-dependent ambiguity
- Deterministic node startup across all deployments

All configuration MUST be declared and validated at startup.

---

# 2. Design Principles

## 2.1 Explicit Configuration Only

The system MUST NOT rely on:

- implicit defaults
- hidden environment behavior
- hardcoded infrastructure values
- runtime-inferred configuration

---

## 2.2 Immutable After Startup

Configuration is immutable once the node starts.

Changes require a full restart.

---

## 2.3 Fail-Fast Validation

If configuration is invalid:

- the node MUST NOT start
- partial initialization is forbidden

---

## 2.4 Environment Isolation

Supported environments:

- development
- staging
- production
- test (fully mocked)

All environments share the same schema.

---

# 3. Configuration Resolution Order

Configuration values are resolved in strict precedence:

```
1. CLI arguments (highest priority)
2. Environment variables
3. config.toml (base configuration)
```

Rules:
- Lower layers are overridden by higher layers
- No silent merging of conflicting values
- Final resolved config MUST be fully materialized at startup

---

# 4. Configuration Categories

---

# 4.1 Node Identity

Defines the identity of the MedMesh node.

### Fields

- node_id (UUID)
- organization_id (UUID)
- node_private_key_source (see below)
- node_public_key

---

### 4.1.1 Private Key Source

Replaces legacy file-path-only design.

### Type

```
NodePrivateKeySource =
    FilePath(String)
  | EnvironmentVariable(String)
```

### Behavior

- FilePath → loads key from disk
- EnvironmentVariable → loads key from process environment
- Key MUST be materialized in memory before runtime starts

---

# 4.2 Networking

Defines P2P behavior.

### Fields

- listen_addresses (multiaddr list)
- bootstrap_peers (multiaddr list)
- connection_timeout_ms
- heartbeat_interval_ms

### Rules

- bootstrap_peers are optional for local-only mode
- node MUST support degraded startup without peers

---

# 4.3 Transport Limits

Controls DICOM transfer behavior.

### Fields

- max_concurrent_transfers
- max_transfer_bandwidth_bytes_per_sec
- chunk_size_bytes
- spool_directory_path

### Rules

- chunk_size MUST be consistent across federation
- spool_directory MUST be persistent and writable
- large transfers MUST NOT block control plane

---

# 4.4 PACS Integration

Defines local imaging system adapter.

### Fields

- pacs_backend_type (e.g., orthanc)
- pacs_base_url
- pacs_auth_token (optional)
- pacs_timeout_ms

### Rules

- PACS is treated as a black box
- authentication MUST be externalized

---

# 4.5 Ledger Integration

Defines consortium ledger connectivity.

### Fields

- ledger_rpc_url
- ledger_ws_url
- ledger_poll_interval_ms
- ledger_max_retries
- ledger_retry_backoff_ms

### Rules

- ledger may be temporarily unavailable
- system MUST support pending_operations queue during downtime

---

# 4.6 Storage

Defines local persistence layer.

### Fields

- sqlite_db_path
- migration_directory
- enable_wal_mode (boolean)

### Rules

- WAL mode SHOULD be enabled in production
- database path MUST be stable across restarts

---

# 4.7 Observability

Defines logging and metrics.

### Fields

- log_level (DEBUG | INFO | WARN | ERROR)
- log_format (json | pretty)
- metrics_enabled (boolean)
- metrics_port

---

# 4.8 Security

Defines transport and identity security.

### Fields

- tls_enabled (boolean)
- certificate_path
- private_key_path
- trusted_root_certs_path

---

# 4.9 Workflow Behavior

Controls distributed workflow execution.

### Fields

- workflow_retry_limit
- workflow_timeout_ms
- pending_operation_retry_interval_ms

---

# 4.10 Feature Flags

Controls staged rollout.

### Fields

- enable_transfer_engine
- enable_ledger_sync
- enable_audit_streaming

---

# 5. Validation Rules

At startup, the system MUST validate:

- all required fields exist
- all file paths are accessible (if applicable)
- all URLs are syntactically valid
- all keys can be loaded into memory
- all numeric values are within safe bounds
- multiaddrs are syntactically valid

If validation fails:

> The node MUST NOT start.

---

# 6. Runtime Behavior Rules

## 6.1 No Runtime Mutation

Configuration is immutable after startup.

---

## 6.2 No Hidden Defaults

All critical values MUST be explicitly provided.

---

## 6.3 Deterministic Startup

Given the same config inputs:

> The node MUST behave identically across environments.

---

# 7. Module Dependencies

Configuration is consumed by:

- medmesh-node
- medmesh-transport
- medmesh-transfer
- medmesh-pacs
- medmesh-ledger
- medmesh-storage
- medmesh-api

Configuration MUST NOT depend on any module.

---

# 8. Failure Modes

If configuration is invalid:

- node MUST fail fast
- no partial runtime state allowed
- no fallback defaults permitted

Only network or ledger unavailability may result in degraded mode.

---

# 9. Security Considerations

- secrets MUST NOT be logged
- private keys MUST be protected in memory
- filesystem permissions SHOULD be restricted
- TLS SHOULD be enabled in production deployments

---

# 10. Summary

This configuration system ensures MedMesh nodes are:

- deterministic
- explicitly configured
- environment-independent
- secure by default
- free of hidden runtime behavior

It completes the full specification layer required before implementation.

---

# 11. Final System State

At this point, the MedMesh specification suite is complete:

- Product Definition
- Protocol Specification
- Ledger Model
- Database Schema
- Node Architecture
- Module Contracts
- Implementation Plan
- Configuration Model

The system is now **implementation-ready**.