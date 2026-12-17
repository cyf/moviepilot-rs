//! Privileged boot-service registration for the persistent daemon.
//!
//! A boot service keeps one machine-profile daemon running before anyone signs
//! in. Definition builders here are pure and compile on every host, so a
//! Windows developer can generate and unit-test the systemd, OpenRC and
//! LaunchDaemon outputs. Side effects happen only inside `install` and
//! `uninstall`, and both re-read authoritative state afterwards: an action is
//! never reported as successful without a following typed status.
mod account;
mod linux;
mod macos;
mod windows;
#[cfg(windows)]
mod windows_service;

/// Run the current process as the registered Windows boot service. On other
/// platforms the service manager starts `mpd` in the foreground.
#[cfg(windows)]
pub use windows_service::run as run_windows_service;
#[cfg(not(windows))]
pub fn run_windows_service(_profile: &Path) -> Result<()> {
    Err(AppError::new(
        "service_unsupported",
        "The service dispatcher is only available on Windows. Use `mpd` under systemd, OpenRC or launchd.",
    ))
}

use moviepilot_core::{AppError, Result};
use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Windows service name. The service control manager automatically creates the
/// matching virtual service account when the service is registered.
pub const WINDOWS_SERVICE_NAME: &str = "moviepilot";
/// Windows service display name shown by `services.msc`.
pub const WINDOWS_DISPLAY_NAME: &str = "MoviePilot Daemon";
/// Virtual service account used by the Windows boot service.
pub const WINDOWS_SERVICE_ACCOUNT: &str = "NT SERVICE\\moviepilot";
/// Linux unit and init-script name.
pub const LINUX_SERVICE_NAME: &str = "moviepilot";
/// Dedicated Linux service user referenced by the unit and init script.
pub const LINUX_USER: &str = "moviepilot";
/// Dedicated Linux service group.
pub const LINUX_GROUP: &str = "moviepilot";
/// macOS LaunchDaemon label shared by install, status and removal.
pub const MACOS_SERVICE_NAME: &str = "rs.moviepilot";
/// Dedicated macOS daemon account referenced by the LaunchDaemon plist.
pub const MACOS_USER: &str = "_moviepilot";
/// Dedicated macOS daemon group.
pub const MACOS_GROUP: &str = "_moviepilot";
/// Short description written into every generated definition.
pub const SERVICE_DESCRIPTION: &str = "MoviePilot Desktop background engine";
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Windows,
    Linux,
    MacOS,
    Other,
}

/// Init environment that owns machine startup on the current host.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InitSystem {
    ServiceControlManager,
    Systemd,
    Procd,
    Openrc,
    Launchd,
    Unsupported,
}

/// Authoritative boot-service state read back from the service manager.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    NotInstalled,
    InstalledStopped,
    InstalledRunning,
    PendingApproval,
    Unsupported,
    Unknown,
}

/// Everything a definition builder needs, kept free of I/O so builders stay
/// pure. `daemon_arguments` excludes `--profile`; builders append the canonical
/// machine profile as separate arguments, mirroring the interactive launcher.
pub struct ServiceSpec {
    pub executable: PathBuf,
    pub daemon_arguments: Vec<OsString>,
    pub profile: PathBuf,
    pub high_priority: bool,
}

impl ServiceSpec {
    pub fn from_launch(launch: &crate::LaunchSpec, profile: PathBuf, high_priority: bool) -> Self {
        Self {
            executable: launch.executable.clone(),
            daemon_arguments: launch.args.clone(),
            profile,
            high_priority,
        }
    }

    /// Full daemon argv for the service: executable, daemon arguments, then
    /// `--profile <machine profile>`. All members must be UTF-8 text because
    /// every generated definition format is text.
    pub(crate) fn command(&self) -> Result<Vec<String>> {
        let mut command = vec![text(self.executable.as_os_str())?];
        for argument in &self.daemon_arguments {
            command.push(text(argument)?);
        }
        command.push("--profile".to_owned());
        command.push(text(self.profile.as_os_str())?);
        Ok(command)
    }

    pub(crate) fn working_directory(&self) -> Result<String> {
        text(self.profile.as_os_str())
    }
}

fn text(value: &OsStr) -> Result<String> {
    value.to_str().map(ToOwned::to_owned).ok_or_else(|| {
        AppError::new(
            "service_encoding",
            "Boot service registration requires UTF-8 executable paths and daemon arguments.",
        )
    })
}

/// A generated, not-yet-applied boot service definition. Every variant exists
/// on every host so builders and their tests are platform independent.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "definition")]
pub enum ServiceDefinition {
    Systemd(linux::SystemdUnit),
    #[serde(rename = "procd")]
    Procd(linux::ProcdScript),
    #[serde(rename = "openrc")]
    OpenRc(linux::OpenRcScript),
    #[serde(rename = "launchd")]
    LaunchDaemon(macos::LaunchDaemonPlist),
    #[serde(rename = "windows_scm")]
    WindowsScm(windows::ScmRegistration),
}

pub fn detect_platform() -> Platform {
    platform_from(std::env::consts::OS)
}

pub use account::provision_account;

pub fn prepare_upgrade(spec: &ServiceSpec) -> Result<()> {
    require_privileges()?;
    #[cfg(windows)]
    if owns_registration(spec)? {
        windows::prepare_upgrade()?;
    }
    #[cfg(not(windows))]
    let _ = spec;
    Ok(())
}

fn owns_registration(_spec: &ServiceSpec) -> Result<bool> {
    #[cfg(windows)]
    return windows::owns_registration(&windows::scm_registration(_spec)?.bin_path);
    #[cfg(not(windows))]
    Ok(true)
}

fn platform_from(name: &str) -> Platform {
    match name {
        "windows" => Platform::Windows,
        "macos" => Platform::MacOS,
        "linux" => Platform::Linux,
        _ => Platform::Other,
    }
}

/// Init environment used for registration on the current machine.
pub fn detect_init_system() -> InitSystem {
    detect_init_system_for(detect_platform(), &|path| path.exists())
}

fn detect_init_system_for(platform: Platform, exists: &dyn Fn(&Path) -> bool) -> InitSystem {
    match platform {
        Platform::Windows => InitSystem::ServiceControlManager,
        Platform::MacOS => InitSystem::Launchd,
        Platform::Linux => {
            if exists(Path::new("/run/systemd/system")) {
                InitSystem::Systemd
            } else if exists(Path::new(linux::PROCD_RC_COMMON))
                && linux::PROCD_CANDIDATES
                    .iter()
                    .any(|candidate| exists(Path::new(candidate)))
            {
                InitSystem::Procd
            } else if linux::OPENRC_RUN_CANDIDATES
                .iter()
                .any(|candidate| exists(Path::new(candidate)))
            {
                InitSystem::Openrc
            } else {
                InitSystem::Unsupported
            }
        }
        Platform::Other => InitSystem::Unsupported,
    }
}

/// Machine profile owned by the boot service. The daemon calls this in service
/// mode; interactive clients keep using [`crate::default_profile`].
pub fn machine_profile() -> Result<PathBuf> {
    machine_profile_for(detect_platform(), &environment)
}

fn environment(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

fn machine_profile_for(
    platform: Platform,
    environment: &dyn Fn(&str) -> Option<OsString>,
) -> Result<PathBuf> {
    match platform {
        Platform::Windows => {
            let root = environment("ProgramData")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .ok_or_else(|| AppError::new("service_profile", "Windows did not provide a ProgramData directory, so the machine profile has no location. Restore the ProgramData environment variable or run the daemon with an explicit --profile instead of a boot service."))?;
            Ok(root.join("MoviePilot"))
        }
        Platform::Linux => Ok(PathBuf::from("/var/lib/moviepilot")),
        Platform::MacOS => Ok(PathBuf::from("/Library/Application Support/MoviePilot")),
        Platform::Other => Err(AppError::new("service_unsupported", "System packages support Windows, Linux with systemd, OpenRC or procd, and macOS. Run `mpd` under a supervisor you control on this system.")),
    }
}

/// Generate the definition matching one init environment. Pure: it touches no
/// filesystem or service manager state.
pub fn definition(init: InitSystem, spec: &ServiceSpec) -> Result<ServiceDefinition> {
    match init {
        InitSystem::Systemd => Ok(ServiceDefinition::Systemd(linux::systemd_unit(spec)?)),
        InitSystem::Procd => Ok(ServiceDefinition::Procd(linux::procd_script(spec)?)),
        InitSystem::Openrc => Ok(ServiceDefinition::OpenRc(linux::openrc_script(spec)?)),
        InitSystem::Launchd => Ok(ServiceDefinition::LaunchDaemon(macos::launch_daemon(
            spec,
        )?)),
        InitSystem::ServiceControlManager => Ok(ServiceDefinition::WindowsScm(
            windows::scm_registration(spec)?,
        )),
        InitSystem::Unsupported => Err(AppError::new("service_unsupported", "This operating system's init environment is not supported for boot services. Windows, Linux with systemd, procd or OpenRC, and macOS are supported; run `mpc daemon start` under a supervisor you control instead.")),
    }
}

/// Current process privileges sufficient to write machine configuration and
/// talk to the service manager (root on unix, an elevated token on Windows).
pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        windows::is_elevated_token()
    }
    #[cfg(not(windows))]
    {
        unsafe { libc::geteuid() == 0 }
    }
}

/// Register, enable and start the system daemon.
pub fn install(definition: &ServiceDefinition) -> Result<ServiceStatus> {
    require_privileges()?;
    match definition {
        ServiceDefinition::Systemd(unit) => linux::install_systemd(unit)?,
        ServiceDefinition::Procd(script) => linux::install_procd(script)?,
        ServiceDefinition::OpenRc(script) => linux::install_openrc(script)?,
        ServiceDefinition::LaunchDaemon(plist) => macos::install_launch_daemon(plist)?,
        ServiceDefinition::WindowsScm(registration) => windows::install_scm(registration)?,
    }
    Ok(status())
}

/// Stop and unregister the system daemon.
pub fn uninstall(spec: &ServiceSpec) -> Result<ServiceStatus> {
    require_privileges()?;
    if !owns_registration(spec)? {
        return Ok(status());
    }
    match detect_init_system() {
        InitSystem::Systemd => linux::uninstall_systemd()?,
        InitSystem::Procd => linux::uninstall_procd()?,
        InitSystem::Openrc => linux::uninstall_openrc()?,
        InitSystem::Launchd => macos::uninstall_launch_daemon()?,
        InitSystem::ServiceControlManager => windows::uninstall_scm()?,
        InitSystem::Unsupported => {
            return Err(AppError::new(
                "service_unsupported",
                "This init environment has no boot service registration to remove.",
            ))
        }
    }
    Ok(status())
}

/// Typed boot-service state on this machine. Read-only; never starts anything.
pub fn status() -> ServiceStatus {
    match detect_init_system() {
        InitSystem::Systemd => linux::systemd_status(),
        InitSystem::Procd => linux::procd_status(),
        InitSystem::Openrc => linux::openrc_status(),
        InitSystem::Launchd => macos::launch_daemon_status(),
        InitSystem::ServiceControlManager => windows::scm_status(),
        InitSystem::Unsupported => ServiceStatus::Unsupported,
    }
}

pub(crate) fn registration_exists() -> bool {
    let path = match detect_init_system() {
        InitSystem::Systemd => PathBuf::from(linux::SYSTEMD_UNIT_PATH),
        InitSystem::Procd => PathBuf::from(linux::PROCD_SCRIPT_PATH),
        InitSystem::Openrc => PathBuf::from(linux::OPENRC_SCRIPT_PATH),
        InitSystem::Launchd => {
            Path::new(macos::LAUNCH_DAEMON_DIRECTORY).join("rs.moviepilot.plist")
        }
        InitSystem::ServiceControlManager => {
            return std::process::Command::new("reg.exe")
                .args([
                    "query",
                    r"HKLM\SYSTEM\CurrentControlSet\Services\moviepilot",
                ])
                .output()
                .is_ok_and(|output| output.status.success());
        }
        InitSystem::Unsupported => return false,
    };
    path.is_file()
}

fn require_privileges() -> Result<()> {
    if is_elevated() {
        return Ok(());
    }
    Err(AppError::new(
        "service_elevation_required",
        "The system installer must run with administrator privileges.",
    ))
}

/// Execute a machine-level helper command and surface its failure with the
/// operating system's own short response, if any.
pub(crate) fn execute(
    program: &str,
    arguments: &[impl AsRef<OsStr>],
) -> Result<std::process::Output> {
    let output = command(program, arguments)
        .output()
        .map_err(|_| command_unavailable(program))?;
    if output.status.success() {
        return Ok(output);
    }
    let code = output
        .status
        .code()
        .map(|code| code.to_string())
        .unwrap_or_else(|| "signal".to_owned());
    let mut response = String::new();
    response.push_str(&String::from_utf8_lossy(&output.stdout));
    response.push('\n');
    response.push_str(&String::from_utf8_lossy(&output.stderr));
    let response: String = response
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(240)
        .collect();
    let mut message = format!("The `{program}` command failed with exit code {code}.");
    if !response.is_empty() {
        message.push_str(&format!(" Service manager response: {response}"));
    }
    Err(AppError::new("service_registration_failed", message))
}

/// Run a best-effort cleanup step whose failure the caller deliberately
/// tolerates (for example `sc stop` for a service that was already stopped).
pub(crate) fn execute_optional(program: &str, arguments: &[impl AsRef<OsStr>]) {
    let _ = command(program, arguments).output();
}

fn command(program: &str, arguments: &[impl AsRef<OsStr>]) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command.args(arguments);
    command
}

fn command_unavailable(program: &str) -> AppError {
    AppError::new(
        "service_manager_unavailable",
        format!(
            "The `{program}` helper needed for boot service registration is unavailable on this machine."
        ),
    )
}

/// Service account identifier lookups used by the unix installers so a
/// missing dedicated account fails with instructions instead of producing a
/// registration that cannot start.
#[cfg(unix)]
pub(crate) fn unix_user(name: &str) -> Result<u32> {
    let Ok(name_c) = std::ffi::CString::new(name) else {
        return Err(missing_account(name));
    };
    unsafe {
        let passwd = libc::getpwnam(name_c.as_ptr());
        if passwd.is_null() {
            return Err(missing_account(name));
        }
        Ok((*passwd).pw_uid as u32)
    }
}

#[cfg(unix)]
pub(crate) fn unix_group(name: &str) -> Result<u32> {
    let Ok(name_c) = std::ffi::CString::new(name) else {
        return Err(missing_account(name));
    };
    unsafe {
        let group = libc::getgrnam(name_c.as_ptr());
        if group.is_null() {
            return Err(missing_account(name));
        }
        Ok((*group).gr_gid as u32)
    }
}

#[cfg(unix)]
fn missing_account(name: &str) -> AppError {
    AppError::new("service_account_missing", format!("The dedicated service account `{name}` does not exist. Run the system installer to provision the service account."))
}

#[cfg(unix)]
pub(crate) fn unix_chown(path: &Path, user: u32, group: u32) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path_c) = std::ffi::CString::new(path.as_os_str().as_bytes().to_vec()) else {
        return Err(AppError::new(
            "service_encoding",
            "The boot service path contains a null character.",
        ));
    };
    let result = unsafe { libc::chown(path_c.as_ptr(), user as libc::uid_t, group as libc::gid_t) };
    if result == 0 {
        return Ok(());
    }
    Err(AppError::new(
        "service_profile",
        format!(
            "The boot service profile directory `{}` could not be assigned to its dedicated account.",
            path.display()
        ),
    ))
}

#[cfg(test)]
#[path = "../../tests/unit/service/mod.rs"]
mod tests;
