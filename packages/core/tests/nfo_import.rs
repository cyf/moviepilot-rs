use moviepilot_core::{library::nfo::*, models::*, vault::Vault, AppError, Engine, Result};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tempfile::tempdir;

#[derive(Default)]
struct OfflineVault(AtomicUsize);
impl Vault for OfflineVault {
    fn get(&self, _: &str) -> Result<String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(AppError::new("credentials", "No fixture secrets"))
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("NFO imports must not write credentials")
    }
}
fn setup(root: &Path) -> (Arc<Engine>, Arc<OfflineVault>) {
    let vault = Arc::new(OfflineVault::default());
    let engine = Engine::with_vault(&root.join("data"), vault.clone()).unwrap();
    let library = root.join("Media");
    fs::create_dir(&library).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    (engine, vault)
}
fn write(engine: &Engine, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
    let path = Path::new(&engine.settings().unwrap().library_path).join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, data).unwrap();
    path
}
fn movie(id: u32) -> String {
    format!("<movie><title>影片 &amp; Movie {id}</title><originaltitle>Original</originaltitle><year>2026</year><plot><![CDATA[Line one\n中文剧情]]></plot><uniqueid type=\"tmdb\">{id}</uniqueid><tmdbid>{id}</tmdbid><genre>Drama</genre><studio>Studio</studio><runtime>90</runtime><rating>8.2</rating><thumb>https://do-not-fetch.invalid/poster.jpg</thumb></movie>")
}
fn episode(n: u32, show_id: Option<u32>) -> String {
    format!("<episodedetails><title>Episode</title><showtitle>测试节目</showtitle><season>0</season><episode>{n}</episode><uniqueid type=\"tmdb\">{}</uniqueid><tmdbid>{}</tmdbid>{}</episodedetails>", 900+n, 900+n, show_id.map(|id| format!("<showid type=\"tmdb\">{id}</showid>")).unwrap_or_default())
}
async fn ids(engine: &Arc<Engine>) -> Vec<String> {
    engine.scan_library().await.unwrap();
    let mut files = engine.library_inventory().unwrap().files;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files.into_iter().map(|f| f.id).collect()
}
fn code(plan: &NfoImportPlan) -> Option<&str> {
    plan.entries[0].error_code.as_deref()
}

#[tokio::test]
async fn scan_can_import_new_nfo_matches_without_replacing_existing_titles() {
    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    let video = write(&engine, "Film [tmdb-1]/Film.mkv", b"film");
    write(&engine, "Film [tmdb-1]/Film.nfo", movie(1));
    write(&engine, "Show/Season 01/E02.mkv", b"episode");
    write(
        &engine,
        "Show/tvshow.nfo",
        "<tvshow><title>Show</title><tmdbid>42</tmdbid></tvshow>",
    );
    write(&engine, "Other [tmdb-3]/Other.mkv", b"other");
    write(&engine, "Other [tmdb-3]/Other.nfo", movie(4));
    assert_eq!(engine.scan_library().await.unwrap().unidentified, 3);

    let mut settings = engine.settings().unwrap();
    settings.library_auto_import_nfo = true;
    engine.save_settings(settings).unwrap();
    assert_eq!(engine.scan_library().await.unwrap().unidentified, 1);
    let mut items = engine.db.list::<LibraryItem>("library").unwrap();
    items.sort_by_key(|item| item.media.id);
    assert_eq!(
        items.iter().map(|item| item.media.id).collect::<Vec<_>>(),
        [1, 42]
    );
    assert_eq!(items[1].recognition.as_ref().unwrap().episodes, [2]);
    let data = engine.root.clone();
    drop(engine);

    let engine = Engine::with_vault(&data, vault.clone()).unwrap();
    write(&engine, "Film [tmdb-1]/Film.nfo", movie(5));
    assert_eq!(engine.scan_library().await.unwrap().unidentified, 1);
    assert_eq!(engine.db.list::<LibraryItem>("library").unwrap().len(), 2);
    assert_eq!(
        engine
            .db
            .get::<LibraryItem>("library", &items[0].id)
            .unwrap()
            .unwrap()
            .media
            .id,
        1
    );
    assert_eq!(fs::read(video).unwrap(), b"film");
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn automatic_import_resumes_after_restart_when_conflicting_sidecars_fill_the_scan_budget() {
    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    let invalid = format!("{}<!--{}-->", movie(1), "x".repeat(900_000));
    for n in 0..20 {
        let stem = format!("A Film {n:02} [tmdb-99]");
        write(&engine, &format!("{stem}.mkv"), b"video");
        write(&engine, &format!("{stem}.nfo"), &invalid);
    }
    write(&engine, "Z Film.mkv", b"video");
    write(&engine, "Z Film.nfo", movie(42));
    let mut settings = engine.settings().unwrap();
    settings.library_auto_import_nfo = true;
    engine.save_settings(settings).unwrap();
    assert_eq!(engine.scan_library().await.unwrap().unidentified, 21);
    let profile = engine.root.clone();
    drop(engine);

    let engine = Engine::with_vault(&profile, vault.clone()).unwrap();
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: None,
            reject_delete: Some(("library_scan".into(), Some("nfo_cursor".into()))),
        }));
    assert_eq!(engine.scan_library().await.unwrap_err().code, "database");
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    assert_eq!(
        engine
            .library_inventory()
            .unwrap()
            .last_scan
            .unwrap()
            .unidentified,
        21
    );
    engine.db.inject_failure(None);
    assert_eq!(engine.scan_library().await.unwrap().unidentified, 20);
    let items = engine.db.list::<LibraryItem>("library").unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].media.id, 42);
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn offline_movie_batch_is_reviewed_atomic_persistent_and_idempotent_without_touching_files() {
    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    let video = write(&engine, "a.mkv", b"original video");
    write(
        &engine,
        "a.nfo",
        movie(1).replace("</movie>", "<id>tt1234567</id></movie>"),
    );
    write(&engine, "b.mp4", b"second video");
    write(
        &engine,
        "b.NFO",
        movie(2).replace(
            "<rating>8.2</rating>",
            r#"<ratings>
                <rating name="tmdb" max="10"><value>7.4</value><votes>900</votes></rating>
                <rating name="critic" max="100" default="true"><value>87.5</value></rating>
            </ratings>"#,
        ),
    );
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    assert_eq!(engine.db.list::<LibraryItem>("library").unwrap().len(), 0);
    assert_eq!(plan.entries.len(), 2);
    assert!(plan.entries.iter().all(|v| v.error_code.is_none()));
    let media = plan.entries[0].media.as_ref().unwrap();
    assert_eq!(media.title, "影片 & Movie 1");
    assert_eq!(media.imdb_id.as_deref(), Some("tt1234567"));
    assert_eq!(media.facts.genre_names.as_ref().unwrap(), &["Drama"]);
    assert_eq!(media.facts.runtime, Some(90));
    assert_eq!(media.rating, 8.2);
    assert_eq!(plan.entries[1].media.as_ref().unwrap().rating, 8.75);
    assert!(media.poster.is_none());
    assert_eq!(media.overview, "Line one\n中文剧情");
    let data = engine.root.clone();
    drop(engine);
    let engine = Engine::with_vault(&data, vault.clone()).unwrap();
    assert_eq!(engine.nfo_import_plans().unwrap()[0].id, plan.id);
    assert!(engine.nfo_import_history().unwrap().is_empty());
    let result = engine
        .execute_nfo_import(plan.id.clone(), file_ids.clone())
        .await
        .unwrap();
    assert_eq!(result.items.len(), 2);
    assert!(result
        .items
        .iter()
        .any(|item| item.media.id == 2 && item.media.rating == 8.75));
    assert!(engine.nfo_import_plans().unwrap().is_empty());
    drop(engine);
    let engine = Engine::with_vault(&data, vault.clone()).unwrap();
    let again = engine
        .execute_nfo_import(plan.id.clone(), file_ids)
        .await
        .unwrap();
    assert_eq!(
        result.items.iter().map(|i| &i.id).collect::<Vec<_>>(),
        again.items.iter().map(|i| &i.id).collect::<Vec<_>>()
    );
    assert_eq!(engine.nfo_import_history().unwrap().len(), 1);
    assert_eq!(fs::read(video).unwrap(), b"original video");
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn parent_show_and_exact_multi_episode_scopes_never_confuse_episode_ids_with_show_ids() {
    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    write(&engine, "Show/Season 00/special.mkv", b"specials");
    write(
        &engine,
        "Show/Season 00/special.nfo",
        format!("{}{}", episode(2, None), episode(4, Some(42))),
    );
    write(&engine, "Show/tvshow.nfo", "<tvshow><title>节目中文</title><uniqueid type=\"TheMovieDb\">42</uniqueid><year>2025</year></tvshow>");
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    assert!(code(&plan).is_none());
    assert_eq!(plan.entries[0].sources.len(), 2);
    assert_eq!(plan.entries[0].media.as_ref().unwrap().id, 42);
    assert_eq!(plan.entries[0].season, Some(0));
    assert_eq!(plan.entries[0].episodes, [2, 4]);
    let result = engine.execute_nfo_import(plan.id, file_ids).await.unwrap();
    assert_eq!(result.items[0].media.title, "节目中文");
    assert_eq!(
        result.items[0].recognition.as_ref().unwrap().episodes,
        [2, 4]
    );
    let sub: Subscription = serde_json::from_value(json!({"id":"tv:42:0","media":result.items[0].media,"query":"show","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":false,"last_run":null,"season":0,"start_episode":1,"end_episode":4})).unwrap();
    engine.save_subscription(sub).unwrap();
    let progress = engine.subscription_progress().await.unwrap();
    assert_eq!(progress[0].available, 2);
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn show_sidecar_and_episode_paths_import_offline_after_review() {
    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    let show = "<tvshow><title>Test Show</title><tmdbid>42</tmdbid><episodegroup>alternate</episodegroup></tvshow>";
    let sidecar = write(&engine, "Test Show/tvshow.nfo", show);
    write(
        &engine,
        "Test Show/Season 00/Test.Show.S00E02E04.mkv",
        b"specials",
    );
    write(&engine, "Test Show/Season 00/bonus.mkv", b"bonus");
    write(
        &engine,
        "Test Show/Season 00/Test.Show.S01E03.mkv",
        b"wrong season",
    );
    write(
        &engine,
        "Other Show [tmdb-99]/Season 01/E02.mkv",
        b"wrong show",
    );
    write(&engine, "Other Show [tmdb-99]/tvshow.nfo", show);
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let entry = plan
        .entries
        .iter()
        .find(|entry| entry.media.is_some())
        .unwrap();
    let selected = vec![entry.file_id.clone()];
    assert!(entry.path.ends_with("E02E04.mkv"));
    assert_eq!(entry.season, Some(0));
    assert_eq!(entry.episodes, [2, 4]);
    assert_eq!(entry.media.as_ref().unwrap().id, 42);
    assert_eq!(
        entry.media.as_ref().unwrap().episode_group.as_deref(),
        Some("alternate")
    );
    assert_eq!(entry.sources.len(), 1);
    assert_eq!(
        plan.entries
            .iter()
            .filter(|entry| entry.error_code.as_deref() == Some("nfo_identity"))
            .count(),
        2
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());

    fs::write(&sidecar, show.replace("Test Show", "Updated Show")).unwrap();
    assert_eq!(
        engine
            .execute_nfo_import(plan.id, selected.clone())
            .await
            .unwrap_err()
            .code,
        "nfo_changed"
    );
    let plan = engine.preview_nfo_import(file_ids).await.unwrap();
    let result = engine.execute_nfo_import(plan.id, selected).await.unwrap();
    let item = &result.items[0];
    assert_eq!(item.media.title, "Updated Show");
    assert_eq!(item.recognition.as_ref().unwrap().episodes, [2, 4]);
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn explicit_episode_show_ids_work_offline_and_series_metadata_round_trips_from_our_writer() {
    let root = tempdir().unwrap();
    let (engine, _) = setup(root.path());
    write(&engine, "show.mkv", b"episodes");
    let nfo = write(
        &engine,
        "show.nfo",
        format!("{}{}", episode(2, Some(42)), episode(5, Some(42))),
    );
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    assert!(code(&plan).is_none());
    assert_eq!(plan.entries[0].media.as_ref().unwrap().title, "测试节目");
    let show: MediaMetadata = serde_json::from_value(json!({"media":plan.entries[0].media,"release_date":"2026-01-01","tagline":"","runtime_minutes":30,"genres":[],"studios":[],"countries":[],"imdb_id":null,"tvdb_id":null,"directors":[],"writers":[],"cast":[]})).unwrap();
    let episode: EpisodeMetadata = serde_json::from_value(json!({"id":900,"season":0,"episode":5,"title":"special","overview":"","air_date":"2026-01-01","rating":9,"runtime_minutes":30,"still":null,"directors":[],"writers":[],"cast":[]})).unwrap();
    fs::write(
        nfo,
        moviepilot_core::nfo::episodes(&show, &[episode]).unwrap(),
    )
    .unwrap();
    let plan = engine.preview_nfo_import(file_ids).await.unwrap();
    assert!(code(&plan).is_none());
    assert_eq!(plan.entries[0].episodes, [5]);
    assert_eq!(plan.entries[0].media.as_ref().unwrap().id, 42);
}

#[tokio::test]
async fn missing_conflicting_zero_and_incomplete_identities_are_excluded_from_confirmation() {
    let root = tempdir().unwrap();
    let (engine, _) = setup(root.path());
    write(&engine, "video.mkv", b"video");
    let nfo = write(&engine, "video.nfo", "<movie><title>No ID</title></movie>");
    let file_ids = ids(&engine).await;
    let bad = [
        "<movie><title>No ID</title></movie>".into(),
        "<movie><title>Zero</title><tmdbid>0</tmdbid></movie>".into(),
        "<movie><title>Conflict</title><tmdbid>1</tmdbid><uniqueid type=\"tmdb\">2</uniqueid></movie>".into(),
        "<movie><title>Conflict</title><tmdbid>1</tmdbid><id>tt1234567</id><imdbid>tt1234568</imdbid></movie>".into(),
        episode(1,None), format!("{}{}",episode(1,Some(42)),episode(1,Some(42))),
        format!("{}{}",episode(1,Some(42)),episode(2,Some(43))),
        format!("{}{}",episode(1,Some(42)),episode(2,None)),
        episode(1,Some(42)).replace("<season>0</season>","<season>100</season>"),
        episode(1000,Some(42)), format!("{}{}",movie(1),movie(2)),
    ];
    for text in bad {
        fs::write(&nfo, text).unwrap();
        let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
        assert_eq!(code(&plan), Some("nfo_identity"));
        assert_eq!(
            engine
                .execute_nfo_import(plan.id.clone(), file_ids.clone())
                .await
                .unwrap_err()
                .code,
            "nfo_selection"
        );
        engine.discard_nfo_import(&plan.id).unwrap();
    }
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
}

#[tokio::test]
async fn xml_entities_encodings_depth_events_and_size_are_bounded_without_external_requests() {
    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    write(&engine, "video.mkv", b"video");
    let nfo = write(&engine, "video.nfo", movie(1));
    let file_ids = ids(&engine).await;
    let invalid = ["<!DOCTYPE movie [<!ENTITY x SYSTEM 'file:///private'>]><movie><title>&x;</title><tmdbid>1</tmdbid></movie>",
        "<movie><title>Broken</movie>", "<?xml version=\"1.0\" encoding=\"GBK\"?><movie/>", "<movie><title>&unknown;</title></movie>",
        "<movie><title>Control&#0;</title><tmdbid>1</tmdbid></movie>", "<?fetch https://do-not-fetch.invalid?><movie/>"];
    for text in invalid {
        fs::write(&nfo, text).unwrap();
        let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
        assert_eq!(code(&plan), Some("nfo_invalid"));
        engine.discard_nfo_import(&plan.id).unwrap();
    }
    for text in [
        format!(
            "<movie>{}x{}</movie>",
            "<nested>".repeat(33),
            "</nested>".repeat(33)
        ),
        format!("<movie>{}</movie>", "<!--event-->".repeat(50001)),
        "x".repeat(1024 * 1024 + 1),
    ] {
        fs::write(&nfo, text).unwrap();
        let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
        assert_eq!(code(&plan), Some("nfo_limit"));
        engine.discard_nfo_import(&plan.id).unwrap();
    }
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn imports_imdb_only_movie_sidecars_without_resolving_tmdb_ids() {
    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    let sidecar = r#"<movie><title>Movie</title><uniqueid type="tmdb"></uniqueid><id>tt1234567</id><year>2026</year></movie>"#;
    write(&engine, "Movie/Movie.mkv", b"video");
    write(&engine, "Movie/movie.nfo", sidecar);
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let proposed = plan.entries[0].media.as_ref().unwrap();
    assert_eq!(proposed.provider, MetadataProviderKind::Imdb);
    assert_eq!(proposed.id, 1234567);
    assert_eq!(proposed.imdb_id.as_deref(), Some("tt1234567"));
    let result = engine.execute_nfo_import(plan.id, file_ids).await.unwrap();
    assert_eq!(result.items[0].media.provider, MetadataProviderKind::Imdb);

    write(&engine, "Another Movie/Another Movie.mkv", b"another video");
    write(&engine, "Another Movie/movie.nfo", sidecar);
    write(
        &engine,
        "Conflicting [tmdb-1234567]/Film.mkv",
        b"conflicting video",
    );
    write(&engine, "Conflicting [tmdb-1234567]/movie.nfo", sidecar);
    let mut settings = engine.settings().unwrap();
    settings.library_auto_import_nfo = true;
    engine.save_settings(settings).unwrap();
    assert_eq!(engine.scan_library().await.unwrap().unidentified, 1);
    let items = engine.db.list::<LibraryItem>("library").unwrap();
    assert_eq!(items.len(), 2);
    assert!(items
        .iter()
        .all(|item| item.media.provider == MetadataProviderKind::Imdb));
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn imdb_only_movie_import_supplies_current_tmdb_subscription_coverage() {
    use moviepilot_core::commands::CommandRequest;

    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    let video = write(&engine, "Movie.mkv", b"video");
    write(
        &engine,
        "Movie.nfo",
        "<movie><title>Movie</title><imdbid>tt1234567</imdbid></movie>",
    );
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let result = engine.execute_nfo_import(plan.id, file_ids).await.unwrap();
    let stored = &result.items[0];
    let mut target = stored.media.clone();
    target.provider = MetadataProviderKind::Tmdb;
    target.id = 42;
    let subscription: Subscription = serde_json::from_value(json!({
        "id": "movie:42", "media": target, "query": "Movie", "min_seeders": 0,
        "required": "", "excluded": "", "interval_minutes": 60, "enabled": false,
    }))
    .unwrap();
    engine.save_subscription(subscription.clone()).unwrap();

    target.id = stored.media.id;
    target.imdb_id = Some("tt1234568".into());
    let numeric_collision = Subscription {
        id: "movie:1234567".into(),
        media: target,
        ..subscription.clone()
    };
    engine.save_subscription(numeric_collision).unwrap();
    let progress = engine.subscription_progress().await.unwrap();
    let available = |id: &str| {
        progress
            .iter()
            .find(|progress| progress.subscription_id == id)
            .unwrap()
            .available
    };
    assert_eq!(available("movie:42"), 1);
    assert_eq!(available("movie:1234567"), 0);
    let files = engine
        .execute(CommandRequest::SubscriptionFiles {
            id: subscription.id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        files["episodes"][0]["files"]["library"],
        json!([{ "storage": "local", "file_path": stored.path }])
    );

    fs::remove_file(video).unwrap();
    let progress = engine.subscription_progress().await.unwrap();
    assert!(progress.iter().all(|progress| progress.available == 0));
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn imdb_only_show_import_supplies_exact_episode_coverage() {
    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    let video = write(&engine, "Show/Season 02/Show.S02E03.mkv", b"video");
    write(
        &engine,
        "Show/tvshow.nfo",
        r#"<tvshow><title>Show</title><uniqueid type="tmdb"/><uniqueid type="imdb">tt1234567</uniqueid></tvshow>"#,
    );
    write(
        &engine,
        "Show/Season 02/Show.S02E03.nfo",
        r#"<episodedetails><season>2</season><episode>3</episode><uniqueid type="tmdb">103</uniqueid></episodedetails>"#,
    );
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let result = engine.execute_nfo_import(plan.id, file_ids).await.unwrap();
    let stored = &result.items[0];
    assert_eq!(stored.media.provider, MetadataProviderKind::Imdb);
    assert_eq!(stored.media.id, 1234567);
    assert_eq!(stored.media.imdb_id.as_deref(), Some("tt1234567"));
    let recognition = stored.recognition.as_ref().unwrap();
    assert_eq!(recognition.season, Some(2));
    assert_eq!(recognition.episodes, [3]);

    let mut target = stored.media.clone();
    target.provider = MetadataProviderKind::Tmdb;
    target.id = 42;
    let sub: Subscription = serde_json::from_value(json!({
        "id": "", "media": target, "query": "Show", "min_seeders": 0,
        "required": "", "excluded": "", "interval_minutes": 60, "enabled": false,
        "season": 2, "start_episode": 2, "end_episode": 4,
    }))
    .unwrap();
    engine.save_subscription(sub).unwrap();
    let progress = engine.subscription_progress().await.unwrap();
    assert_eq!(progress[0].available, 1);
    assert_eq!(progress[0].missing_episodes, [2, 4]);
    fs::remove_file(video).unwrap();
    assert_eq!(
        engine.subscription_progress().await.unwrap()[0].available,
        0
    );
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn imports_tvdb_only_show_and_rejects_conflicting_show_ids() {
    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    write(&engine, "Show/Season 02/Show.S02E03.mkv", b"video");
    write(
        &engine,
        "Show/tvshow.nfo",
        r#"<tvshow><title>Show</title><uniqueid type="tvdb">1234</uniqueid><tvdbid>1234</tvdbid></tvshow>"#,
    );
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let media = plan.entries[0].media.as_ref().unwrap();
    assert_eq!(media.provider, MetadataProviderKind::Tvdb);
    assert_eq!(media.id, 1234);

    write(
        &engine,
        "Show/tvshow.nfo",
        r#"<tvshow><title>Show</title><uniqueid type="tvdb">1234</uniqueid><tvdbid>5678</tvdbid></tvshow>"#,
    );
    let conflict = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    assert_eq!(code(&conflict), Some("nfo_identity"));

    write(
        &engine,
        "Show/tvshow.nfo",
        "<tvshow><title>Show</title><tvdbid>1234</tvdbid></tvshow>",
    );
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let result = engine.execute_nfo_import(plan.id, file_ids).await.unwrap();
    let stored = &result.items[0];
    assert_eq!(stored.media.provider, MetadataProviderKind::Tvdb);
    assert_eq!(stored.media.id, 1234);
    let scope = stored.recognition.as_ref().unwrap();
    assert_eq!(scope.season, Some(2));
    assert_eq!(scope.episodes, [3]);
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn generic_movie_nfo_is_used_only_for_a_single_video_and_filename_sidecars_take_priority() {
    let root = tempdir().unwrap();
    let (engine, _) = setup(root.path());
    write(&engine, "a.mkv", b"video");
    write(&engine, "movie.nfo", movie(1));
    let file_ids = ids(&engine).await;
    write(&engine, ".hidden.mkv", b"hidden video");
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    assert!(code(&plan).is_none());
    write(&engine, "b.mkv", b"video");
    let changed = engine
        .execute_nfo_import(plan.id, file_ids.clone())
        .await
        .unwrap_err();
    assert_eq!(changed.code, "nfo_changed");
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    assert_eq!(code(&plan), Some("nfo_identity"));
    write(&engine, "a.nfo", movie(2));
    let plan = engine.preview_nfo_import(file_ids).await.unwrap();
    assert_eq!(plan.entries[0].media.as_ref().unwrap().id, 2);
    // Case-only sidecar names require a case-sensitive filesystem; macOS APFS is not.
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        write(&engine, "a.NFO", movie(3));
        let plan = engine
            .preview_nfo_import(vec![plan.entries[0].file_id.clone()])
            .await
            .unwrap();
        assert_eq!(code(&plan), Some("nfo_identity"));
    }
}

#[tokio::test]
async fn imports_the_blu_ray_folder_sidecar_for_the_main_stream() {
    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    let video = write(&engine, "Film.2026/BDMV/STREAM/00001.m2ts", b"main stream");
    write(&engine, "Film.2026/BDMV/STREAM/00002.m2ts", b"bonus");
    write(&engine, "Film.2026/Film.2026.nfo", movie(42));
    let file_ids = ids(&engine).await;
    assert_eq!(file_ids.len(), 1);
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    assert_eq!(plan.entries[0].media.as_ref().unwrap().id, 42);
    let result = engine.execute_nfo_import(plan.id, file_ids).await.unwrap();
    assert_eq!(result.items[0].media.id, 42);
    assert_eq!(
        fs::canonicalize(&result.items[0].path).unwrap(),
        fs::canonicalize(video).unwrap()
    );
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn changed_sidecar_hash_video_root_and_inventory_reject_whole_batch_before_publication() {
    let root = tempdir().unwrap();
    let (engine, _) = setup(root.path());
    let a = write(&engine, "a.mkv", b"original");
    write(&engine, "a.nfo", movie(1));
    write(&engine, "b.mkv", b"original");
    let b = write(&engine, "b.nfo", movie(2));
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let modified = fs::metadata(&b).unwrap().modified().unwrap();
    fs::write(&b, movie(2).replace("Movie 2", "Movie 3")).unwrap();
    fs::File::options()
        .write(true)
        .open(&b)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(
        engine
            .execute_nfo_import(plan.id, file_ids.clone())
            .await
            .unwrap_err()
            .code,
        "nfo_changed"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    fs::write(a, b"changed video").unwrap();
    assert_eq!(
        engine
            .execute_nfo_import(plan.id, file_ids.clone())
            .await
            .unwrap_err()
            .code,
        "nfo_changed"
    );
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = root.path().to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    assert_eq!(
        engine
            .execute_nfo_import(plan.id, file_ids)
            .await
            .unwrap_err()
            .code,
        "nfo_changed"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
}

#[tokio::test]
async fn classification_is_previewed_offline_and_changed_policies_or_matches_require_a_new_review()
{
    let root = tempdir().unwrap();
    let (engine, vault) = setup(root.path());
    write(&engine, "a.mkv", b"video");
    let nfo = write(&engine, "a.nfo", movie(1));
    let mut policy = engine.classification_library().unwrap().state.policy;
    policy.enabled = true;
    policy.categories.push(ClassificationCategory {
        id: "movies".into(),
        name: "Movies".into(),
        media_kind: "movie".into(),
        path: vec!["Movies".into()],
        enabled: true,
        labels: vec![],
    });
    policy.fallbacks.insert("movie".into(), "movies".into());
    engine.save_classification_policy(policy).unwrap();
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    assert_eq!(
        plan.entries[0]
            .classification
            .as_ref()
            .unwrap()
            .effective
            .as_ref()
            .unwrap()
            .category_id,
        "movies"
    );
    let mut policy = engine.classification_library().unwrap().state.policy;
    policy.categories[0].name = "Changed".into();
    engine.save_classification_policy(policy).unwrap();
    assert_eq!(
        engine
            .execute_nfo_import(plan.id, file_ids.clone())
            .await
            .unwrap_err()
            .code,
        "nfo_changed"
    );
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let first = engine
        .execute_nfo_import(plan.id, file_ids.clone())
        .await
        .unwrap()
        .items
        .remove(0);
    fs::write(nfo, movie(2)).unwrap();
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    assert_eq!(plan.entries[0].replaces.as_ref().unwrap().id, 1);
    let mut altered = first.clone();
    altered.media.title = "Other correction".into();
    engine.db.put("library", &altered.id, &altered).unwrap();
    assert_eq!(
        engine
            .execute_nfo_import(plan.id, file_ids.clone())
            .await
            .unwrap_err()
            .code,
        "nfo_changed"
    );
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let result = engine.execute_nfo_import(plan.id, file_ids).await.unwrap();
    assert_eq!(result.items[0].id, first.id);
    assert_eq!(result.items[0].added_at, first.added_at);
    assert_eq!(result.items[0].media.id, 2);
    assert_eq!(vault.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn database_failure_rolls_back_all_matches_and_keeps_the_reviewed_plan_for_retry() {
    let root = tempdir().unwrap();
    let (engine, _) = setup(root.path());
    for (name, id) in [("a", 1), ("b", 2)] {
        write(&engine, &format!("{name}.mkv"), b"video");
        write(&engine, &format!("{name}.nfo"), movie(id));
    }
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("library".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        engine
            .execute_nfo_import(plan.id.clone(), file_ids.clone())
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    assert!(engine
        .library_inventory()
        .unwrap()
        .files
        .iter()
        .all(|v| v.library_item_id.is_none()));
    assert_eq!(engine.nfo_import_plans().unwrap().len(), 1);
    assert!(engine.nfo_import_history().unwrap().is_empty());
    engine.db.inject_failure(None);
    assert_eq!(
        engine
            .execute_nfo_import(plan.id, file_ids)
            .await
            .unwrap()
            .items
            .len(),
        2
    );
}

#[tokio::test]
async fn unselected_missing_and_invalid_entries_are_never_imported_and_preview_quota_is_explicit() {
    let root = tempdir().unwrap();
    let (engine, _) = setup(root.path());
    write(&engine, "a.mkv", b"video");
    write(&engine, "a.nfo", movie(1));
    write(&engine, "b.mkv", b"no sidecar");
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    assert_eq!(plan.entries[1].error_code.as_deref(), Some("nfo_missing"));
    assert_eq!(
        engine
            .execute_nfo_import(plan.id.clone(), file_ids.clone())
            .await
            .unwrap_err()
            .code,
        "nfo_selection"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    let result = engine
        .execute_nfo_import(plan.id.clone(), vec![file_ids[0].clone()])
        .await
        .unwrap();
    assert_eq!(result.items.len(), 1);
    assert_eq!(
        engine
            .execute_nfo_import(plan.id, file_ids.clone())
            .await
            .unwrap_err()
            .code,
        "nfo_selection"
    );
    for bad in [
        vec![],
        vec![file_ids[0].clone(); 2],
        (0..201).map(|v| v.to_string()).collect(),
    ] {
        assert_eq!(
            engine.preview_nfo_import(bad).await.unwrap_err().code,
            "nfo_selection"
        );
    }
    for _ in 0..20 {
        engine
            .preview_nfo_import(vec![file_ids[0].clone()])
            .await
            .unwrap();
    }
    assert_eq!(
        engine
            .preview_nfo_import(vec![file_ids[0].clone()])
            .await
            .unwrap_err()
            .code,
        "nfo_plan_limit"
    );
    engine
        .discard_nfo_import(&engine.nfo_import_plans().unwrap()[0].id)
        .unwrap();
    engine
        .preview_nfo_import(vec![file_ids[0].clone()])
        .await
        .unwrap();
}

#[tokio::test]
async fn cumulative_read_budget_and_cancellation_preserve_inventory_and_publish_no_partial_plan() {
    let root = tempdir().unwrap();
    let (engine, _) = setup(root.path());
    for n in 0..20 {
        write(&engine, &format!("{n:02}.mkv"), b"video");
        write(
            &engine,
            &format!("{n:02}.nfo"),
            format!("{}<!--{}-->", movie(n + 1), "x".repeat(900_000)),
        );
    }
    let file_ids = ids(&engine).await;
    assert_eq!(
        engine
            .preview_nfo_import(file_ids.clone())
            .await
            .unwrap_err()
            .code,
        "nfo_limit"
    );
    assert!(engine.nfo_import_plans().unwrap().is_empty());
    let mut events = engine.events();
    let worker = {
        let engine = engine.clone();
        tokio::spawn(async move { engine.preview_nfo_import(file_ids).await })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let _ = events.recv().await.unwrap();
            if let Some(job) = engine
                .db
                .list::<Job>("jobs")
                .unwrap()
                .into_iter()
                .find(|job| job.kind == "nfo_import_preview" && job.state == "running")
            {
                engine.cancel_job(&job.id).unwrap();
                break;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(worker.await.unwrap().unwrap_err().code, "cancelled");
    assert!(engine.nfo_import_plans().unwrap().is_empty());
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
}

#[tokio::test]
async fn source_junction_changes_are_rejected_before_reading_outside_the_library() {
    let root = tempdir().unwrap();
    let (engine, _) = setup(root.path());
    write(&engine, "Movie/a.mkv", b"video");
    write(&engine, "Movie/a.nfo", movie(1));
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let library = PathBuf::from(engine.settings().unwrap().library_path);
    let original = library.join("Movie");
    let outside = root.path().join("outside");
    fs::rename(&original, &outside).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&original)
        .arg(&outside)
        .output()
        .unwrap()
        .status
        .success());
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &original).unwrap();
    assert_eq!(
        engine
            .execute_nfo_import(plan.id, file_ids)
            .await
            .unwrap_err()
            .code,
        "unsafe_path"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    assert_eq!(fs::read(outside.join("a.mkv")).unwrap(), b"video");
    #[cfg(windows)]
    fs::remove_dir(original).unwrap();
    #[cfg(unix)]
    fs::remove_file(original).unwrap();
}

#[tokio::test]
async fn cancelling_confirmation_preserves_all_matches_and_allows_explicit_reviewed_retry() {
    let root = tempdir().unwrap();
    let (engine, _) = setup(root.path());
    for n in 0..15 {
        write(&engine, &format!("{n:02}.mkv"), b"source video");
        write(
            &engine,
            &format!("{n:02}.nfo"),
            format!("{}<!--{}-->", movie(n + 1), "x".repeat(900_000)),
        );
    }
    let file_ids = ids(&engine).await;
    let plan = engine.preview_nfo_import(file_ids.clone()).await.unwrap();
    let mut events = engine.events();
    let worker = {
        let engine = engine.clone();
        let plan_id = plan.id.clone();
        let file_ids = file_ids.clone();
        tokio::spawn(async move { engine.execute_nfo_import(plan_id, file_ids).await })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let _ = events.recv().await.unwrap();
            if let Some(job) = engine
                .db
                .list::<Job>("jobs")
                .unwrap()
                .into_iter()
                .find(|job| job.kind == "nfo_import" && job.state == "running")
            {
                engine.cancel_job(&job.id).unwrap();
                break;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(worker.await.unwrap().unwrap_err().code, "cancelled");
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    assert!(engine.nfo_import_history().unwrap().is_empty());
    assert_eq!(engine.nfo_import_plans().unwrap().len(), 1);
    assert_eq!(
        engine
            .execute_nfo_import(plan.id, file_ids)
            .await
            .unwrap()
            .items
            .len(),
        15
    );
}
