use moviepilot_core::{
    commands::CommandRequest,
    models::Settings,
    music::recognition::{MusicRecognitionCacheItem, MusicRecognitionCachePage},
    Engine,
};

#[tokio::test]
async fn recognition_cache_lists_counts_deletes_and_clears_without_touching_settings() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::open(root.path()).unwrap();
    let mut settings = Settings::initial();
    settings.memory_cache = true;
    engine
        .execute(CommandRequest::SaveSettings {
            settings: settings.clone(),
        })
        .await
        .unwrap();

    engine
        .remember_music_recognition(MusicRecognitionCacheItem {
            key: "[music:v1]positive".into(),
            media_id: "recording-1".into(),
            title: "Fixture Song".into(),
            artists: vec!["Fixture Artist".into()],
            album: "Fixture Album".into(),
            year: "2026".into(),
            music_type: "recording".into(),
            cover_url: "https://cover.example/a.jpg".into(),
        })
        .unwrap();
    engine
        .remember_music_recognition(MusicRecognitionCacheItem {
            key: "[music:v1]negative".into(),
            media_id: String::new(),
            title: "Missing Song".into(),
            artists: vec!["Missing Artist".into()],
            album: String::new(),
            year: String::new(),
            music_type: "recording".into(),
            cover_url: String::new(),
        })
        .unwrap();

    let page: MusicRecognitionCachePage = serde_json::from_value(
        engine
            .execute(CommandRequest::MusicRecognitionCache)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(page.count, 2);
    assert_eq!(page.recognized, 1);
    assert_eq!(page.unrecognized, 1);
    assert_eq!(page.data[0].key, "[music:v1]negative");
    assert_eq!(page.data[1].media_id, "recording-1");

    engine
        .execute(CommandRequest::DeleteMusicRecognitionCache {
            key: "[music:v1]negative".into(),
        })
        .await
        .unwrap();
    let page: MusicRecognitionCachePage = serde_json::from_value(
        engine
            .execute(CommandRequest::MusicRecognitionCache)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(page.count, 1);
    assert_eq!(page.recognized, 1);
    assert_eq!(page.unrecognized, 0);

    engine
        .execute(CommandRequest::ClearMusicRecognitionCache)
        .await
        .unwrap();
    let page: MusicRecognitionCachePage = serde_json::from_value(
        engine
            .execute(CommandRequest::MusicRecognitionCache)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(page.count, 0);

    let after = engine.settings().unwrap();
    assert_eq!(after.memory_cache, settings.memory_cache);
    assert_eq!(after.tmdb_url, settings.tmdb_url);
}

#[tokio::test]
async fn positive_entries_survive_memory_cache_disable_while_negatives_do_not() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::open(root.path()).unwrap();
    let mut settings = Settings::initial();
    settings.memory_cache = true;
    engine
        .execute(CommandRequest::SaveSettings {
            settings: settings.clone(),
        })
        .await
        .unwrap();
    engine
        .remember_music_recognition(MusicRecognitionCacheItem {
            key: "[music:v1]keep".into(),
            media_id: "album-1".into(),
            title: "Keep".into(),
            artists: vec!["Artist".into()],
            album: "Album".into(),
            year: "2024".into(),
            music_type: "recording".into(),
            cover_url: String::new(),
        })
        .unwrap();
    engine
        .remember_music_recognition(MusicRecognitionCacheItem {
            key: "[music:v1]drop".into(),
            media_id: String::new(),
            title: "Drop".into(),
            artists: vec!["Artist".into()],
            album: String::new(),
            year: String::new(),
            music_type: "recording".into(),
            cover_url: String::new(),
        })
        .unwrap();

    settings.memory_cache = false;
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();

    let page: MusicRecognitionCachePage = serde_json::from_value(
        engine
            .execute(CommandRequest::MusicRecognitionCache)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(page.count, 1);
    assert_eq!(page.data[0].key, "[music:v1]keep");
    assert_eq!(page.recognized, 1);
}

#[tokio::test]
async fn delete_missing_cache_key_fails_without_clearing_others() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::open(root.path()).unwrap();
    engine
        .remember_music_recognition(MusicRecognitionCacheItem {
            key: "[music:v1]only".into(),
            media_id: "id".into(),
            title: "Only".into(),
            artists: vec!["A".into()],
            album: "B".into(),
            year: "2020".into(),
            music_type: "recording".into(),
            cover_url: String::new(),
        })
        .unwrap();
    let error = engine
        .execute(CommandRequest::DeleteMusicRecognitionCache {
            key: "[music:v1]missing".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code, "music_recognition_cache");
    let page: MusicRecognitionCachePage = serde_json::from_value(
        engine
            .execute(CommandRequest::MusicRecognitionCache)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(page.count, 1);
}
