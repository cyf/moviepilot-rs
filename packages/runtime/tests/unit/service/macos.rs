use super::*;
use std::path::PathBuf;

fn spec(profile: &str, high_priority: bool) -> ServiceSpec {
    ServiceSpec {
        executable: PathBuf::from("/Applications/mpg.app/Contents/MacOS/mpd"),
        daemon_arguments: Vec::new(),
        profile: PathBuf::from(profile),
        high_priority,
    }
}

#[test]
fn launch_daemon_plist_carries_the_machine_contract() {
    let plist = launch_daemon(&spec("/Library/Application Support/MoviePilot", false)).unwrap();
    assert_eq!(plist.label, "org.moviepilot.desktop");
    assert_eq!(
        plist.path,
        "/Library/LaunchDaemons/org.moviepilot.desktop.plist"
    );
    assert_eq!(plist.user, "_moviepilot");
    assert_eq!(plist.group, "_moviepilot");
    assert_eq!(
        plist.stdout_path,
        "/Library/Application Support/MoviePilot/logs/service.stdout.log"
    );
    assert_eq!(
        plist.stderr_path,
        "/Library/Application Support/MoviePilot/logs/service.stderr.log"
    );
    let contents = &plist.contents;
    assert!(contents.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
    assert!(contents.contains("<!DOCTYPE plist PUBLIC"));
    assert!(contents.contains("<key>Label</key>\n    <string>org.moviepilot.desktop</string>"));
    assert!(contents.contains("<key>ProgramArguments</key>"));
    assert!(contents.contains("<string>/Applications/mpg.app/Contents/MacOS/mpd</string>"));
    assert!(contents.contains("<string>--profile</string>"));
    assert!(contents.contains("<string>/Library/Application Support/MoviePilot</string>"));
    assert!(contents.contains("<key>RunAtLoad</key>\n    <true/>"));
    assert!(contents.contains("<key>KeepAlive</key>"));
    assert!(contents.contains("<key>SuccessfulExit</key>\n        <false/>"));
    assert!(contents.contains("<key>UserName</key>\n    <string>_moviepilot</string>"));
    assert!(contents.contains("<key>GroupName</key>\n    <string>_moviepilot</string>"));
    assert!(contents.contains("<key>StandardOutPath</key>"));
    assert!(contents.contains("<key>StandardErrorPath</key>"));
    assert!(contents.contains("<key>ProcessType</key>\n    <string>Background</string>"));
    assert!(!contents.contains("<key>Nice</key>"));
    assert!(contents.ends_with("</plist>\n"));
}

#[test]
fn launch_daemon_high_priority_adds_only_the_nice_key() {
    let plist = launch_daemon(&spec("/Library/Application Support/MoviePilot", true)).unwrap();
    assert!(plist.high_priority);
    assert!(plist.contents.contains("<key>Nice</key>"));
    assert!(plist.contents.contains("<integer>-5</integer>"));
    assert!(!plist.contents.contains("LowPriorityBackgroundIO"));
}

#[test]
fn plist_values_are_xml_escaped() {
    assert_eq!(xml_escape("a & b"), "a &amp; b");
    assert_eq!(xml_escape("<x>"), "&lt;x&gt;");
    assert_eq!(xml_escape("\"q\"'r'"), "&quot;q&quot;&apos;r&apos;");
    let plist = launch_daemon(&spec("/mnt/R&D/MoviePilot", false)).unwrap();
    assert!(plist
        .contents
        .contains("<string>/mnt/R&amp;D/MoviePilot</string>"));
    assert!(!plist
        .contents
        .contains("<string>/mnt/R&D/MoviePilot</string>"));
}

#[test]
fn launchd_replies_map_onto_typed_status() {
    assert_eq!(
        parse_launchd(true, "pid = 4242\nstate = running\n", true),
        ServiceStatus::InstalledRunning
    );
    assert_eq!(
        parse_launchd(true, "state = not running\n", true),
        ServiceStatus::InstalledStopped
    );
    assert_eq!(
        parse_launchd(
            false,
            "Bad request: Could not find service \"org.moviepilot.desktop\" in domain for system",
            false
        ),
        ServiceStatus::NotInstalled
    );
    assert_eq!(
        parse_launchd(false, "Could not find service in domain", true),
        ServiceStatus::InstalledStopped
    );
    assert_eq!(
        parse_launchd(false, "operation not permitted: not privileged", false),
        ServiceStatus::Unknown
    );
    assert_eq!(
        parse_launchd(false, "you are not privileged to query this service", true),
        ServiceStatus::InstalledStopped
    );
    assert_eq!(
        parse_launchd(false, "some other launchd fault", true),
        ServiceStatus::Unknown
    );
}

#[test]
fn foreign_hosts_never_run_macos_side_effects() {
    let plist = launch_daemon(&spec("/Library/Application Support/MoviePilot", false)).unwrap();
    if !cfg!(target_os = "macos") {
        assert_eq!(
            install_launch_daemon(&plist).unwrap_err().code,
            "service_unsupported"
        );
        assert_eq!(
            uninstall_launch_daemon().unwrap_err().code,
            "service_unsupported"
        );
    }
    if crate::service::detect_platform() != crate::service::Platform::MacOS {
        assert_eq!(launch_daemon_status(), ServiceStatus::Unsupported);
    }
}

#[test]
fn elevation_command_quoting_is_safe() {
    assert_eq!(
        shell_quote("/Applications/Movie Pilot/mpc"),
        "'/Applications/Movie Pilot/mpc'"
    );
    assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    assert_eq!(
        applescript_quote("echo \"hello\""),
        "\"echo \\\"hello\\\"\""
    );
    if !cfg!(target_os = "macos") {
        let error = elevate(Path::new("/usr/local/bin/mpc"), &[]).unwrap_err();
        assert_eq!(error.code, "service_unsupported");
    }
}
