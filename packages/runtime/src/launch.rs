use crate::private;
#[cfg(windows)]
use crate::windows::Process;
use moviepilot_core::{
    control::{self, Client},
    AppError, Result,
};
use serde::{Deserialize, Serialize};
#[cfg(not(windows))]
use std::process::Child as Process;
#[cfg(any(not(windows), test))]
use std::process::{Command, Stdio};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(15);
const FAILURE_FILE: &str = "startup-failure.json";

/// The daemon entry point in an installed executable. `args` excludes --profile;
/// the launcher appends the canonical profile path as a separate OS argument.
pub struct LaunchSpec {
    pub executable: PathBuf,
    pub args: Vec<OsString>,
}

impl LaunchSpec {
    /// Check for a launchable installation or an existing daemon without starting one.
    pub fn available(&self, profile: &Path) -> bool {
        validate(self).is_ok() || control::is_running(profile).is_ok_and(|running| running)
    }

    pub fn installed() -> Result<Self> {
        let current = std::env::current_exe()?;
        let executable = current.with_file_name(format!("mpd{}", std::env::consts::EXE_SUFFIX));
        #[cfg(target_os = "linux")]
        let executable = if current.file_name().is_some_and(|name| name == "mpg") {
            // The AppImage mount ends with the desktop process. Use the ZIP's
            // sibling executable so the daemon and its resources stay available.
            std::env::var_os("APPIMAGE")
                .map(std::path::PathBuf::from)
                .filter(|image| image.is_absolute() && image.is_file())
                .map(|image| image.with_file_name("mpd"))
                .unwrap_or(executable)
        } else {
            executable
        };
        Ok(Self {
            executable,
            args: Vec::new(),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Failure {
    pid: u32,
    code: String,
    retryable: bool,
}

pub(crate) fn clear_failure(profile: &Path) {
    let path = profile.join("run").join(FAILURE_FILE);
    if private::regular(&path).is_ok() {
        let _ = std::fs::remove_file(path);
    }
}

pub(crate) fn publish_failure(profile: &Path, error: &AppError) {
    use std::io::Write;
    let path = profile.join("run").join(FAILURE_FILE);
    // Only a daemon holding the profile lease calls this. No request values or
    // provider messages enter the launcher's diagnostic side channel.
    clear_failure(profile);
    let failure = Failure {
        pid: std::process::id(),
        code: error.code.clone(),
        retryable: error.retryable,
    };
    if let Ok(bytes) = serde_json::to_vec(&failure) {
        if let Ok(mut file) = private::append(&path) {
            let _ = file.write_all(&bytes).and_then(|_| file.sync_all());
        }
    }
}

fn failure(profile: &Path, pid: u32) -> Option<AppError> {
    let failure: Failure =
        serde_json::from_slice(&private::read(&profile.join("run").join(FAILURE_FILE), 4096).ok()?)
            .ok()?;
    if failure.pid != pid
        || failure.code.is_empty()
        || failure.code.len() > 64
        || !failure
            .code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return None;
    }
    let mut error = AppError::new(&failure.code, "The daemon could not start. Review this profile's logs/daemon.YYYY-MM-DD.log for its error code, and resolve any pending offline recovery before retrying.");
    error.retryable = failure.retryable;
    Some(error)
}

fn validate(launch: &LaunchSpec) -> Result<()> {
    if !launch.executable.is_absolute() || !launch.executable.is_file() {
        return Err(AppError::new(
            "daemon_executable",
            "Install mpd in the same directory as the MoviePilot client.",
        ));
    }
    Ok(())
}

#[cfg(any(not(windows), test))]
fn command(profile: &Path, launch: &LaunchSpec) -> Result<Command> {
    validate(launch)?;
    let mut command = Command::new(&launch.executable);
    command
        .args(&launch.args)
        .arg("--profile")
        .arg(profile)
        .current_dir(profile)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Only the async-signal-safe setsid syscall runs between fork and exec.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    Ok(command)
}

fn spawn(profile: &Path, launch: &LaunchSpec) -> Result<Process> {
    validate(launch)?;
    #[cfg(windows)]
    let result = crate::windows::spawn(profile, launch);
    #[cfg(not(windows))]
    let result = command(profile, launch)?.spawn();
    result.map_err(|_| AppError::new("daemon_start", "The daemon executable could not start. Check its installation and filesystem permissions."))
}

async fn ready(profile: &Path) -> Result<Option<Client>> {
    let Ok(client) = Client::connect(profile) else {
        return Ok(None);
    };
    let status = match tokio::time::timeout(Duration::from_secs(1), client.status()).await {
        Ok(Ok(status)) => status,
        _ => return Ok(None),
    };
    if status.version != env!("CARGO_PKG_VERSION") {
        return Err(AppError::new("daemon_version", "The running daemon belongs to another application version. Stop it with the matching mpc client before restarting this version."));
    }
    match status.state.as_str() {
        "running" | "setup_required" => Ok(Some(client)),
        "starting" => Ok(None),
        _ => Err(AppError::retryable(
            "daemon_stopping",
            "The daemon is stopping. Wait for it to finish before starting it again.",
        )),
    }
}

fn reap(child: Option<Process>) {
    if let Some(mut child) = child {
        // The waiting thread owns the OS process handle. It never controls the
        // daemon's lifetime, and client process exit does not kill the child.
        let _ = std::thread::Builder::new()
            .name("daemon-reaper".into())
            .spawn(move || {
                let _ = child.wait();
            });
    }
}

/// Attach or start one daemon. This performs readiness reads only and never
/// replays an application mutation after an uncertain connection failure.
pub async fn connect_or_start(profile: &Path, launch: &LaunchSpec) -> Result<Client> {
    std::fs::create_dir_all(profile)?;
    let profile = profile.canonicalize()?;
    if let Some(client) = ready(&profile).await? {
        return Ok(client);
    }
    let mut child = if control::is_running(&profile)? {
        None
    } else {
        Some(spawn(&profile, launch)?)
    };
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    loop {
        match ready(&profile).await {
            Ok(Some(client)) => {
                reap(child);
                return Ok(client);
            }
            Err(error) => {
                reap(child);
                return Err(error);
            }
            Ok(None) => {}
        }
        if let Some(process) = child.as_mut() {
            if process.try_wait()?.is_some() && !control::is_running(&profile)? {
                let error = failure(&profile, process.id()).unwrap_or_else(|| AppError::new("daemon_start", "The daemon exited before it was ready. Review this profile's logs/daemon.YYYY-MM-DD.log."));
                return Err(error);
            }
        }
        if Instant::now() >= deadline {
            reap(child);
            return Err(AppError::retryable("daemon_start_timeout", "The daemon did not become ready within 15 seconds. Check mpc daemon status and this profile's daily daemon log before retrying."));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub async fn start_daemon(profile: &Path, launch: &LaunchSpec) -> Result<Client> {
    connect_or_start(profile, launch).await
}

pub async fn connect_service(
    profile: &Path,
    status: crate::service::ServiceStatus,
) -> Result<Client> {
    if status == crate::service::ServiceStatus::InstalledStopped {
        return Err(AppError::new(
            "service_stopped",
            "The MoviePilot service is stopped. Start it with the system service manager.",
        ));
    }
    let client = Client::connect_service(profile).map_err(|error| {
        if error.code == "control_permissions" {
            AppError::new("control_permissions", "The MoviePilot service is unavailable to this user. Check service readiness and membership in the MoviePilot group.")
        } else {
            error
        }
    })?;
    let daemon = client.status().await?;
    if daemon.version != env!("CARGO_PKG_VERSION") {
        return Err(AppError::new(
            "daemon_version",
            "The running MoviePilot service belongs to another application version.",
        ));
    }
    Ok(client)
}

/// Connect a default GUI or CLI client to the registered service or its user profile.
pub async fn connect_or_start_default(
    profile: &Path,
    launch: &LaunchSpec,
) -> Result<(PathBuf, Client)> {
    if let Some((machine, status)) = crate::installed_service() {
        let client = connect_service(&machine, status).await?;
        return Ok((machine, client));
    }
    let client = connect_or_start(profile, launch).await?;
    Ok((profile.to_path_buf(), client))
}

#[cfg(test)]
#[path = "../tests/unit/launch.rs"]
mod tests;
