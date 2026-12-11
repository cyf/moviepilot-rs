//! Bounded spawn_blocking for async callers that must not pin Tokio workers on Fjall I/O.
use crate::Result;
use std::sync::{Arc, OnceLock};
use tokio::sync::Semaphore;

static LIMIT: OnceLock<Arc<Semaphore>> = OnceLock::new();

fn permits() -> Arc<Semaphore> {
    LIMIT
        .get_or_init(|| {
            let n = std::thread::available_parallelism()
                .map(|n| n.get().saturating_mul(2).clamp(4, 32))
                .unwrap_or(8);
            Arc::new(Semaphore::new(n))
        })
        .clone()
}

pub async fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let permit = permits()
        .acquire_owned()
        .await
        .map_err(|_| crate::AppError::new("database", "Database worker unavailable"))?;
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .map_err(|e| crate::AppError::new("database", e.to_string()))?;
    result
}
