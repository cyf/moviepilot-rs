use super::*;
use crate::{control::events::EventHub, vault::Vault};
use tokio::sync::watch;

struct NoVault;

impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        Err(AppError::new("credentials", "No fixture credential"))
    }

    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}

fn state() -> (tempfile::TempDir, State) {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let accepting = Arc::new(AtomicBool::new(true));
    let event_hub = EventHub::new("instance".into(), accepting.clone());
    let (stop_request, _) = watch::channel(false);
    (
        root,
        State {
            engine,
            accepting,
            lifecycle: Lifecycle {
                instance: "instance".into(),
                event_hub,
                stop_request,
                phase: watch::channel(Phase::Ready).0,
            },
            requests: Arc::new(Semaphore::new(16)),
            lifecycle_requests: Arc::new(Semaphore::new(16)),
            event_requests: Arc::new(Semaphore::new(8)),
            service: false,
        },
    )
}

#[tokio::test]
async fn lifecycle_stop_requires_the_current_instance() {
    let (_root, state) = state();
    assert_eq!(
        state
            .clone()
            .stop(Context::current(), "stale-instance".into(), true,)
            .await
            .unwrap_err()
            .code,
        "daemon_changed"
    );
    let stopped = state
        .stop(Context::current(), "instance".into(), true)
        .await
        .unwrap();
    assert_eq!(stopped.state, "stopping");
}
