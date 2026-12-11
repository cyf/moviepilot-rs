use moviepilot_core::{models::*, vault::Vault, Engine, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, fs, path::Path, sync::Arc, time::Duration};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const HASH: &str = "1111111111111111111111111111111111111111";

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("isolated-download-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Tests must not write real credentials")
    }
}

fn media(group: Option<&str>) -> Media {
    serde_json::from_value(json!({
        "episode_group":group,"id":42,"kind":"tv","title":"Grouped Show",
        "original_title":"Original Show","year":"2026","overview":"",
        "poster":null,"backdrop":null,"rating":0
    }))
    .unwrap()
}

async fn setup(root: &Path, server: &MockServer) -> Arc<Engine> {
    setup_release(root, server, "Grouped.Show.S03E01.1080p.WEB-DL").await
}

async fn setup_release(root: &Path, server: &MockServer, title: &str) -> Arc<Engine> {
    let engine = Engine::with_vault(root, Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.library_path = root.join("Library").to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "guid":"grouped-release","title":title,
            "indexer":"Fixture","downloadUrl":format!("magnet:?xt=urn:btih:{HASH}"),
            "protocol":"torrent","seeders":10,"size":1024
        }])))
        .mount(server)
        .await;
    engine
}

async fn mount_group(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/tv/42/episode_groups"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"results":[{"id":"collection","name":"Collection",
            "description":"Alternate cut","type":3,"group_count":1,"episode_count":1}]
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tv/episode_group/collection"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":"collection","name":"Collection","description":"Alternate cut",
            "type":3,"group_count":1,"episode_count":1,"show_id":42,
            "groups":[{"id":"collection-season","name":"Collected stories","order":3,
            "episodes":[{"id":205,"season_number":2,"episode_number":5,
            "name":"Originally season two","air_date":"2025-06-07"}]}]
        })))
        .mount(server)
        .await;
}

async fn release(engine: &Engine) -> String {
    engine.search("Grouped Show").await.unwrap().remove(0).guid
}

fn task(engine: &Engine) -> DownloadTask {
    let mut tasks = engine.download_history().unwrap().tasks;
    assert_eq!(tasks.len(), 1);
    tasks.remove(0)
}

fn subscription(id: &str, group: Option<&str>) -> Subscription {
    serde_json::from_value(json!({
        "id":id,"media":media(group),"query":"Grouped Show","min_seeders":0,
        "required":"","excluded":"","enabled":false,"last_run":null,
        "season":3,"start_episode":1,"end_episode":1
    }))
    .unwrap()
}

fn acquisition(id: &str, sub: &Subscription, release_id: &str) -> SubscriptionAcquisition {
    serde_json::from_value(json!({
        "id":id,"subscription_id":sub.id,"media_id":42,"media_kind":"tv",
        "episode_group":sub.media.episode_group,"release_id":release_id,
        "release_title":"Grouped.Show.S03E01.1080p.WEB-DL",
        "scope":{"kind":"episodes","season":3,"episodes":[1]},
        "recognition":{"title":"Grouped Show","year":null,"season":3,"episodes":[1],
        "resolution":1080,"source":"webdl","proper":false},
        "state":"submitted","error_code":null,"created_at":"2026-10-29T00:00:00Z"
    }))
    .unwrap()
}

#[tokio::test]
async fn classification_enrichment_keeps_selected_order_pinned_before_post_and_after_restart() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server).await;
    mount_group(&server).await;
    Mock::given(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"name":"Enriched provider title","first_air_date":"2026-01-01",
            "genres":[{"id":18,"name":"Drama"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let mut policy: ClassificationPolicy = serde_json::from_value(json!({
        "version":1,"revision":"","enabled":true,"category_folders":false,
        "fetch_missing_metadata":true,
        "categories":[{"id":"series","name":"Series","media_kind":"tv",
        "path":["Series"],"enabled":true,"labels":[]}],
        "rules":[{"id":"drama","name":"Drama","kind":"label","enabled":true,
        "media_kinds":["tv"],"when":{"kind":"compare","field":"media.genre_keys",
        "operator":"contains_any","value":["drama"]},"category_id":null,"labels":["drama"]}],
        "fallbacks":{"tv":"series"},"aliases":{}
    }))
    .unwrap();
    policy.revision = engine
        .classification_library()
        .unwrap()
        .state
        .policy
        .revision;
    engine.save_classification_policy(policy).unwrap();
    let weak = Arc::downgrade(&engine);
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(move |request: &wiremock::Request| {
            let engine = weak.upgrade().unwrap();
            let task = task(&engine);
            assert_eq!(task.state, DownloadTaskState::Submitting);
            let media = task.media.as_ref().unwrap();
            assert_eq!(media.episode_group.as_deref(), Some("collection"));
            assert_eq!(media.title, "Grouped Show");
            assert!(media
                .facts
                .genre_keys
                .as_ref()
                .unwrap()
                .contains(&"drama".into()));
            let revision = media.episode_order_revision.as_ref().unwrap();
            let snapshot = engine
                .db
                .get::<Value>("episode_orders", revision)
                .unwrap()
                .unwrap();
            assert_eq!(
                snapshot["details"]["seasons"][0]["episodes"][0]["source_season"],
                2
            );
            assert_eq!(
                snapshot["details"]["seasons"][0]["episodes"][0]["episode"]["season"],
                3
            );
            let fields: HashMap<_, _> = url::form_urlencoded::parse(&request.body)
                .into_owned()
                .collect();
            assert_eq!(fields.get("tags"), task.reference.as_ref());
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .expect(1)
        .mount(&server)
        .await;
    let release = release(&engine).await;
    engine
        .submit(&release, Some(media(Some("collection"))))
        .await
        .unwrap();
    let accepted = task(&engine);
    let accepted_media = accepted.media.as_ref().unwrap().clone();
    assert_eq!(accepted.state, DownloadTaskState::Awaiting);
    assert!(accepted.release_title.contains("S03E01"));
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let restored = task(&engine);
    assert_eq!(
        restored.media.as_ref().unwrap().episode_group.as_deref(),
        Some("collection")
    );
    assert_eq!(
        restored.media.as_ref().unwrap().episode_order_revision,
        accepted_media.episode_order_revision
    );
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "hash":HASH,"name":"Grouped.Show.S03E01.mkv","state":"uploading",
            "progress":1.0,"category":"moviepilot","tags":accepted.reference,
            "content_path":"/downloads/Grouped.Show.S03E01.mkv"
        }])))
        .mount(&server)
        .await;
    engine.reconcile_downloads().await.unwrap();
    let completed = task(&engine);
    assert_eq!(completed.state, DownloadTaskState::Completed);
    assert_eq!(
        completed.media.unwrap().episode_order_revision,
        accepted_media.episode_order_revision
    );
    assert!(completed.release_title.contains("S03E01"));
}

#[tokio::test]
async fn duplicate_torrent_cannot_be_relabelled_from_grouped_to_aired() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server).await;
    mount_group(&server).await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    let release = release(&engine).await;
    engine
        .submit(&release, Some(media(Some("collection"))))
        .await
        .unwrap();
    let accepted = task(&engine);
    assert_eq!(
        engine
            .submit(&release, Some(media(None)))
            .await
            .unwrap_err()
            .code,
        "duplicate"
    );
    let unchanged = task(&engine);
    assert_eq!(unchanged.id, accepted.id);
    assert_eq!(
        unchanged.media.unwrap().episode_group.as_deref(),
        Some("collection")
    );
}

#[tokio::test]
async fn foreign_group_is_rejected_before_any_downloader_write() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server).await;
    mount_group(&server).await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let release = release(&engine).await;
    assert_eq!(
        engine
            .submit(&release, Some(media(Some("foreign"))))
            .await
            .unwrap_err()
            .code,
        "episode_group_foreign"
    );
    assert!(engine.download_history().unwrap().tasks.is_empty());
    assert!(!engine.db.has_claim(&format!("download:{release}")).unwrap());
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| request.url.path() != "/api/v2/auth/login"));
}

#[tokio::test]
async fn missing_or_outside_grouped_coordinates_are_rejected_before_any_downloader_write() {
    for title in [
        "Grouped.Show.1080p.WEB-DL",
        "Grouped.Show.S02E05.1080p.WEB-DL",
        "Grouped.Show.S03E02.1080p.WEB-DL",
        "Grouped.Show.S02.1080p.WEB-DL",
    ] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = setup_release(root.path(), &server, title).await;
        mount_group(&server).await;
        Mock::given(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let release = release(&engine).await;
        assert_eq!(
            engine
                .submit(&release, Some(media(Some("collection"))))
                .await
                .unwrap_err()
                .code,
            "episode_group_scope",
            "{title}"
        );
        assert!(engine.download_history().unwrap().tasks.is_empty());
        assert!(!engine.db.has_claim(&format!("download:{release}")).unwrap());
        assert!(server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .all(|request| request.url.path() != "/api/v2/auth/login"));
    }
}

#[tokio::test]
async fn an_explicit_existing_grouped_season_pack_keeps_its_coordinates() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let title = "Grouped.Show.S03.1080p.WEB-DL";
    let engine = setup_release(root.path(), &server, title).await;
    mount_group(&server).await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    let release = release(&engine).await;
    engine
        .submit(&release, Some(media(Some("collection"))))
        .await
        .unwrap();
    let accepted = task(&engine);
    assert_eq!(accepted.release_title, title);
    let selected = accepted.media.unwrap();
    assert_eq!(selected.episode_group.as_deref(), Some("collection"));
    assert!(selected.episode_order_revision.is_some());
}

#[tokio::test]
async fn workflow_cancelled_during_group_lookup_cannot_journal_or_submit_a_download() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server).await;
    mount_group(&server).await;
    Mock::given(path("/tv/episode_group/collection"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({
                    "id":"collection","name":"Collection","description":"Alternate cut",
                    "type":3,"group_count":1,"episode_count":1,"show_id":42,
                    "groups":[{"id":"collection-season","name":"Collected stories","order":3,
                    "episodes":[{"id":205,"season_number":2,"episode_number":5,
                    "name":"Originally season two","air_date":"2025-06-07"}]}]
                }))
                .set_delay(Duration::from_secs(5)),
        )
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let search = WorkflowNode {
        id: "search".into(),
        name: "Search".into(),
        action: WorkflowAction::SearchResources {
            request: WorkflowResourceSearch {
                medias: vec![media(Some("collection"))],
                match_media: false,
                ..Default::default()
            },
        },
        join: WorkflowJoin::All,
        fail_policy: None,
        timing: None,
        max_attempts: 1,
        retry_delay_seconds: 0,
        concurrency_key: None,
        when: String::new(),
        inputs: Default::default(),
    };
    let download = WorkflowNode {
        id: "download".into(),
        name: "Download".into(),
        action: WorkflowAction::DownloadResources {
            resources: vec![],
            policy: Default::default(),
        },
        inputs: [("resources".into(), "outputs.search.resources".into())]
            .into_iter()
            .collect(),
        ..search.clone()
    };
    engine
        .save_workflow(Workflow {
            id: "group-download".into(),
            name: "Grouped download".into(),
            nodes: vec![search, download],
            edges: vec![WorkflowEdge {
                source: "search".into(),
                target: "download".into(),
                condition: WorkflowCondition::Success,
            }],
            ..Default::default()
        })
        .unwrap();
    let run = engine.start_workflow("group-download").unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .any(|request| request.url.path() == "/tv/episode_group/collection")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    engine.cancel_job(&run.id).unwrap();
    let stopped = tokio::time::timeout(Duration::from_secs(1), async {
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
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(stopped.nodes[1].error_code.as_deref(), Some("cancelled"));
    assert!(engine.download_history().unwrap().tasks.is_empty());
    assert!(engine
        .db
        .list::<Value>("workflow_download_attempts")
        .unwrap()
        .is_empty());
    assert!(engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .iter()
        .all(|job| job.kind != "download"));
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| !request.url.path().starts_with("/api/v2/")));
}

#[tokio::test]
async fn a_stale_organization_preview_cannot_reidentify_a_download_under_another_order() {
    for first_group in [None, Some("collection")] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = setup(root.path(), &server).await;
        mount_group(&server).await;
        let downloads = root.path().join("Downloads");
        Mock::given(path("/tv/42"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":42,"name":"Grouped Show","first_air_date":"2024-01-01"
            })))
            .mount(&server)
            .await;
        Mock::given(path("/tv/42/season/3"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":303,"season_number":3,"air_date":"2026-04-05",
                "episodes":[{"id":301,"season_number":3,"episode_number":1,"name":"Aired episode"}]
            })))
            .mount(&server)
            .await;
        fs::create_dir_all(&downloads).unwrap();
        let source = downloads.join("Grouped.Show.S03E01.mkv");
        fs::write(&source, b"preserved download bytes").unwrap();
        let mut settings = engine.settings().unwrap();
        settings.path_mappings = vec![PathMapping {
            remote: "/downloads".into(),
            local: downloads.to_string_lossy().into_owned(),
        }];
        settings.naming.tv = "TV/{{title}} [{{episode_group}}]/Season {{season}} ({{season_year}})/{{title}} - {{season_episode}}{{fileExt}}".into();
        engine.save_settings(settings).unwrap();
        Mock::given(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .expect(1)
            .mount(&server)
            .await;
        let release = release(&engine).await;
        engine.submit(&release, None).await.unwrap();
        let accepted = task(&engine);
        Mock::given(path("/api/v2/torrents/info"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                "hash":HASH,"name":"Grouped.Show.S03E01.mkv","state":"uploading",
                "progress":1.0,"category":"moviepilot","tags":accepted.reference,
                "content_path":"/downloads/Grouped.Show.S03E01.mkv"
            }])))
            .mount(&server)
            .await;
        engine.reconcile_downloads().await.unwrap();
        assert!(task(&engine).media.is_none());
        let other_group = if first_group.is_some() {
            None
        } else {
            Some("collection")
        };
        let first = engine
            .preview_organization(HASH, media(first_group))
            .await
            .unwrap();
        let other = engine
            .preview_organization(HASH, media(other_group))
            .await
            .unwrap();
        assert_eq!(first.entries.len(), 1);
        assert_eq!(other.entries.len(), 1);
        assert_ne!(first.entries[0].destination, other.entries[0].destination);
        let (grouped, aired) = if first_group.is_some() {
            (&first, &other)
        } else {
            (&other, &first)
        };
        assert!(Path::new(&grouped.entries[0].destination)
            .ends_with("Grouped Show [collection]/Season 03 (2025)/Grouped Show - S03E01.mkv"));
        assert!(Path::new(&aired.entries[0].destination)
            .ends_with("Grouped Show [aired]/Season 03 (2026)/Grouped Show - S03E01.mkv"));
        assert!(task(&engine).media.is_none());
        engine.execute_organization(&first.id).await.unwrap();
        assert_eq!(
            task(&engine).media.unwrap().episode_group.as_deref(),
            first_group
        );
        assert!(Path::new(&first.entries[0].destination).is_file());
        assert_eq!(
            engine
                .execute_organization(&other.id)
                .await
                .unwrap_err()
                .code,
            "episode_group_changed"
        );
        assert!(!Path::new(&other.entries[0].destination).exists());
        assert_eq!(fs::read(&source).unwrap(), b"preserved download bytes");
        assert_eq!(engine.db.list::<LibraryItem>("library").unwrap().len(), 1);
    }
}

#[tokio::test]
async fn imported_acquisitions_match_subscription_order_and_never_borrow_an_aired_identity() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server).await;
    let grouped = subscription("tv:42:3:g:collection", Some("collection"));
    let aired = subscription("tv:42:3", None);
    let orphan = subscription("removed-grouped-subscription", Some("other"));
    for sub in [&grouped, &aired] {
        engine.db.put("subscriptions", &sub.id, sub).unwrap();
    }
    for (id, sub, release) in [
        ("grouped", &grouped, "grouped-release"),
        ("aired", &aired, "aired-release"),
        ("orphan", &orphan, "orphan-release"),
    ] {
        engine
            .db
            .put(
                "subscription_acquisitions",
                id,
                &acquisition(id, sub, release),
            )
            .unwrap();
    }
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let tasks = engine.download_history().unwrap().tasks;
    assert_eq!(tasks.len(), 2);
    assert_eq!(
        tasks
            .iter()
            .find(|task| task.release_id == "grouped-release")
            .unwrap()
            .media
            .as_ref()
            .unwrap()
            .episode_group
            .as_deref(),
        Some("collection")
    );
    assert!(tasks
        .iter()
        .find(|task| task.release_id == "aired-release")
        .unwrap()
        .media
        .as_ref()
        .unwrap()
        .episode_group
        .is_none());
    let acquisitions = engine.acquisitions().unwrap();
    let orphan = acquisitions
        .iter()
        .find(|record| record.id == "orphan")
        .unwrap();
    assert_eq!(orphan.episode_group.as_deref(), Some("other"));
    assert_eq!(orphan.state, AcquisitionState::Uncertain);
    assert_eq!(orphan.error_code.as_deref(), Some("download_order_missing"));
    assert!(orphan.download_task_id.is_none());
}

#[tokio::test]
async fn import_cannot_link_aired_coverage_to_an_existing_grouped_torrent() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server).await;
    mount_group(&server).await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    let release = release(&engine).await;
    engine
        .submit(&release, Some(media(Some("collection"))))
        .await
        .unwrap();
    let original = task(&engine);
    let aired = subscription("tv:42:3", None);
    engine.db.put("subscriptions", &aired.id, &aired).unwrap();
    engine
        .db
        .put(
            "subscription_acquisitions",
            "aired",
            &acquisition("aired", &aired, &release),
        )
        .unwrap();
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let after = task(&engine);
    assert_eq!(after.id, original.id);
    assert_eq!(
        after.media.as_ref().unwrap().episode_group.as_deref(),
        Some("collection")
    );
    let acquisition = engine.acquisitions().unwrap().remove(0);
    assert!(acquisition.download_task_id.is_none());
    assert_eq!(acquisition.state, AcquisitionState::Uncertain);
    assert_eq!(
        acquisition.error_code.as_deref(),
        Some("download_order_conflict")
    );
}
