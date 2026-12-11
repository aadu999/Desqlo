//! Platform GUI capture and input backends (compiled only with the `desktop` feature).

mod enigo_input;

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "linux")]
pub mod mutter;
#[cfg(target_os = "linux")]
mod pipewire;
#[cfg(target_os = "linux")]
pub mod portal;
#[cfg(target_os = "linux")]
pub mod x11;
