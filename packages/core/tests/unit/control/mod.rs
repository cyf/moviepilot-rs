use super::*;
use crate::vault::Vault;

struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        Err(AppError::new("credentials", "No fixture credential"))
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn terminal_listener_cancellation_wakes_the_daemon_host() {
    let root = tempfile::tempdir().unwrap();
    let lease = RuntimeLease::acquire(root.path()).unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let server = start(engine, &lease).await.unwrap();
    server.task.as_ref().unwrap().abort();
    tokio::time::timeout(Duration::from_secs(1), server.stop_requested())
        .await
        .unwrap();
    server.shutdown().await;
    assert!(!root.path().join("run/control.json").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn service_control_is_group_readable_and_lifecycle_is_managed_by_the_os() {
    use std::os::unix::fs::{chown, FileTypeExt, PermissionsExt};

    let root = tempfile::tempdir_in("/tmp").unwrap();
    // macOS inherits the parent directory's group. Match the installed profile.
    // SAFETY: getegid takes no arguments.
    let service_group = unsafe { libc::getegid() };
    chown(root.path(), None, Some(service_group)).unwrap();
    let lease = RuntimeLease::acquire_service(root.path()).unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let server = start(engine, &lease).await.unwrap();
    let run = root.path().join("run");
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&run), 0o750);
    assert_eq!(mode(&run.join("engine.lock")), 0o600);
    assert_eq!(mode(&run.join("control.json")), 0o640);

    let client = Client::connect_service(root.path()).unwrap();
    let socket = run.join(&client.discovery.name);
    assert!(std::fs::symlink_metadata(&socket)
        .unwrap()
        .file_type()
        .is_socket());
    assert_eq!(mode(&socket), 0o660);
    assert_eq!(client.status().await.unwrap().state, "running");
    assert_eq!(client.stop(true).await.unwrap_err().code, "service_managed");
    server.shutdown().await;
}
