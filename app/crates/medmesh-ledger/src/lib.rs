//! Substrate adapter (submit/validate/sync) implementing `LedgerPort`. Milestone 7;
//! spike-first per ADR-0017. Never touches SQLite directly — persists its cursor via
//! `LedgerSyncPort`, wired in `medmesh-node`.
