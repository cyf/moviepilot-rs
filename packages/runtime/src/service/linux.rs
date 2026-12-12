//! Linux boot services: a systemd system unit or an OpenRC init script.
//!
//! Definition builders and status parsers are pure and compile on every host.
//! Registration and removal execute only on Linux; the status runners guard on
//! the host platform before touching commands or the filesystem.
use super::{
    text, Result, ServiceSpec, ServiceStatus, LINUX_GROUP, LINUX_SERVICE_NAME, LINUX_USER,
    SERVICE_DESCRIPTION,
};
use moviepilot_core::AppError;
use serde::Serialize;
use std::path::Path;

/// Directories checked, in order, to recognize an OpenRC host.
pub const OPENRC_RUN_CANDIDATES: &[&str] = &[
    "/sbin/openrc-run",
    "/usr/sbin/openrc-run",
    "/bin/openrc-run",
    "/usr/bin/openrc-run",
];
/// `/etc/rc.common` plus a procd binary identifies OpenWrt-style images
/// (OpenWrt, ImmortalWrt and derivatives) that use procd rather than OpenRC.
pub const PROCD_RC_COMMON: &str = "/etc/rc.common";
pub const PROCD_CANDIDATES: &[&str] = &["/sbin/procd", "/usr/sbin/procd"];
pub const PROCD_SCRIPT_PATH: &str = "/etc/init.d/moviepilot";
pub const SYSTEMD_UNIT_PATH: &str = "/etc/systemd/system/moviepilot.service";
pub const OPENRC_SCRIPT_PATH: &str = "/etc/init.d/moviepilot";
const OPENRC_PIDFILE: &str = "/run/moviepilot/moviepilot.pid";
const SYSTEMD_UNIT_NAME: &str = "moviepilot.service";

/// Generated `/etc/systemd/system` unit.
#[derive(Debug, Serialize)]
pub struct SystemdUnit {
    pub path: String,
    pub init: &'static str,
    pub user: &'static str,
    pub group: &'static str,
    pub profile: String,
    pub high_priority: bool,
    pub contents: String,
}

/// Generated `/etc/init.d` OpenRC script.
/// Generated `/etc/init.d` procd script for OpenWrt-style hosts.
#[derive(Debug, Serialize)]
pub struct ProcdScript {
    pub path: String,
    pub init: &'static str,
    pub user: &'static str,
    pub group: &'static str,
    pub profile: String,
    pub high_priority: bool,
    pub contents: String,
}

/// Generated `/etc/init.d` OpenRC script.
#[derive(Debug, Serialize)]
pub struct OpenRcScript {
    pub path: String,
    pub init: &'static str,
    pub user: &'static str,
    pub group: &'static str,
    pub profile: String,
    pub high_priority: bool,
    pub contents: String,
}

pub(super) fn systemd_unit(spec: &ServiceSpec) -> Result<SystemdUnit> {
    let command = spec.command()?;
    let exec_start = command
        .iter()
        .map(|argument| systemd_quote(argument))
        .collect::<Vec<_>>()
        .join(" ");
    let mut service_lines = vec![
        "Type=exec".to_owned(),
        format!("User={LINUX_USER}"),
        format!("Group={LINUX_GROUP}"),
        format!(
            "WorkingDirectory={}",
            systemd_quote(&spec.working_directory()?)
        ),
        format!("ExecStart={exec_start}"),
        "Restart=on-failure".to_owned(),
        "RestartSec=5s".to_owned(),
    ];
    if spec.high_priority {
        service_lines.push("Nice=-5".to_owned());
        service_lines.push("IOSchedulingClass=best-effort".to_owned());
    }
    let contents = format!(
        "[Unit]\nDescription={SERVICE_DESCRIPTION}\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\n{}\n\n[Install]\nWantedBy=multi-user.target\n",
        service_lines.join("\n")
    );
    Ok(SystemdUnit {
        path: SYSTEMD_UNIT_PATH.to_owned(),
        init: "systemd",
        user: LINUX_USER,
        group: LINUX_GROUP,
        profile: text(spec.profile.as_os_str())?,
        high_priority: spec.high_priority,
        contents,
    })
}

pub(super) fn openrc_script(spec: &ServiceSpec) -> Result<OpenRcScript> {
    let command = spec.command()?;
    let executable = shell_quote(&command[0]);
    let arguments = command[1..]
        .iter()
        .map(|argument| shell_quote(argument))
        .collect::<Vec<_>>()
        .join(" ");
    let nice = if spec.high_priority {
        " --nicelevel -5"
    } else {
        ""
    };
    let contents = format!(
        "#!/sbin/openrc-run\n\ndescription=\"{SERVICE_DESCRIPTION}\"\nname=\"{LINUX_SERVICE_NAME}\"\n\ncommand={executable}\ncommand_user=\"{LINUX_USER}:{LINUX_GROUP}\"\npidfile=\"{OPENRC_PIDFILE}\"\n\ndepend() {{\n    need net\n    after net\n}}\n\nstart() {{\n    ebegin \"Starting $name\"\n    checkpath -q -d -o \"$command_user\" \"$(dirname \"$pidfile\")\"\n    start-stop-daemon --start --quiet{nice} --background --make-pidfile --pidfile \"$pidfile\" \\\n        --chuid \"$command_user\" --exec \"$command\" -- {arguments}\n    eend $?\n}}\n\nstop() {{\n    ebegin \"Stopping $name\"\n    start-stop-daemon --stop --quiet --pidfile \"$pidfile\" --retry TERM/30/KILL/5\n    eend $?\n    rm -f \"$pidfile\"\n}}\n"
    );
    Ok(OpenRcScript {
        path: OPENRC_SCRIPT_PATH.to_owned(),
        init: "openrc",
        user: LINUX_USER,
        group: LINUX_GROUP,
        profile: text(spec.profile.as_os_str())?,
        high_priority: spec.high_priority,
        contents,
    })
}

/// Generate a procd service script. procd supervises the daemon directly, so
/// the script only declares the instance; `respawn` mirrors the systemd unit's
/// restart policy and `nice` carries the same optional priority choice.
pub(super) fn procd_script(spec: &ServiceSpec) -> Result<ProcdScript> {
    let command = spec
        .command()?
        .iter()
        .map(|argument| shell_quote(argument))
        .collect::<Vec<_>>()
        .join(" ");
    let nice = if spec.high_priority {
        "    procd_set_param nice -5\n"
    } else {
        ""
    };
    let contents = format!(
        "#!/bin/sh /etc/rc.common\n\nUSE_PROCD=1\nSTART=95\nSTOP=10\n\nstart_service() {{\n    procd_open_instance\n    procd_set_param command {command}\n    procd_set_param user \"{LINUX_USER}\"\n    procd_set_param group \"{LINUX_GROUP}\"\n    procd_set_param respawn 3600 5 5\n    procd_set_param stdout 1\n    procd_set_param stderr 1\n{nice}    procd_close_instance\n}}\n"
    );
    Ok(ProcdScript {
        path: PROCD_SCRIPT_PATH.to_owned(),
        init: "procd",
        user: LINUX_USER,
        group: LINUX_GROUP,
        profile: text(spec.profile.as_os_str())?,
        high_priority: spec.high_priority,
        contents,
    })
}

/// Quote one systemd command-line word. Words from the documented safe set
/// stay bare; everything else is double-quoted with backslash escapes.
pub(super) fn systemd_quote(value: &str) -> String {
    if !value.is_empty()
        && value
            .chars()
            .all(|character| matches!(character, 'a'..='z' | 'A'..='Z' | '0'..='9' | '@' | '.' | '_' | '+' | ':' | '/' | '-'))
    {
        return value.to_owned();
    }
    let mut quoted = String::from("\"");
    for character in value.chars() {
        match character {
            '\\' | '"' => quoted.push('\\'),
            '%' => {
                quoted.push('%');
                quoted.push('%');
                continue;
            }
            _ => {}
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

/// POSIX single-quote an argument for the generated shell script.
pub(super) fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value
            .chars()
            .all(|character| matches!(character, 'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '.' | '/' | '-' | '+' | ':' | '=' | '%'))
    {
        return value.to_owned();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Map a `systemctl show -p LoadState -p ActiveState` reply onto the typed
/// status. Pure so any host can unit-test the exact fragments.
pub(super) fn parse_systemctl_show(output: &str) -> ServiceStatus {
    let load = property(output, "LoadState");
    let active = property(output, "ActiveState");
    match load {
        Some("not-found") | Some("bad") | Some("error") => return ServiceStatus::NotInstalled,
        None => return ServiceStatus::Unknown,
        Some(_) => {}
    }
    match active {
        Some("active") => ServiceStatus::InstalledRunning,
        Some("activating") | Some("deactivating") => ServiceStatus::PendingApproval,
        Some("inactive") | Some("failed") => ServiceStatus::InstalledStopped,
        _ => ServiceStatus::Unknown,
    }
}

fn property<'a>(output: &'a str, key: &str) -> Option<&'a str> {
    output.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name == key).then_some(value)
    })
}

/// Map the init-script presence and `rc-service <name> status` exit code onto
/// the typed status (0 started, 3 stopped, anything else unreadable).
pub(super) fn openrc_status_for(script_exists: bool, status_exit: Option<i32>) -> ServiceStatus {
    if !script_exists {
        return ServiceStatus::NotInstalled;
    }
    match status_exit {
        Some(0) => ServiceStatus::InstalledRunning,
        Some(3) => ServiceStatus::InstalledStopped,
        _ => ServiceStatus::Unknown,
    }
}

#[cfg(target_os = "linux")]
pub(super) fn install_systemd(unit: &SystemdUnit) -> Result<()> {
    prepare_profile(&unit.profile)?;
    write_definition(&unit.path, &unit.contents, 0o644)?;
    super::execute("systemctl", &["daemon-reload"])?;
    super::execute("systemctl", &["enable", "--now", SYSTEMD_UNIT_NAME])?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn install_systemd(_unit: &SystemdUnit) -> Result<()> {
    Err(other_host())
}

#[cfg(target_os = "linux")]
pub(super) fn install_procd(script: &ProcdScript) -> Result<()> {
    prepare_profile(&script.profile)?;
    write_definition(&script.path, &script.contents, 0o755)?;
    // rc.common creates the /etc/rc.d enable links, then procd starts it.
    super::execute(PROCD_SCRIPT_PATH, &["enable"])?;
    super::execute(PROCD_SCRIPT_PATH, &["start"])?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn install_procd(_script: &ProcdScript) -> Result<()> {
    Err(other_host())
}

#[cfg(target_os = "linux")]
pub(super) fn install_openrc(script: &OpenRcScript) -> Result<()> {
    prepare_profile(&script.profile)?;
    write_definition(&script.path, &script.contents, 0o755)?;
    super::execute("rc-update", &["add", LINUX_SERVICE_NAME, "default"])?;
    super::execute("rc-service", &[LINUX_SERVICE_NAME, "start"])?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn install_openrc(_script: &OpenRcScript) -> Result<()> {
    Err(other_host())
}

/// Create (or correct) the machine profile directory owned by the dedicated
/// service account, so the boot daemon can write its database and logs.
#[cfg(target_os = "linux")]
fn prepare_profile(profile: &str) -> Result<()> {
    let path = Path::new(profile);
    std::fs::create_dir_all(path).map_err(|_| profile_error(path))?;
    let user = super::unix_user(LINUX_USER)?;
    let group = super::unix_group(LINUX_GROUP)?;
    super::unix_chown(path, user, group)?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o750))
        .map_err(|_| profile_error(path))?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn profile_error(path: &Path) -> AppError {
    AppError::new(
        "service_profile",
        format!(
            "The machine profile directory `{}` could not be prepared for the dedicated service account.",
            path.display()
        ),
    )
}

#[cfg(target_os = "linux")]
fn write_definition(path: &str, contents: &str, mode: u32) -> Result<()> {
    let target = Path::new(path);
    if let Some(directory) = target.parent() {
        std::fs::create_dir_all(directory).map_err(|_| definition_directory_error(directory))?;
    }
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let temporary = target.with_file_name(format!(
        ".{}.tmp-{}-{}",
        target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("moviepilot"),
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|_| definition_write_error(target))?;
        file.write_all(contents.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| definition_write_error(target))?;
        std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(mode))
            .map_err(|_| definition_write_error(target))?;
        match std::fs::symlink_metadata(target) {
            Ok(metadata) => {
                if is_link(&metadata) || !metadata.is_file() {
                    return Err(definition_write_error(target));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(definition_write_error(target)),
        }
        std::fs::rename(&temporary, target).map_err(|_| definition_write_error(target))?;
        if let Some(directory) = target.parent() {
            if let Ok(directory) = std::fs::File::open(directory) {
                let _ = directory.sync_all();
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(target_os = "linux")]
fn is_link(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

#[cfg(target_os = "linux")]
fn definition_directory_error(directory: &Path) -> AppError {
    AppError::new(
        "service_write",
        format!(
            "The system service directory `{}` could not be created. Boot service registration writes machine configuration and requires elevated privileges.",
            directory.display()
        ),
    )
}

#[cfg(target_os = "linux")]
fn definition_write_error(path: &Path) -> AppError {
    AppError::new(
        "service_write",
        format!(
            "The service definition `{}` could not be written. Boot service registration writes machine configuration and requires elevated privileges.",
            path.display()
        ),
    )
}

#[cfg(target_os = "linux")]
pub(super) fn uninstall_systemd() -> Result<()> {
    super::execute_optional("systemctl", &["disable", "--now", SYSTEMD_UNIT_NAME]);
    remove_definition(Path::new(SYSTEMD_UNIT_PATH))?;
    super::execute("systemctl", &["daemon-reload"])?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn uninstall_systemd() -> Result<()> {
    Err(other_host())
}

#[cfg(target_os = "linux")]
pub(super) fn uninstall_procd() -> Result<()> {
    super::execute_optional(PROCD_SCRIPT_PATH, &["stop"]);
    super::execute_optional(PROCD_SCRIPT_PATH, &["disable"]);
    remove_definition(Path::new(PROCD_SCRIPT_PATH))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn uninstall_procd() -> Result<()> {
    Err(other_host())
}

#[cfg(target_os = "linux")]
pub(super) fn uninstall_openrc() -> Result<()> {
    super::execute_optional("rc-service", &[LINUX_SERVICE_NAME, "stop"]);
    super::execute_optional("rc-update", &["delete", LINUX_SERVICE_NAME, "default"]);
    remove_definition(Path::new(OPENRC_SCRIPT_PATH))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn uninstall_openrc() -> Result<()> {
    Err(other_host())
}

#[cfg(target_os = "linux")]
fn remove_definition(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(AppError::new(
            "service_write",
            format!(
                "The service definition `{}` could not be removed. Boot service removal requires elevated privileges.",
                path.display()
            ),
        )),
    }
}

pub(super) fn systemd_status() -> ServiceStatus {
    if !host_is_linux() {
        return ServiceStatus::Unsupported;
    }
    match std::process::Command::new("systemctl")
        .args([
            "show",
            SYSTEMD_UNIT_NAME,
            "-p",
            "LoadState",
            "-p",
            "ActiveState",
        ])
        .output()
    {
        Ok(output) if output.status.success() => {
            parse_systemctl_show(&String::from_utf8_lossy(&output.stdout))
        }
        _ => ServiceStatus::Unknown,
    }
}

pub(super) fn procd_status() -> ServiceStatus {
    if !host_is_linux() {
        return ServiceStatus::Unsupported;
    }
    let exists = Path::new(PROCD_SCRIPT_PATH).is_file();
    if !exists {
        return ServiceStatus::NotInstalled;
    }
    // ubus reports procd's live instance table. A missing or failing ubus means
    // the state cannot be established, not that the service stopped.
    let request = format!("{{\"name\":\"{LINUX_SERVICE_NAME}\"}}");
    let output = std::process::Command::new("ubus")
        .args(["call", "service", "list", &request])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
    procd_status_for(exists, output.as_deref())
}

/// Map one ubus service-list reply onto a typed status.
pub(super) fn procd_status_for(script_exists: bool, ubus: Option<&str>) -> ServiceStatus {
    if !script_exists {
        return ServiceStatus::NotInstalled;
    }
    let Some(text) = ubus else {
        return ServiceStatus::Unknown;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return ServiceStatus::Unknown;
    };
    let Some(instances) = value
        .get(LINUX_SERVICE_NAME)
        .and_then(|service| service.get("instances"))
        .and_then(serde_json::Value::as_object)
    else {
        return ServiceStatus::Unknown;
    };
    if instances
        .values()
        .any(|instance| instance.get("running").and_then(|v| v.as_bool()) == Some(true))
    {
        ServiceStatus::InstalledRunning
    } else {
        ServiceStatus::InstalledStopped
    }
}

pub(super) fn openrc_status() -> ServiceStatus {
    if !host_is_linux() {
        return ServiceStatus::Unsupported;
    }
    let exists = Path::new(OPENRC_SCRIPT_PATH).is_file();
    if !exists {
        return ServiceStatus::NotInstalled;
    }
    let code = std::process::Command::new("rc-service")
        .args([LINUX_SERVICE_NAME, "status"])
        .output()
        .ok()
        .and_then(|output| output.status.code());
    openrc_status_for(exists, code)
}

fn host_is_linux() -> bool {
    super::detect_platform() == super::Platform::Linux
}

/// Re-execute the current command through `pkexec`. Exit code 126 is a
/// declined prompt or failed authentication and 127 means no authentication
/// agent is reachable; both surface as explicit errors.
#[cfg(target_os = "linux")]
pub(super) fn elevate(executable: &Path, arguments: &[std::ffi::OsString]) -> Result<()> {
    let status = std::process::Command::new("pkexec")
        .arg(executable)
        .args(arguments)
        .env(super::ELEVATED_CHILD_MARKER, "1")
        .status();
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) if status.code() == Some(126) => Err(AppError::retryable(
            "service_elevation_declined",
            "The polkit authorization was cancelled or failed. Retry this command or run it with sudo.",
        )),
        Ok(status) if status.code() == Some(127) => Err(AppError::new(
            "service_elevation_unavailable",
            format!(
                "pkexec could not contact an authentication agent. Run this command with elevated privileges instead: sudo {}",
                super::displayed_command()
            ),
        )),
        Ok(status) => Err(AppError::retryable(
            "service_elevation_failed",
            format!(
                "The pkexec privilege escalation did not complete (exit {}). Check the privileged run before retrying.",
                status
                    .code()
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "signal".to_owned())
            ),
        )),
        Err(_) => Err(AppError::new(
            "service_elevation_unavailable",
            format!(
                "pkexec is not installed, so this command cannot elevate itself. Run it with elevated privileges instead: sudo {}",
                super::displayed_command()
            ),
        )),
    }
}

#[cfg(not(target_os = "linux"))]
pub(super) fn elevate(_executable: &Path, _arguments: &[std::ffi::OsString]) -> Result<()> {
    Err(AppError::new(
        "service_unsupported",
        "Linux privilege elevation helpers are only available on Linux hosts.",
    ))
}

#[cfg(not(target_os = "linux"))]
fn other_host() -> AppError {
    AppError::new(
        "service_unsupported",
        "Linux boot service definitions can only be registered, removed or started on a Linux host.",
    )
}

#[cfg(test)]
#[path = "../../tests/unit/service/linux.rs"]
mod tests;
