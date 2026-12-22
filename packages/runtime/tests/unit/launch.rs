use super::*;

#[test]
fn local_availability_requires_a_daemon_binary_or_an_active_lease() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("profile");
    let mut launch = LaunchSpec {
        executable: root.path().join("mpd"),
        args: Vec::new(),
    };
    assert!(!launch.available(&profile));
    assert!(!profile.exists());
    let lease = control::RuntimeLease::acquire(&profile).unwrap();
    assert!(launch.available(&profile));
    drop(lease);
    assert!(!launch.available(&profile));
    launch.executable = std::env::current_exe().unwrap();
    assert!(launch.available(&profile));
}

#[tokio::test]
async fn stopped_system_service_returns_without_starting_a_user_daemon() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("uncreated-profile");
    let error = connect_service(&profile, crate::service::ServiceStatus::InstalledStopped)
        .await
        .err()
        .expect("A stopped service cannot supply a client");
    assert_eq!(error.code, "service_stopped");
    assert!(!profile.exists());
}

#[test]
fn launcher_preserves_os_arguments_and_appends_an_explicit_profile() {
    let root = tempfile::tempdir().unwrap();
    let executable = std::env::current_exe().unwrap();
    let args: Vec<OsString> = vec!["--daemon".into(), "literal argument with spaces".into()];
    let command = command(
        root.path(),
        &LaunchSpec {
            executable: executable.clone(),
            args: args.clone(),
        },
    )
    .unwrap();
    assert_eq!(command.get_program(), executable);
    let actual: Vec<_> = command.get_args().map(OsString::from).collect();
    assert_eq!(&actual[..2], &args);
    assert_eq!(actual[2], "--profile");
    assert_eq!(actual[3], root.path());
}
#[test]
fn startup_diagnostics_are_pid_fenced_and_never_contain_provider_messages() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("run")).unwrap();
    publish_failure(
        root.path(),
        &AppError::new("restore_pending", "credential-bearing-private-message"),
    );
    let bytes = std::fs::read(root.path().join("run").join(FAILURE_FILE)).unwrap();
    assert!(!String::from_utf8(bytes)
        .unwrap()
        .contains("credential-bearing"));
    assert_eq!(
        failure(root.path(), std::process::id()).unwrap().code,
        "restore_pending"
    );
    assert!(failure(root.path(), std::process::id().wrapping_add(1)).is_none());
    clear_failure(root.path());
    assert!(failure(root.path(), std::process::id()).is_none());
}
