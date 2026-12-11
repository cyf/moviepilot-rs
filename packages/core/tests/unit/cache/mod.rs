use super::*;
use crate::AppError;
use std::sync::atomic::AtomicUsize;
use tokio::sync::oneshot;

#[tokio::test]
async fn concurrent_misses_share_success_but_errors_are_retried() {
    let policy = Arc::new(CachePolicy::new(true));
    let cache = MemoryCache::new(policy.clone(), 4, Duration::from_secs(60));
    let calls = AtomicUsize::new(0);
    let fetch = || async {
        calls.fetch_add(1, Ordering::SeqCst);
        tokio::task::yield_now().await;
        Ok(42)
    };
    let (first, second) = tokio::join!(
        cache.get_or_fetch(policy.generation(), "success", fetch()),
        cache.get_or_fetch(policy.generation(), "success", fetch())
    );
    assert_eq!((first.unwrap(), second.unwrap()), (42, 42));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let failed: Result<i32> = cache
        .get_or_fetch(policy.generation(), "failure", async {
            Err(AppError::new("authentication", "Test rejection"))
        })
        .await;
    assert_eq!(failed.unwrap_err().code, "authentication");
    assert_eq!(
        cache
            .get_or_fetch(policy.generation(), "failure", async { Ok(7) })
            .await
            .unwrap(),
        7
    );
}

#[tokio::test]
async fn disabling_and_reenabling_cannot_resurrect_an_inflight_read() {
    let policy = Arc::new(CachePolicy::new(true));
    let cache = Arc::new(MemoryCache::new(policy.clone(), 4, Duration::from_secs(60)));
    let generation = policy.generation();
    let (started, wait_started) = oneshot::channel();
    let (finish, wait_finish) = oneshot::channel();
    let task_cache = cache.clone();
    let pending = tokio::spawn(async move {
        task_cache
            .get_or_fetch(generation, "key", async {
                started.send(()).unwrap();
                wait_finish.await.unwrap();
                Ok(1)
            })
            .await
            .unwrap()
    });
    wait_started.await.unwrap();
    policy.configure(false);
    cache.clear();
    assert_eq!(
        cache
            .get_or_fetch(policy.generation(), "key", async { Ok(2) })
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        cache
            .get_or_fetch(policy.generation(), "key", async { Ok(3) })
            .await
            .unwrap(),
        3
    );
    policy.configure(true);
    finish.send(()).unwrap();
    assert_eq!(pending.await.unwrap(), 1);
    assert_eq!(
        cache
            .get_or_fetch(policy.generation(), "key", async { Ok(4) })
            .await
            .unwrap(),
        4
    );
    assert_eq!(
        cache
            .get_or_fetch(policy.generation(), "key", async { Ok(5) })
            .await
            .unwrap(),
        4
    );
    // A provider created before invalidation also cannot read or write new entries.
    assert_eq!(
        cache
            .get_or_fetch(generation, "key", async { Ok(6) })
            .await
            .unwrap(),
        6
    );
}

#[tokio::test]
async fn entries_expire_and_capacity_is_bounded() {
    let policy = Arc::new(CachePolicy::new(true));
    let cache = MemoryCache::new(policy.clone(), 3, Duration::from_millis(40));
    cache
        .get_or_fetch(policy.generation(), 0, async { Ok(1) })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(
        cache
            .get_or_fetch(policy.generation(), 0, async { Ok(2) })
            .await
            .unwrap(),
        2
    );
    for key in 1..100 {
        cache
            .get_or_fetch(policy.generation(), key, async { Ok(key) })
            .await
            .unwrap();
    }
    cache.values.run_pending_tasks().await;
    assert!(cache.values.entry_count() <= 3);
}

#[tokio::test]
async fn disabling_optional_cache_preserves_private_download_selection_handles() {
    struct NoVault;
    impl crate::vault::Vault for NoVault {
        fn get(&self, _: &str) -> Result<String> {
            Err(AppError::new("credentials", "Not configured"))
        }
        fn set(&self, _: &str, _: &str) -> Result<()> {
            Ok(())
        }
    }
    let root = tempfile::tempdir().unwrap();
    let engine = crate::Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let release: crate::models::Release = serde_json::from_value(serde_json::json!({
        "guid":"private-guid", "title":"Selected film", "indexer":"test",
        "download_url":"https://tracker.invalid/download?passkey=private", "size":1000,
        "seeders":1, "protocol":"torrent"
    }))
    .unwrap();
    let public = engine.cache_releases(vec![release]).unwrap().remove(0);
    assert!(public.download_url.is_empty());
    assert_ne!(public.guid, "private-guid");
    for enabled in [false, true, false] {
        let mut settings = engine.settings().unwrap();
        settings.memory_cache = enabled;
        engine.save_settings(settings).unwrap();
        let selected = crate::service::lock(&engine.releases).unwrap();
        assert_eq!(
            selected.get(&public.guid).unwrap().release.download_url,
            "https://tracker.invalid/download?passkey=private"
        );
    }
    assert!(engine
        .db
        .list::<serde_json::Value>("releases")
        .unwrap()
        .is_empty());
}
