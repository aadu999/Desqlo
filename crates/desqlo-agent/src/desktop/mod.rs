//! Platform GUI capture and input backends (compiled only with the `desktop` feature).

mod enigo_input;

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(all(target_os = "linux", feature = "wayland"))]
pub mod mutter;
#[cfg(all(target_os = "linux", feature = "wayland"))]
mod pipewire;
#[cfg(all(target_os = "linux", feature = "wayland"))]
pub mod portal;
#[cfg(target_os = "linux")]
pub mod x11;
