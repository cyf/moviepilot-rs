//! Persistent engine hosting shared by the desktop and `mpc` executables.
//!
//! A client starts a detached daemon when necessary, then uses authenticated
//! tarpc requests over an interprocess local socket. Closing clients has no
//! effect on the daemon's lifetime.
mod host;
mod launch;
mod logging;
mod private;
pub mod service;
#[cfg(windows)]
mod windows;

pub use host::{serve, serve_until};
pub use launch::{connect_or_start, connect_or_start_default, start_daemon, LaunchSpec};

use moviepilot_core::{AppError, Result};
use std::path::PathBuf;

/// Keep this identifier aligned with the desktop's Tauri application identifier.
pub const APPLICATION_ID: &str = "org.moviepilot.desktop";

pub fn default_profile() -> Result<PathBuf> {
    dirs::data_dir()
        .map(|path| path.join(APPLICATION_ID))
        .ok_or_else(|| AppError::new("profile_directory", "The operating system did not provide an application data directory. Choose an explicit --profile path."))
}

/// Return the machine profile when an installed boot service is already
/// running.  A client never starts a service profile: if its discovery file is
/// inaccessible (for example while the service account ACL is still being
/// provisioned), callers simply continue with their normal user profile.
pub fn running_service_profile() -> Option<PathBuf> {
    if service::status() != service::ServiceStatus::InstalledRunning {
        return None;
    }
    service::machine_profile().ok()
}
