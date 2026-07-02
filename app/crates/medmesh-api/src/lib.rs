//! REST admin/ops API (thin inbound adapter; contracts/openapi/admin_api.yaml). No business
//! logic — delegates to `medmesh-application`.

mod health;

pub use health::{router, HealthState};
