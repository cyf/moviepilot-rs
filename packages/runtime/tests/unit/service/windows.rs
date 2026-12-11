use super::*;
use std::path::PathBuf;

fn spec(profile: &str, high_priority: bool) -> ServiceSpec {
    ServiceSpec {
        executable: PathBuf::from("C:\\Program Files\\MoviePilot\\mpd.exe"),
        daemon_arguments: vec!["--service".into()],
        profile: PathBuf::from(profile),
        high_priority,
    }
}

#[test]
fn scm_create_sequence_carries_name_account_and_start_type() {
    let registration = scm_registration(&spec("C:\\ProgramData\\MoviePilot", false)).unwrap();
    assert_eq!(registration.service_name, "MoviePilot");
    assert_eq!(registration.display_name, "MoviePilot Daemon");
    assert_eq!(registration.account_name, "NT SERVICE\\MoviePilot");
    assert_eq!(registration.start_type, "delayed-auto");
    assert!(!registration.high_priority);
    assert_eq!(
            registration.install_commands[0],
            vec![
                "sc.exe",
                "create",
                "MoviePilot",
                "binPath=",
                "\"C:\\Program Files\\MoviePilot\\mpd.exe\" --service --profile C:\\ProgramData\\MoviePilot",
                "start=",
                "delayed-auto",
                "obj=",
                "NT SERVICE\\MoviePilot",
                "password=",
                "",
                "DisplayName=",
                "MoviePilot Daemon",
            ]
        );
    assert_eq!(
        registration.install_commands[1],
        vec![
            "sc.exe",
            "description",
            "MoviePilot",
            "MoviePilot Desktop background engine",
        ]
    );
    assert_eq!(
        registration.install_commands[2],
        vec![
            "sc.exe",
            "failure",
            "MoviePilot",
            "reset=",
            "86400",
            "actions=",
            "restart/5000/restart/10000/restart/30000",
        ]
    );
    assert_eq!(registration.start_commands.len(), 1);
    assert_eq!(
        registration.start_commands[0],
        vec!["sc.exe", "start", "MoviePilot"]
    );
    assert_eq!(
        registration.uninstall_commands,
        vec![
            vec!["sc.exe", "stop", "MoviePilot"],
            vec!["sc.exe", "delete", "MoviePilot"],
        ]
    );
}

#[test]
fn scm_high_priority_switches_to_immediate_autostart() {
    let registration = scm_registration(&spec("C:\\ProgramData\\MoviePilot", true)).unwrap();
    assert_eq!(registration.start_type, "auto");
    assert_eq!(registration.install_commands[0][6], "auto");
}

#[test]
fn scm_update_sequence_reconfigures_the_existing_service() {
    let registration = scm_registration(&spec("C:\\ProgramData\\MoviePilot", false)).unwrap();
    assert_eq!(registration.update_commands[0][1], "config");
    assert_eq!(
        registration.update_commands[0][4],
        registration.install_commands[0][4]
    );
}

#[test]
fn bin_path_quotes_profile_paths_containing_spaces() {
    let registration = scm_registration(&spec("C:\\Program Data\\My MoviePilot", false)).unwrap();
    let bin_path = &registration.install_commands[0][4];
    assert!(bin_path.starts_with("\"C:\\Program Files\\MoviePilot\\mpd.exe\""));
    assert!(bin_path.ends_with("--profile \"C:\\Program Data\\My MoviePilot\""));
}

#[test]
fn windows_quoting_follows_createprocess_rules() {
    assert_eq!(windows_quote("C:\\plain\\mpc.exe"), "C:\\plain\\mpc.exe");
    assert_eq!(windows_quote("a b"), "\"a b\"");
    assert_eq!(windows_quote("a\"b"), "\"a\\\"b\"");
    assert_eq!(windows_quote("ends\\"), "ends\\");
    // A quoted word doubles its trailing backslashes so the closing quote
    // survives the parser.
    assert_eq!(windows_quote("ends \\"), "\"ends \\\\\"");
    assert_eq!(windows_quote("a\\\"b"), "\"a\\\\\\\"b\"");
    assert_eq!(windows_quote(""), "\"\"");
}

#[test]
fn sc_query_states_map_even_with_localized_labels() {
    assert_eq!(
            parse_sc_query(
                true,
                "\nSERVICE_NAME: MoviePilot \n        TYPE : 10 WIN32_OWN_PROCESS \n        STATE : 4 RUNNING\n        WIN32_EXIT_CODE : 0 (0x0)\n"
            ),
            ServiceStatus::InstalledRunning
        );
    assert_eq!(
        parse_sc_query(true, "        状态              : 1  STOPPED \n"),
        ServiceStatus::InstalledStopped
    );
    assert_eq!(
        parse_sc_query(true, "        STATE : 2  START_PENDING \n"),
        ServiceStatus::PendingApproval
    );
    assert_eq!(
        parse_sc_query(true, "        STATE : 3  STOP_PENDING \n"),
        ServiceStatus::PendingApproval
    );
    assert_eq!(
        parse_sc_query(true, "        STATE : 7  PAUSED \n"),
        ServiceStatus::InstalledStopped
    );
    assert_eq!(
        parse_sc_query(false, "[SC] OpenService 失败 1060:\n\n指定的服务未安装。\n"),
        ServiceStatus::NotInstalled
    );
    assert_eq!(
        parse_sc_query(false, "[SC] OpenService failed 1058:"),
        ServiceStatus::InstalledStopped
    );
    assert_eq!(
        parse_sc_query(false, "[SC] OpenService failed 5: Access Denied"),
        ServiceStatus::Unknown
    );
    assert_eq!(
        parse_sc_query(true, "no state line at all"),
        ServiceStatus::Unknown
    );
}

#[test]
fn foreign_hosts_never_run_scm_side_effects() {
    let registration = scm_registration(&spec("C:\\ProgramData\\MoviePilot", false)).unwrap();
    if !cfg!(windows) {
        assert_eq!(
            install_scm(&registration).unwrap_err().code,
            "service_unsupported"
        );
        assert_eq!(uninstall_scm().unwrap_err().code, "service_unsupported");
        assert_eq!(
            elevate(&PathBuf::from("C:\\mpc.exe"), &[])
                .unwrap_err()
                .code,
            "service_unsupported"
        );
        assert_eq!(scm_status(), ServiceStatus::Unsupported);
    }
}

#[cfg(windows)]
#[test]
fn powershell_quoting_doubles_single_quotes() {
    assert_eq!(powershell_quote("it's"), "'it''s'");
    assert_eq!(powershell_quote("plain"), "'plain'");
}
