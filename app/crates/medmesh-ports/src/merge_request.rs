//! In-memory pending-merge-request state (UC-17, ADR-0054-style scope decision: no schema
//! table, matching `medmesh-node::dispatch::PendingProposal`'s precedent for in-flight
//! negotiation state -- a restart loses it, re-triggerable by the operator). Shared between
//! `medmesh-node`'s dispatch coordinator (writes on inbound `RequestMerge`/`AcceptMerge`/
//! `RejectMerge`) and `medmesh-api`'s admin endpoints (reads/writes on an operator's
//! accept/reject decision), constructed once by `bootstrap` -- lives here (not in either crate)
//! since both need the same plain type and neither may depend on the other.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use medmesh_core::{FederationPatientId, NodeId, OperationId, OrganizationId};

/// A `RequestMerge` this node received (as counterparty) and hasn't yet accepted/rejected.
#[derive(Debug, Clone)]
pub struct PendingInboundMerge {
    pub initiator_node_id: NodeId,
    pub alias_patient_id: FederationPatientId,
    pub canonical_patient_id_candidate: FederationPatientId,
    pub requesting_org_id: OrganizationId,
    pub justification: String,
}

/// A `RequestMerge` this node sent (as initiator) and is awaiting `AcceptMerge`/`RejectMerge`
/// for. Tracked so an inbound `AcceptMerge` can be cross-checked against a merge this node's own
/// operator actually proposed, rather than blindly submitting `PatientMerged` (with this node as
/// writer/initiator) for whatever any peer claims to have accepted.
#[derive(Debug, Clone)]
pub struct PendingOutboundMerge {
    pub counterparty_node_id: NodeId,
    pub counterparty_org_id: OrganizationId,
    pub alias_patient_id: FederationPatientId,
    pub canonical_patient_id_candidate: FederationPatientId,
}

pub type PendingInboundMerges = Arc<Mutex<HashMap<OperationId, PendingInboundMerge>>>;
pub type PendingOutboundMerges = Arc<Mutex<HashMap<OperationId, PendingOutboundMerge>>>;
