use super::*;
use std::path::PathBuf;

fn spec(profile: &str, high_priority: bool) -> ServiceSpec {
    ServiceSpec {
        executable: PathBuf::from("/usr/local/bin/mpd"),
        daemon_arguments: Vec::new(),
        profile: PathBuf::from(profile),
        high_priority,
    }
}

fn contains(contents: &str, line: &str) -> bool {
    contents.lines().any(|candidate| candidate == line)
}

#[test]
fn systemd_unit_carries_the_machine_daemon_contract() {
    let unit = systemd_unit(&spec("/var/lib/moviepilot", false)).unwrap();
    assert_eq!(unit.path, "/etc/systemd/system/moviepilot.service");
    assert_eq!(unit.user, "moviepilot");
    assert_eq!(unit.group, "moviepilot");
    assert!(!unit.high_priority);
    let contents = &unit.contents;
    assert!(contains(contents, "[Unit]"));
    assert!(contains(
        contents,
        "Description=MoviePilot Desktop background engine"
    ));
    assert!(contains(contents, "After=network-online.target"));
    assert!(contains(contents, "Wants=network-online.target"));
    assert!(contains(contents, "[Service]"));
    assert!(contains(contents, "Type=exec"));
    assert!(contains(contents, "User=moviepilot"));
    assert!(contains(contents, "Group=moviepilot"));
    assert!(contains(contents, "WorkingDirectory=/var/lib/moviepilot"));
    assert!(contains(
        contents,
        "ExecStart=/usr/local/bin/mpd --profile /var/lib/moviepilot"
    ));
    assert!(contains(contents, "Restart=on-failure"));
    assert!(contains(contents, "RestartSec=5s"));
    assert!(!contents.contains("Nice="));
    assert!(!contents.contains("IOSchedulingClass="));
    assert!(contains(contents, "[Install]"));
    assert!(contains(contents, "WantedBy=multi-user.target"));
    assert!(contents.ends_with('\n'));
}

#[test]
fn systemd_high_priority_adds_only_the_documented_tunings() {
    let unit = systemd_unit(&spec("/var/lib/moviepilot", true)).unwrap();
    assert!(unit.high_priority);
    assert!(contains(&unit.contents, "Nice=-5"));
    assert!(contains(&unit.contents, "IOSchedulingClass=best-effort"));
    assert!(!unit.contents.contains("IOSchedulingPriority="));
}

#[test]
fn systemd_exec_start_quotes_words_outside_the_safe_set() {
    let unit = systemd_unit(&spec("/srv/daemons/my daemon", false)).unwrap();
    assert!(contains(
        &unit.contents,
        "ExecStart=/usr/local/bin/mpd --profile \"/srv/daemons/my daemon\""
    ));
    assert!(contains(
        &unit.contents,
        "WorkingDirectory=\"/srv/daemons/my daemon\""
    ));
}

#[test]
fn systemd_quoting_escapes_backslashes_and_quotes() {
    assert_eq!(systemd_quote("plain/path-1"), "plain/path-1");
    assert_eq!(systemd_quote("a b"), "\"a b\"");
    assert_eq!(systemd_quote("a\"b"), "\"a\\\"b\"");
    assert_eq!(systemd_quote("a\\b"), "\"a\\\\b\"");
    assert_eq!(systemd_quote("100%ready"), "\"100%%ready\"");
    assert_eq!(systemd_quote(""), "\"\"");
}

#[test]
fn shell_quoting_survives_single_quotes_and_spaces() {
    assert_eq!(shell_quote("/usr/local/bin/mpc"), "/usr/local/bin/mpc");
    assert_eq!(shell_quote("/a b"), "'/a b'");
    assert_eq!(shell_quote("/it's"), "'/it'\\''s'");
}

#[test]
fn openrc_script_uses_the_documented_directives() {
    let script = openrc_script(&spec("/var/lib/moviepilot", false)).unwrap();
    assert_eq!(script.path, "/etc/init.d/moviepilot");
    assert_eq!(script.user, "moviepilot");
    let contents = &script.contents;
    assert_eq!(contents.lines().next().unwrap(), "#!/sbin/openrc-run");
    assert!(contains(contents, "command=/usr/local/bin/mpd"));
    assert!(contains(contents, "command_user=\"moviepilot:moviepilot\""));
    assert!(contains(
        contents,
        "pidfile=\"/run/moviepilot/moviepilot.pid\""
    ));
    assert!(contains(contents, "depend() {"));
    assert!(contains(contents, "    need net"));
    assert!(contains(
            contents,
            "    start-stop-daemon --start --quiet --background --make-pidfile --pidfile \"$pidfile\" \\"
        ));
    assert!(contents.contains(
        "--chuid \"$command_user\" --exec \"$command\" -- --profile /var/lib/moviepilot"
    ));
    assert!(contents.contains(
        "start-stop-daemon --stop --quiet --pidfile \"$pidfile\" --retry TERM/30/KILL/5"
    ));
    assert!(!contents.contains("--nicelevel"));
    assert!(contents.ends_with('\n'));
}

#[test]
fn openrc_high_priority_nices_the_daemon_and_quotes_special_paths() {
    let script = openrc_script(&spec("/srv/my daemon", true)).unwrap();
    let contents = &script.contents;
    assert!(contents.contains("--start --quiet --nicelevel -5 --background"));
    assert!(contents.contains("-- --profile '/srv/my daemon'"));
}

#[test]
fn systemctl_show_replies_map_onto_typed_status() {
    for (output, expected) in [
        (
            "LoadState=loaded\nActiveState=active\n",
            ServiceStatus::InstalledRunning,
        ),
        (
            "LoadState=loaded\nActiveState=inactive\n",
            ServiceStatus::InstalledStopped,
        ),
        (
            "LoadState=loaded\nActiveState=failed\n",
            ServiceStatus::InstalledStopped,
        ),
        (
            "LoadState=loaded\nActiveState=activating\n",
            ServiceStatus::PendingApproval,
        ),
        (
            "LoadState=loaded\nActiveState=deactivating\n",
            ServiceStatus::PendingApproval,
        ),
        (
            "LoadState=not-found\nActiveState=inactive\n",
            ServiceStatus::NotInstalled,
        ),
        ("LoadState=bad\n", ServiceStatus::NotInstalled),
        ("", ServiceStatus::Unknown),
        ("LoadState=loaded\n", ServiceStatus::Unknown),
        (
            "LoadState=loaded\nActiveState=weird\n",
            ServiceStatus::Unknown,
        ),
    ] {
        assert_eq!(parse_systemctl_show(output), expected, "{output}");
    }
}

#[test]
fn openrc_status_mapping_follows_rc_service_exit_codes() {
    assert_eq!(
        openrc_status_for(false, Some(0)),
        ServiceStatus::NotInstalled
    );
    assert_eq!(
        openrc_status_for(true, Some(0)),
        ServiceStatus::InstalledRunning
    );
    assert_eq!(
        openrc_status_for(true, Some(3)),
        ServiceStatus::InstalledStopped
    );
    assert_eq!(openrc_status_for(true, Some(4)), ServiceStatus::Unknown);
    assert_eq!(openrc_status_for(true, None), ServiceStatus::Unknown);
}

#[test]
fn procd_script_uses_the_documented_directives() {
    let script = procd_script(&spec("/var/lib/moviepilot", false)).unwrap();
    assert_eq!(script.path, "/etc/init.d/moviepilot");
    assert_eq!(script.init, "procd");
    assert_eq!(script.user, "moviepilot");
    let contents = &script.contents;
    assert_eq!(contents.lines().next().unwrap(), "#!/bin/sh /etc/rc.common");
    assert!(contains(contents, "USE_PROCD=1"));
    assert!(contains(contents, "start_service() {"));
    assert!(contains(contents, "    procd_open_instance"));
    assert!(contains(
        contents,
        "    procd_set_param command /usr/local/bin/mpd --profile /var/lib/moviepilot"
    ));
    assert!(contains(
        contents,
        "    procd_set_param user \"moviepilot\""
    ));
    assert!(contains(
        contents,
        "    procd_set_param group \"moviepilot\""
    ));
    assert!(contains(contents, "    procd_set_param respawn 3600 5 5"));
    assert!(contains(contents, "    procd_close_instance"));
    assert!(!contents.contains("procd_set_param nice"));
    assert!(contents.ends_with('\n'));
}

#[test]
fn procd_high_priority_only_adds_the_nice_parameter() {
    let script = procd_script(&spec("/var/lib/moviepilot", true)).unwrap();
    assert!(contains(&script.contents, "    procd_set_param nice -5"));
    let normal = procd_script(&spec("/var/lib/moviepilot", false)).unwrap();
    assert!(!normal.contents.contains("nice"));
}

#[test]
fn procd_status_maps_ubus_instance_state() {
    assert_eq!(procd_status_for(false, None), ServiceStatus::NotInstalled);
    assert_eq!(procd_status_for(true, None), ServiceStatus::Unknown);
    assert_eq!(
        procd_status_for(true, Some("not json")),
        ServiceStatus::Unknown
    );
    assert_eq!(
        procd_status_for(true, Some(r#"{"moviepilot":{"instances":{}}}"#)),
        ServiceStatus::InstalledStopped
    );
    assert_eq!(
        procd_status_for(
            true,
            Some(r#"{"moviepilot":{"instances":{"instance1":{"running":true,"pid":42}}}}"#)
        ),
        ServiceStatus::InstalledRunning
    );
    assert_eq!(
        procd_status_for(
            true,
            Some(r#"{"moviepilot":{"instances":{"instance1":{"running":false}}}}"#)
        ),
        ServiceStatus::InstalledStopped
    );
}

#[test]
fn foreign_hosts_never_run_linux_side_effects() {
    let script = openrc_script(&spec("/var/lib/moviepilot", false)).unwrap();
    let procd = procd_script(&spec("/var/lib/moviepilot", false)).unwrap();
    let unit = systemd_unit(&spec("/var/lib/moviepilot", false)).unwrap();
    if !cfg!(target_os = "linux") {
        assert_eq!(
            install_systemd(&unit).unwrap_err().code,
            "service_unsupported"
        );
        assert_eq!(
            install_procd(&procd).unwrap_err().code,
            "service_unsupported"
        );
        assert_eq!(
            install_openrc(&script).unwrap_err().code,
            "service_unsupported"
        );
        assert_eq!(uninstall_systemd().unwrap_err().code, "service_unsupported");
        assert_eq!(uninstall_procd().unwrap_err().code, "service_unsupported");
        assert_eq!(uninstall_openrc().unwrap_err().code, "service_unsupported");
        assert_eq!(
            elevate(&PathBuf::from("/usr/local/bin/mpc"), &[])
                .unwrap_err()
                .code,
            "service_unsupported"
        );
        // Status runners guard the host before touching commands.
        if crate::service::detect_platform() != crate::service::Platform::Linux {
            assert_eq!(systemd_status(), ServiceStatus::Unsupported);
            assert_eq!(procd_status(), ServiceStatus::Unsupported);
            assert_eq!(openrc_status(), ServiceStatus::Unsupported);
        }
    }
}
