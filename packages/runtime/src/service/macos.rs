//! macOS LaunchDaemon registration.
//!
//! The plist builder and status parser are pure and compile on every host.
//! Registration and removal execute only on macOS. Non-root callers are
//! re-executed through the native administrator prompt before registration.
use super::{text, Result, ServiceSpec, ServiceStatus, MACOS_GROUP, MACOS_USER};
use moviepilot_core::AppError;
use serde::Serialize;
use std::path::Path;

pub const LAUNCH_DAEMON_DIRECTORY: &str = "/Library/LaunchDaemons";

/// Generated `/Library/LaunchDaemons` property list.
#[derive(Debug, Serialize)]
pub struct LaunchDaemonPlist {
    pub label: &'static str,
    pub path: String,
    pub user: &'static str,
    pub group: &'static str,
    pub profile: String,
    pub stdout_path: String,
    pub stderr_path: String,
    pub high_priority: bool,
    pub contents: String,
}

pub(super) fn launch_daemon(spec: &ServiceSpec) -> Result<LaunchDaemonPlist> {
    let command = spec.command()?;
    let profile = text(spec.profile.as_os_str())?;
    let stdout_path = format!("{}/logs/service.stdout.log", profile.trim_end_matches('/'));
    let stderr_path = format!("{}/logs/service.stderr.log", profile.trim_end_matches('/'));
    let program_arguments = command
        .iter()
        .map(|argument| format!("        <string>{}</string>", xml_escape(argument)))
        .collect::<Vec<_>>()
        .join("\n");
    let nice = if spec.high_priority {
        "\n    <key>Nice</key>\n    <integer>-5</integer>"
    } else {
        ""
    };
    let contents = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n    <key>Label</key>\n    <string>{}</string>\n    <key>ProgramArguments</key>\n    <array>\n{}\n    </array>\n    <key>RunAtLoad</key>\n    <true/>\n    <key>KeepAlive</key>\n    <dict>\n        <key>SuccessfulExit</key>\n        <false/>\n    </dict>\n    <key>UserName</key>\n    <string>{MACOS_USER}</string>\n    <key>GroupName</key>\n    <string>{MACOS_GROUP}</string>\n    <key>StandardOutPath</key>\n    <string>{}</string>\n    <key>StandardErrorPath</key>\n    <string>{}</string>\n    <key>ProcessType</key>\n    <string>Background</string>{}\n</dict>\n</plist>\n",
        super::MACOS_SERVICE_NAME, program_arguments, xml_escape(&stdout_path), xml_escape(&stderr_path), nice
    );
    Ok(LaunchDaemonPlist {
        label: super::MACOS_SERVICE_NAME,
        path: format!(
            "{LAUNCH_DAEMON_DIRECTORY}/{}.plist",
            super::MACOS_SERVICE_NAME
        ),
        user: MACOS_USER,
        group: MACOS_GROUP,
        profile,
        stdout_path,
        stderr_path,
        high_priority: spec.high_priority,
        contents,
    })
}

fn xml_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// Map `launchctl print system/<label>` onto the typed status. `plist_exists`
/// distinguishes an unregistered daemon from one that is installed but not
/// currently loaded into system launchd. Pure so any host can test it.
pub(super) fn parse_launchd(exit_ok: bool, output: &str, plist_exists: bool) -> ServiceStatus {
    if exit_ok {
        return if output.contains("pid = ") {
            ServiceStatus::InstalledRunning
        } else {
            ServiceStatus::InstalledStopped
        };
    }
    let lower = output.to_lowercase();
    if lower.contains("could not find service") || lower.contains("no such service") {
        return if plist_exists {
            ServiceStatus::InstalledStopped
        } else {
            ServiceStatus::NotInstalled
        };
    }
    if lower.contains("not privileged") || lower.contains("permission denied") {
        // The registration is visible in the filesystem even when the current
        // user may not interrogate the system domain.
        return if plist_exists {
            ServiceStatus::InstalledStopped
        } else {
            ServiceStatus::Unknown
        };
    }
    ServiceStatus::Unknown
}

#[cfg(target_os = "macos")]
pub(super) fn install_launch_daemon(plist: &LaunchDaemonPlist) -> Result<()> {
    prepare_profile(plist)?;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let target = Path::new(&plist.path);
    let temporary = target.with_file_name(format!(
        ".{}.tmp-{}-{}",
        target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("rs.moviepilot.plist"),
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|_| write_error(target))?;
        file.write_all(plist.contents.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| write_error(target))?;
        std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o644))
            .map_err(|_| write_error(target))?;
        match std::fs::symlink_metadata(target) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() || !metadata.is_file() {
                    return Err(write_error(target));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(write_error(target)),
        }
        std::fs::rename(&temporary, target).map_err(|_| write_error(target))?;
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
    result?;
    // LaunchDaemons must be owned by root:wheel or launchd refuses them.
    super::unix_chown(target, 0, 0)?;
    let target = format!("system/{}", plist.label);
    super::execute_optional("launchctl", &["bootout", target.as_str()]);
    super::execute("launchctl", &["bootstrap", "system", plist.path.as_str()])?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(super) fn install_launch_daemon(_plist: &LaunchDaemonPlist) -> Result<()> {
    Err(other_host())
}

#[cfg(target_os = "macos")]
pub(super) fn uninstall_launch_daemon() -> Result<()> {
    let label = super::MACOS_SERVICE_NAME;
    let path = format!("{LAUNCH_DAEMON_DIRECTORY}/{label}.plist");
    let target = format!("system/{label}");
    super::execute_optional("launchctl", &["bootout", target.as_str()]);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(AppError::new(
            "service_write",
            format!(
                "The LaunchDaemon `{path}` could not be removed. Boot service removal requires root privileges."
            ),
        )),
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn uninstall_launch_daemon() -> Result<()> {
    Err(other_host())
}

/// Create the machine profile plus its log directory, owned by the dedicated
/// daemon account so launchd redirection and the engine both work.
#[cfg(target_os = "macos")]
fn prepare_profile(plist: &LaunchDaemonPlist) -> Result<()> {
    let user = super::unix_user(MACOS_USER)?;
    let group = super::unix_group(MACOS_GROUP)?;
    for directory in [
        Path::new(&plist.profile),
        Path::new(&plist.stdout_path)
            .parent()
            .unwrap_or(Path::new(&plist.profile)),
    ] {
        std::fs::create_dir_all(directory).map_err(|_| profile_error(directory))?;
        super::unix_chown(directory, user, group)?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o750))
            .map_err(|_| profile_error(directory))?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn profile_error(directory: &Path) -> AppError {
    AppError::new(
        "service_profile",
        format!(
            "The machine profile directory `{}` could not be prepared for the dedicated daemon account.",
            directory.display()
        ),
    )
}

#[cfg(target_os = "macos")]
fn write_error(path: &Path) -> AppError {
    AppError::new(
        "service_write",
        format!(
            "The LaunchDaemon `{}` could not be written. Boot service registration writes machine configuration and requires root privileges.",
            path.display()
        ),
    )
}

pub(super) fn launch_daemon_status() -> ServiceStatus {
    if super::detect_platform() != super::Platform::MacOS {
        return ServiceStatus::Unsupported;
    }
    let label = super::MACOS_SERVICE_NAME;
    let path = format!("{LAUNCH_DAEMON_DIRECTORY}/{label}.plist");
    let target = format!("system/{label}");
    let plist_exists = Path::new(&path).is_file();
    match std::process::Command::new("launchctl")
        .args(["print", target.as_str()])
        .output()
    {
        Ok(output) => {
            let mut response = String::from_utf8_lossy(&output.stdout).into_owned();
            response.push_str(&String::from_utf8_lossy(&output.stderr));
            parse_launchd(output.status.success(), &response, plist_exists)
        }
        Err(_) => {
            if plist_exists {
                ServiceStatus::InstalledStopped
            } else {
                ServiceStatus::Unknown
            }
        }
    }
}

/// Re-execute the current command through macOS's native administrator prompt.
///
/// `osascript` is present on supported macOS installations and delegates the
/// privileged write to the system authorization UI. The command is passed as
/// a single shell-quoted string, and the marker is embedded in that command so
/// the elevated child cannot recursively prompt if it still lacks privileges.
#[cfg(target_os = "macos")]
pub(super) fn elevate(executable: &Path, arguments: &[std::ffi::OsString]) -> Result<()> {
    let mut command = format!(
        "MOVIEPILOT_SERVICE_ELEVATED=1 {}",
        shell_quote(&super::text(executable.as_os_str())?)
    );
    for argument in arguments {
        command.push(' ');
        command.push_str(&shell_quote(&super::text(argument.as_os_str())?));
    }
    let script = format!(
        "do shell script {} with administrator privileges",
        applescript_quote(&command)
    );
    let status = std::process::Command::new("osascript")
        .args(["-e", script.as_str()])
        .status();
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(AppError::retryable(
            "service_elevation_declined",
            format!(
                "The macOS administrator prompt did not complete successfully (exit {}). The prompt may have been cancelled or the privileged command failed.",
                status
                    .code()
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "signal".to_owned())
            ),
        )),
        Err(_) => Err(AppError::new(
            "service_elevation_unavailable",
            format!(
                "The macOS administrator helper could not start. Run this command from an elevated shell instead: sudo {}",
                super::displayed_command()
            ),
        )),
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn elevate(_executable: &Path, _arguments: &[std::ffi::OsString]) -> Result<()> {
    Err(AppError::new(
        "service_unsupported",
        "macOS privilege elevation is only available on macOS hosts.",
    ))
}

/// POSIX single-quote a command argument before embedding it in `do shell
/// script`. Unlike the display helper this also quotes shell metacharacters.
#[cfg(any(target_os = "macos", test))]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(any(target_os = "macos", test))]
fn applescript_quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(not(target_os = "macos"))]
fn other_host() -> AppError {
    AppError::new(
        "service_unsupported",
        "macOS LaunchDaemons can only be registered, removed or started on a macOS host.",
    )
}

#[cfg(test)]
#[path = "../../tests/unit/service/macos.rs"]
mod tests;
