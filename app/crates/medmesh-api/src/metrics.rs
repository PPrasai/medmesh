//! `GET /metrics` (M8 T2) — Prometheus text exposition, bound separately from the admin API on
//! `observability.metrics_bind_addr` (`03_runtime.md`: internal-network-only, never the public
//! admin port). Unauthenticated like `/health`, for the same reason: a scraper has no operator
//! token, and the surface carries only counts/gauges, never PHI.

use axum::extract::State;
use axum::routing::get;
use axum::Router;
use metrics_exporter_prometheus::PrometheusHandle;

#[derive(Clone)]
pub struct MetricsState {
    pub handle: PrometheusHandle,
}

async fn get_metrics(State(state): State<MetricsState>) -> String {
    state.handle.render()
}

pub fn router(state: MetricsState) -> Router {
    Router::new()
        .route("/metrics", get(get_metrics))
        .with_state(state)
}
