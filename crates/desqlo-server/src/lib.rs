//! Desqlo server storage, authentication, CLI, and gateway primitives.

mod advisor;
pub mod auth;
pub mod cli;
pub mod db;
mod downlinks;
pub mod evidence;
mod recovery;
pub mod relay;
mod routing;
pub mod tasks;

pub use auth::{
    AppState, AuthError, AuthenticatedSession, LoginRateLimiter, OnlineDeviceState,
    PendingCeremony, RuntimeLimits, SESSION_COOKIE_NAME, SESSION_TTL_SECS, STEPUP_WINDOW_SECS,
    ServerConfig, SteppedUpSession, StepupStatus, build_auth_router, hash_password,
    require_session, stepup_status, verify_password, verify_stepup_grant,
};
pub use db::{
    AdminUser, Database, DbError, DeviceRecord, PasskeyRecord, SessionRecord, unix_now_secs,
};
pub use relay::{AgentConnection, build_app_router, build_relay_router};
