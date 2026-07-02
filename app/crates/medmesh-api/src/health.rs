//! `GET /health` — unauthenticated per ADR-0012, bound separately from the mutating API
//! surface. Matches `openapi/admin_api.yaml`'s `Health` schema exactly.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use medmesh_core::NodeMode;
use serde::Serialize;

/// The node's current health snapshot. Milestone 1 has no PACS/ledger/transport adapters
/// wired yet, so `orthanc`/`ledger`/`peers` are always reported down/zero and `mode` is
/// always `LocalOnly` — computed for real once those adapters land (later milestones).
#[derive(Debug, Clone, Copy)]
pub struct HealthState {
    pub mode: NodeMode,
    pub orthanc_up: bool,
    pub ledger_up: bool,
    pub peers: u32,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    mode: NodeMode,
    orthanc: &'static str,
    ledger: &'static str,
    peers: u32,
}

impl From<HealthState> for HealthResponse {
    fn from(state: HealthState) -> Self {
        Self {
            mode: state.mode,
            orthanc: if state.orthanc_up { "up" } else { "down" },
            ledger: if state.ledger_up { "up" } else { "down" },
            peers: state.peers,
        }
    }
}

async fn get_health(State(state): State<HealthState>) -> Json<HealthResponse> {
    Json(state.into())
}

/// Builds the admin API router. Only `/health` exists in Milestone 1 (01_foundation.md: "Out
/// of scope: ... auth on mutating endpoints (health only)" — there are no mutating endpoints
/// yet either).
pub fn router(state: HealthState) -> Router {
    Router::new()
        .route("/health", get(get_health))
        .with_state(state)
}
