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
            token: "a".repeat(64).into(),
            accepting,
            lifecycle: Lifecycle {
                instance: "instance".into(),
                event_hub,
                stop_request,
            },
            requests: Arc::new(Semaphore::new(16)),
            lifecycle_requests: Arc::new(Semaphore::new(16)),
            event_requests: Arc::new(Semaphore::new(8)),
        },
    )
}

#[tokio::test]
async fn lifecycle_methods_require_the_current_token_and_instance() {
    let (_root, state) = state();
    assert_eq!(
        state
            .clone()
            .status(Context::current(), "b".repeat(64))
            .await
            .unwrap_err()
            .code,
        "control_authentication"
    );
    assert_eq!(
        state
            .clone()
            .stop(
                Context::current(),
                "a".repeat(64),
                "stale-instance".into(),
                true,
            )
            .await
            .unwrap_err()
            .code,
        "daemon_changed"
    );
    let stopped = state
        .stop(Context::current(), "a".repeat(64), "instance".into(), true)
        .await
        .unwrap();
    assert_eq!(stopped.state, "stopping");
}
