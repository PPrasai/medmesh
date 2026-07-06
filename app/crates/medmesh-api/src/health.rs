//! `GET /health` — unauthenticated per ADR-0012, bound separately from the mutating API
//! surface. Matches `openapi/admin_api.yaml`'s `Health` schema exactly.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use medmesh_core::NodeMode;
use serde::Serialize;

/// The node's current health snapshot. `peers` is a live count (M2 T4: `medmesh-node` updates
/// it as `medmesh-transport` connects/disconnects peers); `ledger_up` is a live flag
/// (`medmesh-node`'s UC-9 background poll of `LedgerPort::is_available`); `orthanc_up` is a
/// live flag too (M8 T2's Health Monitor background poll of `PacsPort::discover`, mirroring the
/// ledger poll -- `false` until the first poll completes). `mode` is derived from `peers` only
/// (not `ledger_up`, per M2's existing contract): `LOCAL_ONLY` with none connected, `READY`
/// with at least one (`STARTING` never applies once this router is serving requests). Whether
/// the federation mode should ALSO fold in ledger reachability is `01_use_cases.md` UC-9's
/// still-open question -- deliberately not decided here, since it would flip every existing
/// peers-only health assertion.
#[derive(Debug, Clone)]
pub struct HealthState {
    pub peers: Arc<AtomicU32>,
    pub orthanc_up: Arc<AtomicBool>,
    pub ledger_up: Arc<AtomicBool>,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    mode: NodeMode,
    orthanc: &'static str,
    ledger: &'static str,
    peers: u32,
}

impl From<&HealthState> for HealthResponse {
    fn from(state: &HealthState) -> Self {
        let peers = state.peers.load(Ordering::Relaxed);
        Self {
            mode: if peers > 0 {
                NodeMode::Ready
            } else {
                NodeMode::LocalOnly
            },
            orthanc: if state.orthanc_up.load(Ordering::Relaxed) {
                "up"
            } else {
                "down"
            },
            ledger: if state.ledger_up.load(Ordering::Relaxed) {
                "up"
            } else {
                "down"
            },
            peers,
        }
    }
}

async fn get_health(State(state): State<HealthState>) -> Json<HealthResponse> {
    Json((&state).into())
}

/// Builds the admin API router. Only `/health` exists in Milestone 1 (01_foundation.md: "Out
/// of scope: ... auth on mutating endpoints (health only)" — there are no mutating endpoints
/// yet either).
pub fn router(state: HealthState) -> Router {
    Router::new()
        .route("/health", get(get_health))
        .with_state(state)
}
