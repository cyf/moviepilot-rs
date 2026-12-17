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

pub use host::{serve, serve_service};
pub use launch::{
    connect_or_start, connect_or_start_default, connect_service, start_daemon, LaunchSpec,
};

use moviepilot_core::{AppError, Result};
use std::path::PathBuf;

/// Keep this identifier aligned with the desktop's Tauri application identifier.
pub const APPLICATION_ID: &str = "org.moviepilot.desktop";

pub fn default_profile() -> Result<PathBuf> {
    if let Some(profile) = docker_profile() {
        return Ok(profile);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let data_dir = std::env::home_dir()
        .filter(|home| home.is_absolute())
        .map(|home| home.join(".local/share"));
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let data_dir = dirs::data_dir();
    data_dir
        .map(|path| path.join(APPLICATION_ID))
        .ok_or_else(|| AppError::new("profile_directory", "The operating system did not provide an application data directory. Choose an explicit --profile path."))
}

fn in_docker_container() -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("DOCKER_CONTAINER").is_some_and(|value| value == "true")
}

pub fn docker_profile() -> Option<PathBuf> {
    in_docker_container().then(|| PathBuf::from("/data"))
}

/// Select the registered service even while the service manager has it stopped.
pub fn installed_service() -> Option<(PathBuf, service::ServiceStatus)> {
    if in_docker_container() {
        return None;
    }
    let status = match service::status() {
        service::ServiceStatus::Unsupported => return None,
        service::ServiceStatus::NotInstalled if service::registration_exists() => {
            service::ServiceStatus::InstalledStopped
        }
        service::ServiceStatus::NotInstalled => return None,
        service::ServiceStatus::Unknown if !service::registration_exists() => return None,
        status => status,
    };
    service::machine_profile()
        .ok()
        .map(|profile| (profile, status))
}
