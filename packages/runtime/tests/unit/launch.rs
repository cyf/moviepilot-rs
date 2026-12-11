use super::*;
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
