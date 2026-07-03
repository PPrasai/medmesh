//! `GET /health` — unauthenticated per ADR-0012, bound separately from the mutating API
//! surface. Matches `openapi/admin_api.yaml`'s `Health` schema exactly.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use medmesh_core::NodeMode;
use serde::Serialize;

/// The node's current health snapshot. `peers` is a live count (M2 T4: `medmesh-node` updates
/// it as `medmesh-transport` connects/disconnects peers); `orthanc`/`ledger` stay down until
/// their adapters land in later milestones. `mode` is derived from `peers` at request time:
/// `LOCAL_ONLY` with none connected, `READY` with at least one (`STARTING` never applies once
/// this router is serving requests).
#[derive(Debug, Clone)]
pub struct HealthState {
    pub peers: Arc<AtomicU32>,
    pub orthanc_up: bool,
    pub ledger_up: bool,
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
            orthanc: if state.orthanc_up { "up" } else { "down" },
            ledger: if state.ledger_up { "up" } else { "down" },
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
