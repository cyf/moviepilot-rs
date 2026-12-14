use super::*;

#[tokio::test]
async fn polls_library_when_native_notifications_are_unavailable() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("Media");
    fs::create_dir(&root).unwrap();
    let engine = Engine::open(&temporary.path().join("profile")).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = root.to_str().unwrap().to_owned();
    settings.library_watch_enabled = true;
    engine.save_settings(settings).unwrap();

    let monitored = engine.clone();
    let worker = tokio::spawn(async move {
        monitored
            .monitor_library(None, &Notify::new(), Duration::from_millis(100))
            .await;
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while engine.library_inventory().unwrap().last_scan.is_none() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let video = root.join("Film.2026.mkv");
        fs::write(&video, b"video fixture").unwrap();
        while !engine
            .library_inventory()
            .unwrap()
            .files
            .iter()
            .any(|file| {
                Path::new(&file.path).file_name() == video.file_name()
                    && file.availability == LibraryAvailability::Present
            })
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        fs::remove_file(&video).unwrap();
        while !engine
            .library_inventory()
            .unwrap()
            .files
            .iter()
            .any(|file| {
                Path::new(&file.path).file_name() == video.file_name()
                    && file.availability == LibraryAvailability::Missing
            })
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
}
