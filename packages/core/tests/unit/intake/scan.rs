use super::*;

struct NoCredentials;
impl crate::vault::Vault for NoCredentials {
    fn get(&self, _: &str) -> Result<String> {
        Err(failure("credentials"))
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("No credentials are needed for a scan");
    }
}

#[test]
fn aborting_monitor_cancels_its_queued_blocking_scan_before_publishing_observations() {
    let temporary = tempfile::tempdir().unwrap();
    let incoming = temporary.path().join("incoming");
    let destination = temporary.path().join("destination");
    std::fs::create_dir(&incoming).unwrap();
    std::fs::create_dir(&destination).unwrap();
    std::fs::write(incoming.join("Arrival.2026.mkv"), b"source preserved").unwrap();
    let engine =
        Engine::with_vault(&temporary.path().join("profile"), Arc::new(NoCredentials)).unwrap();
    let source = engine
        .save_intake_source(IntakeSource {
            name: "Monitor cancellation".into(),
            source_path: incoming.to_string_lossy().into(),
            destination_path: destination.to_string_lossy().into(),
            monitoring_enabled: true,
            import_existing: true,
            settle_seconds: 0,
            ..Default::default()
        })
        .unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let blocker = runtime.spawn_blocking(move || {
        started_tx.send(()).unwrap();
        release_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
    });
    started_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    runtime.block_on(async {
        let scanning = engine.clone();
        let monitor = tokio::spawn(async move { scanning.intake_monitor_tick().await });
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while engine.intake_scan_gate.available_permits() != 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        monitor.abort();
        assert!(monitor.await.unwrap_err().is_cancelled());
        release_tx.send(()).unwrap();
        blocker.await.unwrap();
        // This fence runs after the queued scanner in the single blocking worker.
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        assert!(engine
            .intake_entries(IntakePageRequest::default())
            .unwrap()
            .items
            .is_empty());
        assert!(!engine.saved_intake_source(&source.id).unwrap().initialized);
    });
    assert_eq!(
        std::fs::read(incoming.join("Arrival.2026.mkv")).unwrap(),
        b"source preserved"
    );
}
