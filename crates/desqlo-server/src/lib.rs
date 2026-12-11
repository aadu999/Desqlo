//! Desqlo server storage, authentication, CLI, and gateway primitives.

pub mod auth;
pub mod cli;
pub mod db;
pub mod relay;

pub use auth::{
    AppState, AuthError, AuthenticatedSession, OnlineDeviceState, PendingCeremony,
    SESSION_COOKIE_NAME, SESSION_TTL_SECS, STEPUP_WINDOW_SECS, ServerConfig, build_auth_router,
    hash_password, require_session, verify_password, verify_stepup_grant,
};
pub use db::{
    AdminUser, Database, DbError, DeviceRecord, PasskeyRecord, SessionRecord, unix_now_secs,
};
pub use relay::{AgentConnection, build_app_router, build_relay_router};
