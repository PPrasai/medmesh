//! REST admin/ops API (thin inbound adapter; contracts/openapi/admin_api.yaml). No business
//! logic — delegates to `medmesh-application`.

mod admin;
mod health;
mod metrics;

pub use admin::AdminState;
pub use health::HealthState;
pub use metrics::MetricsState;

/// The full admin API router: `/health` (unauthenticated) plus the mutating admin endpoints
/// (bearer-token-guarded, ADR-0012). `/metrics` is bound separately (`metrics::router`) on
/// `observability.metrics_bind_addr`, never on this port (`03_runtime.md`).
pub fn router(health_state: HealthState, admin_state: AdminState) -> axum::Router {
    health::router(health_state).merge(admin::router(admin_state))
}

/// The metrics-only router, bound to its own listener by `medmesh-node::bootstrap` when
/// `observability.metrics_enabled` is set.
pub fn metrics_router(metrics_state: MetricsState) -> axum::Router {
    metrics::router(metrics_state)
}
