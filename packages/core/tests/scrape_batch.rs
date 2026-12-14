use async_trait::async_trait;
use moviepilot_core::{
    models::*, providers::ArtworkProvider, scrape::batch::*, vault::Vault, Engine, Result,
};
use serde_json::json;
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("batch-test-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("No real credential writes in batch tests")
    }
}
fn setup(root: &Path, server: &MockServer) -> Arc<Engine> {
    let engine = Engine::with_vault(&root.join("data"), Arc::new(TestVault)).unwrap();
    fs::create_dir(root.join("Media")).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = root.join("Media").to_string_lossy().into_owned();
    settings.tmdb_url = server.uri();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    engine
}
fn item(engine: &Engine, id: &str, name: &str, media_id: u32, kind: &str) -> LibraryItem {
    let source = Path::new(&engine.settings().unwrap().library_path).join(name);
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, b"preserved source").unwrap();
    let item = LibraryItem {
        location: None,
        id: id.into(),
        media: Media {
            episode_group: None,
            episode_order_revision: None,
            provider: Default::default(),
            id: media_id,
            kind: kind.into(),
            title: format!("Title {media_id}"),
            original_title: String::new(),
            aliases: Vec::new(),
            year: "2026".into(),
            overview: String::new(),
            poster: None,
            backdrop: None,
            rating: 0.,
            imdb_id: None,
            original_language: None,
            facts: Default::default(),
        },
        path: source.to_string_lossy().into_owned(),
        added_at: "2026-10-24T00:00:00Z".into(),
        recognition: Some(moviepilot_core::recognize::recognize(name)),
        availability: LibraryAvailability::Present,
        checked_at: None,
        classification: None,
    };
    engine.db.put("library", &item.id, &item).unwrap();
    item
}
fn request(item: &LibraryItem, series_root: Option<PathBuf>) -> ScrapeBatchRequest {
    ScrapeBatchRequest {
        item_id: item.id.clone(),
        series_root: series_root.map(|path| path.to_string_lossy().into_owned()),
        replace_existing: false,
        all_season_artwork: false,
    }
}
async fn metadata(server: &MockServer, id: u32, kind: &str, artwork: bool) {
    Mock::given(method("GET")).and(path(format!("/{kind}/{id}"))).and(query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":id,"title":format!("电影 {id} & Film"),"name":format!("节目 {id}"),"overview":"中文剧情 & text","release_date":"2026-01-01","first_air_date":"2026-01-01","poster_path":artwork.then_some("/poster.jpg"),"backdrop_path":artwork.then_some("/backdrop.jpg")})))
        .mount(server).await;
    if kind == "tv" {
        let episodes = [2, 4].map(|episode| json!({"id":900+episode,"season_number":0,"episode_number":episode,"name":format!("Special {episode}"),"still_path":artwork.then_some(format!("/still{episode}.jpg"))}));
        Mock::given(path(format!("/tv/{id}/season/0"))).respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":100,"season_number":0,"name":"Specials","poster_path":artwork.then_some("/season.jpg"),"episodes":episodes}))).mount(server).await;
    }
}
#[derive(Default)]
struct Images(AtomicUsize);
#[async_trait]
impl ArtworkProvider for Images {
    async fn image(&self, _: &str) -> Result<Vec<u8>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let mut buffer = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 2, image::Rgb([20, 40, 60])))
            .write_to(&mut buffer, image::ImageFormat::Jpeg)
            .unwrap();
        Ok(buffer.into_inner())
    }
}
fn selected(batch: &ScrapeBatch) -> Vec<String> {
    batch
        .entries
        .iter()
        .filter(|entry| entry.plan.is_some())
        .map(|entry| entry.item_id.clone())
        .collect()
}
async fn wait_job(engine: &Engine, kind: &str) -> String {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(job) = engine
                .db
                .list::<Job>("jobs")
                .unwrap()
                .into_iter()
                .find(|job| job.kind == kind && job.state == "running")
            {
                return job.id;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn streams_from_one_movie_disc_share_metadata_and_backups() {
    for replace in [false, true] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = setup(root.path(), &server);
        let disc = root.path().join("Media/Film.2026");
        let a = item(
            &engine,
            "a",
            "Film.2026/BDMV/STREAM/00001.m2ts",
            42,
            "movie",
        );
        let b = item(
            &engine,
            "b",
            "Film.2026/BDMV/STREAM/00002.m2ts",
            42,
            "movie",
        );
        let other = item(
            &engine,
            "other",
            "Film.2026/BDMV/STREAM/00003.m2ts",
            43,
            "movie",
        );
        metadata(&server, 42, "movie", true).await;
        metadata(&server, 43, "movie", true).await;
        let nfo = disc.join("movie.nfo");
        if replace {
            fs::write(&nfo, b"previous metadata").unwrap();
        }
        let requests = [&a, &b, &other]
            .map(|item| ScrapeBatchRequest {
                replace_existing: replace,
                ..request(item, None)
            })
            .to_vec();
        let batch = engine
            .preview_scrape_batch(requests, true, true)
            .await
            .unwrap();
        assert_eq!(selected(&batch), ["a", "b"]);
        assert_eq!(
            batch.entries[2].error.as_ref().unwrap().code,
            "scrape_batch_collision"
        );
        let images = Images::default();
        let completed = engine
            .execute_scrape_batch_using(&batch.id, selected(&batch), &images)
            .await
            .unwrap();
        assert!(completed.completed_at.is_some(), "{:?}", completed.entries);
        assert_eq!(images.0.load(Ordering::SeqCst), 2);
        assert!(fs::read_to_string(&nfo).unwrap().contains("电影 42"));
        for source in [&a.path, &b.path, &other.path] {
            assert_eq!(fs::read(source).unwrap(), b"preserved source");
            assert!(!Path::new(source).with_extension("nfo").exists());
        }
        if replace {
            let plan = completed.entries[0].plan.as_ref().unwrap();
            let entry = plan
                .entries
                .iter()
                .find(|entry| entry.kind == "movie_nfo")
                .unwrap();
            assert_eq!(
                fs::read(entry.backup_path.as_ref().unwrap()).unwrap(),
                b"previous metadata"
            );
        }
    }
}

#[tokio::test]
async fn exact_tv_batches_share_show_and_season_sidecars_and_refresh_once() {
    for (kind, series_match) in [("jellyfin", false), ("emby", true), ("emby", false)] {
        assert_tv_batch_refresh(kind, series_match, None).await;
    }
}

#[tokio::test]
async fn imdb_only_tv_batches_scrape_episodes_and_refresh_the_resolved_show() {
    assert_tv_batch_refresh("emby", true, Some("tt0000123")).await;
}

async fn assert_tv_batch_refresh(kind: &str, series_match: bool, imdb: Option<&str>) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let mut a = item(&engine, "a", "Show/Season 00/Show.S00E02.mkv", 42, "tv");
    let mut b = item(&engine, "b", "Show/Season 00/Show.S00E04.mkv", 42, "tv");
    if let Some(imdb) = imdb {
        for item in [&mut a, &mut b] {
            item.media.provider = MetadataProviderKind::Imdb;
            item.media.id = 123;
            item.media.imdb_id = Some(imdb.into());
            engine.db.put("library", &item.id, item).unwrap();
        }
        Mock::given(path(format!("/find/{imdb}")))
            .and(query_param("external_source", "imdb_id"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "tv_results": [{"id": 42, "name": "Title 42"}]
            })))
            .mount(&server)
            .await;
    }
    metadata(&server, 42, "tv", true).await;
    let series = root.path().join("Media/Show");
    let batch = engine
        .preview_scrape_batch(
            vec![
                request(&a, Some(series.clone())),
                request(&b, Some(series.clone())),
            ],
            true,
            true,
        )
        .await
        .unwrap();
    assert!(batch.entries.iter().all(|entry| entry.error.is_none()));
    assert!(engine.scrape_plans().unwrap().is_empty());
    assert!(!series.join("tvshow.nfo").exists());
    let mut settings = engine.settings().unwrap();
    settings.media_server_url = server.uri();
    settings.media_server_kind = kind.into();
    engine.save_settings(settings).unwrap();
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
            {"ItemId":"shows","Name":"Shows","CollectionType":"tvshows","Locations":[root.path().join("Media")]}
        ])))
        .expect(1)
        .mount(&server)
        .await;
    if kind == "emby" {
        Mock::given(method("GET"))
            .and(path("/Items"))
            .and(query_param("ParentId", "shows"))
            .and(query_param("IncludeItemTypes", "Series"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "TotalRecordCount": 2,
                "Items": [
                    {"Id":"wrong-folder","Type":"Series","Name":"Title 42","ProviderIds":{"Tmdb":"42"},"Path":root.path().join("Media/Other")},
                    {"Id":"known-series","Type":"Series","Name":"Title 42","ProductionYear":2026,
                        "ProviderIds":{"Tmdb":if series_match { "42" } else { "43" }},"Path":series}
                ]
            })))
            .expect(1)
            .mount(&server)
            .await;
    }
    let refresh = if series_match {
        "/Items/known-series/Refresh"
    } else {
        "/Items/shows/Refresh"
    };
    Mock::given(method("POST"))
        .and(path(refresh))
        .and(query_param("Recursive", "true"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let images = Images::default();
    let done = engine
        .execute_scrape_batch_using(&batch.id, selected(&batch), &images)
        .await
        .unwrap();
    assert!(done.completed_at.is_some());
    assert!(done.entries.iter().all(|entry| entry.result.is_some()));
    let refreshes = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|request| request.method.as_str() == "POST")
        .map(|request| request.url.path().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(refreshes, [refresh]);
    assert_eq!(
        images.0.load(Ordering::SeqCst),
        5,
        "Shared show/season images should transfer once"
    );
    let nfo = fs::read_to_string(Path::new(&a.path).with_extension("nfo")).unwrap();
    assert!(nfo.contains("<episode>2</episode>"));
    assert!(!nfo.contains("<episode>4</episode>"));
    assert!(nfo.contains("902"));
    assert!(fs::read_to_string(series.join("tvshow.nfo"))
        .unwrap()
        .contains("<tmdbid>42</tmdbid>"));
    assert!(series.join("Season 00/season.nfo").exists());
    assert_eq!(fs::read(&a.path).unwrap(), b"preserved source");
    assert_eq!(fs::read(&b.path).unwrap(), b"preserved source");
    assert!(engine
        .db
        .list::<serde_json::Value>("scrape_plans")
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn selected_subset_is_locked_persistent_idempotent_and_owned_by_its_batch() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let a = item(&engine, "a", "a.mkv", 42, "movie");
    let b = item(&engine, "b", "b.mkv", 43, "movie");
    metadata(&server, 42, "movie", false).await;
    metadata(&server, 43, "movie", false).await;
    fs::write(
        Path::new(&a.path).with_extension("nfo"),
        b"existing user sidecar",
    )
    .unwrap();
    let batch = engine
        .preview_scrape_batch(
            vec![
                request(&a, None),
                request(&b, None),
                ScrapeBatchRequest {
                    item_id: "missing".into(),
                    series_root: None,
                    replace_existing: false,
                    all_season_artwork: false,
                },
            ],
            true,
            false,
        )
        .await
        .unwrap();
    assert_eq!(batch.entries[2].error.as_ref().unwrap().code, "not_found");
    let plan = batch.entries[0].plan.as_ref().unwrap();
    assert_eq!(
        engine.execute_scrape(&plan.id).await.unwrap_err().code,
        "scrape_batch_owned"
    );
    assert_eq!(
        engine.discard_scrape_plan(&plan.id).unwrap_err().code,
        "scrape_batch_owned"
    );
    for ids in [
        vec![],
        vec![a.id.clone(), a.id.clone()],
        vec!["missing".into()],
    ] {
        assert_eq!(
            engine
                .execute_scrape_batch(&batch.id, ids)
                .await
                .unwrap_err()
                .code,
            "scrape_batch_selection"
        );
    }
    let data = engine.root.clone();
    drop(engine);
    let engine = Engine::with_vault(&data, Arc::new(TestVault)).unwrap();
    assert_eq!(engine.scrape_batches().unwrap()[0].id, batch.id);
    let done = engine
        .execute_scrape_batch(&batch.id, vec![a.id.clone()])
        .await
        .unwrap();
    assert_eq!(done.entries[0].result.as_ref().unwrap().preserved.len(), 1);
    assert!(!Path::new(&b.path).with_extension("nfo").exists());
    assert!(engine
        .db
        .list::<serde_json::Value>("scrape_plans")
        .unwrap()
        .is_empty());
    let jobs = engine.db.list::<Job>("jobs").unwrap().len();
    server.reset().await;
    let again = engine
        .execute_scrape_batch(&batch.id, vec![a.id.clone()])
        .await
        .unwrap();
    assert_eq!(done.completed_at, again.completed_at);
    assert_eq!(engine.db.list::<Job>("jobs").unwrap().len(), jobs);
    assert_eq!(
        engine
            .execute_scrape_batch(&batch.id, vec![b.id])
            .await
            .unwrap_err()
            .code,
        "scrape_batch_selection"
    );
    assert_eq!(
        fs::read(Path::new(&a.path).with_extension("nfo")).unwrap(),
        b"existing user sidecar"
    );
    assert!(engine.scrape_batches().unwrap().is_empty());
    assert_eq!(engine.scrape_batch_history().unwrap().len(), 1);
}

#[tokio::test]
async fn workflow_saves_reviewed_metadata_and_reports_a_changed_source() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let first = item(&engine, "first", "First.2026.mkv", 40, "movie");
    let second = item(&engine, "second", "Second.2026.mkv", 41, "movie");
    metadata(&server, 40, "movie", false).await;
    metadata(&server, 41, "movie", false).await;
    let batch = engine
        .preview_scrape_batch(
            vec![request(&first, None), request(&second, None)],
            true,
            false,
        )
        .await
        .unwrap();
    fs::write(&second.path, b"changed source bytes").unwrap();
    let workflow = engine
        .save_workflow(Workflow {
            name: "Save reviewed metadata".into(),
            nodes: vec![WorkflowNode {
                id: "scrape".into(),
                name: "Scrape".into(),
                action: WorkflowAction::ScrapeLibraryFiles {
                    batch_id: batch.id.clone(),
                    item_ids: vec![first.id.clone(), second.id.clone()],
                },
                join: WorkflowJoin::All,
                fail_policy: None,
                timing: None,
                max_attempts: 1,
                retry_delay_seconds: 0,
                concurrency_key: None,
                when: String::new(),
                inputs: Default::default(),
            }],
            ..Default::default()
        })
        .unwrap();
    for _ in 0..2 {
        engine.run_workflow(&workflow.id).await.unwrap();
        let run = engine.workflow_runs().unwrap().remove(0);
        let output = &run.nodes[0].output.as_ref().unwrap().value;
        assert_eq!(output["item_ids"], json!([first.id]));
        assert_eq!(output["failed"][0]["item_id"], second.id);
        assert!(Path::new(&first.path).with_extension("nfo").is_file());
        assert!(!Path::new(&second.path).with_extension("nfo").exists());
        assert_eq!(fs::read(&first.path).unwrap(), b"preserved source");
    }
}

#[tokio::test]
async fn changed_file_identity_is_isolated_and_resume_retains_completed_results() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let a = item(&engine, "a", "a.mkv", 42, "movie");
    let b = item(&engine, "b", "b.mkv", 43, "movie");
    metadata(&server, 42, "movie", false).await;
    metadata(&server, 43, "movie", false).await;
    let batch = engine
        .preview_scrape_batch(vec![request(&a, None), request(&b, None)], true, false)
        .await
        .unwrap();
    engine
        .db
        .update::<LibraryItem>("library", &a.id, |item| item.media.id = 99)
        .unwrap();
    let partial = engine
        .execute_scrape_batch(&batch.id, selected(&batch))
        .await
        .unwrap();
    assert!(partial.completed_at.is_none());
    assert_eq!(
        partial.entries[0].error.as_ref().unwrap().code,
        "source_changed"
    );
    assert!(partial.entries[1].result.is_some());
    assert!(Path::new(&b.path).with_extension("nfo").exists());
    assert_eq!(
        engine
            .db
            .list::<Job>("jobs")
            .unwrap()
            .iter()
            .find(|job| job.kind == "scrape_batch")
            .unwrap()
            .state,
        "failed"
    );
    engine.db.put("library", &a.id, &a).unwrap();
    fs::remove_file(Path::new(&b.path).with_extension("nfo")).unwrap();
    let data = engine.root.clone();
    drop(engine);
    let engine = Engine::with_vault(&data, Arc::new(TestVault)).unwrap();
    assert_eq!(engine.scrape_batches().unwrap().len(), 1);
    let done = engine
        .execute_scrape_batch(&batch.id, selected(&batch))
        .await
        .unwrap();
    assert!(done.completed_at.is_some());
    assert!(Path::new(&a.path).with_extension("nfo").exists());
    assert!(
        !Path::new(&b.path).with_extension("nfo").exists(),
        "A completed file must never replay because a later batch entry failed"
    );
    assert_eq!(
        engine
            .db
            .list::<ScrapeResult>("scrape_history")
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn completed_child_history_recovers_after_failed_batch_checkpoint_without_replaying_writes() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let a = item(&engine, "a", "a.mkv", 42, "movie");
    let b = item(&engine, "b", "b.mkv", 43, "movie");
    metadata(&server, 42, "movie", false).await;
    metadata(&server, 43, "movie", false).await;
    let batch = engine
        .preview_scrape_batch(vec![request(&a, None), request(&b, None)], true, false)
        .await
        .unwrap();
    let ids = selected(&batch);
    let mut frozen = batch.clone();
    frozen.selected_item_ids = Some(ids.clone());
    engine
        .db
        .put("scrape_batches", &frozen.id, &frozen)
        .unwrap();
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("scrape_batches".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        engine
            .execute_scrape_batch(&batch.id, ids)
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(Path::new(&a.path).with_extension("nfo").exists());
    assert!(!Path::new(&b.path).with_extension("nfo").exists());
    engine.db.inject_failure(None);
    fs::remove_file(Path::new(&a.path).with_extension("nfo")).unwrap();
    let data = engine.root.clone();
    drop(engine);
    let engine = Engine::with_vault(&data, Arc::new(TestVault)).unwrap();
    assert!(engine.scrape_batches().unwrap()[0].entries[0]
        .result
        .is_none());
    let done = engine
        .execute_scrape_batch(&batch.id, selected(&batch))
        .await
        .unwrap();
    assert!(done.completed_at.is_some());
    assert!(!Path::new(&a.path).with_extension("nfo").exists());
    assert!(Path::new(&b.path).with_extension("nfo").exists());
}

#[tokio::test]
async fn preview_publication_is_atomic_and_discard_preserves_preexisting_files() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let a = item(&engine, "a", "a.mkv", 42, "movie");
    metadata(&server, 42, "movie", false).await;
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("scrape_batches".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        engine
            .preview_scrape_batch(vec![request(&a, None)], true, false)
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(engine
        .db
        .list::<serde_json::Value>("scrape_plans")
        .unwrap()
        .is_empty());
    assert!(engine.scrape_batches().unwrap().is_empty());
    engine.db.inject_failure(None);
    let batch = engine
        .preview_scrape_batch(vec![request(&a, None)], true, false)
        .await
        .unwrap();
    fs::write(
        Path::new(&a.path).with_extension("nfo"),
        b"sidecar appeared after preview",
    )
    .unwrap();
    let partial = engine
        .execute_scrape_batch(&batch.id, selected(&batch))
        .await
        .unwrap();
    assert_eq!(partial.entries[0].error.as_ref().unwrap().code, "collision");
    engine.discard_scrape_batch(&batch.id).unwrap();
    assert_eq!(
        fs::read(Path::new(&a.path).with_extension("nfo")).unwrap(),
        b"sidecar appeared after preview"
    );
    assert!(engine
        .db
        .list::<serde_json::Value>("scrape_plans")
        .unwrap()
        .is_empty());
    assert!(engine.scrape_batches().unwrap().is_empty());
}

#[tokio::test]
async fn cancellation_during_metadata_read_publishes_no_previews_and_releases_the_gate() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let a = item(&engine, "a", "a.mkv", 42, "movie");
    Mock::given(path("/movie/42"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_secs(10))
                .set_body_json(json!({"id":42,"title":"Delayed"})),
        )
        .mount(&server)
        .await;
    let worker = engine.clone();
    let requests = vec![request(&a, None)];
    let operation =
        tokio::spawn(async move { worker.preview_scrape_batch(requests, true, false).await });
    let job_id = wait_job(&engine, "scrape_batch_preview").await;
    assert_eq!(
        engine
            .preview_scrape_batch(vec![request(&a, None)], true, false)
            .await
            .unwrap_err()
            .code,
        "busy"
    );
    assert_eq!(
        engine.discard_scrape_batch("missing").unwrap_err().code,
        "busy"
    );
    engine.cancel_job(&job_id).unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), operation)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert!(engine
        .db
        .list::<serde_json::Value>("scrape_plans")
        .unwrap()
        .is_empty());
    assert!(engine.scrape_batches().unwrap().is_empty());
    assert_eq!(
        engine
            .db
            .get::<Job>("jobs", &job_id)
            .unwrap()
            .unwrap()
            .state,
        "cancelled"
    );
    server.reset().await;
    metadata(&server, 42, "movie", false).await;
    engine
        .preview_scrape_batch(vec![request(&a, None)], true, false)
        .await
        .unwrap();
}

struct PausedArtwork(tokio::sync::Notify);
#[async_trait]
impl ArtworkProvider for PausedArtwork {
    async fn image(&self, _: &str) -> Result<Vec<u8>> {
        self.0.notify_one();
        std::future::pending().await
    }
}
#[tokio::test]
async fn cancellation_retains_completed_files_and_explicit_resume_uses_the_saved_subset() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let a = item(&engine, "a", "a.mkv", 42, "movie");
    let b = item(&engine, "b", "b.mkv", 43, "movie");
    metadata(&server, 42, "movie", false).await;
    metadata(&server, 43, "movie", true).await;
    let batch = engine
        .preview_scrape_batch(vec![request(&a, None), request(&b, None)], true, true)
        .await
        .unwrap();
    let paused = Arc::new(PausedArtwork(tokio::sync::Notify::new()));
    let artwork = paused.clone();
    let worker = engine.clone();
    let batch_id = batch.id.clone();
    let ids = selected(&batch);
    let operation = tokio::spawn(async move {
        worker
            .execute_scrape_batch_using(&batch_id, ids, artwork.as_ref())
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), paused.0.notified())
        .await
        .unwrap();
    let job_id = wait_job(&engine, "scrape_batch").await;
    engine.cancel_job(&job_id).unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), operation)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .code,
        "cancelled"
    );
    let partial = &engine.scrape_batches().unwrap()[0];
    assert!(partial.entries[0].result.is_some());
    assert_eq!(partial.entries[1].error.as_ref().unwrap().code, "cancelled");
    assert!(Path::new(&a.path).with_extension("nfo").exists());
    assert!(!Path::new(&b.path).with_extension("nfo").exists());
    assert_eq!(
        engine
            .execute_scrape_batch(&batch.id, vec![b.id.clone()])
            .await
            .unwrap_err()
            .code,
        "scrape_batch_selection"
    );
    let images = Images::default();
    let done = engine
        .execute_scrape_batch_using(&batch.id, selected(&batch), &images)
        .await
        .unwrap();
    assert!(done.completed_at.is_some());
    assert_eq!(images.0.load(Ordering::SeqCst), 2);
    assert_eq!(
        engine
            .db
            .list::<ScrapeResult>("scrape_history")
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn conflicting_targets_are_rejected_and_tampered_shared_sidecars_are_never_adopted() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let a = item(&engine, "a", "Film.mkv", 42, "movie");
    let b = item(&engine, "b", "Film.mp4", 43, "movie");
    metadata(&server, 42, "movie", false).await;
    metadata(&server, 43, "movie", false).await;
    let collision = engine
        .preview_scrape_batch(vec![request(&a, None), request(&b, None)], true, false)
        .await
        .unwrap();
    assert!(collision.entries[0].plan.is_some());
    assert_eq!(
        collision.entries[1].error.as_ref().unwrap().code,
        "scrape_batch_collision"
    );
    engine.discard_scrape_batch(&collision.id).unwrap();
    let a = item(
        &engine,
        "show-a",
        "Show/Season 00/Show.S00E02.mkv",
        99,
        "tv",
    );
    let b = item(
        &engine,
        "show-b",
        "Show/Season 00/Show.S00E04.mkv",
        99,
        "tv",
    );
    metadata(&server, 99, "tv", false).await;
    let series = root.path().join("Media/Show");
    let batch = engine
        .preview_scrape_batch(
            vec![
                request(&a, Some(series.clone())),
                request(&b, Some(series.clone())),
            ],
            true,
            false,
        )
        .await
        .unwrap();
    engine
        .db
        .update::<LibraryItem>("library", &b.id, |item| item.media.id = 100)
        .unwrap();
    // Shared-directory checks reject the first file too while another identified title occupies it.
    let partial = engine
        .execute_scrape_batch(&batch.id, selected(&batch))
        .await
        .unwrap();
    assert!(partial.completed_at.is_none());
    engine.db.put("library", &b.id, &b).unwrap();
    let modified = fs::metadata(&b.path).unwrap().modified().unwrap();
    fs::remove_file(&b.path).unwrap();
    let partial = engine
        .execute_scrape_batch(&batch.id, selected(&batch))
        .await
        .unwrap();
    assert!(partial.entries[0].result.is_some());
    assert!(partial.entries[1].error.is_some());
    fs::write(series.join("tvshow.nfo"), b"user changed show metadata").unwrap();
    fs::write(&b.path, b"preserved source").unwrap();
    fs::File::options()
        .write(true)
        .open(&b.path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    let partial = engine
        .execute_scrape_batch(&batch.id, selected(&batch))
        .await
        .unwrap();
    assert_eq!(partial.entries[1].error.as_ref().unwrap().code, "collision");
    assert_eq!(
        fs::read(series.join("tvshow.nfo")).unwrap(),
        b"user changed show metadata"
    );
}

#[tokio::test]
async fn provider_errors_and_bounded_saved_reviews_remain_actionable_without_file_effects() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let a = item(&engine, "a", "a.mkv", 42, "movie");
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let batch = engine
        .preview_scrape_batch(vec![request(&a, None)], true, false)
        .await
        .unwrap();
    assert_eq!(
        batch.entries[0].error.as_ref().unwrap().code,
        "authentication"
    );
    assert!(batch.entries[0].plan.is_none());
    assert!(!Path::new(&a.path).with_extension("nfo").exists());
    engine.discard_scrape_batch(&batch.id).unwrap();
    server.reset().await;
    metadata(&server, 42, "movie", false).await;
    for requests in [
        vec![],
        vec![request(&a, None), request(&a, None)],
        (0..51)
            .map(|i| ScrapeBatchRequest {
                item_id: format!("item-{i}"),
                series_root: None,
                replace_existing: false,
                all_season_artwork: false,
            })
            .collect(),
    ] {
        assert_eq!(
            engine
                .preview_scrape_batch(requests, true, false)
                .await
                .unwrap_err()
                .code,
            "scrape_batch_selection"
        );
    }
    assert_eq!(
        engine
            .preview_scrape_batch(vec![request(&a, None)], false, false)
            .await
            .unwrap_err()
            .code,
        "validation"
    );
    for _ in 0..10 {
        engine
            .preview_scrape_batch(vec![request(&a, None)], true, false)
            .await
            .unwrap();
    }
    assert_eq!(
        engine
            .preview_scrape_batch(vec![request(&a, None)], true, false)
            .await
            .unwrap_err()
            .code,
        "scrape_batch_limit"
    );
    engine
        .discard_scrape_batch(&engine.scrape_batches().unwrap()[0].id)
        .unwrap();
    engine
        .preview_scrape_batch(vec![request(&a, None)], true, false)
        .await
        .unwrap();
}

#[tokio::test]
async fn retained_history_is_bounded_before_loading_and_pending_reviews_stay_separate() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let a = item(&engine, "a", "a.mkv", 42, "movie");
    metadata(&server, 42, "movie", false).await;
    let pending = engine
        .preview_scrape_batch(vec![request(&a, None)], true, false)
        .await
        .unwrap();
    let mut completed = vec![];
    for _ in 0..21 {
        let batch = engine
            .preview_scrape_batch(vec![request(&a, None)], true, false)
            .await
            .unwrap();
        let done = engine
            .execute_scrape_batch(&batch.id, selected(&batch))
            .await
            .unwrap();
        completed.push(done);
    }
    // An old body outside this page must not be decoded by either listing operation.
    let settings = engine.settings().unwrap();
    engine
        .db
        .put(
            "scrape_batches",
            "older-unreadable-history",
            &ScrapeBatch {
                id: "older-unreadable-history".into(),
                root: settings.library_path.clone(),
                language: settings.language.clone(),
                created_at: "2000-01-01T00:00:00Z".into(),
                entries: vec![],
                selected_item_ids: None,
                completed_at: Some("2000-01-01T00:00:00Z".into()),
            },
        )
        .unwrap();
    let history = engine.scrape_batch_history().unwrap();
    assert_eq!(history.len(), 20);
    assert_eq!(history[0].id, completed.last().unwrap().id);
    assert!(!history.iter().any(|batch| batch.id == completed[0].id));
    assert_eq!(engine.scrape_batches().unwrap()[0].id, pending.id);
    assert!(
        engine
            .db
            .get::<ScrapeBatch>("scrape_batches", &completed[0].id)
            .unwrap()
            .is_some(),
        "Paging must retain older records"
    );
}
