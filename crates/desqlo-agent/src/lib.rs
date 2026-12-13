//! Desqlo desktop agent: Ed25519-enrolled daemon providing E2EE desktop, shell, and files.

pub mod aether;
pub mod capture;
pub mod config;
#[cfg(all(feature = "desktop", any(target_os = "linux", target_os = "macos")))]
pub mod desktop;
mod discovery;
pub mod enroll;
pub mod files;
pub mod input;
pub mod keymap;
pub mod main_thread;
mod monitor;
mod pacing;
pub mod semantic;
pub mod service;
pub mod session;
pub mod shell;
pub mod tile_encoder;
pub mod visual;

pub use aether::AetherRuntime;
pub use capture::{
    CaptureBackend, DesktopBackends, DesktopEnv, DesktopLost, RawFrame, capabilities,
    probe_desktop_backends, probe_desktop_backends_with,
};
pub use config::AgentConfig;
pub use discovery::local_inventory;
pub use enroll::enroll_agent;
pub use files::FilesHandler;
pub use input::{InputBackend, InputEvent, MouseButton};
pub use semantic::{ObservedEnvironment, SemanticObserver, SystemSemanticObserver};
pub use service::install_user_service;
pub use session::AgentRuntime;
pub use shell::{ShellEvent, ShellManager};
pub use tile_encoder::{EncodedTile, TileEncoder};
