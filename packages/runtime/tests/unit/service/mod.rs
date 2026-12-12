use super::*;
#[cfg(unix)]
use std::os::unix::ffi::OsStringExt;
use std::path::Path;

fn spec(executable: &str, profile: &str, high_priority: bool) -> ServiceSpec {
    ServiceSpec {
        executable: PathBuf::from(executable),
        daemon_arguments: Vec::new(),
        profile: PathBuf::from(profile),
        high_priority,
    }
}

#[test]
fn platform_mapping_covers_the_three_targets() {
    assert_eq!(platform_from("windows"), Platform::Windows);
    assert_eq!(platform_from("macos"), Platform::MacOS);
    assert_eq!(platform_from("linux"), Platform::Linux);
    assert_eq!(platform_from("freebsd"), Platform::Other);
}

#[test]
fn machine_profile_follows_each_platform_contract() {
    let windows = |name: &str| -> Option<OsString> {
        (name == "ProgramData").then(|| OsString::from("D:/ProgramData"))
    };
    assert_eq!(
        machine_profile_for(Platform::Windows, &windows).unwrap(),
        PathBuf::from("D:/ProgramData").join("MoviePilot")
    );
    let missing = |_: &str| -> Option<OsString> { None };
    let error = machine_profile_for(Platform::Windows, &missing).unwrap_err();
    assert_eq!(error.code, "service_profile");
    assert_eq!(
        machine_profile_for(Platform::Linux, &missing).unwrap(),
        Path::new("/var/lib/moviepilot")
    );
    assert_eq!(
        machine_profile_for(Platform::MacOS, &missing).unwrap(),
        Path::new("/Library/Application Support/MoviePilot")
    );
    assert_eq!(
        machine_profile_for(Platform::Other, &missing)
            .unwrap_err()
            .code,
        "service_unsupported"
    );
}

#[test]
fn empty_programdata_is_not_a_machine_profile() {
    let empty = |_: &str| -> Option<OsString> { Some(OsString::new()) };
    assert_eq!(
        machine_profile_for(Platform::Windows, &empty)
            .unwrap_err()
            .code,
        "service_profile"
    );
}

#[test]
fn linux_init_detection_prefers_systemd_then_procd_then_openrc() {
    let systemd = |path: &Path| path == Path::new("/run/systemd/system");
    assert_eq!(
        detect_init_system_for(Platform::Linux, &systemd),
        InitSystem::Systemd
    );
    let procd = |path: &Path| {
        matches!(
            path.to_str(),
            Some("/etc/rc.common" | "/sbin/procd" | "/usr/sbin/procd")
        )
    };
    assert_eq!(
        detect_init_system_for(Platform::Linux, &procd),
        InitSystem::Procd
    );
    // systemd wins when an image carries both.
    let both = |path: &Path| path == Path::new("/run/systemd/system") || procd(path);
    assert_eq!(
        detect_init_system_for(Platform::Linux, &both),
        InitSystem::Systemd
    );
    // rc.common without procd is not enough to claim procd.
    let rc_only = |path: &Path| path == Path::new("/etc/rc.common");
    assert_eq!(
        detect_init_system_for(Platform::Linux, &rc_only),
        InitSystem::Unsupported
    );
    let openrc = |path: &Path| path == Path::new("/sbin/openrc-run");
    assert_eq!(
        detect_init_system_for(Platform::Linux, &openrc),
        InitSystem::Openrc
    );
    for candidate in linux::OPENRC_RUN_CANDIDATES {
        let present = |path: &Path| path == Path::new(candidate);
        assert_eq!(
            detect_init_system_for(Platform::Linux, &present),
            InitSystem::Openrc,
            "{candidate}"
        );
    }
    let nothing = |_: &Path| false;
    assert_eq!(
        detect_init_system_for(Platform::Linux, &nothing),
        InitSystem::Unsupported
    );
}

#[test]
fn fixed_platforms_map_to_their_init_environment() {
    let nothing = |_: &Path| false;
    assert_eq!(
        detect_init_system_for(Platform::Windows, &nothing),
        InitSystem::ServiceControlManager
    );
    assert_eq!(
        detect_init_system_for(Platform::MacOS, &nothing),
        InitSystem::Launchd
    );
    assert_eq!(
        detect_init_system_for(Platform::Other, &nothing),
        InitSystem::Unsupported
    );
}

#[test]
fn spec_appends_the_canonical_profile_argument_and_validates_text() {
    let command = spec("/usr/local/bin/mpd", "/var/lib/moviepilot", false)
        .command()
        .unwrap();
    assert_eq!(
        command,
        vec!["/usr/local/bin/mpd", "--profile", "/var/lib/moviepilot"]
    );
    #[cfg(unix)]
    {
        let invalid = ServiceSpec {
            executable: PathBuf::from(&std::ffi::OsString::from_vec(vec![0xff])),
            daemon_arguments: vec![],
            profile: PathBuf::from("/var/lib/moviepilot"),
            high_priority: false,
        };
        assert_eq!(invalid.command().unwrap_err().code, "service_encoding");
    }
}

#[test]
fn definition_dispatch_reports_the_unsupported_init_environment() {
    let target = spec("/usr/local/bin/mpd", "/var/lib/moviepilot", false);
    assert_eq!(
        definition(InitSystem::Unsupported, &target)
            .unwrap_err()
            .code,
        "service_unsupported"
    );
}

#[test]
fn status_serializes_to_the_documented_snake_case_states() {
    for (status, expected) in [
        (ServiceStatus::NotInstalled, "not_installed"),
        (ServiceStatus::InstalledStopped, "installed_stopped"),
        (ServiceStatus::InstalledRunning, "installed_running"),
        (ServiceStatus::PendingApproval, "pending_approval"),
        (ServiceStatus::Unsupported, "unsupported"),
        (ServiceStatus::Unknown, "unknown"),
    ] {
        assert_eq!(serde_json::to_value(status).unwrap(), expected);
    }
    assert_eq!(
        serde_json::to_value(InitSystem::ServiceControlManager).unwrap(),
        "service_control_manager"
    );
    assert_eq!(serde_json::to_value(Platform::MacOS).unwrap(), "macos");
}

#[test]
fn displayed_command_quotes_arguments_containing_spaces() {
    assert_eq!(
        quoted(OsStr::new("/usr/local/bin/mpc daemon")),
        "\"/usr/local/bin/mpc daemon\""
    );
    assert_eq!(quoted(OsStr::new("install")), "install");
    assert_eq!(quoted(OsStr::new("")), "\"\"");
}
