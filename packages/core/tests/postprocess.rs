use moviepilot_core::{
    models::*, storage_browser::StorageDeleteRequest, vault::Vault, Engine, Result,
};
use serde_json::json;
use std::{fs, path::Path, sync::Arc, time::Duration};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const HASH: &str = "1111111111111111111111111111111111111111";
struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("test-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}
fn media(kind: &str) -> Media {
    serde_json::from_value(json!({"id":42,"kind":kind,"title":if kind=="movie"{"A Film"}else{"A Show"},"original_title":"Original","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8})).unwrap()
}
async fn setup(root: &Path, server: &MockServer, source: &Path, kind: &str) -> Arc<Engine> {
    setup_with_release(root, server, source, kind, "A Film 1080p").await
}
async fn setup_with_release(
    root: &Path,
    server: &MockServer,
    source: &Path,
    kind: &str,
    release_title: &str,
) -> Arc<Engine> {
    let engine = Engine::with_vault(&root.join("data"), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.library_path = root.join("library").to_string_lossy().into();
    engine.save_settings(settings).unwrap();
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("GET")).and(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"guid":"release","title":release_title,"indexer":"Test","downloadUrl":format!("magnet:?xt=urn:btih:{HASH}"),"protocol":"torrent","seeders":10,"size":1024}]))).mount(server).await;
    Mock::given(method("GET")).and(path("/api/v2/torrents/info")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"hash":HASH,"name":"A Film","progress":1.0,"state":"uploading","content_path":source.to_string_lossy(),"category":"moviepilot"}]))).mount(server).await;
    let release = engine.search("A Film").await.unwrap().remove(0);
    engine
        .submit(&release.guid, Some(media(kind)))
        .await
        .unwrap();
    engine.reconcile_downloads().await.unwrap();
    engine
}
fn enable(engine: &Engine, scrape: bool) {
    let mut settings = engine.settings().unwrap();
    settings.postprocessing.enabled = true;
    settings.postprocessing.scrape = scrape;
    engine.save_settings(settings).unwrap();
}
async fn wait(engine: &Engine) -> PostprocessTask {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if let Some(record) = engine.postprocess_tasks().unwrap().into_iter().find(|r| {
                matches!(
                    r.state,
                    PostprocessState::Completed
                        | PostprocessState::Review
                        | PostprocessState::Skipped
                )
            }) {
                return record;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("post-processing did not finish")
}
async fn ready_retry(engine: &Arc<Engine>, id: &str, rebuild: bool) {
    for _ in 0..100 {
        match engine.retry_postprocess(id, rebuild) {
            Ok(()) => return,
            Err(error) if error.code == "busy" => {
                tokio::time::sleep(Duration::from_millis(10)).await
            }
            Err(error) => panic!("retry failed: {error:?}"),
        }
    }
    panic!("worker did not release its gate");
}
async fn metadata(server: &MockServer, kind: &str) {
    Mock::given(method("GET"))
        .and(path(format!("/{kind}/42")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42, "title": "A Film", "name": "A Show",
            "original_title": "原題", "original_name": "A Show", "original_language": "ja",
            "release_date": "2026-01-01", "first_air_date": "2026-01-01", "overview": "Plot",
            "credits": {"cast": [], "crew": []}, "external_ids": {"imdb_id": "tt0000042"},
            "translations": {"translations": [
                {"iso_3166_1": "US", "iso_639_1": "es", "data": {"title": "Spanish Title"}},
                {"iso_3166_1": "US", "iso_639_1": "en", "data": {"title": "A Film: English"}}
            ]},
            "belongs_to_collection": {"id": 7, "name": "Films: Collection"}
        })))
        .mount(server)
        .await;
    if kind == "tv" {
        Mock::given(method("GET")).and(path("/tv/42/season/1")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":100,"season_number":1,"episodes":[{"id":202,"season_number":1,"episode_number":2,"name":"Two"},{"id":204,"season_number":1,"episode_number":4,"name":"Four"}]}))).mount(server).await;
    }
}

#[tokio::test]
async fn workflow_download_status_wait_observes_completion_and_can_be_cancelled() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.2026.mkv");
    fs::write(&source, b"workflow video").unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    let mut task = engine.download_history().unwrap().tasks.remove(0);
    let workflow = engine
        .save_workflow(Workflow {
            name: "Check selected downloads".into(),
            nodes: vec![WorkflowNode {
                id: "check".into(),
                name: "Check".into(),
                action: WorkflowAction::FetchDownloads {
                    task_ids: vec![task.id.clone()],
                    wait_seconds: 30,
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
    for cancel in [false, true] {
        task.state = DownloadTaskState::Downloading;
        engine.db.put("download_tasks", &task.id, &task).unwrap();
        let started = engine.start_workflow(&workflow.id).unwrap();
        let wait_for = async |state| loop {
            let run: WorkflowRun = engine
                .db
                .get("workflow_runs", &started.id)
                .unwrap()
                .unwrap();
            if run.nodes[0].state == state {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        tokio::time::timeout(Duration::from_secs(5), wait_for(WorkflowNodeState::Running))
            .await
            .unwrap();
        if cancel {
            engine.cancel_job(&started.id).unwrap();
            tokio::time::timeout(
                Duration::from_secs(5),
                wait_for(WorkflowNodeState::Cancelled),
            )
            .await
            .unwrap();
        } else {
            task.state = DownloadTaskState::Completed;
            task.downloader_id = Some("fixture-downloader".into());
            engine.db.put("download_tasks", &task.id, &task).unwrap();
            let run = tokio::time::timeout(
                Duration::from_secs(5),
                wait_for(WorkflowNodeState::Succeeded),
            )
            .await
            .unwrap();
            assert_eq!(
                run.nodes[0].output.as_ref().unwrap().value["all_completed"],
                true
            );
            let download = &run.nodes[0].output.as_ref().unwrap().value["downloads"][0];
            assert_eq!(download["downloader_id"], "fixture-downloader");
            assert_eq!(download["content_path"], json!(task.content_path));
            tokio::time::timeout(Duration::from_secs(5), async {
                while engine
                    .db
                    .get::<WorkflowRun>("workflow_runs", &started.id)
                    .unwrap()
                    .unwrap()
                    .state
                    != WorkflowRunState::Completed
                {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
        }
    }
}

#[tokio::test]
async fn workflow_organizes_completed_download_and_skips_it_on_a_later_run() {
    workflow_organize_and_scrape("movie", "A.Film.2026").await;
    workflow_organize_and_scrape("tv", "A.Show.2026.S01E02").await;
}

async fn workflow_organize_and_scrape(kind: &str, release: &str) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join(format!("{release}.mkv"));
    fs::write(&source, b"workflow video").unwrap();
    let engine = setup_with_release(root.path(), &server, &source, kind, release).await;
    metadata(&server, kind).await;
    let mut settings = engine.settings().unwrap();
    settings.naming.movie = "Movies/Archive/Playback{{fileExt}}".into();
    settings.naming.tv = "TV/Archive/Season {{season}}/Playback{{fileExt}}".into();
    engine.save_settings(settings).unwrap();
    let task_id = engine.download_history().unwrap().tasks.remove(0).id;
    let workflow = engine
        .save_workflow(Workflow {
            name: "Organize fixture download".into(),
            enabled: true,
            trigger: WorkflowTrigger::Event {
                event: WorkflowEventKind::DownloadCompleted,
            },
            edges: [("check", "organize"), ("organize", "scrape")]
                .into_iter()
                .map(|(source, target)| WorkflowEdge {
                    source: source.into(),
                    target: target.into(),
                    condition: WorkflowCondition::Success,
                })
                .collect(),
            nodes: vec![
                WorkflowNode {
                    id: "check".into(),
                    name: "Check selected downloads".into(),
                    action: WorkflowAction::FetchDownloads {
                        task_ids: vec![],
                        wait_seconds: 0,
                    },
                    join: WorkflowJoin::All,
                    fail_policy: None,
                    timing: None,
                    max_attempts: 1,
                    retry_delay_seconds: 0,
                    concurrency_key: None,
                    when: String::new(),
                    inputs: [("task_ids".into(), "[event.subject_id, 'missing']".into())].into(),
                },
                WorkflowNode {
                    id: "organize".into(),
                    name: "Organize".into(),
                    action: WorkflowAction::OrganizeDownloads { task_ids: vec![] },
                    join: WorkflowJoin::All,
                    fail_policy: None,
                    timing: None,
                    max_attempts: 1,
                    retry_delay_seconds: 0,
                    concurrency_key: None,
                    when: String::new(),
                    inputs: [(
                        "task_ids".into(),
                        "['missing', event.subject_id] if event.title == 'A Film' else outputs['check'].task_ids"
                            .into(),
                    )]
                    .into(),
                },
                WorkflowNode {
                    id: "scrape".into(),
                    name: "Scrape".into(),
                    action: WorkflowAction::ScrapeWebdav {
                        files: vec![],
                        artwork: false,
                    },
                    join: WorkflowJoin::All,
                    fail_policy: None,
                    timing: None,
                    max_attempts: 1,
                    retry_delay_seconds: 0,
                    concurrency_key: None,
                    when: String::new(),
                    inputs: [("files".into(), "outputs['organize'].files".into())].into(),
                },
            ],
            ..Default::default()
        })
        .unwrap();
    for repeated in [false, true] {
        engine
            .db
            .write_once(|tx| {
                moviepilot_core::db::insert_event(
                    tx,
                    &format!("fixture:{repeated}"),
                    WorkflowEventKind::DownloadCompleted,
                    &task_id,
                    if repeated { "Repeat" } else { "A Film" },
                )?;
                Ok(())
            })
            .unwrap();
        let run = engine
            .schedule_workflows(chrono::Utc::now())
            .await
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(run.workflow_id, workflow.id);
        let finished = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let current = engine
                    .db
                    .get::<WorkflowRun>("workflow_runs", &run.id)
                    .unwrap()
                    .unwrap();
                if !matches!(
                    current.state,
                    WorkflowRunState::Queued | WorkflowRunState::Running
                ) {
                    break current;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(finished.state, WorkflowRunState::Completed, "{finished:?}");
        let check = &finished.nodes[0].output.as_ref().unwrap().value;
        assert_eq!(check["task_ids"], json!([&task_id]));
        assert_eq!(check["downloads"][1]["state"], "not_found");
        assert_eq!(check["all_completed"], false);
        let output = &finished.nodes[1].output.as_ref().unwrap().value;
        let scraped = &finished.nodes[2].output.as_ref().unwrap().value;
        if repeated {
            assert_eq!(output["organized"], json!([]));
            assert_eq!(output["skipped_task_ids"], json!([&task_id]));
            assert_eq!(output["failed"], json!([]));
            assert_eq!(output["files"], json!([]));
            assert_eq!(scraped["created"], 0);
        } else {
            assert_eq!(
                output["failed"],
                json!([{"task_id": "missing", "code": "not_found"}])
            );
            assert_eq!(output["organized"][0]["task_id"], task_id);
            assert!(output["organized"][0]["job_id"].is_string());
            assert_eq!(output["files"][0]["root_id"], "library");
            assert_eq!(output["files_omitted"], 0);
            assert!(scraped["created"].as_u64().unwrap() > 0, "{scraped:?}");
            assert_eq!(scraped["unresolved"], json!([]));
        }
    }
    let task = engine.download_history().unwrap().tasks.remove(0);
    assert!(task.organized_at.is_some());
    let item: LibraryItem = engine
        .db
        .get("library", &task.library_item_ids[0])
        .unwrap()
        .unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"workflow video");
    assert_eq!(fs::read(&item.path).unwrap(), b"workflow video");
    assert!(Path::new(&item.path).ends_with("Playback.mkv"));
    let nfo = fs::read_to_string(Path::new(&item.path).with_extension("nfo")).unwrap();
    if kind == "movie" {
        assert!(nfo.contains("<title>A Film</title>"), "{nfo}");
    } else {
        assert!(nfo.contains("<season>1</season>"), "{nfo}");
        assert!(nfo.contains("<episode>2</episode>"), "{nfo}");
    }
    assert!(!source.with_extension("nfo").exists());
}

#[tokio::test]
async fn completed_unassigned_movie_is_identified_from_its_video_in_a_generic_folder() {
    for (from_workflow, catalog_date, release_title, organized) in [
        (false, "2026-01-01", "A Film 1080p", true),
        (true, "2026-01-01", "A Film 1080p", true),
        (false, "2025-01-01", "A Film 2026 1080p", true),
        (true, "2025-01-01", "A Film 2026 1080p", true),
        (false, "2025-01-01", "Other Film 2026 1080p", false),
        (false, "2025-01-01", "A Film 1080p", false),
    ] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join("Unsorted");
        fs::create_dir(&source).unwrap();
        let video = source.join("A.Film.2026.mkv");
        fs::write(&video, b"unassigned movie").unwrap();
        let ignored = source.join("@eaDir");
        fs::create_dir(&ignored).unwrap();
        fs::write(ignored.join("Other.Film.2026.mkv"), b"NAS metadata").unwrap();
        fs::write(source.join(".Other.Film.2026.mkv"), b"hidden video").unwrap();
        let engine =
            setup_with_release(root.path(), &server, &source, "movie", release_title).await;
        if from_workflow {
            fs::write(source.join("Unselected.mkv"), b"unselected").unwrap();
            Mock::given(method("GET"))
                .and(path("/api/v2/torrents/files"))
                .and(query_param("hash", HASH))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                    {"index":0,"name":"A.Film.2026.mkv","size":16,"priority":1,"progress":1.0},
                    {"index":1,"name":"Unselected.mkv","size":10,"priority":0,"progress":1.0},
                    {"index":2,"name":"@eaDir/Other.Film.2026.mkv","size":12,"priority":1,"progress":1.0},
                    {"index":3,"name":".Other.Film.2026.mkv","size":12,"priority":1,"progress":1.0}
                ])))
                .expect(2)
                .mount(&server)
                .await;
        }
        let task_id = engine.download_history().unwrap().tasks.remove(0).id;
        engine
            .db
            .update::<DownloadTask>("download_tasks", &task_id, |task| task.media = None)
            .unwrap();
        Mock::given(method("GET"))
            .and(path("/search/movie"))
            .and(query_param("query", "A Film"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "page":1,"total_pages":1,"total_results":1,
                "results":[{"id":42,"title":"A Film","release_date":catalog_date}]
            })))
            .expect(1)
            .mount(&server)
            .await;

        if from_workflow {
            let workflow = engine
                .save_workflow(Workflow {
                    name: "Organize completed movie".into(),
                    nodes: vec![WorkflowNode {
                        id: "organize".into(),
                        name: "Organize".into(),
                        action: WorkflowAction::OrganizeDownloads {
                            task_ids: vec![task_id.clone()],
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
            engine.run_workflow(&workflow.id).await.unwrap();
        } else {
            enable(&engine, false);
            engine.schedule_postprocessing().unwrap();
            let record = wait(&engine).await;
            if !organized {
                assert_eq!(record.state, PostprocessState::Review, "{record:?}");
                assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
                assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
                assert_eq!(fs::read(video).unwrap(), b"unassigned movie");
                continue;
            }
            assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
        }
        let task = engine.download_history().unwrap().tasks.remove(0);
        assert_eq!(task.media.unwrap().id, 42);
        assert!(task.organized_at.is_some());
        let [item_id] = task.library_item_ids.as_slice() else {
            panic!("expected one library item");
        };
        let item: LibraryItem = engine.db.get("library", item_id).unwrap().unwrap();
        assert_eq!(fs::read(item.path).unwrap(), b"unassigned movie");
        assert_eq!(fs::read(video).unwrap(), b"unassigned movie");
        assert_eq!(
            fs::read(ignored.join("Other.Film.2026.mkv")).unwrap(),
            b"NAS metadata"
        );
        if from_workflow {
            assert_eq!(
                fs::read(source.join("Unselected.mkv")).unwrap(),
                b"unselected"
            );
        }
    }
}

#[tokio::test]
async fn defaults_preserve_manual_flow_and_movie_processing_is_durable_and_deduplicated() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.2026.mkv");
    fs::write(&source, b"video-content").unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    assert!(!engine.settings().unwrap().postprocessing.enabled);
    engine.schedule_postprocessing().unwrap();
    assert!(engine.postprocess_tasks().unwrap().is_empty());
    assert!(!root.path().join("library").exists());
    enable(&engine, true);
    metadata(&server, "movie").await;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(204))
        .expect(2)
        .mount(&server)
        .await;
    let mut settings = engine.settings().unwrap();
    settings.media_server_url = server.uri();
    settings.naming.movie = "Movies/{% if collection_id %}{{collection_name}} [{{collection_id}}]/{% endif %}{{en_title}}{{fileExt}}".into();
    engine.save_settings(settings).unwrap();
    engine.schedule_postprocessing().unwrap();
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
    assert_eq!(record.scrapes.len(), 1);
    assert!(record.scrapes[0].completed);
    let task = engine.download_history().unwrap().tasks.remove(0);
    assert!(task.organized_at.is_some());
    assert_eq!(task.library_item_ids.len(), 1);
    let item: LibraryItem = engine
        .db
        .get("library", &task.library_item_ids[0])
        .unwrap()
        .unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"video-content");
    assert_eq!(fs::read(&item.path).unwrap(), b"video-content");
    assert!(Path::new(&item.path).ends_with("Movies/Films_ Collection [7]/A Film_ English.mkv"));
    assert!(
        fs::read_to_string(Path::new(&item.path).with_extension("nfo"))
            .unwrap()
            .contains("tt0000042")
    );
    let jobs = engine.db.list::<Job>("jobs").unwrap().len();
    engine.schedule_postprocessing().unwrap();
    assert_eq!(engine.db.list::<Job>("jobs").unwrap().len(), jobs);
    drop(engine);
    let engine = Engine::with_vault(&root.path().join("data"), Arc::new(TestVault)).unwrap();
    assert_eq!(
        engine.postprocess_tasks().unwrap()[0].state,
        PostprocessState::Completed
    );
    engine.schedule_postprocessing().unwrap();
    assert_eq!(engine.dashboard().unwrap().library_items, 1);
}

#[tokio::test]
async fn automatic_movie_naming_resolves_missing_overview_and_artwork_for_the_template() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.2026.mkv");
    fs::write(&source, b"video-content").unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42, "title": "A Film", "overview": "Plot / summary",
            "poster_path": "/poster.jpg", "backdrop_path": "/backdrop.jpg"
        })))
        .expect(1)
        .mount(&server)
        .await;
    enable(&engine, false);
    let mut settings = engine.settings().unwrap();
    settings.naming.movie = "Movies/{% if overview %}{{overview}}/{% endif %}{{title}}{% if poster and backdrop %} [art]{% endif %}{{fileExt}}".into();
    engine.save_settings(settings).unwrap();

    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
    let destination = root
        .path()
        .join("library/Movies/Plot _ summary/A Film [art].mkv");
    assert_eq!(fs::read(destination).unwrap(), b"video-content");
    assert_eq!(fs::read(source).unwrap(), b"video-content");
}

#[tokio::test]
async fn movie_naming_fetches_catalog_fields_used_in_the_template() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.2026.mkv");
    fs::write(&source, b"video-content").unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42, "title": "A Film", "tagline": "Against / the odds", "runtime": 123,
            "genres": [{"name": "Action"}, {"name": "Drama"}],
            "production_companies": [{"name": "A / B Studio"}],
            "production_countries": [{"name": "Canada"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    enable(&engine, false);
    let mut settings = engine.settings().unwrap();
    settings.naming.movie = concat!(
        "Movies/{% if countries %}{{countries|join(' + ')}}/{% endif %}",
        "{% if genres %}{{genres|join(' + ')}}/{% endif %}",
        "{{title}}{% if studios %} - {{studios|join(' + ')}}{% endif %}",
        "{% if runtime %} - {{runtime}} min{% endif %}",
        "{% if tagline %} - {{tagline}}{% endif %}{{fileExt}}"
    )
    .into();
    engine.save_settings(settings).unwrap();

    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
    let destination = root.path().join(
        "library/Movies/Canada/Action + Drama/A Film - A _ B Studio - 123 min - Against _ the odds.mkv",
    );
    assert_eq!(fs::read(destination).unwrap(), b"video-content");
    assert_eq!(fs::read(source).unwrap(), b"video-content");
}

#[tokio::test]
async fn emby_refresh_checks_movie_imdb_identity_and_the_published_path() {
    for (title, imdb, published_path, scans) in [
        ("Translated Film", "tt0000042", true, 0),
        ("A Film", "tt0000099", true, 1),
        ("Translated Film", "tt0000042", false, 1),
    ] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join("A.Film.2026.mkv");
        fs::write(&source, b"video-content").unwrap();
        let engine = setup(root.path(), &server, &source, "movie").await;
        let task_id = engine.download_history().unwrap().tasks.remove(0).id;
        engine
            .db
            .update::<DownloadTask>("download_tasks", &task_id, |task| {
                task.media.as_mut().unwrap().imdb_id = Some("tt0000042".into());
            })
            .unwrap();
        let mut settings = engine.settings().unwrap();
        settings.media_server_kind = "emby".into();
        settings.media_server_url = server.uri();
        settings.naming.movie = "Movies/{{title}}{{fileExt}}".into();
        engine.save_settings(settings).unwrap();
        let library = root.path().join("library").join("Movies");
        let expected = library.join("A Film.mkv");
        let indexed = if published_path {
            expected.clone()
        } else {
            library.join("Other Copy.mkv")
        };
        Mock::given(method("GET"))
            .and(path("/Library/VirtualFolders"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"ItemId":"films","Name":"Movies","CollectionType":"movies","Locations":[library]}
            ])))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/Items"))
            .and(query_param("ParentId", "films"))
            .and(query_param("SearchTerm", "A Film"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "TotalRecordCount":1,
                "Items":[{"Id":"film","Type":"Movie","Name":title,"ProductionYear":2026,
                    "ProviderIds":{"Imdb":imdb},"Path":indexed}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/Items/films/Refresh"))
            .respond_with(ResponseTemplate::new(204))
            .expect(scans)
            .mount(&server)
            .await;
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
        assert_eq!(fs::read(expected).unwrap(), b"video-content");
        assert_eq!(fs::read(source).unwrap(), b"video-content");
    }
}

#[tokio::test]
async fn emby_scans_the_selectable_movie_library_when_virtual_folders_omit_locations() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.2026.mkv");
    fs::write(&source, b"video-content").unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    let library = root.path().join("library").join("Movies");
    let mut settings = engine.settings().unwrap();
    settings.media_server_kind = "emby".into();
    settings.media_server_url = server.uri();
    settings.naming.movie = "Movies/{{title}}{{fileExt}}".into();
    engine.save_settings(settings).unwrap();
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"ItemId":"42","Name":"Movies","CollectionType":"movies"}
        ])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/Library/SelectableMediaFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"Id":42,"Name":"Movies","SubFolders":[{"Path":library}]}
        ])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("ParentId", "42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "TotalRecordCount":0,"Items":[]
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/Items/42/Refresh"))
        .and(query_param("Recursive", "true"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&server)
        .await;

    enable(&engine, false);
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
    assert_eq!(
        fs::read(library.join("A Film.mkv")).unwrap(),
        b"video-content"
    );
    assert_eq!(fs::read(source).unwrap(), b"video-content");
    server.verify().await;
}

#[tokio::test]
async fn movie_bluray_discs_keep_separate_trees_and_sidecars() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.2026.BluRay");
    for disc in ["Disc 1", "Disc 2"] {
        let source_disc = source.join(disc);
        fs::create_dir_all(source_disc.join("BDMV/STREAM")).unwrap();
        fs::write(source_disc.join("BDMV/STREAM/00001.m2ts"), disc).unwrap();
        fs::write(source_disc.join("BDMV/index.bdmv"), disc).unwrap();
    }
    let engine = setup(root.path(), &server, &source, "movie").await;
    enable(&engine, true);
    metadata(&server, "movie").await;

    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
    assert_eq!(record.scrapes.len(), 2);
    assert!(record.scrapes.iter().all(|scrape| scrape.completed));
    assert_eq!(engine.dashboard().unwrap().library_items, 2);
    let library = root.path().join("library/Movies/A Film (2026) [tmdb-42]");
    for disc in ["Disc 1", "Disc 2"] {
        let destination = library.join(disc);
        for file in ["BDMV/STREAM/00001.m2ts", "BDMV/index.bdmv"] {
            assert_eq!(fs::read_to_string(destination.join(file)).unwrap(), disc);
            assert_eq!(
                fs::read_to_string(source.join(disc).join(file)).unwrap(),
                disc
            );
        }
        assert!(fs::read_to_string(destination.join("movie.nfo"))
            .unwrap()
            .contains("tt0000042"));
    }
    fs::write(
        library.join("Disc 1/BDMV/STREAM/00002.m2ts"),
        b"larger bonus stream",
    )
    .unwrap();
    let report = engine.scan_library().await.unwrap();
    assert_eq!((report.present, report.unidentified), (2, 0));
    assert!(engine
        .library_inventory()
        .unwrap()
        .files
        .iter()
        .all(|file| { file.path.ends_with("00001.m2ts") && file.library_item_id.is_some() }));
}

#[tokio::test]
async fn unassigned_bluray_discs_use_the_release_folder_and_check_each_sidecar() {
    for conflicting_sidecar in [false, true] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join("A.Film.2026.BluRay");
        for disc in ["Disc 1", "Disc 2"] {
            let folder = source.join(disc);
            fs::create_dir_all(folder.join("BDMV/STREAM")).unwrap();
            fs::write(folder.join("BDMV/STREAM/00001.m2ts"), disc).unwrap();
            fs::write(folder.join("BDMV/index.bdmv"), disc).unwrap();
        }
        if conflicting_sidecar {
            fs::write(
                source.join("Disc 2/movie.nfo"),
                "<movie><title>Another Movie</title><tmdbid>43</tmdbid></movie>",
            )
            .unwrap();
        }
        let engine = setup(root.path(), &server, &source, "movie").await;
        let task_id = engine.download_history().unwrap().tasks.remove(0).id;
        engine
            .db
            .update::<DownloadTask>("download_tasks", &task_id, |task| task.media = None)
            .unwrap();
        Mock::given(method("GET"))
            .and(path("/search/movie"))
            .and(query_param("query", "A Film"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "page": 1, "total_pages": 1, "total_results": 1,
                "results": [{"id": 42, "title": "A Film", "release_date": "2026-01-01"}]
            })))
            .mount(&server)
            .await;

        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        let library = root.path().join("library/Movies/A Film (2026) [tmdb-42]");
        if conflicting_sidecar {
            assert_eq!(record.state, PostprocessState::Review, "{record:?}");
            assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
            assert!(!library.exists());
        } else {
            assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
            assert_eq!(engine.dashboard().unwrap().library_items, 2);
            for disc in ["Disc 1", "Disc 2"] {
                assert_eq!(
                    fs::read_to_string(library.join(disc).join("BDMV/index.bdmv")).unwrap(),
                    disc
                );
            }
        }
        for disc in ["Disc 1", "Disc 2"] {
            assert_eq!(
                fs::read_to_string(source.join(disc).join("BDMV/STREAM/00001.m2ts")).unwrap(),
                disc
            );
        }
    }
}

#[tokio::test]
async fn unassigned_numbered_movie_files_use_the_release_folder() {
    for (nested, conflicting_sidecar) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join("A.Film.2026.1080p");
        fs::create_dir(&source).unwrap();
        let paths = if nested {
            ["CD1/Feature.mkv", "Disc 2/Video.mkv"]
        } else {
            ["CD1.mkv", "Disc.2.mkv"]
        };
        for name in paths {
            let file = source.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, name).unwrap();
        }
        fs::write(source.join(paths[0]).with_extension("en.srt"), b"subtitle").unwrap();
        if conflicting_sidecar {
            fs::write(
                source.join(paths[1]).with_extension("nfo"),
                "<movie><title>Another Movie</title><tmdbid>43</tmdbid></movie>",
            )
            .unwrap();
        }
        let engine = setup(root.path(), &server, &source, "movie").await;
        let task_id = engine.download_history().unwrap().tasks.remove(0).id;
        engine
            .db
            .update::<DownloadTask>("download_tasks", &task_id, |task| task.media = None)
            .unwrap();
        Mock::given(path("/search/movie"))
            .and(query_param("query", "A Film"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "page": 1, "total_pages": 1, "total_results": 1,
                "results": [{"id": 42, "title": "A Film", "release_date": "2026-01-01"}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        let items = engine.db.list::<LibraryItem>("library").unwrap();
        if conflicting_sidecar {
            assert_eq!(record.state, PostprocessState::Review, "{record:?}");
            assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
            assert!(items.is_empty());
        } else {
            assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
            assert_eq!(items.len(), 2);
            for (disc, name) in (1..=2).zip(paths) {
                let item = items
                    .iter()
                    .find(|item| {
                        Path::new(&item.path)
                            .parent()
                            .unwrap()
                            .ends_with(format!("Disc {disc}"))
                    })
                    .unwrap();
                assert_eq!(item.media.id, 42);
                let recognition = item.recognition.as_ref().unwrap();
                assert_eq!(
                    recognition.part.as_deref(),
                    Some(format!("CD{disc}").as_str())
                );
                assert_eq!(recognition.resolution, 1080);
                assert_eq!(fs::read(&item.path).unwrap(), name.as_bytes());
                if disc == 1 {
                    assert_eq!(
                        fs::read(Path::new(&item.path).with_extension("en.srt")).unwrap(),
                        b"subtitle"
                    );
                }
            }
        }
        for name in paths {
            assert_eq!(fs::read(source.join(name)).unwrap(), name.as_bytes());
        }
    }
}

#[tokio::test]
async fn organizing_a_download_pointing_at_a_bluray_stream_preserves_its_disc() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.2026.BluRay");
    let disc = source.join("Disc 1");
    let other_disc = source.join("Disc 2");
    for path in [&disc, &other_disc] {
        fs::create_dir_all(path.join("BDMV/STREAM")).unwrap();
        fs::write(path.join("BDMV/index.bdmv"), b"index").unwrap();
        fs::write(path.join("BDMV/STREAM/00001.m2ts"), b"main feature").unwrap();
        fs::write(path.join("BDMV/STREAM/00002.m2ts"), b"bonus").unwrap();
    }
    let reported = disc.join("BDMV/STREAM/00002.m2ts");
    let engine = setup(root.path(), &server, &reported, "movie").await;
    let plan = engine
        .preview_organization(HASH, media("movie"))
        .await
        .unwrap();
    assert_eq!(
        plan.entries
            .iter()
            .filter(|file| file.kind == OrganizationFileKind::Video)
            .count(),
        1
    );
    assert_eq!(plan.entries.len(), 3);
    engine.execute_organization(&plan.id).await.unwrap();

    let destination = root
        .path()
        .join("library/Movies/A Film (2026) [tmdb-42]/Disc 1");
    for file in [
        "BDMV/index.bdmv",
        "BDMV/STREAM/00001.m2ts",
        "BDMV/STREAM/00002.m2ts",
    ] {
        assert_eq!(
            fs::read(destination.join(file)).unwrap(),
            fs::read(disc.join(file)).unwrap()
        );
    }
    assert!(!destination.with_file_name("Disc 2").exists());
    assert!(other_disc.join("BDMV/index.bdmv").is_file());
}

#[tokio::test]
async fn automatic_organization_matches_unassigned_tv_by_season_year_and_episodes() {
    for (folder, files, expected_episodes) in [
        (None, &["A.Show.2027.S02E02.mkv"][..], &[2][..]),
        (Some("Unsorted"), &["A.Show.2027.S02E02.mkv"][..], &[2][..]),
        (None, &["A.Show.2027.S02E03.mkv"][..], &[][..]),
        (
            Some("A.Show.2027.S02"),
            &[
                "A.Show.S02E01.mkv",
                "A.Show.S02E02.mkv",
                "A.Show.NCOP01.mkv",
                "A.Show.Trailer.mkv",
            ][..],
            &[1, 2][..],
        ),
        (
            Some("A.Show.2027.S02.1080p"),
            &["Season 02/E01.mkv", "A.Show.S02E02.720p.mkv"][..],
            &[1, 2][..],
        ),
        (
            Some("A.Show.2027.S02"),
            &["A.Show.EP01.mkv", "A.Show.EP02.mkv"][..],
            &[1, 2][..],
        ),
        (
            Some("A.Show.2027.S02"),
            &["A.Show.EP01.mkv", "Other.Show.EP02.mkv"][..],
            &[][..],
        ),
        (
            Some("A.Show.2027.S02"),
            &["E01.mkv", "02.Other.Show.mkv"][..],
            &[][..],
        ),
        (
            Some("A.Show.2027.S02"),
            &["Season 01/E01.mkv", "02.mkv"][..],
            &[][..],
        ),
        (
            Some("A.Show.2027.S02"),
            &["A.Show.S02E01.mkv", "Other.Show.S02E02.mkv"][..],
            &[][..],
        ),
    ] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = if let Some(folder) = folder {
            let directory = root.path().join(folder);
            fs::create_dir(&directory).unwrap();
            directory
        } else {
            root.path().join(files[0])
        };
        let parent = if folder.is_some() {
            &source
        } else {
            root.path()
        };
        for name in files {
            let path = parent.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"episode").unwrap();
        }
        let engine =
            setup_with_release(root.path(), &server, &source, "tv", "A Show 2027 S02 1080p").await;
        let task = engine.download_history().unwrap().tasks.remove(0);
        engine
            .db
            .update::<DownloadTask>("download_tasks", &task.id, |task| task.media = None)
            .unwrap();
        Mock::given(path("/search/tv"))
            .and(query_param("query", "A Show"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "page":1,"total_pages":1,"total_results":1,
                "results":[{"id":42,"name":"A Show","first_air_date":"2026-01-01"}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/tv/42"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":42,"name":"A Show","first_air_date":"2026-01-01",
                "seasons":[{"id":100,"season_number":2,"episode_count":2,"air_date":"2027-03-01"}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/tv/42/season/2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":100,"season_number":2,"air_date":"2027-03-01",
                "episodes":[{"id":201,"season_number":2,"episode_number":1,"name":"One"},
                            {"id":202,"season_number":2,"episode_number":2,"name":"Two"}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        let items = engine.db.list::<LibraryItem>("library").unwrap();
        if expected_episodes.is_empty() {
            assert_eq!(record.state, PostprocessState::Review, "{record:?}");
            assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
            assert!(items.is_empty());
        } else {
            assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
            let mut episodes = Vec::new();
            for item in items {
                assert_eq!(item.media.id, 42);
                let recognition = item.recognition.unwrap();
                assert_eq!(recognition.season, Some(2));
                if folder == Some("A.Show.2027.S02.1080p") {
                    let expected = if recognition.episodes == [1] {
                        1080
                    } else {
                        720
                    };
                    assert_eq!(recognition.resolution, expected);
                }
                episodes.extend(recognition.episodes);
                assert_eq!(fs::read(&item.path).unwrap(), b"episode");
            }
            episodes.sort_unstable();
            assert_eq!(episodes, expected_episodes);
            assert!(files.iter().all(|name| parent.join(name).is_file()));
        }
        for name in files {
            assert_eq!(fs::read(parent.join(name)).unwrap(), b"episode");
        }
    }
}

#[tokio::test]
async fn organization_preview_uses_the_catalog_season_year() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Show.S01E02.mkv");
    fs::write(&source, b"episode").unwrap();
    let engine = setup(root.path(), &server, &source, "tv").await;
    let mut settings = engine.settings().unwrap();
    settings.naming.tv =
        "{{title}}/{{season_fmt}} ({{season_year}})/{{season_episode}}{{fileExt}}".into();
    engine.save_settings(settings).unwrap();
    Mock::given(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42, "name": "A Show", "first_air_date": "2026-01-01",
            "seasons": [{"id": 100, "season_number": 1, "episode_count": 2, "air_date": "2027-02-03"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/tv/42/season/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 100, "season_number": 1,
            "episodes": [{"id": 202, "season_number": 1, "episode_number": 2, "name": "Two"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let plan = engine
        .preview_organization(HASH, media("tv"))
        .await
        .unwrap();
    assert!(Path::new(&plan.entries[0].destination).ends_with("A Show/S01 (2027)/S01E02.mkv"));
}

#[tokio::test]
async fn tv_processing_scrapes_exact_episodes_and_validated_show_and_season_directories() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Show.S01E02E04.mkv");
    fs::write(&source, b"episodes").unwrap();
    let subtitle = root.path().join("A.Show.S01E02E04.zh-Hans.srt");
    fs::write(&subtitle, "字幕".as_bytes()).unwrap();
    let engine = setup(root.path(), &server, &source, "tv").await;
    enable(&engine, true);
    metadata(&server, "tv").await;
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
    let item = engine.db.list::<LibraryItem>("library").unwrap().remove(0);
    let dest = Path::new(&item.path);
    assert_eq!(engine.db.list::<LibraryItem>("library").unwrap().len(), 1);
    assert_eq!(
        fs::read(dest.with_extension("zh-Hans.srt")).unwrap(),
        "字幕".as_bytes()
    );
    assert_eq!(fs::read(&subtitle).unwrap(), "字幕".as_bytes());
    let text = fs::read_to_string(dest.with_extension("nfo")).unwrap();
    assert!(text.contains("202"));
    assert!(text.contains("204"));
    assert!(!text.contains("203"));
    assert!(dest.parent().unwrap().join("season.nfo").exists());
    assert!(dest
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tvshow.nfo")
        .exists());
    assert!(source.exists());
}

#[tokio::test]
async fn collisions_require_review_and_a_new_preview_preserves_existing_files() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.mkv");
    fs::write(&source, b"source").unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    enable(&engine, false);
    let destination = root
        .path()
        .join("library/Movies/A Film (2026) [tmdb-42]/A Film (2026).mkv");
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    fs::write(&destination, b"existing").unwrap();
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.error_code.as_deref(), Some("collision"));
    assert_eq!(fs::read(&destination).unwrap(), b"existing");
    assert_eq!(engine.dashboard().unwrap().library_items, 0);
    assert!(
        engine
            .postprocess_detail(&record.id)
            .unwrap()
            .organization
            .unwrap()
            .entries[0]
            .collision
    );
    fs::remove_file(&destination).unwrap();
    ready_retry(&engine, &record.id, true).await;
    engine.schedule_postprocessing().unwrap();
    assert_eq!(wait(&engine).await.state, PostprocessState::Completed);
    assert_eq!(fs::read(&destination).unwrap(), b"source");
    assert!(source.exists());
}

#[tokio::test]
async fn movie_organization_uses_release_folder_quality_for_missing_filename_fields() {
    for (folder, filename, expected) in [
        (
            "A.Film.2026.2160p.WEB-DL",
            "A.Film.mkv",
            "A Film - 2160p - WEB-DL.mkv",
        ),
        (
            "A.Film.2026.2160p.WEB-DL",
            "A.Film.2026.1080p.BluRay.mkv",
            "A Film - 1080p - Blu-ray.mkv",
        ),
        (
            "Another.Film.2026.2160p.WEB-DL",
            "A.Film.2026.mkv",
            "A Film.mkv",
        ),
    ] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join(folder);
        fs::create_dir(&source).unwrap();
        let video = source.join(filename);
        fs::write(&video, b"movie").unwrap();
        let engine = setup(root.path(), &server, &source, "movie").await;
        let mut settings = engine.settings().unwrap();
        settings.naming.movie = "Movies/{{title}}{% if videoFormat %} - {{videoFormat}}{% endif %}{% if resourceType %} - {{resourceType}}{% endif %}{{fileExt}}".into();
        engine.save_settings(settings).unwrap();

        let destination = root.path().join("library/Movies").join(expected);
        let preview = engine
            .preview_organization(HASH, media("movie"))
            .await
            .unwrap();
        assert_eq!(Path::new(&preview.entries[0].destination), destination);
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
        assert_eq!(fs::read(&destination).unwrap(), b"movie");
        assert_eq!(fs::read(video).unwrap(), b"movie");
    }
}

#[tokio::test]
async fn same_resolution_movie_upgrade_keeps_both_versions() {
    upgrade_keeps_both_versions("movie", ["A.Film.2026"; 2], "1080p", false).await;
}

#[tokio::test]
async fn movie_upgrade_keeps_a_different_cut_out_of_older_version_review() {
    upgrade_keeps_both_versions(
        "movie",
        ["A.Film.2026.Directors.Cut", "A.Film.2026"],
        "1080p",
        false,
    )
    .await;
}

#[tokio::test]
async fn tv_upgrade_keeps_both_versions() {
    upgrade_keeps_both_versions("tv", ["A.Show.2026.S01E02"; 2], "2160p", false).await;
}

#[tokio::test]
async fn restarted_tv_upgrade_reuses_versioned_video_and_subtitle() {
    upgrade_keeps_both_versions("tv", ["A.Show.2026.S01E02"; 2], "2160p", true).await;
}

async fn upgrade_keeps_both_versions(
    kind: &str,
    [original_release, upgrade_release]: [&str; 2],
    resolution: &str,
    recover: bool,
) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let original = root
        .path()
        .join(format!("{original_release}.1080p.WEB-DL.mkv"));
    let same_cut = original_release == upgrade_release;
    let upgrade_release = format!("{upgrade_release}.{resolution}.BluRay.REMUX");
    let upgrade = root.path().join(format!("{upgrade_release}.mkv"));
    fs::write(&original, b"original").unwrap();
    fs::write(&upgrade, b"upgrade").unwrap();
    fs::write(upgrade.with_extension("en.srt"), b"subtitle").unwrap();
    let engine = setup_with_release(root.path(), &server, &upgrade, kind, &upgrade_release).await;
    let original_hash = "2".repeat(40);
    let manual_hash = "3".repeat(40);
    let download = |hash: &str, file: &Path| {
        json!({
            "hash":hash,"name":"A Film","progress":1.0,"state":"uploading",
            "content_path":file.to_string_lossy(),"category":"moviepilot"
        })
    };
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            download(&original_hash, &original),
            download(HASH, &upgrade),
            download(&manual_hash, &upgrade)
        ])))
        .with_priority(1)
        .mount(&server)
        .await;
    let plan = engine
        .preview_organization(&original_hash, media(kind))
        .await
        .unwrap();
    engine.execute_organization(&plan.id).await.unwrap();
    let engine = if recover {
        let settings = engine.settings().unwrap();
        let mut manual = settings.clone();
        manual.naming.tv = manual.naming.tv.replacen(
            "{{fileExt}}",
            " - {{videoFormat}} - {{resourceType}}{{fileExt}}",
            1,
        );
        engine.save_settings(manual).unwrap();
        let plan = engine
            .preview_organization(&manual_hash, media(kind))
            .await
            .unwrap();
        engine.execute_organization(&plan.id).await.unwrap();
        assert!(engine.download_history().unwrap().tasks[0]
            .organized_at
            .is_none());
        engine.save_settings(settings).unwrap();
        engine.db.persist().unwrap();
        drop(engine);
        Engine::with_vault(&root.path().join("data"), Arc::new(TestVault)).unwrap()
    } else {
        engine
    };
    enable(&engine, false);
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(
        record.state,
        PostprocessState::Completed,
        "{:?}",
        record.error_code
    );
    let base = if kind == "movie" {
        "library/Movies/A Film (2026) [tmdb-42]/A Film (2026) - 1080p"
    } else {
        "library/TV/A Show (2026) [tmdb-42]/Season 01/A Show (2026) - S01E02"
    };
    let new_base = if kind == "movie" {
        format!("{base} - Remux")
    } else {
        format!("{base} - {resolution} - Remux")
    };
    assert_eq!(
        fs::read(root.path().join(format!("{base}.mkv"))).unwrap(),
        b"original"
    );
    assert_eq!(
        fs::read(root.path().join(format!("{new_base}.mkv"))).unwrap(),
        b"upgrade"
    );
    assert_eq!(
        fs::read(root.path().join(format!("{new_base}.en.srt"))).unwrap(),
        b"subtitle"
    );
    assert!(original.is_file() && upgrade.is_file());
    assert_eq!(engine.dashboard().unwrap().library_items, 2);

    let detail = engine.postprocess_detail(&record.id).unwrap();
    if !same_cut {
        assert!(detail.older_versions.is_empty());
        return;
    }
    assert_eq!(detail.older_versions.len(), 1);
    let version = &detail.older_versions[0];
    assert_eq!(fs::read(&version.path).unwrap(), b"original");
    assert_eq!(fs::read(&version.replacement).unwrap(), b"upgrade");
    if kind == "movie" {
        let replacement = Path::new(&version.replacement);
        let absent = replacement.with_extension("hidden");
        fs::rename(replacement, &absent).unwrap();
        assert!(engine
            .postprocess_detail(&record.id)
            .unwrap()
            .older_versions
            .is_empty());
        fs::rename(absent, replacement).unwrap();

        let review = &version.deletion;
        let job = engine
            .delete_storage_entry(StorageDeleteRequest {
                root_id: review.root_id.clone(),
                root_revision: review.root_revision.clone(),
                path: review.path.clone(),
                revision: review.revision.clone(),
                confirmed: true,
            })
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let saved = engine.db.get::<Job>("jobs", &job.id).unwrap().unwrap();
                if saved.state != "running" {
                    assert_eq!(saved.state, "completed", "{}", saved.detail);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(!Path::new(&version.path).exists());
        assert_eq!(fs::read(original).unwrap(), b"original");
        assert_eq!(fs::read(replacement).unwrap(), b"upgrade");
        assert!(engine
            .postprocess_detail(&record.id)
            .unwrap()
            .older_versions
            .is_empty());
    }
}

#[tokio::test]
async fn missing_mapping_and_changed_settings_require_a_fresh_preview() {
    use sha2::Digest;
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("Release.mkv");
    fs::write(&source, b"source").unwrap();
    let engine = setup(
        root.path(),
        &server,
        Path::new("/remote/Release.mkv"),
        "movie",
    )
    .await;
    enable(&engine, false);
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.error_code.as_deref(), Some("path_mapping"));
    let mut settings = engine.settings().unwrap();
    // The pre-Transmission fingerprint stays readable for existing qBittorrent attempts.
    let legacy = serde_json::to_value((
        &settings.library_path,
        &settings.path_mappings,
        &settings.naming,
        &settings.qbittorrent_url,
        &settings.postprocessing,
    ))
    .unwrap();
    assert_eq!(
        record.context_key,
        hex::encode(sha2::Sha256::digest(serde_json::to_vec(&legacy).unwrap()))
    );
    settings.path_mappings.push(PathMapping {
        remote: "/remote".into(),
        local: root.path().to_string_lossy().into(),
    });
    engine.save_settings(settings).unwrap();
    // A direct check of retry must leave the review entry unchanged on configuration mismatch.
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(
        engine
            .retry_postprocess(&record.id, false)
            .unwrap_err()
            .code,
        "postprocess_configuration"
    );
    ready_retry(&engine, &record.id, true).await;
    engine.schedule_postprocessing().unwrap();
    assert_eq!(wait(&engine).await.state, PostprocessState::Completed);
    assert!(source.exists());
}

#[tokio::test]
async fn unknown_identity_and_unknown_episodes_cannot_write_library_files() {
    for identity in [false, true] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join("Unknown.mkv");
        fs::write(&source, b"source").unwrap();
        let engine = setup(root.path(), &server, &source, "tv").await;
        if !identity {
            let id = engine.download_history().unwrap().tasks[0].id.clone();
            engine
                .db
                .update::<DownloadTask>("download_tasks", &id, |task| task.media = None)
                .unwrap();
        }
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        assert_eq!(
            record.error_code.as_deref(),
            Some(if identity {
                "postprocess_episodes"
            } else {
                "postprocess_identity"
            })
        );
        assert!(!root.path().join("library").exists());
    }
}

#[tokio::test]
async fn automatic_movie_organization_defers_a_file_with_a_conflicting_tmdb_id() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.2026.[tmdbid-43].mkv");
    fs::write(&source, b"source").unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    enable(&engine, false);

    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.state, PostprocessState::Review);
    assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
    assert_eq!(engine.dashboard().unwrap().library_items, 0);
    assert!(!root.path().join("library").exists());
    assert_eq!(fs::read(&source).unwrap(), b"source");
}

#[tokio::test]
async fn automatic_movie_organization_checks_the_file_year_and_nfo_identity() {
    for (name, release, nfo_id, completed) in [
        ("A.Film.2025", "A Film 1080p", None, false),
        ("A.Film.2025", "A Film 2025 1080p", None, true),
        ("Other.Film.2025", "A Film 2025 1080p", None, false),
        ("A.Film.2024", "A Film 2024 1080p", None, false),
        ("A.Film.2025", "A Film 2025 1080p", Some(43), false),
        ("A.Film.2025", "A Film 1080p", Some(42), true),
    ] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join(format!("{name}.mkv"));
        fs::write(&source, b"source").unwrap();
        if let Some(id) = nfo_id {
            fs::write(
                source.with_extension("nfo"),
                format!("<movie><title>A Film</title><tmdbid>{id}</tmdbid></movie>"),
            )
            .unwrap();
        }
        let engine = setup_with_release(root.path(), &server, &source, "movie", release).await;
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;

        if completed {
            assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
            assert_eq!(engine.dashboard().unwrap().library_items, 1);
        } else {
            assert_eq!(record.state, PostprocessState::Review, "{record:?}");
            assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
            assert_eq!(engine.dashboard().unwrap().library_items, 0);
            assert!(!root.path().join("library").exists());
        }
        assert_eq!(fs::read(&source).unwrap(), b"source");
    }
}

#[tokio::test]
async fn executing_a_saved_completed_movie_preview_rechecks_the_sidecar() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.2026.mkv");
    fs::write(&source, b"source").unwrap();
    fs::write(
        source.with_extension("nfo"),
        "<movie><title>Another Film</title><tmdbid>43</tmdbid></movie>",
    )
    .unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    enable(&engine, false);
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
    let plan_id = record.organization_plan_id.as_deref().unwrap();
    let mut saved: serde_json::Value = engine.db.get("plans", plan_id).unwrap().unwrap();
    assert_eq!(saved["completed_download_task_id"], record.id);
    assert_eq!(
        engine.execute_organization(plan_id).await.unwrap_err().code,
        "postprocess_identity"
    );

    saved
        .as_object_mut()
        .unwrap()
        .remove("completed_download_task_id");
    engine.db.put("plans", plan_id, &saved).unwrap();
    assert_eq!(
        engine.execute_organization(plan_id).await.unwrap_err().code,
        "postprocess_identity"
    );
    assert_eq!(engine.dashboard().unwrap().library_items, 0);
    assert!(!root.path().join("library").exists());
    assert_eq!(fs::read(source).unwrap(), b"source");
}

#[tokio::test]
async fn automatic_movie_organization_uses_imdb_path_ids_and_checks_conflicts() {
    for (folder, name, nfo_id, lookups, completed) in [
        ("Unsorted", "Untitled [imdb-tt0000042]", None, 1, true),
        ("Untitled [imdb-tt0000042]", "Video", None, 1, true),
        (
            "Untitled [imdb-tt0000042]",
            "Video tt0000043",
            None,
            1,
            false,
        ),
        ("Unsorted", "Video tt0000042", Some("tt0000043"), 0, false),
        ("Unsorted", "Video [tmdb-43] tt0000042", None, 1, false),
    ] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join(folder);
        fs::create_dir(&source).unwrap();
        let video = source.join(format!("{name}.mkv"));
        fs::write(&video, b"movie").unwrap();
        if let Some(id) = nfo_id {
            fs::write(
                video.with_extension("nfo"),
                format!("<movie><title>Other Film</title><uniqueid type=\"imdb\">{id}</uniqueid></movie>"),
            )
            .unwrap();
        }
        let engine = setup(root.path(), &server, &source, "movie").await;
        let task = engine.download_history().unwrap().tasks.remove(0);
        engine
            .db
            .update::<DownloadTask>("download_tasks", &task.id, |task| task.media = None)
            .unwrap();
        Mock::given(path("/find/tt0000042"))
            .and(query_param("external_source", "imdb_id"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "movie_results":[{"id":42,"title":"A Film","release_date":"2026-01-01"}]
            })))
            .expect(lookups)
            .mount(&server)
            .await;
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        let items = engine.db.list::<LibraryItem>("library").unwrap();
        if completed {
            assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].media.id, 42);
            assert_eq!(items[0].media.imdb_id.as_deref(), Some("tt0000042"));
            assert_eq!(fs::read(&items[0].path).unwrap(), b"movie");
        } else {
            assert_eq!(record.state, PostprocessState::Review, "{record:?}");
            assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
            assert!(items.is_empty());
        }
        assert_eq!(fs::read(&video).unwrap(), b"movie");
    }
}

#[tokio::test]
async fn automatic_tv_organization_resolves_imdb_ids_and_checks_catalog_episodes() {
    for (folder, names, completed) in [
        ("Unsorted", &["Video.S02E02.tt0000042.mkv"][..], true),
        ("Pack.S02.tt0000042", &["E01.mkv", "E02.mkv"][..], true),
        ("Pack.S02.tt0000042", &["E02.mkv", "E03.mkv"][..], false),
        (
            "Pack.S02.tt0000042",
            &["E01.mkv", "Video.S02E02.tt0000043.mkv"][..],
            false,
        ),
    ] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join(folder);
        fs::create_dir(&source).unwrap();
        for name in names {
            fs::write(source.join(name), b"episode").unwrap();
        }
        let engine = setup(root.path(), &server, &source, "tv").await;
        let task = engine.download_history().unwrap().tasks.remove(0);
        engine
            .db
            .update::<DownloadTask>("download_tasks", &task.id, |task| task.media = None)
            .unwrap();
        Mock::given(path("/find/tt0000042"))
            .and(query_param("external_source", "imdb_id"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "tv_results":[{"id":42,"name":"A Show","first_air_date":"2026-01-01"}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/tv/42/season/2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":100,"season_number":2,
                "episodes":[{"id":201,"season_number":2,"episode_number":1,"name":"One"},
                            {"id":202,"season_number":2,"episode_number":2,"name":"Two"}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        let items = engine.db.list::<LibraryItem>("library").unwrap();
        if completed {
            assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
            assert_eq!(items.len(), names.len());
            assert!(items.iter().all(|item| {
                item.media.id == 42
                    && item.media.imdb_id.as_deref() == Some("tt0000042")
                    && item.recognition.as_ref().unwrap().season == Some(2)
            }));
        } else {
            assert_eq!(record.state, PostprocessState::Review, "{record:?}");
            assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
            assert!(items.is_empty());
        }
        for name in names {
            assert_eq!(fs::read(source.join(name)).unwrap(), b"episode");
        }
    }
}

#[tokio::test]
async fn automatic_tv_organization_checks_series_and_episode_sidecars() {
    for (show_id, episode, completed) in [(42, 2, true), (43, 2, false), (42, 3, false)] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join("A.Show.S01");
        fs::create_dir(&source).unwrap();
        let video = source.join("A.Show.S01E02.mkv");
        fs::write(&video, b"episode").unwrap();
        fs::write(
            source.join("tvshow.nfo"),
            format!("<tvshow><title>A Show</title><tmdbid>{show_id}</tmdbid></tvshow>"),
        )
        .unwrap();
        fs::write(
            video.with_extension("nfo"),
            format!(
                "<episodedetails><season>1</season><episode>{episode}</episode></episodedetails>"
            ),
        )
        .unwrap();
        let engine = setup(root.path(), &server, &source, "tv").await;
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        if completed {
            assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
            assert_eq!(engine.dashboard().unwrap().library_items, 1);
        } else {
            assert_eq!(record.state, PostprocessState::Review, "{record:?}");
            assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
            assert_eq!(engine.dashboard().unwrap().library_items, 0);
            assert!(!root.path().join("library").exists());
        }
        assert_eq!(fs::read(&video).unwrap(), b"episode");
    }
}

#[tokio::test]
async fn automatic_tv_organization_fills_missing_numbers_from_verified_sidecars() {
    for (episode, remove_sidecar, completed) in
        [(2, false, true), (3, false, false), (2, true, false)]
    {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join("A.Show.S01");
        fs::create_dir(&source).unwrap();
        let video = source.join("Playback.mkv");
        fs::write(&video, b"episode").unwrap();
        fs::write(
            source.join("tvshow.nfo"),
            "<tvshow><title>A Show</title><tmdbid>42</tmdbid></tvshow>",
        )
        .unwrap();
        let sidecar = video.with_extension("nfo");
        fs::write(
            &sidecar,
            format!(
                "<episodedetails><season>1</season><episode>{episode}</episode></episodedetails>"
            ),
        )
        .unwrap();
        let engine = setup(root.path(), &server, &source, "tv").await;
        Mock::given(path("/tv/42/season/1"))
            .respond_with(move |_: &wiremock::Request| {
                if remove_sidecar {
                    fs::remove_file(&sidecar).unwrap();
                }
                ResponseTemplate::new(200).set_body_json(json!({
                    "id": 100, "season_number": 1,
                    "episodes": [{"id": 202, "season_number": 1, "episode_number": 2, "name": "Two"}]
                }))
            })
            .expect(1)
            .mount(&server)
            .await;
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        if completed {
            assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
            let items = engine.db.list::<LibraryItem>("library").unwrap();
            assert_eq!(items.len(), 1);
            let recognition = items[0].recognition.as_ref().unwrap();
            assert_eq!(recognition.season, Some(1));
            assert_eq!(recognition.episodes, [2]);
            assert_eq!(fs::read(&items[0].path).unwrap(), b"episode");
        } else {
            assert_eq!(record.state, PostprocessState::Review, "{record:?}");
            assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
            assert_eq!(engine.dashboard().unwrap().library_items, 0);
            assert!(!root.path().join("library").exists());
            if remove_sidecar {
                let plan_id = record.organization_plan_id.as_deref().unwrap();
                assert_eq!(
                    engine.execute_organization(plan_id).await.unwrap_err().code,
                    "postprocess_identity"
                );
            }
        }
        assert_eq!(fs::read(&video).unwrap(), b"episode");
    }
}

#[tokio::test]
async fn automatic_organization_identifies_an_unassigned_tv_episode_from_sidecars() {
    for (filename, tvdb, expected_state) in [
        ("Playback.mkv", None, PostprocessState::Completed),
        ("A.Show.S01E04.mkv", None, PostprocessState::Review),
        ("Playback.mkv", Some(1234), PostprocessState::Completed),
        (
            "Playback [tmdb-43].mkv",
            Some(1234),
            PostprocessState::Review,
        ),
    ] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join("Unsorted");
        fs::create_dir(&source).unwrap();
        let video = source.join(filename);
        fs::write(&video, b"episode").unwrap();
        fs::write(
            source.join("tvshow.nfo"),
            match tvdb {
                Some(id) => format!("<tvshow><title>A Show</title><tvdbid>{id}</tvdbid></tvshow>"),
                None => "<tvshow><title>A Show</title><tmdbid>42</tmdbid></tvshow>".into(),
            },
        )
        .unwrap();
        fs::write(
            video.with_extension("nfo"),
            "<episodedetails><season>1</season><episode>2</episode></episodedetails>",
        )
        .unwrap();
        let engine = setup(root.path(), &server, &source, "tv").await;
        let task = engine.download_history().unwrap().tasks.remove(0);
        engine
            .db
            .update::<DownloadTask>("download_tasks", &task.id, |task| task.media = None)
            .unwrap();
        metadata(&server, "tv").await;
        if let Some(id) = tvdb {
            Mock::given(path(format!("/find/{id}")))
                .and(query_param("external_source", "tvdb_id"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "tv_results": [{"id":42,"name":"A Show","first_air_date":"2026-01-01"}]
                })))
                .expect(1)
                .mount(&server)
                .await;
        }
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        assert_eq!(record.state, expected_state, "{record:?}");
        let items = engine.db.list::<LibraryItem>("library").unwrap();
        if expected_state == PostprocessState::Completed {
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].media.id, 42);
            if let Some(id) = tvdb {
                assert_eq!(items[0].media.facts.tvdb_id, Some(id));
            }
            assert_eq!(items[0].recognition.as_ref().unwrap().episodes, [2]);
        } else {
            assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
            assert!(items.is_empty());
        }
        assert_eq!(fs::read(video).unwrap(), b"episode");
    }
}

#[tokio::test]
async fn automatic_organization_validates_every_sidecar_in_an_unassigned_season_pack() {
    for (second_show_id, expected_state) in [
        (42, PostprocessState::Completed),
        (43, PostprocessState::Review),
    ] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join("Unsorted");
        fs::create_dir(&source).unwrap();
        for (name, episode, show_id) in [("First", 2, 42), ("Second", 4, second_show_id)] {
            fs::write(source.join(format!("{name}.mkv")), name).unwrap();
            fs::write(
                source.join(format!("{name}.nfo")),
                format!(
                    "<episodedetails><showid type=\"tmdb\">{show_id}</showid><season>1</season><episode>{episode}</episode></episodedetails>"
                ),
            )
            .unwrap();
        }
        let engine = setup(root.path(), &server, &source, "tv").await;
        let task = engine.download_history().unwrap().tasks.remove(0);
        engine
            .db
            .update::<DownloadTask>("download_tasks", &task.id, |task| task.media = None)
            .unwrap();
        metadata(&server, "tv").await;
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        assert_eq!(record.state, expected_state, "{record:?}");
        let items = engine.db.list::<LibraryItem>("library").unwrap();
        if expected_state == PostprocessState::Completed {
            assert_eq!(items.len(), 2);
            assert!(items.iter().all(|item| item.media.id == 42));
            let mut episodes: Vec<_> = items
                .iter()
                .flat_map(|item| item.recognition.as_ref().unwrap().episodes.iter().copied())
                .collect();
            episodes.sort_unstable();
            assert_eq!(episodes, [2, 4]);
        } else {
            assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
            assert!(items.is_empty());
        }
        assert_eq!(fs::read(source.join("First.mkv")).unwrap(), b"First");
        assert_eq!(fs::read(source.join("Second.mkv")).unwrap(), b"Second");
    }
}

#[tokio::test]
async fn automatic_organization_keeps_each_movie_in_a_mixed_download() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("Films");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("A.Film.2026.mkv"), b"first").unwrap();
    fs::write(source.join("Second.Film.2022.mkv"), b"second").unwrap();
    fs::write(source.join("Second.Film.2022.en.srt"), b"subtitle").unwrap();
    fs::write(
        source.join("Second.Film.2022.nfo"),
        "<movie><title>Second Film</title><tmdbid>43</tmdbid></movie>",
    )
    .unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    Mock::given(method("GET"))
        .and(path("/movie/43"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 43, "title": "Second Film", "original_title": "Second Film",
            "release_date": "2022-01-01"
        })))
        .expect(1)
        .mount(&server)
        .await;
    enable(&engine, false);
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
    let task = engine.download_history().unwrap().tasks.remove(0);
    assert_eq!(task.media.unwrap().id, 42);
    assert_eq!(task.library_item_ids.len(), 2);
    assert!(task.organized_at.is_some());
    let mut items = task
        .library_item_ids
        .iter()
        .map(|id| {
            engine
                .db
                .get::<LibraryItem>("library", id)
                .unwrap()
                .unwrap()
        })
        .collect::<Vec<_>>();
    items.sort_by_key(|item| item.media.id);
    assert_eq!(items[0].media.id, 42);
    assert_eq!(items[1].media.id, 43);
    assert_eq!(fs::read(&items[0].path).unwrap(), b"first");
    assert_eq!(fs::read(&items[1].path).unwrap(), b"second");
    let second = Path::new(&items[1].path);
    assert!(second
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("Second Film"));
    assert_eq!(
        fs::read(second.with_extension("en.srt")).unwrap(),
        b"subtitle"
    );
    assert!(source.join("Second.Film.2022.mkv").exists());
}

#[tokio::test]
async fn automatic_organization_identifies_selected_movies_in_an_unassigned_download() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("Unsorted");
    let first = "A.Film.2026/简体中字.mkv";
    fs::create_dir_all(source.join("A.Film.2026")).unwrap();
    fs::write(source.join(first), b"first").unwrap();
    fs::write(source.join("Second.mkv"), b"second").unwrap();
    fs::write(source.join("Unselected.mkv"), b"unselected").unwrap();
    fs::write(
        source.join("Second.nfo"),
        "<movie><title>Second Film</title><tmdbid>43</tmdbid></movie>",
    )
    .unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    let task_id = engine.download_history().unwrap().tasks.remove(0).id;
    engine
        .db
        .update::<DownloadTask>("download_tasks", &task_id, |task| task.media = None)
        .unwrap();
    Mock::given(method("GET"))
        .and(path("/api/v2/torrents/files"))
        .and(query_param("hash", HASH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"index":0,"name":first,"size":5,"priority":1,"progress":1.0},
            {"index":1,"name":"Second.mkv","size":6,"priority":1,"progress":1.0},
            {"index":2,"name":"Unselected.mkv","size":10,"priority":0,"progress":1.0}
        ])))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "A Film"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page":1,"total_pages":1,"total_results":1,
            "results":[{"id":42,"title":"A Film","release_date":"2026-01-01"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/43"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":43,"title":"Second Film","release_date":"2022-01-01"
        })))
        .expect(1)
        .mount(&server)
        .await;
    enable(&engine, false);
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
    let task = engine.download_history().unwrap().tasks.remove(0);
    assert_eq!(task.media.unwrap().id, 42);
    assert!(task.organized_at.is_some());
    let mut movies = task
        .library_item_ids
        .iter()
        .map(|id| {
            let item = engine
                .db
                .get::<LibraryItem>("library", id)
                .unwrap()
                .unwrap();
            (item.media.id, fs::read(item.path).unwrap())
        })
        .collect::<Vec<_>>();
    movies.sort_by_key(|(id, _)| *id);
    assert_eq!(movies, [(42, b"first".to_vec()), (43, b"second".to_vec())]);
    assert_eq!(fs::read(source.join(first)).unwrap(), b"first");
    assert_eq!(
        fs::read(source.join("Unselected.mkv")).unwrap(),
        b"unselected"
    );
}

#[tokio::test]
async fn automatic_organization_resolves_distinct_movie_titles_from_the_same_year() {
    for ambiguous in [false, true] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join("Films");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("A.Film.2026.mkv"), b"first").unwrap();
        fs::write(source.join("Second.Film.2026.mkv"), b"second").unwrap();
        let engine = setup(root.path(), &server, &source, "movie").await;
        let mut results = vec![json!({
            "id":43, "title":"Second Film", "original_title":"Second Film",
            "release_date":"2026-06-12"
        })];
        if ambiguous {
            results.push(json!({
                "id":44, "title":"Second Film", "original_title":"Second Film",
                "release_date":"2026-08-12"
            }));
        }
        Mock::given(method("GET"))
            .and(path("/search/movie"))
            .and(query_param("query", "Second Film"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "page":1,"total_pages":1,"total_results":results.len(),"results":results,
            })))
            .expect(1)
            .mount(&server)
            .await;
        enable(&engine, false);
        engine.schedule_postprocessing().unwrap();
        let record = wait(&engine).await;
        let task = engine.download_history().unwrap().tasks.remove(0);
        if ambiguous {
            assert_eq!(record.state, PostprocessState::Review, "{record:?}");
            assert_eq!(record.error_code.as_deref(), Some("postprocess_identity"));
            assert!(task.library_item_ids.is_empty());
            assert!(!root.path().join("library").exists());
        } else {
            assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
            let mut movies = task
                .library_item_ids
                .iter()
                .map(|id| {
                    let item = engine
                        .db
                        .get::<LibraryItem>("library", id)
                        .unwrap()
                        .unwrap();
                    (item.media.id, fs::read(item.path).unwrap())
                })
                .collect::<Vec<_>>();
            movies.sort_by_key(|(id, _)| *id);
            assert_eq!(movies, [(42, b"first".to_vec()), (43, b"second".to_vec())]);
        }
        assert_eq!(
            fs::read(source.join("Second.Film.2026.mkv")).unwrap(),
            b"second"
        );
    }
}

#[tokio::test]
async fn subscription_episode_scope_applies_to_episode_filenames() {
    for (filename, expected_error) in [
        ("A.Show.EP01.mkv", None),
        ("A.Show.EP02.mkv", Some("postprocess_scope")),
        ("A.Show.S001EP01.mkv", None),
        ("A.Show.S001EP01-EP02.mkv", Some("postprocess_scope")),
        ("A.Show.S02E01.mkv", Some("postprocess_scope")),
        ("Another.Show.EP01.mkv", Some("postprocess_episodes")),
    ] {
        check_subscription_episode_scope(filename, expected_error).await;
    }
}

async fn check_subscription_episode_scope(filename: &str, expected_error: Option<&str>) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join(filename);
    fs::write(&source, b"source").unwrap();
    let engine = setup(root.path(), &server, &source, "tv").await;
    let task = engine.download_history().unwrap().tasks.remove(0);
    let acquisition = SubscriptionAcquisition {
        episode_group: None,
        id: "scope".into(),
        subscription_id: "tv:42:1".into(),
        media_id: 42,
        media_kind: "tv".into(),
        release_id: task.release_id.clone(),
        release_title: task.release_title.clone(),
        scope: AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![1],
        },
        recognition: ReleaseRecognition::default(),
        state: AcquisitionState::Submitted,
        error_code: None,
        created_at: task.created_at.clone(),
        download_task_id: Some(task.id),
    };
    engine
        .db
        .put("subscription_acquisitions", "scope", &acquisition)
        .unwrap();
    let path = "library/TV/A Show (2026) [tmdb-42]/Season 01/A Show (2026) - S01E01.mkv";
    if expected_error.is_none() {
        let preview = engine
            .preview_organization(HASH, media("tv"))
            .await
            .unwrap();
        assert_eq!(preview.entries.len(), 1);
        assert_eq!(
            Path::new(&preview.entries[0].destination),
            root.path().join(path)
        );
    }
    enable(&engine, false);
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.error_code.as_deref(), expected_error, "{filename}");
    if expected_error.is_some() {
        assert_eq!(record.state, PostprocessState::Review, "{filename}");
        assert!(!root.path().join("library").exists());
    } else {
        assert_eq!(record.state, PostprocessState::Completed, "{filename}");
        assert_eq!(fs::read(root.path().join(path)).unwrap(), b"source");
        let item = engine
            .db
            .get::<LibraryItem>("library", &record.scrapes[0].item_id)
            .unwrap()
            .unwrap();
        assert_eq!(item.recognition.unwrap().season, Some(1));
    }
    assert_eq!(fs::read(source).unwrap(), b"source");
}

#[tokio::test]
async fn parent_cancellation_and_disabling_stop_metadata_requests_without_replaying_organization() {
    for disable in [false, true] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let source = root.path().join("A.Film.mkv");
        fs::write(&source, b"source").unwrap();
        let engine = setup(root.path(), &server, &source, "movie").await;
        enable(&engine, true);
        Mock::given(method("GET"))
            .and(path("/movie/42"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"id":42,"title":"A Film"}))
                    .set_delay(Duration::from_secs(3)),
            )
            .with_priority(1)
            .up_to_n_times(1)
            .mount(&server)
            .await;
        metadata(&server, "movie").await;
        engine.schedule_postprocessing().unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if engine
                    .db
                    .list::<Job>("jobs")
                    .unwrap()
                    .iter()
                    .any(|job| job.kind == "scrape_preview" && job.state == "running")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        if disable {
            let mut settings = engine.settings().unwrap();
            settings.postprocessing.enabled = false;
            engine.save_settings(settings).unwrap();
        } else {
            let parent = engine.postprocess_tasks().unwrap().remove(0);
            engine
                .cancel_job(parent.job_id.as_deref().unwrap())
                .unwrap();
        }
        let record = wait(&engine).await;
        assert_eq!(record.error_code.as_deref(), Some("cancelled"));
        assert_eq!(record.phase, PostprocessPhase::Metadata);
        assert_eq!(engine.dashboard().unwrap().library_items, 1);
        assert!(engine
            .db
            .list::<ScrapeResult>("scrape_history")
            .unwrap()
            .is_empty());
        enable(&engine, true);
        ready_retry(&engine, &record.id, false).await;
        engine.schedule_postprocessing().unwrap();
        assert_eq!(wait(&engine).await.state, PostprocessState::Completed);
        assert_eq!(engine.dashboard().unwrap().library_items, 1);
        assert!(source.exists());
    }
}

#[tokio::test]
async fn interrupted_records_require_review_and_completed_organization_is_not_repeated() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.mkv");
    fs::write(&source, b"source").unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    enable(&engine, false);
    engine.schedule_postprocessing().unwrap();
    let mut record = wait(&engine).await;
    assert_eq!(record.state, PostprocessState::Completed);
    record.state = PostprocessState::Running;
    record.phase = PostprocessPhase::Organization;
    engine.db.put("postprocess", &record.id, &record).unwrap();
    drop(engine);
    let engine = Engine::with_vault(&root.path().join("data"), Arc::new(TestVault)).unwrap();
    let recovered = engine.postprocess_tasks().unwrap().remove(0);
    assert_eq!(recovered.state, PostprocessState::Review);
    assert_eq!(
        recovered.error_code.as_deref(),
        Some("postprocess_interrupted")
    );
    engine.schedule_postprocessing().unwrap();
    assert_eq!(
        engine.postprocess_tasks().unwrap()[0].state,
        PostprocessState::Review
    );
    ready_retry(&engine, &record.id, false).await;
    engine.schedule_postprocessing().unwrap();
    assert_eq!(wait(&engine).await.state, PostprocessState::Completed);
    assert_eq!(engine.dashboard().unwrap().library_items, 1);
}

#[tokio::test]
async fn failed_metadata_can_resume_when_downloader_is_unconfigured_and_skip_preserves_sources() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.mkv");
    fs::write(&source, b"source").unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    enable(&engine, true);
    Mock::given(method("GET"))
        .and(path("/movie/42"))
        .respond_with(ResponseTemplate::new(401))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    metadata(&server, "movie").await;
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.error_code.as_deref(), Some("authentication"));
    assert_eq!(record.phase, PostprocessPhase::Metadata);
    let mut settings = engine.settings().unwrap();
    settings.qbittorrent_url.clear();
    engine.save_settings(settings).unwrap();
    ready_retry(&engine, &record.id, false).await;
    engine.schedule_postprocessing().unwrap();
    assert_eq!(wait(&engine).await.state, PostprocessState::Completed);
    assert!(source.exists());
    let mut record = engine.postprocess_tasks().unwrap().remove(0);
    record.state = PostprocessState::Review;
    engine.db.put("postprocess", &record.id, &record).unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    engine.skip_postprocess(&record.id).unwrap();
    engine.schedule_postprocessing().unwrap();
    assert_eq!(
        engine.postprocess_tasks().unwrap()[0].state,
        PostprocessState::Skipped
    );
    assert!(source.exists());
}

#[tokio::test]
async fn shared_or_wrong_series_directories_require_review_before_show_sidecars() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Show.S01E02E04.mkv");
    fs::write(&source, b"source").unwrap();
    let engine = setup(root.path(), &server, &source, "tv").await;
    enable(&engine, true);
    metadata(&server, "tv").await;
    let mut settings = engine.settings().unwrap();
    settings.postprocessing.tv_series_directory = "TV".into();
    engine.save_settings(settings).unwrap();
    let other = LibraryItem {
        location: None,
        classification: None,
        id: "other".into(),
        media: Media {
            provider: Default::default(),
            imdb_id: None,
            facts: Default::default(),
            id: 43,
            ..media("tv")
        },
        path: root
            .path()
            .join("library/TV/Other.mkv")
            .to_string_lossy()
            .into(),
        added_at: "2026-10-21T00:00:00Z".into(),
        availability: LibraryAvailability::Present,
        checked_at: None,
        recognition: None,
    };
    engine.db.put("library", "other", &other).unwrap();
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.error_code.as_deref(), Some("scrape_layout"));
    assert!(!root.path().join("library/TV/tvshow.nfo").exists());
    let mut settings = engine.settings().unwrap();
    settings.postprocessing.tv_series_directory = PostprocessPolicy::default().tv_series_directory;
    engine.save_settings(settings).unwrap();
    ready_retry(&engine, &record.id, true).await;
    engine.schedule_postprocessing().unwrap();
    assert_eq!(wait(&engine).await.state, PostprocessState::Completed);
    assert!(source.exists());
}

#[tokio::test]
async fn unjournaled_matching_files_are_not_assumed_to_be_completed_work() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("A.Film.mkv");
    fs::write(&source, b"same-content").unwrap();
    let engine = setup(root.path(), &server, &source, "movie").await;
    enable(&engine, false);
    let destination = root
        .path()
        .join("library/Movies/A Film (2026) [tmdb-42]/A Film (2026).mkv");
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    fs::write(&destination, b"same-content").unwrap();
    engine.schedule_postprocessing().unwrap();
    let record = wait(&engine).await;
    assert_eq!(record.error_code.as_deref(), Some("collision"));
    // Simulate a crash after file publication and before its journal: the saved preview had no
    // collision, but an identical destination now exists with no committed operation record.
    let plan_id = record.organization_plan_id.as_deref().unwrap();
    let mut saved: serde_json::Value = engine.db.get("plans", plan_id).unwrap().unwrap();
    saved["plan"]["entries"][0]["collision"] = json!(false);
    engine.db.put("plans", plan_id, &saved).unwrap();
    ready_retry(&engine, &record.id, false).await;
    engine.schedule_postprocessing().unwrap();
    let retried = wait(&engine).await;
    assert_eq!(retried.error_code.as_deref(), Some("collision"));
    assert_eq!(engine.dashboard().unwrap().library_items, 0);
    assert_eq!(fs::read(&destination).unwrap(), b"same-content");
    assert!(source.exists());
    // An independently recorded partial result must also block replacing its organization plan.
    engine
        .db
        .update::<DownloadTask>("download_tasks", &record.id, |task| {
            task.library_item_ids.push("partial-file".into())
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(
        engine.retry_postprocess(&record.id, true).unwrap_err().code,
        "postprocess_partial"
    );
}
