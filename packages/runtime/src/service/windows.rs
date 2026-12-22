//! Windows boot service registration through the service control manager.
//!
//! The command sequence builder and the `sc query` status parser are pure and
//! compile on every host. State names emitted by `sc.exe` are English on all
//! locales (only surrounding labels translate), so the parser scans state
//! tokens rather than labels. Registration executes only on Windows and uses
//! `sc.exe` because the SCM APIs would require a new windows-sys feature.
use super::{
    text, Result, ServiceSpec, ServiceStatus, WINDOWS_DISPLAY_NAME, WINDOWS_SERVICE_ACCOUNT,
    WINDOWS_SERVICE_NAME,
};
use moviepilot_core::AppError;
use serde::Serialize;
#[cfg(windows)]
use std::path::Path;

/// The Windows boot service runs with the highest available automatic start
/// priority when requested and with delayed automatic start otherwise.
pub const START_TYPE_HIGH: &str = "auto";
pub const START_TYPE_NORMAL: &str = "delayed-auto";
/// Automatic restart on failure, mirroring the unit's `Restart=on-failure`:
/// restart after 5 s, then 10 s, then 30 s, resetting the counter daily.
const FAILURE_ACTIONS: &str = "restart/5000/restart/10000/restart/30000";
const RESET_PERIOD_SECONDS: &str = "86400";

/// Complete `sc.exe` command sequence that registers one machine daemon.
#[derive(Debug, Serialize)]
pub struct ScmRegistration {
    pub service_name: &'static str,
    pub display_name: &'static str,
    pub account_name: &'static str,
    pub start_type: &'static str,
    pub bin_path: String,
    pub profile: String,
    pub high_priority: bool,
    pub install_commands: Vec<Vec<String>>,
    pub update_commands: Vec<Vec<String>>,
    pub start_commands: Vec<Vec<String>>,
    pub uninstall_commands: Vec<Vec<String>>,
}

pub(super) fn scm_registration(spec: &ServiceSpec) -> Result<ScmRegistration> {
    let command = spec.command()?;
    let mut bin_path = windows_quote(&command[0]);
    for argument in &command[1..] {
        bin_path.push(' ');
        bin_path.push_str(&windows_quote(argument));
    }
    let start_type = if spec.high_priority {
        START_TYPE_HIGH
    } else {
        START_TYPE_NORMAL
    };
    let create = vec![
        "sc.exe".to_owned(),
        "create".to_owned(),
        WINDOWS_SERVICE_NAME.to_owned(),
        "binPath=".to_owned(),
        bin_path.clone(),
        "start=".to_owned(),
        start_type.to_owned(),
        "obj=".to_owned(),
        WINDOWS_SERVICE_ACCOUNT.to_owned(),
        "password=".to_owned(),
        String::new(),
        "DisplayName=".to_owned(),
        WINDOWS_DISPLAY_NAME.to_owned(),
    ];
    let configure = vec![
        "sc.exe".to_owned(),
        "config".to_owned(),
        WINDOWS_SERVICE_NAME.to_owned(),
        "binPath=".to_owned(),
        bin_path.clone(),
        "start=".to_owned(),
        start_type.to_owned(),
        "obj=".to_owned(),
        WINDOWS_SERVICE_ACCOUNT.to_owned(),
        "password=".to_owned(),
        String::new(),
        "DisplayName=".to_owned(),
        WINDOWS_DISPLAY_NAME.to_owned(),
    ];
    Ok(ScmRegistration {
        service_name: WINDOWS_SERVICE_NAME,
        display_name: WINDOWS_DISPLAY_NAME,
        account_name: WINDOWS_SERVICE_ACCOUNT,
        start_type,
        bin_path,
        profile: text(spec.profile.as_os_str())?,
        high_priority: spec.high_priority,
        install_commands: vec![
            create,
            vec![
                "sc.exe".to_owned(),
                "description".to_owned(),
                WINDOWS_SERVICE_NAME.to_owned(),
                super::SERVICE_DESCRIPTION.to_owned(),
            ],
            vec![
                "sc.exe".to_owned(),
                "failure".to_owned(),
                WINDOWS_SERVICE_NAME.to_owned(),
                "reset=".to_owned(),
                RESET_PERIOD_SECONDS.to_owned(),
                "actions=".to_owned(),
                FAILURE_ACTIONS.to_owned(),
            ],
        ],
        update_commands: vec![
            configure,
            vec![
                "sc.exe".to_owned(),
                "description".to_owned(),
                WINDOWS_SERVICE_NAME.to_owned(),
                super::SERVICE_DESCRIPTION.to_owned(),
            ],
            vec![
                "sc.exe".to_owned(),
                "failure".to_owned(),
                WINDOWS_SERVICE_NAME.to_owned(),
                "reset=".to_owned(),
                RESET_PERIOD_SECONDS.to_owned(),
                "actions=".to_owned(),
                FAILURE_ACTIONS.to_owned(),
            ],
        ],
        start_commands: vec![vec![
            "sc.exe".to_owned(),
            "start".to_owned(),
            WINDOWS_SERVICE_NAME.to_owned(),
        ]],
        uninstall_commands: vec![
            vec![
                "sc.exe".to_owned(),
                "stop".to_owned(),
                WINDOWS_SERVICE_NAME.to_owned(),
            ],
            vec![
                "sc.exe".to_owned(),
                "delete".to_owned(),
                WINDOWS_SERVICE_NAME.to_owned(),
            ],
        ],
    })
}

/// Quote one Windows command-line word per the CreateProcess rules: bare when
/// it contains no space or quote, otherwise wrapped with backslash escapes.
pub(super) fn windows_quote(value: &str) -> String {
    if !value.is_empty() && !value.chars().any(|c| c == ' ' || c == '"') {
        return value.to_owned();
    }
    let mut quoted = String::from("\"");
    let mut backslashes = 0usize;
    for character in value.chars() {
        match character {
            '\\' => backslashes += 1,
            '"' => {
                quoted.push_str(&"\\".repeat(backslashes * 2 + 1));
                quoted.push('"');
                backslashes = 0;
            }
            _ => {
                quoted.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                quoted.push(character);
            }
        }
    }
    quoted.push_str(&"\\".repeat(backslashes * 2));
    quoted.push('"');
    quoted
}

/// Map `sc query <name>` onto the typed status. `exit_ok` is the process
/// success flag; the operating system's numeric error stays in the output on
/// every locale, so the error-code scan is locale independent.
pub(super) fn parse_sc_query(exit_ok: bool, output: &str) -> ServiceStatus {
    if !exit_ok {
        if output.contains("1060") {
            return ServiceStatus::NotInstalled;
        }
        if output.contains("1058") {
            return ServiceStatus::InstalledStopped;
        }
        return ServiceStatus::Unknown;
    }
    let upper = output.to_ascii_uppercase();
    if [
        "START_PENDING",
        "STOP_PENDING",
        "PAUSE_PENDING",
        "CONTINUE_PENDING",
    ]
    .iter()
    .any(|token| upper.contains(token))
    {
        return ServiceStatus::PendingApproval;
    }
    if upper.contains("RUNNING") {
        return ServiceStatus::InstalledRunning;
    }
    if upper.contains("STOPPED") || upper.contains("PAUSED") {
        return ServiceStatus::InstalledStopped;
    }
    ServiceStatus::Unknown
}

// A desktop login check must not open a console window.
pub(super) fn query(program: &str, args: &[&str]) -> std::io::Result<std::process::Output> {
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.args(args).output()
}

pub(super) fn scm_status() -> ServiceStatus {
    if super::detect_platform() != super::Platform::Windows {
        return ServiceStatus::Unsupported;
    }
    match query("sc.exe", &["query", WINDOWS_SERVICE_NAME]) {
        Ok(output) => {
            let mut response = String::from_utf8_lossy(&output.stdout).into_owned();
            response.push_str(&String::from_utf8_lossy(&output.stderr));
            parse_sc_query(output.status.success(), &response)
        }
        Err(_) => ServiceStatus::Unknown,
    }
}

#[cfg(windows)]
pub(super) fn owns_registration(expected_command: &str) -> Result<bool> {
    use std::{io, ptr};
    use windows_sys::Win32::{
        Foundation::ERROR_SERVICE_DOES_NOT_EXIST,
        System::Services::{
            CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceConfigW,
            QUERY_SERVICE_CONFIGW, SC_MANAGER_CONNECT, SERVICE_QUERY_CONFIG,
        },
    };

    let name: Vec<u16> = WINDOWS_SERVICE_NAME.encode_utf16().chain(Some(0)).collect();
    // SAFETY: Open the local SCM and request read access to its named service.
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let service = unsafe { OpenServiceW(manager, name.as_ptr(), SERVICE_QUERY_CONFIG) };
    let open_error = io::Error::last_os_error();
    unsafe { CloseServiceHandle(manager) };
    if service.is_null() {
        return if open_error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST as i32) {
            Ok(false)
        } else {
            Err(open_error.into())
        };
    }

    // SCM caps this buffer at 8 KiB. Pointer-sized words align the returned structure.
    let mut buffer = [0usize; 8192 / size_of::<usize>()];
    let config = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    let mut required = 0;
    let queried = unsafe { QueryServiceConfigW(service, config, 8192, &mut required) };
    let query_error = io::Error::last_os_error();
    unsafe { CloseServiceHandle(service) };
    if queried == 0 {
        return Err(query_error.into());
    }

    // SAFETY: SCM returned a terminated UTF-16 string in the live config buffer.
    let command = unsafe {
        let start = (*config).lpBinaryPathName;
        let length = (0..).take_while(|offset| *start.add(*offset) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(start, length))
    };
    Ok(command.eq_ignore_ascii_case(expected_command))
}

#[cfg(windows)]
pub(super) fn install_scm(registration: &ScmRegistration) -> Result<()> {
    let profile = Path::new(&registration.profile);
    std::fs::create_dir_all(profile).map_err(|_| {
        AppError::new(
            "service_profile",
            format!(
                "The machine profile directory `{}` could not be created for the boot service.",
                profile.display()
            ),
        )
    })?;
    let installed = scm_status() != ServiceStatus::NotInstalled;
    if installed {
        prepare_upgrade()?;
    }
    let sequence = if installed {
        &registration.update_commands
    } else {
        &registration.install_commands
    };
    for arguments in sequence {
        super::execute(&arguments[0], &arguments[1..])?;
    }
    // SCM registers the virtual account before Windows can resolve it for ACLs.
    let grant = format!("{}:(OI)(CI)(M)", registration.account_name);
    super::execute(
        "icacls.exe",
        &[
            registration.profile.as_str(),
            "/inheritance:r",
            "/grant:r",
            "*S-1-5-18:(OI)(CI)(F)",
            "*S-1-5-32-544:(OI)(CI)(F)",
            &grant,
            "MoviePilot:(RX)",
        ],
    )?;
    let run = profile.join("run");
    std::fs::create_dir_all(&run)?;
    super::execute(
        "icacls.exe",
        &[
            run.as_os_str(),
            std::ffi::OsStr::new("/grant:r"),
            std::ffi::OsStr::new("MoviePilot:(RX)"),
        ],
    )?;
    for arguments in &registration.start_commands {
        super::execute(&arguments[0], &arguments[1..])?;
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn prepare_upgrade() -> Result<()> {
    match scm_status() {
        ServiceStatus::NotInstalled | ServiceStatus::InstalledStopped => Ok(()),
        _ => {
            super::execute_optional("sc.exe", &["stop", WINDOWS_SERVICE_NAME]);
            wait_for_status(ServiceStatus::InstalledStopped)
        }
    }
}

#[cfg(not(windows))]
pub(super) fn install_scm(_registration: &ScmRegistration) -> Result<()> {
    Err(other_host())
}

#[cfg(windows)]
pub(super) fn uninstall_scm() -> Result<()> {
    if scm_status() == ServiceStatus::NotInstalled {
        return Ok(());
    }
    // The daemon's own graceful stop protocol runs in the service process on
    // service-control shutdown; `sc stop` failure is tolerated because the
    // state is re-read and delete refuses only a marked-for-deletion service.
    prepare_upgrade()?;
    match super::execute("sc.exe", &["delete", WINDOWS_SERVICE_NAME]) {
        Ok(_) => {}
        // SCM reports ERROR_SERVICE_MARKED_FOR_DELETE (1072) when a prior
        // stop is still draining. The requested state is already durable, so
        // wait for the authoritative query instead of turning it into a false
        // uninstall failure.
        Err(error) if error.message.contains("1072") => {}
        Err(error) => return Err(error),
    }
    wait_for_status(ServiceStatus::NotInstalled)?;
    Ok(())
}

#[cfg(windows)]
fn wait_for_status(target: ServiceStatus) -> Result<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let current = scm_status();
        if current == target {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            return Err(AppError::retryable(
                "service_state_pending",
                format!(
                    "The Windows service manager did not reach `{target:?}` before the state deadline; observed `{current:?}`. Inspect `sc query {WINDOWS_SERVICE_NAME}` before retrying."
                ),
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(not(windows))]
pub(super) fn uninstall_scm() -> Result<()> {
    Err(other_host())
}

/// Current-token elevation probe: TokenElevation reports whether this process
/// runs with an elevated administrator token.
#[cfg(windows)]
pub(super) fn is_elevated_token() -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation: TOKEN_ELEVATION = std::mem::zeroed();
        let mut required = 0u32;
        let queried = GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut required,
        );
        CloseHandle(token);
        queried != 0 && elevation.TokenIsElevated != 0
    }
}

#[cfg(not(windows))]
fn other_host() -> AppError {
    AppError::new(
        "service_unsupported",
        "Windows service control manager registration is only available on Windows hosts.",
    )
}

#[cfg(test)]
#[path = "../../tests/unit/service/windows.rs"]
mod tests;
