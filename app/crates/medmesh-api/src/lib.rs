//! REST admin/ops API (thin inbound adapter; contracts/openapi/admin_api.yaml). No business
//! logic — delegates to `medmesh-application`.

mod admin;
mod health;

pub use admin::AdminState;
pub use health::HealthState;

/// The full admin API router: `/health` (unauthenticated) plus the mutating admin endpoints
/// (bearer-token-guarded, ADR-0012).
pub fn router(health_state: HealthState, admin_state: AdminState) -> axum::Router {
    health::router(health_state).merge(admin::router(admin_state))
}
