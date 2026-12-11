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
