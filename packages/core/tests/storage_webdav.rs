use base64::Engine as _;
use moviepilot_core::{
    models::{SiteConfig, SiteKind},
    storage_browser::{
        StorageConnectionConfig, StorageConnectionCredentials, StorageCreateDirectoryRequest,
        StorageDeleteRequest, StorageFileDownloadRequest, StorageImagePreviewRequest,
        StorageListRequest, StorageRemoteFileDownloadRequest, StorageRemoteListRequest,
        StorageRenameRequest, StorageRootKind, StorageTransferMode,
    },
    subtitles::LibrarySubtitleSource,
    vault::Vault,
    workflows::{StorageOrganizationMedia, StorageOrganizationRequest, StorageOrganizationSource},
    AppError, Engine, Result,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use tempfile::tempdir;
use wiremock::{
    matchers::{body_bytes, body_json, body_string_contains, header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture credential."))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}

const XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/dav/</d:href>
    <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype><d:displayname>dav</d:displayname></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
  <d:response>
    <d:href>/dav/Movies/</d:href>
    <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype><d:displayname>Movies</d:displayname></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
  <d:response>
    <d:href>/dav/movie.txt</d:href>
    <d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;movie-r1&quot;</d:getetag><d:displayname>movie.txt</d:displayname></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
</d:multistatus>"#;

#[tokio::test]
async fn monitored_folder_defers_growing_videos_across_restart() {
    use moviepilot_core::models::{
        Workflow, WorkflowAction, WorkflowJoin, WorkflowNode, WorkflowTrigger,
    };

    let server = MockServer::start().await;
    let scans = AtomicUsize::new(0);
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .respond_with(move |_: &wiremock::Request| {
            let scan = scans.fetch_add(1, Ordering::Relaxed);
            let mut entries = String::from(
                r#"<d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#,
            );
            let mut files = vec![("Existing", 120)];
            if scan > 0 {
                files.push(("Ready", 160));
                files.push(("Growing", if scan == 1 { 10 } else { 20 }));
                entries.push_str(
                    r#"<d:response><d:href>/dav/Disc/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#,
                );
            }
            for (name, size) in files {
                entries.push_str(&format!(
                    "<d:response><d:href>/dav/{name}.mkv</d:href><d:propstat><d:prop><d:getcontentlength>{size}</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
                ));
            }
            ResponseTemplate::new(207).set_body_string(format!(
                r#"<d:multistatus xmlns:d="DAV:">{entries}</d:multistatus>"#
            ))
        })
        .expect(6)
        .mount(&server)
        .await;
    for (directory, child) in [("Disc", "BDMV"), ("Disc/BDMV", "STREAM")] {
        let body = format!(
            r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/{directory}/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response><d:response><d:href>/dav/{directory}/{child}/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#,
        );
        Mock::given(method("PROPFIND"))
            .and(path(format!("/dav/{directory}/")))
            .respond_with(ResponseTemplate::new(207).set_body_string(body))
            .mount(&server)
            .await;
    }
    let disc_scans = AtomicUsize::new(0);
    Mock::given(method("PROPFIND"))
        .and(path("/dav/Disc/BDMV/STREAM/"))
        .respond_with(move |_: &wiremock::Request| {
            let scan = disc_scans.fetch_add(1, Ordering::Relaxed);
            let mut entries = String::from(
                r#"<d:response><d:href>/dav/Disc/BDMV/STREAM/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#,
            );
            for (name, size) in [("00001.m2ts", if scan == 0 { 10 } else { 20 }), ("00002.m2ts", 5)] {
                entries.push_str(&format!(
                    "<d:response><d:href>/dav/Disc/BDMV/STREAM/{name}</d:href><d:propstat><d:prop><d:getcontentlength>{size}</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
                ));
            }
            ResponseTemplate::new(207).set_body_string(format!(
                r#"<d:multistatus xmlns:d="DAV:">{entries}</d:multistatus>"#
            ))
        })
        .expect(5)
        .mount(&server)
        .await;
    let profile = tempdir().unwrap();
    moviepilot_core::vault::ProfileVault::new(profile.path())
        .initialize()
        .unwrap();
    let engine = Engine::open(profile.path()).unwrap();
    let remote = connection(&engine, &server).config;
    let workflow = engine
        .save_workflow(Workflow {
            name: "Monitor videos".into(),
            enabled: true,
            trigger: WorkflowTrigger::Interval { minutes: 1 },
            nodes: vec![WorkflowNode {
                id: "scan".into(),
                name: "Scan".into(),
                action: WorkflowAction::ScanStorageChanges {
                    request: Some(StorageListRequest {
                        root_id: format!("webdav:{}", remote.id),
                        path: String::new(),
                        show_hidden: false,
                    }),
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
    async fn scan_paths(engine: &Arc<Engine>, workflow: &Workflow) -> Vec<String> {
        let job = engine.run_workflow(&workflow.id).await.unwrap();
        let run = engine
            .workflow_runs()
            .unwrap()
            .into_iter()
            .find(|run| run.id == job.id)
            .unwrap();
        run.nodes[0].output.as_ref().unwrap().value["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["path"].as_str().unwrap().to_owned())
            .collect()
    }
    assert!(scan_paths(&engine, &workflow).await.is_empty());
    assert_eq!(scan_paths(&engine, &workflow).await, ["Ready.mkv"]);
    drop(engine);
    let engine = Engine::open(profile.path()).unwrap();
    assert_eq!(
        scan_paths(&engine, &workflow).await,
        ["Disc", "Growing.mkv"]
    );
    assert!(scan_paths(&engine, &workflow).await.is_empty());
}

#[tokio::test]
async fn monitored_folder_retries_a_failed_copy_after_an_intermediate_step_and_restart() {
    use moviepilot_core::models::{
        Workflow, WorkflowAction, WorkflowCondition, WorkflowEdge, WorkflowJoin, WorkflowNode,
    };

    let server = MockServer::start().await;
    let listed = Arc::new(AtomicBool::new(false));
    let listed_for_request = listed.clone();
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .respond_with(move |_: &wiremock::Request| {
            let file = if listed_for_request.load(Ordering::Relaxed) {
                r#"<d:response><d:href>/dav/Example.Film.2022.mkv</d:href><d:propstat><d:prop><d:getcontentlength>5</d:getcontentlength><d:getetag>&quot;video&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#
            } else {
                ""
            };
            ResponseTemplate::new(207).set_body_string(format!(
                r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>{file}</d:multistatus>"#
            ))
        })
        .mount(&server)
        .await;
    let recovered = Arc::new(AtomicBool::new(false));
    let recovered_for_request = recovered.clone();
    Mock::given(method("GET"))
        .and(path("/dav/Example.Film.2022.mkv"))
        .respond_with(move |_: &wiremock::Request| {
            if recovered_for_request.load(Ordering::Relaxed) {
                ResponseTemplate::new(200)
                    .insert_header("etag", "\"video\"")
                    .set_body_bytes(b"video")
            } else {
                ResponseTemplate::new(503)
            }
        })
        .mount(&server)
        .await;
    Mock::given(path("/search/movie"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page":1, "total_pages":1, "total_results":1,
            "results":[{"id":42, "title":"Example Film", "release_date":"2022-01-01"}]
        })))
        .mount(&server)
        .await;

    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(profile.path(), vault.clone()).unwrap();
    let remote = connection(&engine, &server).config;
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_string_lossy().into_owned();
    settings.tmdb_url = server.uri();
    settings.naming.movie = "Movies/{{title}}{{fileExt}}".into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "fixture").unwrap();

    let node = |id: &str, action| WorkflowNode {
        id: id.into(),
        name: id.into(),
        action,
        join: WorkflowJoin::All,
        fail_policy: None,
        timing: None,
        max_attempts: 1,
        retry_delay_seconds: 0,
        concurrency_key: None,
        when: String::new(),
        inputs: Default::default(),
    };
    let scan = node(
        "scan",
        WorkflowAction::ScanStorageChanges {
            request: Some(StorageListRequest {
                root_id: format!("webdav:{}", remote.id),
                path: String::new(),
                show_hidden: false,
            }),
        },
    );
    let note = node(
        "note",
        WorkflowAction::Note {
            text: "Organize new files".into(),
        },
    );
    let mut organize = node(
        "organize",
        WorkflowAction::OrganizeStorage {
            files: vec![],
            target: Some(StorageListRequest {
                root_id: "library".into(),
                path: String::new(),
                show_hidden: false,
            }),
        },
    );
    organize
        .inputs
        .insert("files".into(), "outputs['scan'].files".into());
    let workflow = engine
        .save_workflow(Workflow {
            name: "Organize new downloads".into(),
            nodes: vec![scan, note, organize],
            edges: [("scan", "note"), ("note", "organize")]
                .into_iter()
                .map(|(source, target)| WorkflowEdge {
                    source: source.into(),
                    target: target.into(),
                    condition: WorkflowCondition::Success,
                })
                .collect(),
            ..Default::default()
        })
        .unwrap();

    let run = async |engine: &Arc<Engine>| {
        let job = engine.run_workflow(&workflow.id).await.unwrap();
        let run = engine
            .workflow_runs()
            .unwrap()
            .into_iter()
            .find(|run| run.id == job.id)
            .unwrap();
        let output = |id: &str| {
            run.nodes
                .iter()
                .find(|node| node.node_id == id)
                .and_then(|node| node.output.as_ref())
                .map(|output| output.value.clone())
                .unwrap_or_else(|| panic!("missing {id} output: {run:?}"))
        };
        (output("scan"), output("organize"))
    };
    assert_eq!(run(&engine).await.0["files"], json!([]));
    listed.store(true, Ordering::Relaxed);
    let (scan, organization) = run(&engine).await;
    assert_eq!(scan["files"][0]["path"], "Example.Film.2022.mkv");
    assert_eq!(
        organization["transfers"][0]["state"], "failed",
        "{organization}"
    );
    let destination = library.path().join("Movies/Example Film.mkv");
    assert!(!destination.exists());

    drop(engine);
    recovered.store(true, Ordering::Relaxed);
    let engine = Engine::with_vault(profile.path(), vault).unwrap();
    let (scan, organization) = run(&engine).await;
    assert_eq!(scan["files"][0]["path"], "Example.Film.2022.mkv");
    assert_eq!(organization["all_completed"], true, "{organization}");
    assert_eq!(std::fs::read(destination).unwrap(), b"video");
    assert_eq!(run(&engine).await.0["files"], json!([]));
}

#[tokio::test]
async fn organization_registers_the_reviewed_movie_in_remote_storage() {
    let server = MockServer::start().await;
    let present = Arc::new(AtomicBool::new(false));
    let published = present.clone();
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .respond_with(move |_: &wiremock::Request| {
            let mut entries = String::from(r#"<d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#);
            if published.load(Ordering::Relaxed) {
                entries.push_str(r#"<d:response><d:href>/dav/Reviewed%20Film.mkv</d:href><d:propstat><d:prop><d:getcontentlength>5</d:getcontentlength><d:getetag>&quot;published&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#);
            }
            ResponseTemplate::new(207).set_body_string(format!(r#"<d:multistatus xmlns:d="DAV:">{entries}</d:multistatus>"#))
        })
        .mount(&server)
        .await;
    let published = present.clone();
    Mock::given(method("PUT"))
        .and(path("/dav/Reviewed%20Film.mkv"))
        .and(header("if-none-match", "*"))
        .and(body_bytes(b"movie"))
        .respond_with(move |_: &wiremock::Request| {
            published.store(true, Ordering::Relaxed);
            ResponseTemplate::new(201)
        })
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"title":"Reviewed Film","original_title":"Reviewed Film","release_date":"2025-01-01"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let source_path = library.path().join("Unknown.mkv");
    std::fs::write(&source_path, b"movie").unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_string_lossy().into_owned();
    settings.tmdb_url = server.uri();
    settings.naming.movie = "{{ title }}{{ fileExt }}".into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "workflow-fixture").unwrap();
    let remote = connection(&engine, &server).config;
    let root_id = format!("webdav:{}", remote.id);
    let page = engine
        .storage_list(StorageListRequest {
            root_id: "library".into(),
            path: String::new(),
            show_hidden: false,
        })
        .unwrap();
    let source = page
        .entries
        .iter()
        .find(|entry| entry.path == "Unknown.mkv")
        .unwrap();
    let request = || StorageOrganizationRequest {
        source: StorageFileDownloadRequest {
            root_id: page.root.id.clone(),
            root_revision: page.root.revision.clone(),
            path: source.path.clone(),
            revision: source.revision.clone(),
        },
        directory: false,
        target: StorageListRequest {
            root_id: root_id.clone(),
            path: String::new(),
            show_hidden: false,
        },
        target_revision: remote.revision.clone(),
        media: Some(StorageOrganizationMedia {
            id: 42,
            kind: "movie".into(),
            episode_group: None,
        }),
        additional_sources: None,
        scrape: None,
        mode: None,
        minimum_size_mib: None,
        category_folders: None,
        media_type_folder: None,
        skip_previously_organized: None,
        episodes: None,
        history_ids: None,
    };
    let review = engine.review_storage_organization(request()).await.unwrap();
    assert_eq!(review.transfers.len(), 1);
    assert!(engine.remote_library_inventory(&root_id).unwrap().is_none());
    let job = engine
        .execute_storage_organization(review.id.clone(), true)
        .unwrap();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let current = engine
                .db
                .get::<moviepilot_core::models::Job>("jobs", &job.id)
                .unwrap()
                .unwrap();
            if current.state != "running" {
                break current;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(completed.state, "completed", "{completed:?}");
    assert!(source_path.is_file());
    let skip_request = || StorageOrganizationRequest {
        media: None,
        target: StorageListRequest {
            root_id: page.root.id.clone(),
            path: String::new(),
            show_hidden: false,
        },
        target_revision: page.root.revision.clone(),
        skip_previously_organized: Some(true),
        ..request()
    };
    let skipped = engine
        .review_storage_organization(skip_request())
        .await
        .unwrap();
    assert!(skipped.transfers.is_empty());
    assert_eq!(skipped.skipped_paths, ["Unknown.mkv"]);
    let transfer = &review.transfers[0];
    let child_digest = |parent: &str| {
        hex::encode(Sha256::digest(
            serde_json::to_vec(&(parent, "organize", transfer)).unwrap(),
        ))
    };
    let current_child = format!("manual-organization-{}", child_digest(&job.id));
    let historical_parent = "previous-organization";
    let historical_child = format!("storage-{}", child_digest(historical_parent));
    engine
        .db
        .write(|tx| {
            let mut child = tx
                .get::<moviepilot_core::models::Job>("jobs", &current_child)?
                .unwrap();
            child.id.clone_from(&historical_child);
            tx.put("jobs", &historical_child, &child)?;
            tx.put("storage_transfers", &historical_child, transfer)?;
            tx.delete("jobs", &current_child)?;
            tx.delete("storage_transfers", &current_child)?;
            let mut saved = tx
                .get::<serde_json::Value>("storage_organization_reviews", &review.id)?
                .unwrap();
            saved["job_id"] = json!(historical_parent);
            saved["created_at"] = json!("2020-01-01T00:00:00Z");
            tx.put("storage_organization_reviews", &review.id, &saved)
        })
        .unwrap();
    for _ in 0..2 {
        let skipped = engine
            .review_storage_organization(skip_request())
            .await
            .unwrap();
        assert!(skipped.transfers.is_empty());
        assert_eq!(skipped.skipped_paths, ["Unknown.mkv"]);
    }
    assert!(engine
        .db
        .get::<serde_json::Value>("storage_organization_reviews", &review.id)
        .unwrap()
        .is_none());
    let inventory = engine.remote_library_inventory(&root_id).unwrap().unwrap();
    assert!(inventory.scanned_at.is_empty());
    let movie = inventory.files[0].media.clone().unwrap();
    assert_eq!(movie.id, 42);
    assert_eq!(inventory.files[0].file.path, "Reviewed Film.mkv");
    let history = engine.organization_history(None, None, 1).unwrap();
    let [record] = history.items.as_slice() else {
        panic!("expected one transfer to remote storage in history");
    };
    assert_eq!(record.destination, format!("{root_id}:Reviewed Film.mkv"));
    let sources = engine
        .organization_history_sources(std::slice::from_ref(&record.id))
        .await
        .unwrap();
    assert_eq!(sources.root.id, "library");
    assert_eq!(sources.entries[0].path, "Unknown.mkv");
    let subscription = serde_json::from_value(json!({
        "id":"", "media":movie, "query":"Reviewed Film", "min_seeders":0,
        "required":"", "excluded":"", "enabled":false, "last_run":null,
    }))
    .unwrap();
    engine.save_subscription(subscription).unwrap();
    assert_eq!(
        engine.subscription_progress().await.unwrap()[0].available,
        1
    );
    let rescanned = engine.scan_remote_library(&root_id).await.unwrap();
    assert_eq!(rescanned.files[0].media.as_ref().unwrap().id, 42);
    let site = engine
        .save_site(
            SiteConfig {
                name: "Subtitles".into(),
                url: server.uri(),
                kind: SiteKind::Mtorrent,
                ..Default::default()
            },
            Some("subtitle-key"),
        )
        .unwrap();
    Mock::given(method("POST"))
        .and(path("/api/subtitle/genlink"))
        .and(header("x-api-key", "subtitle-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":0,"data":"fixture"})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/subtitle/dlV2"))
        .and(query_param("credential", "fixture"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string("1\n00:00:00,000 --> 00:00:01,000\nHello\n"),
        )
        .mount(&server)
        .await;
    let subtitle_published = AtomicBool::new(false);
    Mock::given(method("PUT"))
        .and(path("/dav/Reviewed%20Film.en.srt"))
        .and(header("if-none-match", "*"))
        .and(body_string_contains("Hello"))
        .respond_with(move |_: &wiremock::Request| {
            ResponseTemplate::new(if subtitle_published.swap(true, Ordering::Relaxed) {
                412
            } else {
                201
            })
        })
        .expect(2)
        .mount(&server)
        .await;
    let file = rescanned.files[0].file.clone();
    let subtitle = LibrarySubtitleSource::Site {
        site_id: site.config.id,
        revision: site.revision,
        file_id: 42,
        file_name: "release.srt".into(),
    };
    let save =
        || engine.save_remote_library_subtitle(file.clone(), subtitle.clone(), Some("en".into()));
    assert_eq!(save().await.unwrap(), "Reviewed Film.en.srt");
    assert_eq!(save().await.unwrap_err().code, "collision");
    let mut stale = file;
    stale.revision = "stale".into();
    assert_eq!(
        engine
            .save_remote_library_subtitle(stale, subtitle, None)
            .await
            .unwrap_err()
            .code,
        "subtitle_video_changed"
    );
    present.store(false, Ordering::Relaxed);
    assert_eq!(
        engine.subscription_progress().await.unwrap()[0].available,
        0
    );
}

#[tokio::test]
async fn organization_reviews_selected_file_and_folder_together() {
    let server = MockServer::start().await;
    for (id, title) in [(42, "First Film"), (43, "Second Film")] {
        Mock::given(method("GET"))
            .and(path(format!("/movie/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": id, "title": title, "original_title": title, "release_date": "2025-01-01"
            })))
            .expect(2)
            .mount(&server)
            .await;
    }
    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    std::fs::create_dir_all(library.path().join("Incoming/CD01")).unwrap();
    let second_folder = "Incoming/Second.Film.2025.2160p.WEB-DL";
    std::fs::create_dir_all(library.path().join(second_folder)).unwrap();
    let first = "Incoming/CD01/First [tmdb-42].mkv";
    let second = "Incoming/Second.Film.2025.2160p.WEB-DL/Second Film [tmdb-43].mkv";
    let second_audio =
        "Incoming/Second.Film.2025.2160p.WEB-DL/Second Film [tmdb-43].commentary.dts";
    let minimum = 1024 * 1024;
    let first_bytes = vec![1; minimum + 1];
    let second_bytes = vec![2; minimum + 2];
    let small = "Incoming/Second.Film.2025.2160p.WEB-DL/Small [tmdb-44].mkv";
    let small_subtitle = "Incoming/Second.Film.2025.2160p.WEB-DL/Small [tmdb-44].en.srt";
    let small_audio = "Incoming/Second.Film.2025.2160p.WEB-DL/Small [tmdb-44].thd";
    std::fs::write(library.path().join(first), &first_bytes).unwrap();
    std::fs::write(library.path().join(second), &second_bytes).unwrap();
    std::fs::write(library.path().join(second_audio), b"commentary").unwrap();
    std::fs::File::create(library.path().join(small))
        .unwrap()
        .set_len(minimum as u64)
        .unwrap();
    std::fs::write(library.path().join(small_subtitle), b"small subtitle").unwrap();
    std::fs::write(library.path().join(small_audio), b"small audio").unwrap();
    let subtitles = library.path().join("Incoming/CD01/Subs");
    let named = subtitles.join("First [tmdb-42]");
    std::fs::create_dir_all(&named).unwrap();
    std::fs::write(named.join("English.srt"), b"matched subtitle").unwrap();
    std::fs::write(subtitles.join("French.srt"), b"ambiguous subtitle").unwrap();
    std::fs::write(
        library.path().join("Incoming/CD01/Unselected.mkv"),
        b"other",
    )
    .unwrap();
    let recycle = library.path().join(second_folder).join("#recycle");
    std::fs::create_dir(&recycle).unwrap();
    let recycled = recycle.join("Recycled [tmdb-44].mkv");
    std::fs::write(&recycled, b"recycled").unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_str().unwrap().into();
    settings.tmdb_url = server.uri();
    settings.naming.movie =
        "Movies/{% if multiple_files %}Batch/{% endif %}{{ title }}{% if videoFormat %} - {{videoFormat}}{% endif %}{{ fileExt }}".into();
    engine.save_settings(settings).unwrap();
    let policy = serde_json::from_value(json!({
        "version": 1,
        "revision": "",
        "enabled": true,
        "category_folders": false,
        "fetch_missing_metadata": false,
        "categories": [{
            "id": "cinema", "name": "Cinema", "media_kind": "movie",
            "path": ["Cinema"], "enabled": true, "labels": []
        }],
        "rules": [],
        "fallbacks": { "movie": "cinema" },
        "aliases": {}
    }))
    .unwrap();
    engine.save_classification_policy(policy).unwrap();
    engine.set_secret("tmdb_token", "workflow-fixture").unwrap();
    let listing = |path: &str| StorageListRequest {
        root_id: "library".into(),
        path: path.into(),
        show_hidden: false,
    };
    let selection = |path: &str, directory| {
        let parent = path.rsplit_once('/').unwrap().0;
        let page = engine.storage_list(listing(parent)).unwrap();
        let entry = page
            .entries
            .iter()
            .find(|entry| entry.path == path)
            .unwrap();
        StorageOrganizationSource {
            source: StorageFileDownloadRequest {
                root_id: page.root.id,
                root_revision: page.root.revision,
                path: entry.path.clone(),
                revision: entry.revision.clone(),
            },
            directory,
        }
    };
    let primary = selection(first, false);
    let target_revision = primary.source.root_revision.clone();
    let review = engine
        .review_storage_organization(StorageOrganizationRequest {
            source: primary.source,
            directory: false,
            target: listing(""),
            target_revision,
            media: None,
            additional_sources: Some(vec![
                selection(second_folder, true),
                selection(second, false),
            ]),
            scrape: Some(true),
            mode: Some(StorageTransferMode::Move),
            minimum_size_mib: Some(1),
            category_folders: Some(true),
            media_type_folder: Some(false),
            skip_previously_organized: None,
            episodes: None,
            history_ids: None,
        })
        .await
        .unwrap();
    let destinations = review
        .transfers
        .iter()
        .map(|transfer| transfer.request.target.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        destinations,
        [
            "First Film.mkv",
            "First Film.en.srt",
            "Second Film - 2160p.mkv",
            "Second Film - 2160p.commentary.dts",
        ]
    );
    assert_eq!(
        review.transfers[0].request.target.directory,
        "Cinema/Batch/Disc 1"
    );
    assert_eq!(
        review.transfers[1].request.target.directory,
        "Cinema/Batch/Disc 1"
    );
    assert_eq!(review.transfers[2].request.target.directory, "Cinema/Batch");
    assert_eq!(review.skipped_paths, [small]);
    assert!(!library.path().join("Cinema").exists());
    let job = engine
        .execute_storage_organization(review.id, true)
        .unwrap();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let current = engine
                .db
                .get::<moviepilot_core::models::Job>("jobs", &job.id)
                .unwrap()
                .unwrap();
            if current.state != "running" {
                break current;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(completed.state, "completed", "{completed:?}");
    assert!(
        std::fs::read(library.path().join("Cinema/Batch/Disc 1/First Film.mkv")).unwrap()
            == first_bytes,
        "The first video changed during the move."
    );
    assert_eq!(
        std::fs::read(library.path().join("Cinema/Batch/Disc 1/First Film.en.srt")).unwrap(),
        b"matched subtitle"
    );
    assert_eq!(
        std::fs::read(subtitles.join("French.srt")).unwrap(),
        b"ambiguous subtitle"
    );
    assert!(
        std::fs::read(library.path().join("Cinema/Batch/Second Film - 2160p.mkv")).unwrap()
            == second_bytes,
        "The second video changed during the move."
    );
    assert!(!library.path().join(first).exists() && !library.path().join(second).exists());
    assert!(!library.path().join(second_audio).exists());
    assert_eq!(
        std::fs::read(
            library
                .path()
                .join("Cinema/Batch/Second Film - 2160p.commentary.dts")
        )
        .unwrap(),
        b"commentary"
    );
    assert_eq!(
        std::fs::metadata(library.path().join(small)).unwrap().len(),
        minimum as u64
    );
    assert_eq!(
        std::fs::read(library.path().join(small_subtitle)).unwrap(),
        b"small subtitle"
    );
    assert_eq!(
        std::fs::read(library.path().join(small_audio)).unwrap(),
        b"small audio"
    );
    assert_eq!(std::fs::read(recycled).unwrap(), b"recycled");
    let metadata =
        std::fs::read_to_string(library.path().join("Cinema/Batch/Second Film - 2160p.nfo"))
            .unwrap();
    assert!(
        metadata.contains("<title>Second Film</title>"),
        "{metadata}"
    );
    let items = engine
        .db
        .list::<moviepilot_core::models::LibraryItem>("library")
        .unwrap();
    assert_eq!(items.len(), 2);
    let movie = items.iter().find(|item| item.media.id == 43).unwrap();
    assert_eq!(movie.media.title, "Second Film");
    assert_eq!(movie.recognition.as_ref().unwrap().resolution, 2160);
    let history = engine
        .organization_history(Some("Second Film"), None, 1)
        .unwrap();
    assert_eq!(history.total, 1);
    assert_eq!(history.items[0].id, movie.id);
    let first_movie = items.iter().find(|item| item.media.id == 42).unwrap();
    engine.db.delete("storage_transfers", &movie.id).unwrap();
    engine
        .db
        .update::<serde_json::Value>("video_organization_history", &first_movie.id, |receipt| {
            receipt.as_object_mut().unwrap().remove("moved_to");
        })
        .unwrap();
    let reorganization = engine
        .organization_history_sources(&[movie.id.clone(), first_movie.id.clone()])
        .await
        .unwrap();
    assert_eq!(reorganization.root.id, "library");
    assert_eq!(
        reorganization
            .entries
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>(),
        [
            "Cinema/Batch/Second Film - 2160p.mkv",
            "Cinema/Batch/Disc 1/First Film.mkv"
        ]
    );
    assert!(reorganization
        .entries
        .iter()
        .all(|entry| !entry.revision.is_empty()));
    std::fs::create_dir(library.path().join("Reorganized")).unwrap();
    let source = |index: usize| StorageFileDownloadRequest {
        root_id: reorganization.root.id.clone(),
        root_revision: reorganization.root.revision.clone(),
        path: reorganization.entries[index].path.clone(),
        revision: reorganization.entries[index].revision.clone(),
    };
    let restored = engine
        .review_storage_organization(StorageOrganizationRequest {
            source: source(0),
            directory: false,
            target: listing("Reorganized"),
            target_revision: reorganization.root.revision.clone(),
            media: None,
            additional_sources: Some(vec![StorageOrganizationSource {
                source: source(1),
                directory: false,
            }]),
            scrape: None,
            mode: None,
            minimum_size_mib: None,
            category_folders: None,
            media_type_folder: None,
            skip_previously_organized: None,
            episodes: None,
            history_ids: Some(vec![movie.id.clone(), first_movie.id.clone()]),
        })
        .await
        .unwrap();
    let restored_movies: Vec<_> = restored
        .transfers
        .iter()
        .filter(|transfer| transfer.request.target.name.ends_with(".mkv"))
        .map(|transfer| transfer.request.target.name.as_str())
        .collect();
    assert!(restored_movies.contains(&"First Film.mkv"));
    assert!(restored_movies.contains(&"Second Film - 2160p.mkv"));
    let subscription = serde_json::from_value(json!({
        "id":"", "media":movie.media, "query":"Second Film", "min_seeders":0,
        "required":"", "excluded":"", "enabled":false, "last_run":null,
    }))
    .unwrap();
    engine.save_subscription(subscription).unwrap();
    assert_eq!(
        engine.subscription_progress().await.unwrap()[0].available,
        1
    );
    let remove = |ids, confirmed| {
        moviepilot_core::commands::CommandRequest::RemoveOrganizationHistory { ids, confirmed }
    };
    let ids = vec![movie.id.clone()];
    assert_eq!(
        engine
            .execute(remove(ids.clone(), false))
            .await
            .unwrap_err()
            .code,
        "confirmation_required"
    );
    assert_eq!(
        engine
            .execute(remove(vec![movie.id.clone(), "unknown".into()], true))
            .await
            .unwrap_err()
            .code,
        "not_found"
    );
    assert_eq!(engine.organization_history(None, None, 1).unwrap().total, 2);
    engine.execute(remove(ids, true)).await.unwrap();
    drop(engine);
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let remaining = engine.organization_history(None, None, 1).unwrap();
    assert_eq!(remaining.total, 1);
    assert_eq!(remaining.items[0].title, "First Film");
    assert!(
        std::fs::read(&movie.path).unwrap() == second_bytes,
        "Removing organization history changed the video."
    );
    assert_eq!(
        std::fs::read_to_string(std::path::Path::new(&movie.path).with_extension("nfo")).unwrap(),
        metadata
    );
    assert_eq!(
        engine.subscription_progress().await.unwrap()[0].available,
        1
    );
}

#[tokio::test]
async fn storage_folder_organization_leaves_unnumbered_tv_extras_at_source() {
    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let server = MockServer::start().await;
    Mock::given(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42, "name":"Reviewed Show", "first_air_date":"2025-01-01"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let incoming = library.path().join("Incoming");
    std::fs::create_dir(&incoming).unwrap();
    for name in [
        "Reviewed.Show.S01E02.mkv",
        "Reviewed.Show.S00E01.Trailer.mkv",
        "Reviewed.Show.Trailer.mkv",
    ] {
        std::fs::write(incoming.join(name), name.as_bytes()).unwrap();
    }

    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_string_lossy().into_owned();
    settings.tmdb_url = server.uri();
    settings.naming.tv = "TV/{{title}}/{{season_episode}}{{fileExt}}".into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "fixture").unwrap();
    let target = StorageListRequest {
        root_id: "library".into(),
        path: String::new(),
        show_hidden: false,
    };
    let page = engine.storage_list(target.clone()).unwrap();
    let folder = page
        .entries
        .iter()
        .find(|entry| entry.name == "Incoming")
        .unwrap();
    let review = engine
        .review_storage_organization(StorageOrganizationRequest {
            source: StorageFileDownloadRequest {
                root_id: page.root.id,
                root_revision: page.root.revision.clone(),
                path: folder.path.clone(),
                revision: folder.revision.clone(),
            },
            directory: true,
            target,
            target_revision: page.root.revision,
            media: Some(StorageOrganizationMedia {
                id: 42,
                kind: "tv".into(),
                episode_group: None,
            }),
            additional_sources: None,
            scrape: None,
            mode: None,
            minimum_size_mib: None,
            category_folders: None,
            media_type_folder: None,
            skip_previously_organized: None,
            episodes: None,
            history_ids: None,
        })
        .await
        .unwrap();
    assert_eq!(review.skipped_paths, ["Incoming/Reviewed.Show.Trailer.mkv"]);
    let mut names = review
        .transfers
        .iter()
        .map(|transfer| transfer.request.target.name.as_str())
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(names, ["S00E01.mkv", "S01E02.mkv"]);
}

#[tokio::test]
async fn organization_suggests_and_applies_an_episode_pattern() {
    let server = MockServer::start().await;
    Mock::given(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42, "name": "Reviewed Show", "original_name": "Reviewed Show",
            "first_air_date": "2025-01-01"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/tv/42/episode_groups"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id":42,"results":[{"id":"collection","name":"Collection","type":3,"group_count":1,"episode_count":2}]}),
        ))
        .mount(&server)
        .await;
    Mock::given(path("/tv/episode_group/collection"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id":"collection","name":"Collection","type":3,"group_count":1,"episode_count":2,"show_id":42,
                "groups":[{"id":"group-season","name":"Collected Season","order":2,"episodes":[
                    {"id":43,"season_number":4,"episode_number":5,"order":0,"name":"First Episode"},
                    {"id":44,"season_number":4,"episode_number":6,"order":1,"name":"Second Episode"}
                ]}]}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let incoming = library.path().join("Incoming");
    std::fs::create_dir(&incoming).unwrap();
    std::fs::write(incoming.join("Chapter 12.mkv"), b"episode").unwrap();
    std::fs::write(incoming.join("Chapter 13.mkv"), b"outside range").unwrap();
    std::fs::write(incoming.join("Bonus.mkv"), b"bonus").unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_str().unwrap().into();
    settings.tmdb_url = server.uri();
    settings.naming.tv =
        "{{title}} [{{episode_group}}]/{{season_episode}}-{{part}}{{fileExt}}".into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "workflow-fixture").unwrap();
    let target = StorageListRequest {
        root_id: "library".into(),
        path: String::new(),
        show_hidden: false,
    };
    let page = engine.storage_list(target.clone()).unwrap();
    let folder = &page.entries[0];
    let request = |pattern: &str| StorageOrganizationRequest {
        source: StorageFileDownloadRequest {
            root_id: page.root.id.clone(),
            root_revision: page.root.revision.clone(),
            path: folder.path.clone(),
            revision: folder.revision.clone(),
        },
        directory: true,
        target: target.clone(),
        target_revision: page.root.revision.clone(),
        media: Some(StorageOrganizationMedia {
            id: 42,
            kind: "tv".into(),
            episode_group: Some("collection".into()),
        }),
        additional_sources: None,
        scrape: None,
        mode: None,
        minimum_size_mib: None,
        category_folders: None,
        media_type_folder: Some(true),
        skip_previously_organized: None,
        episodes: Some(moviepilot_core::workflows::StorageEpisodeMapping {
            season: Some(2),
            pattern: Some(pattern.into()),
            offset: Some("EP-10".into()),
            range: Some("11,12".into()),
            part: Some("pt1".into()),
        }),
        history_ids: None,
    };
    assert_eq!(
        engine
            .review_storage_organization(request("Chapter.mkv"))
            .await
            .unwrap_err()
            .code,
        "episode_format"
    );
    engine
        .db
        .put(
            "episode_format_rules",
            "main",
            &json!([{
                "name": "Chapters",
                "pattern": r"^Chapter (?P<ep>[0-9]+)\.mkv$",
                "min_file_size_mb": 0
            }]),
        )
        .unwrap();
    let source = StorageOrganizationSource {
        source: request("").source,
        directory: true,
    };
    let mut stale = source.source.clone();
    stale.revision = "stale".into();
    assert_eq!(
        engine
            .recommend_storage_episode_pattern(vec![StorageOrganizationSource {
                source: stale,
                directory: true,
            }])
            .await
            .unwrap_err()
            .code,
        "storage_changed"
    );
    let pattern = engine
        .recommend_storage_episode_pattern(vec![source])
        .await
        .unwrap();
    assert_eq!(pattern, "Chapter {ep}.mkv");
    let review = engine
        .review_storage_organization(request(&pattern))
        .await
        .unwrap();
    assert_eq!(
        review.skipped_paths,
        ["Incoming/Bonus.mkv", "Incoming/Chapter 13.mkv"]
    );
    assert_eq!(review.transfers.len(), 1);
    assert_eq!(review.transfers[0].request.target.name, "S02E02-pt1.mkv");
    assert_eq!(
        review.transfers[0].request.target.directory,
        "TV/Reviewed Show [collection]"
    );
    let job = engine
        .execute_storage_organization(review.id, true)
        .unwrap();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let current = engine
                .db
                .get::<moviepilot_core::models::Job>("jobs", &job.id)
                .unwrap()
                .unwrap();
            if current.state != "running" {
                break current;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(completed.state, "completed", "{completed:?}");
    assert_eq!(
        std::fs::read(
            library
                .path()
                .join("TV/Reviewed Show [collection]/S02E02-pt1.mkv")
        )
        .unwrap(),
        b"episode"
    );
    assert_eq!(std::fs::read(incoming.join("Bonus.mkv")).unwrap(), b"bonus");

    let record = engine
        .organization_history(None, None, 1)
        .unwrap()
        .items
        .remove(0);
    let sources = engine
        .organization_history_sources(std::slice::from_ref(&record.id))
        .await
        .unwrap();
    assert_eq!(sources.root.id, "library");
    assert_eq!(sources.entries.len(), 1);
    assert_eq!(sources.entries[0].path, "Incoming/Chapter 12.mkv");
    assert!(!sources.entries[0].revision.is_empty());
    std::fs::remove_file(incoming.join("Chapter 12.mkv")).unwrap();
    assert_eq!(
        engine
            .organization_history_sources(&[record.id])
            .await
            .unwrap_err()
            .code,
        "organization_source_unavailable"
    );
}

#[tokio::test]
async fn local_storage_organization_keeps_the_episode_group_declared_in_the_show_nfo() {
    let server = MockServer::start().await;
    Mock::given(path("/tv/42/episode_groups"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id":42,"results":[{"id":"collection","name":"Collection","type":3,"group_count":1,"episode_count":2}]}),
        ))
        .mount(&server)
        .await;
    Mock::given(path("/tv/episode_group/collection"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id":"collection","name":"Collection","type":3,"group_count":1,"episode_count":2,"show_id":42,
                "groups":[{"id":"group-season","name":"Collected Season","order":1,"episodes":[
                    {"id":43,"season_number":4,"episode_number":5,"order":0,"name":"First Episode"},
                    {"id":44,"season_number":4,"episode_number":6,"order":1,"name":"Second Episode"}
                ]}]}),
        ))
        .expect(1)
        .mount(&server)
        .await;

    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let release = "Reviewed.Show.S01.1080p";
    let incoming = library.path().join(release).join("Season 01");
    std::fs::create_dir_all(&incoming).unwrap();
    std::fs::write(incoming.join("E02.mkv"), b"grouped episode").unwrap();
    std::fs::write(incoming.join("E03.mkv"), b"unmatched episode").unwrap();
    std::fs::write(
        library.path().join(release).join("tvshow.nfo"),
        "<tvshow><title>Reviewed Show</title><tmdbid>42</tmdbid><episodegroup>collection</episodegroup></tvshow>",
    )
    .unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_str().unwrap().into();
    settings.tmdb_url = server.uri();
    settings.naming.tv =
        "TV/{{title}} [{{episode_group}}]/{{season_episode}} - {{videoFormat}}{{fileExt}}".into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "workflow-fixture").unwrap();
    let target = StorageListRequest {
        root_id: "library".into(),
        path: String::new(),
        show_hidden: false,
    };
    let page = engine.storage_list(target.clone()).unwrap();
    let folder = page
        .entries
        .iter()
        .find(|entry| entry.name == release)
        .unwrap();
    let review = engine
        .review_storage_organization(StorageOrganizationRequest {
            source: StorageFileDownloadRequest {
                root_id: page.root.id,
                root_revision: page.root.revision.clone(),
                path: folder.path.clone(),
                revision: folder.revision.clone(),
            },
            directory: true,
            target,
            target_revision: page.root.revision,
            media: None,
            additional_sources: None,
            scrape: None,
            mode: None,
            minimum_size_mib: None,
            category_folders: None,
            media_type_folder: None,
            skip_previously_organized: None,
            episodes: None,
            history_ids: None,
        })
        .await
        .unwrap();
    assert_eq!(
        review.skipped_paths,
        [format!("{release}/Season 01/E03.mkv")]
    );
    assert_eq!(review.transfers.len(), 1);
    assert_eq!(
        review.transfers[0].request.target.directory,
        "TV/Reviewed Show [collection]"
    );
    let job = engine
        .execute_storage_organization(review.id, true)
        .unwrap();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let current = engine
                .db
                .get::<moviepilot_core::models::Job>("jobs", &job.id)
                .unwrap()
                .unwrap();
            if current.state != "running" {
                break current;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(completed.state, "completed", "{completed:?}");
    assert_eq!(
        std::fs::read(
            library
                .path()
                .join("TV/Reviewed Show [collection]/S01E02 - 1080p.mkv")
        )
        .unwrap(),
        b"grouped episode"
    );
    assert_eq!(
        std::fs::read(incoming.join("E02.mkv")).unwrap(),
        b"grouped episode"
    );
    let items = engine
        .db
        .list::<moviepilot_core::models::LibraryItem>("library")
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].media.episode_group.as_deref(), Some("collection"));
    assert!(items[0].media.episode_order_revision.is_some());
}

#[tokio::test]
async fn reviewed_movie_title_organizes_the_remote_video_and_its_subtitle() {
    organize_reviewed_movie_files(false, false, "Unsorted.S01E03.en.srt").await;
}

#[tokio::test]
async fn selected_subtitle_uses_sibling_video_without_transferring_it() {
    organize_reviewed_movie_files(true, false, "Unsorted.S01E03.en.srt").await;
    organize_reviewed_movie_files(true, true, "Unsorted.S01E03.en.srt").await;
}

#[tokio::test]
async fn selected_audio_track_uses_sibling_video_without_transferring_it() {
    organize_reviewed_movie_files(true, false, "Unsorted.S01E03.commentary.dts").await;
    organize_reviewed_movie_files(true, true, "Unsorted.S01E03.commentary.dts").await;
}

#[tokio::test]
async fn selected_subtitle_in_a_named_folder_uses_the_video_above_it() {
    let sidecar = "Subtitles/Unsorted.S01E03/English.srt";
    organize_reviewed_movie_files(true, false, sidecar).await;
    organize_reviewed_movie_files(true, true, sidecar).await;
}

#[tokio::test]
async fn selected_subtitle_in_a_shared_language_folder_skips_ambiguous_videos() {
    organize_reviewed_movie_files(true, true, "Subtitles/en/English.srt").await;
}

async fn organize_reviewed_movie_files(sidecar_only: bool, local: bool, sidecar: &str) {
    let server = MockServer::start().await;
    let name = "Unsorted.S01E03.mkv";
    let (folder, sidecar_name) = sidecar.rsplit_once('/').unwrap_or(("", sidecar));
    let nested = !folder.is_empty();
    let ambiguous = folder == "Subtitles/en";
    let (expected_name, sidecar_bytes) = if sidecar.ends_with(".dts") {
        ("Reviewed Film.commentary.dts", b"fixture dts\n")
    } else {
        ("Reviewed Film.default.en.srt", b"fixture srt\n")
    };
    let sidecar_path = format!("/dav/{sidecar}");
    let root_sidecar = if nested {
        "/dav/Unsorted.S01E03.en.srt"
    } else {
        &sidecar_path
    };
    let remote_path = format!("/dav/{name}");
    let xml = format!(
        r#"<d:multistatus xmlns:d="DAV:">
        <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        <d:response><d:href>{remote_path}</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;video&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        <d:response><d:href>{root_sidecar}</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;sidecar&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        <d:response><d:href>/dav/Unsorted.S01E03.Extended.mkv</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;extended&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        <d:response><d:href>/dav/Unsorted.S01E03.Extended.en.srt</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;extended-subtitle&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        </d:multistatus>"#
    );
    listing(&server, &xml).await;
    if nested && !local {
        Mock::given(method("PROPFIND"))
            .and(path(format!("/dav/{folder}/")))
            .respond_with(ResponseTemplate::new(207).set_body_string(format!(
                r#"<d:multistatus xmlns:d="DAV:">
                <d:response><d:href>/dav/{folder}/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
                <d:response><d:href>{sidecar_path}</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;sidecar&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
                </d:multistatus>"#
            )))
            .with_priority(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path(&remote_path))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"video\"")
                .set_body_bytes(b"fixture mkv\n".to_vec()),
        )
        .expect(if sidecar_only { 0 } else { 1 })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(&sidecar_path))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"sidecar\"")
                .set_body_bytes(sidecar_bytes.to_vec()),
        )
        .expect(if local { 0 } else { 1 })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"title":"Reviewed Film","original_title":"Reviewed Film","release_date":"2025-01-01"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_str().unwrap().into();
    settings.tmdb_url = server.uri();
    settings.naming.movie = "Movies/{{ title }}{{ fileExt }}".into();
    settings.subtitle_default_language = "en".into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "workflow-fixture").unwrap();
    let page = if local {
        let incoming = library.path().join("Incoming");
        let sidecar_directory = incoming.join(folder);
        std::fs::create_dir_all(&sidecar_directory).unwrap();
        std::fs::write(incoming.join(name), b"fixture mkv\n").unwrap();
        if ambiguous {
            std::fs::write(incoming.join("Unsorted.S01E04.mkv"), b"second video").unwrap();
        }
        std::fs::write(sidecar_directory.join(sidecar_name), sidecar_bytes).unwrap();
        engine
            .storage_list(StorageListRequest {
                root_id: "library".into(),
                path: if nested {
                    format!("Incoming/{folder}")
                } else {
                    "Incoming".into()
                },
                show_hidden: false,
            })
            .unwrap()
    } else {
        let connection_id = connection(&engine, &server).config.id;
        engine
            .storage_remote_list(StorageRemoteListRequest {
                connection_id,
                path: folder.into(),
            })
            .await
            .unwrap()
    };
    let file = page
        .entries
        .iter()
        .find(|entry| entry.name == if sidecar_only { sidecar_name } else { name })
        .unwrap();
    let target_revision = engine
        .storage_roots()
        .unwrap()
        .into_iter()
        .find(|root| root.id == "library")
        .unwrap()
        .revision;
    let review = engine
        .review_storage_organization(StorageOrganizationRequest {
            source: StorageFileDownloadRequest {
                root_id: page.root.id,
                root_revision: page.root.revision,
                path: file.path.clone(),
                revision: file.revision.clone(),
            },
            directory: false,
            target: StorageListRequest {
                root_id: "library".into(),
                path: String::new(),
                show_hidden: false,
            },
            target_revision,
            media: Some(StorageOrganizationMedia {
                id: 42,
                kind: "movie".into(),
                episode_group: None,
            }),
            additional_sources: None,
            scrape: None,
            mode: None,
            minimum_size_mib: None,
            category_folders: None,
            media_type_folder: None,
            skip_previously_organized: None,
            episodes: None,
            history_ids: None,
        })
        .await
        .unwrap();
    if ambiguous {
        assert!(review.transfers.is_empty());
        assert_eq!(review.skipped_paths, ["Incoming/Subtitles/en/English.srt"]);
        server.verify().await;
        return;
    }
    let (video, sidecar) = match (sidecar_only, review.transfers.as_slice()) {
        (true, [sidecar]) => (None, sidecar),
        (false, [video, sidecar]) => (Some(video), sidecar),
        _ => panic!("unexpected transfer selection: {review:?}"),
    };
    if let Some(video) = video {
        assert_eq!(video.request.target.name, "Reviewed Film.mkv");
    }
    assert!(sidecar.request.source.path.ends_with(sidecar_name));
    assert_eq!(sidecar.request.target.name, expected_name);
    assert!(review.skipped_paths.is_empty());
    let output = library.path().join("Movies").join("Reviewed Film.mkv");
    assert!(!output.exists());
    let job = engine
        .execute_storage_organization(review.id.clone(), true)
        .unwrap();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let latest = engine
                .db
                .get::<moviepilot_core::models::Job>("jobs", &job.id)
                .unwrap()
                .unwrap();
            if latest.state != "running" {
                break latest;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(completed.state, "completed", "{completed:?}");
    assert_eq!(
        std::fs::read(library.path().join("Movies").join(expected_name)).unwrap(),
        sidecar_bytes
    );
    let history = engine.organization_history(None, None, 1).unwrap();
    let Some(video) = video else {
        assert!(!output.exists());
        if local {
            assert_eq!(
                std::fs::read(library.path().join("Incoming").join(name)).unwrap(),
                b"fixture mkv\n"
            );
        }
        assert!(history.items.is_empty());
        server.verify().await;
        return;
    };
    assert_eq!(std::fs::read(output).unwrap(), b"fixture mkv\n");
    let record = &history.items[0];
    assert_eq!(
        record.source.as_deref(),
        Some(format!("{}:{name}", video.request.source.root_id).as_str())
    );
    let sources = engine
        .organization_history_sources(std::slice::from_ref(&record.id))
        .await
        .unwrap();
    assert_eq!(sources.root.id, video.request.source.root_id);
    assert_eq!(sources.entries[0].path, name);
    assert_eq!(sources.entries[0].revision, video.request.source.revision);
    engine
        .db
        .update::<serde_json::Value>("video_organization_history", &record.id, |record| {
            record.as_object_mut().unwrap().remove("storage_source");
            record["source"] = json!(name);
        })
        .unwrap();
    let older = engine
        .organization_history_sources(std::slice::from_ref(&record.id))
        .await
        .unwrap();
    assert_eq!(older.entries[0].revision, video.request.source.revision);
    assert_eq!(
        engine
            .execute_storage_organization(review.id, true)
            .unwrap()
            .id,
        job.id
    );
}

#[tokio::test]
async fn offline_remote_movie_nfo_counts_toward_imdb_linked_subscription() {
    offline_remote_nfo_coverage("movie").await;
}

#[tokio::test]
async fn offline_remote_tvdb_nfo_counts_toward_exact_episode_coverage() {
    offline_remote_nfo_coverage("tv").await;
}

async fn offline_remote_nfo_coverage(kind: &str) {
    use moviepilot_core::models::MetadataProviderKind;

    let server = MockServer::start().await;
    let profile = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(profile.path(), vault.clone()).unwrap();
    let config = connection(&engine, &server).config;
    let root = format!("webdav:{}", config.id);
    let (files, provider, id, external_ids) = if kind == "movie" {
        (
            vec![(
                "Video.nfo",
                r#"<movie><title>Example</title><uniqueid type="imdb">tt1234567</uniqueid></movie>"#,
            )],
            MetadataProviderKind::Imdb,
            1_234_567,
            json!({"imdb_id":"tt1234567"}),
        )
    } else {
        (
            vec![
                (
                    "Video.nfo",
                    "<episodedetails><season>1</season><episode>2</episode></episodedetails>",
                ),
                (
                    "tvshow.nfo",
                    "<tvshow><title>Example</title><tvdbid>1234</tvdbid></tvshow>",
                ),
            ],
            MetadataProviderKind::Tvdb,
            1234,
            json!({"tvdb_id":1234}),
        )
    };
    let mut xml = String::from(
        r#"<d:multistatus xmlns:d="DAV:">
        <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        <d:response><d:href>/dav/Video.mkv</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;video&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#,
    );
    for (name, body) in files {
        xml.push_str(&format!(
            r#"<d:response><d:href>/dav/{name}</d:href><d:propstat><d:prop><d:getcontentlength>{}</d:getcontentlength><d:getetag>&quot;original&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#,
            body.len()
        ));
        Mock::given(method("GET"))
            .and(path(format!("/dav/{name}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("etag", "\"original\"")
                    .set_body_string(body),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    xml.push_str("</d:multistatus>");
    let changed = Arc::new(AtomicBool::new(false));
    let changed_for_listing = changed.clone();
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .respond_with(move |_: &wiremock::Request| {
            let xml = if changed_for_listing.load(Ordering::Relaxed) {
                xml.replace("&quot;original&quot;", "&quot;updated&quot;")
            } else {
                xml.clone()
            };
            ResponseTemplate::new(207).set_body_string(xml)
        })
        .mount(&server)
        .await;

    let inventory = engine.scan_remote_library(&root).await.unwrap();
    let [entry] = inventory.files.as_slice() else {
        panic!("expected one video");
    };
    let offline = entry.media.as_ref().unwrap();
    assert_eq!((offline.provider, offline.id), (provider, id));
    if kind == "tv" {
        assert_eq!(entry.recognition.season, Some(1));
        assert_eq!(entry.recognition.episodes, [2]);
    }
    drop(engine);

    let engine = Engine::with_vault(profile.path(), vault).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "fixture").unwrap();
    Mock::given(path(format!("/{kind}/42")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42, "title":"Example", "name":"Example", "external_ids":external_ids
        })))
        .expect(1)
        .mount(&server)
        .await;
    let subscription = |media_id, enabled| {
        serde_json::from_value(json!({
            "id":"", "media":{
                "id":media_id, "kind":kind, "title":"Example", "original_title":"Example",
                "year":"", "overview":"", "poster":null, "backdrop":null, "rating":0
            }, "query":"Example", "min_seeders":0, "required":"", "excluded":"",
            "enabled":enabled, "last_run":null, "season":(kind == "tv").then_some(1),
            "start_episode":2, "end_episode":2
        }))
        .unwrap()
    };
    engine.save_subscription(subscription(42, true)).unwrap();
    let saved_id = engine.subscriptions().unwrap().remove(0).id;
    engine.run_subscriptions(true).await.unwrap();
    assert!(engine.acquisitions().unwrap().is_empty());
    assert_eq!(
        engine.subscription_progress().await.unwrap()[0].available,
        1
    );

    engine.save_subscription(subscription(id, false)).unwrap();
    let progress = engine.subscription_progress().await.unwrap();
    assert_eq!(
        progress
            .iter()
            .find(|row| row.subscription_id != saved_id)
            .unwrap()
            .available,
        0
    );
    changed.store(true, Ordering::Relaxed);
    let progress = engine.subscription_progress().await.unwrap();
    assert!(progress.iter().all(|row| row.available == 0));
}

#[tokio::test]
async fn remote_library_ignores_episode_numbers_from_a_rejected_movie_sidecar() {
    let server = MockServer::start().await;
    let episode = r#"<episodedetails><showtitle>Other Show</showtitle><season>3</season><episode>2</episode><showid type="tmdb">42</showid></episodedetails>"#;
    let xml = format!(
        r#"<d:multistatus xmlns:d="DAV:">
        <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        <d:response><d:href>/dav/Film.mkv</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;video&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        <d:response><d:href>/dav/movie.nfo</d:href><d:propstat><d:prop><d:getcontentlength>{}</d:getcontentlength><d:getetag>&quot;nfo&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        </d:multistatus>"#,
        episode.len()
    );
    listing(&server, &xml).await;
    Mock::given(method("GET"))
        .and(path("/dav/movie.nfo"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"nfo\"")
                .set_body_string(episode),
        )
        .expect(1)
        .mount(&server)
        .await;

    let profile = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let config = connection(&engine, &server).config;
    let inventory = engine
        .scan_remote_library(&format!("webdav:{}", config.id))
        .await
        .unwrap();
    let [entry] = inventory.files.as_slice() else {
        panic!("expected one video");
    };
    assert_eq!(entry.file.path, "Film.mkv");
    assert!(entry.media.is_none());
    assert_eq!(entry.recognition.season, None);
    assert!(entry.recognition.episodes.is_empty());
}

#[tokio::test]
async fn remote_library_scrape_reuses_current_episode_sidecar_coordinates() {
    scrape_remote_episode_with_sidecar(EpisodeSidecar::Tmdb).await;
}

#[tokio::test]
async fn remote_tvdb_show_sidecar_binds_an_exact_episode_for_scraping() {
    scrape_remote_episode_with_sidecar(EpisodeSidecar::Tvdb).await;
}

#[tokio::test]
async fn confirming_tmdb_for_an_offline_tvdb_match_keeps_exact_episode_coordinates() {
    scrape_remote_episode_with_sidecar(EpisodeSidecar::OfflineTvdb).await;
}

enum EpisodeSidecar {
    Tmdb,
    Tvdb,
    OfflineTvdb,
}

async fn scrape_remote_episode_with_sidecar(fixture: EpisodeSidecar) {
    use moviepilot_core::models::{
        MetadataProviderKind, Workflow, WorkflowAction, WorkflowJoin, WorkflowNode,
    };
    let server = MockServer::start().await;
    let offline = matches!(fixture, EpisodeSidecar::OfflineTvdb);
    let tvdb = (!matches!(fixture, EpisodeSidecar::Tmdb)).then_some(1234);
    let episode = if offline {
        "<episodedetails><season>1</season><episode>2</episode></episodedetails>"
    } else {
        r#"<episodedetails><showtitle>Example Show</showtitle><season>1</season><episode>2</episode><showid type="tmdb">42</showid></episodedetails>"#
    };
    let show_nfo =
        tvdb.map(|id| format!("<tvshow><title>Example Show</title><tvdbid>{id}</tvdbid></tvshow>"));
    let show_listing = show_nfo.as_ref().map_or_else(String::new, |body| format!(
        r#"<d:response><d:href>/dav/tvshow.nfo</d:href><d:propstat><d:prop><d:getcontentlength>{}</d:getcontentlength><d:getetag>&quot;show&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#,
        body.len()
    ));
    let changed = Arc::new(AtomicBool::new(false));
    let changed_for_listing = changed.clone();
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .respond_with(move |_: &wiremock::Request| {
            let revision = if changed_for_listing.load(Ordering::Relaxed) {
                "changed"
            } else {
                "episode"
            };
            ResponseTemplate::new(207).set_body_string(format!(
                r#"<d:multistatus xmlns:d="DAV:">
                <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
                <d:response><d:href>/dav/Playback.mkv</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;video&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
                <d:response><d:href>/dav/Playback.nfo</d:href><d:propstat><d:prop><d:getcontentlength>{}</d:getcontentlength><d:getetag>&quot;{revision}&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
                {show_listing}</d:multistatus>"#,
                episode.len()
            ))
        })
        .mount(&server)
        .await;
    if let (Some(id), Some(body)) = (tvdb, show_nfo) {
        Mock::given(method("GET"))
            .and(path("/dav/tvshow.nfo"))
            .and(header("if-match", "\"show\""))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("etag", "\"show\"")
                    .set_body_string(body),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path(format!("/find/{id}")))
            .and(query_param("external_source", "tvdb_id"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "tv_results": [{"id": 42, "name": "Example Show"}]
            })))
            .expect(usize::from(!offline) as u64)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/dav/Playback.nfo"))
        .and(header("if-match", "\"episode\""))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"episode\"")
                .set_body_string(episode),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42, "name": "Example Show", "first_air_date": "2026-01-01",
            "external_ids": {"tvdb_id": tvdb}
        })))
        .expect(if offline { 2 } else { 1 })
        .mount(&server)
        .await;
    Mock::given(path("/tv/42/season/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 101, "season_number": 1,
            "episodes": [{"id": 102, "season_number": 1, "episode_number": 2, "name": "Two"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let profile = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    if !offline {
        engine.set_secret("tmdb_token", "fixture-token").unwrap();
    }
    let config = connection(&engine, &server).config;
    let inventory = engine
        .scan_remote_library(&format!("webdav:{}", config.id))
        .await
        .unwrap();
    let [entry] = inventory.files.as_slice() else {
        panic!("expected one video");
    };
    assert_eq!(entry.recognition.episodes, [2]);
    let mut selected = entry.media.clone().unwrap();
    if offline {
        assert_eq!(selected.provider, MetadataProviderKind::Tvdb);
        assert_eq!(Some(selected.id), tvdb);
        engine.set_secret("tmdb_token", "fixture-token").unwrap();
        selected.provider = MetadataProviderKind::Tmdb;
        selected.id = 42;
        selected.facts = Default::default();
    } else {
        assert_eq!(selected.id, 42);
        assert_eq!(selected.facts.tvdb_id, tvdb);
    }
    let selected = Some(selected);
    let confirmed = engine
        .identify_remote_library_file(&entry.file, selected.clone())
        .await
        .unwrap();
    assert_eq!(confirmed.recognition.season, Some(1));
    assert_eq!(confirmed.recognition.episodes, [2]);
    assert_eq!(
        confirmed.media.as_ref().unwrap().provider,
        MetadataProviderKind::Tmdb
    );
    assert_eq!(confirmed.media.as_ref().unwrap().facts.tvdb_id, tvdb);
    let rescanned = engine
        .scan_remote_library(&inventory.root_id)
        .await
        .unwrap();
    assert_eq!(rescanned.files[0].recognition.episodes, [2]);
    engine
        .scrape_remote_library_file(entry.file.clone())
        .await
        .unwrap();

    let workflow = engine
        .save_workflow(Workflow {
            name: "Scrape a scanned episode".into(),
            nodes: vec![WorkflowNode {
                id: "scrape".into(),
                name: "Scrape".into(),
                join: WorkflowJoin::All,
                fail_policy: None,
                timing: None,
                action: WorkflowAction::ScrapeWebdav {
                    files: vec![entry.file.clone()],
                    artwork: false,
                },
                max_attempts: 1,
                retry_delay_seconds: 0,
                concurrency_key: None,
                when: String::new(),
                inputs: Default::default(),
            }],
            ..Default::default()
        })
        .unwrap();
    let scrape = async || {
        let job = engine.run_workflow(&workflow.id).await.unwrap();
        let run = engine
            .workflow_runs()
            .unwrap()
            .into_iter()
            .find(|run| run.id == job.id)
            .unwrap();
        run.nodes.into_iter().next().unwrap().output.unwrap().value
    };
    let output = scrape().await;
    assert_eq!(output["unresolved"], json!([]));
    assert_eq!(output["preserved"], 1);

    let site = engine
        .save_site(
            SiteConfig {
                name: "Subtitles".into(),
                url: server.uri(),
                kind: SiteKind::Mtorrent,
                ..Default::default()
            },
            Some("subtitle-key"),
        )
        .unwrap();
    Mock::given(method("POST"))
        .and(path("/api/subtitle/genlink"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":0,"data":"fixture"})))
        .mount(&server)
        .await;
    let nfo_changed = changed.clone();
    Mock::given(method("GET"))
        .and(path("/api/subtitle/dlV2"))
        .respond_with(move |_: &wiremock::Request| {
            nfo_changed.store(true, Ordering::Relaxed);
            ResponseTemplate::new(200).set_body_string("1\n00:00:00,000 --> 00:00:01,000\nHello\n")
        })
        .expect(1)
        .mount(&server)
        .await;
    let subtitle = LibrarySubtitleSource::Site {
        site_id: site.config.id,
        revision: site.revision,
        file_id: 42,
        file_name: "release.srt".into(),
    };
    assert_eq!(
        engine
            .save_remote_library_subtitle(entry.file.clone(), subtitle, None)
            .await
            .unwrap_err()
            .code,
        "subtitle_video_changed"
    );
    assert_eq!(
        engine
            .identify_remote_library_file(&entry.file, selected)
            .await
            .unwrap_err()
            .code,
        "storage_changed"
    );
    assert_eq!(
        engine
            .scrape_remote_library_file(entry.file.clone())
            .await
            .unwrap_err()
            .code,
        "storage_changed"
    );
    assert_eq!(scrape().await["unresolved"], json!([entry.file.path]));
}

#[tokio::test]
async fn remote_scan_and_organization_check_movie_ids() {
    let server = MockServer::start().await;
    let matches = [("Matching", 42), ("Conflicting", 43)];
    let mut xml = String::from(
        r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#,
    );
    for (title, id) in matches {
        let nfo = format!(
            r#"<movie><title>{title}</title><uniqueid type="tmdb">{id}</uniqueid></movie>"#
        );
        let stem = format!("/dav/{title}%20%5Btmdb-42%5D");
        for (ext, size) in [("mkv", 12), ("nfo", nfo.len())] {
            xml.push_str(&format!(r#"<d:response><d:href>{stem}.{ext}</d:href><d:propstat><d:prop><d:getcontentlength>{size}</d:getcontentlength><d:getetag>&quot;{ext}&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#));
        }
        Mock::given(method("GET"))
            .and(path(format!("/dav/{title}%20[tmdb-42].nfo")))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("etag", "\"nfo\"")
                    .set_body_string(nfo),
            )
            .expect(2)
            .mount(&server)
            .await;
    }
    for file in [
        "Film%20tt0000042",
        "Film%20tt0000043",
        "Film%20%5Btmdb-42%5D%20tt0000043",
    ] {
        xml.push_str(&format!(r#"<d:response><d:href>/dav/{file}.mkv</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;mkv&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#));
    }
    for (id, title) in [(42, "First IMDb Film"), (43, "Second IMDb Film")] {
        Mock::given(method("GET"))
            .and(path(format!("/find/tt{id:07}")))
            .and(query_param("external_source", "imdb_id"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "movie_results": [{"id":id,"title":title,"release_date":"2026-01-01"}]
            })))
            .mount(&server)
            .await;
    }
    xml.push_str("</d:multistatus>");
    listing(&server, &xml).await;

    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_string_lossy().into_owned();
    settings.tmdb_url = server.uri();
    settings.naming.movie = "Movies/{{ title }}{{ fileExt }}".into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "fixture-token").unwrap();
    let config = connection(&engine, &server).config;
    let inventory = engine
        .scan_remote_library(&format!("webdav:{}", config.id))
        .await
        .unwrap();
    let entry = |path: &str| {
        inventory
            .files
            .iter()
            .find(|entry| entry.file.path == path)
            .unwrap()
    };
    let conflicting = entry("Conflicting [tmdb-42].mkv");
    let matching = entry("Matching [tmdb-42].mkv");
    assert!(conflicting.media.is_none());
    assert_eq!(matching.media.as_ref().map(|media| media.id), Some(42));
    let first = entry("Film tt0000042.mkv");
    let second = entry("Film tt0000043.mkv");
    let conflicting_ids = entry("Film [tmdb-42] tt0000043.mkv");
    assert_eq!(first.media.as_ref().map(|media| media.id), Some(42));
    assert_eq!(second.media.as_ref().map(|media| media.id), Some(43));
    assert!(conflicting_ids.media.is_none());

    let target = StorageListRequest {
        root_id: "library".into(),
        path: String::new(),
        show_hidden: false,
    };
    let target_revision = engine.storage_list(target.clone()).unwrap().root.revision;
    let review = engine
        .review_storage_organization(StorageOrganizationRequest {
            source: matching.file.clone(),
            directory: false,
            target,
            target_revision,
            media: None,
            additional_sources: Some(
                [conflicting, first, second, conflicting_ids]
                    .into_iter()
                    .map(|entry| StorageOrganizationSource {
                        source: entry.file.clone(),
                        directory: false,
                    })
                    .collect(),
            ),
            scrape: None,
            mode: None,
            minimum_size_mib: None,
            category_folders: None,
            media_type_folder: None,
            skip_previously_organized: None,
            episodes: None,
            history_ids: None,
        })
        .await
        .unwrap();
    assert_eq!(
        review.skipped_paths,
        [
            conflicting.file.path.as_str(),
            conflicting_ids.file.path.as_str()
        ]
    );
    let destinations: std::collections::BTreeSet<_> = review
        .transfers
        .iter()
        .map(|transfer| transfer.request.target.name.as_str())
        .collect();
    assert_eq!(
        destinations,
        [
            "First IMDb Film.mkv",
            "Matching.mkv",
            "Second IMDb Film.mkv"
        ]
        .into()
    );
}

#[tokio::test]
async fn a_manual_remote_movie_match_overrides_conflicting_filename_ids() {
    let server = MockServer::start().await;
    let filename = "Film [tmdb-42] [tmdb-43].mkv";
    listing(
        &server,
        r#"<d:multistatus xmlns:d="DAV:">
        <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        <d:response><d:href>/dav/Film%20%5Btmdb-42%5D%20%5Btmdb-43%5D.mkv</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;video&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        </d:multistatus>"#,
    )
    .await;
    let movie = json!({"id":42,"title":"Reviewed Film","release_date":"2025-01-01"});
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(movie))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/movie/43"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 43, "title": "Selected Film", "release_date": "2025-01-01"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/movie/42/images"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42, "posters": [], "backdrops": []
        })))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(header("if-none-match", "*"))
        .and(body_string_contains("<tmdbid>42</tmdbid>"))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;

    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_string_lossy().into_owned();
    settings.tmdb_url = server.uri();
    settings.naming.movie = "Movies/{{ title }}{{ fileExt }}".into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "fixture-token").unwrap();
    let config = connection(&engine, &server).config;
    let root_id = format!("webdav:{}", config.id);
    let scanned = engine.scan_remote_library(&root_id).await.unwrap();
    let [entry] = scanned.files.as_slice() else {
        panic!("expected one video");
    };
    assert_eq!(entry.file.path, filename);
    assert!(entry.media.is_none());
    assert_eq!(
        engine
            .identify_remote_library_file(&entry.file, None)
            .await
            .unwrap_err()
            .code,
        "library_match_identity"
    );

    let selected = serde_json::from_value(json!({
        "id": 42, "kind": "movie", "title": "Reviewed Film", "original_title": "Reviewed Film",
        "year": "2025", "overview": "", "rating": 0
    }))
    .unwrap();
    let identified = engine
        .identify_remote_library_file(&entry.file, Some(selected))
        .await
        .unwrap();
    assert_eq!(identified.media.as_ref().map(|media| media.id), Some(42));
    let rescanned = engine.scan_remote_library(&root_id).await.unwrap();
    assert_eq!(
        rescanned.files[0].media.as_ref().map(|media| media.id),
        Some(42)
    );
    assert_eq!(rescanned.files[0].recognition.season_conflict, None);

    let target = StorageListRequest {
        root_id: "library".into(),
        path: String::new(),
        show_hidden: false,
    };
    let target_revision = engine.storage_list(target.clone()).unwrap().root.revision;
    for (media, title) in [(None, "Reviewed Film"), (Some(43), "Selected Film")] {
        let review = engine
            .review_storage_organization(StorageOrganizationRequest {
                source: identified.file.clone(),
                directory: false,
                target: target.clone(),
                target_revision: target_revision.clone(),
                media: media.map(|id| StorageOrganizationMedia {
                    id,
                    kind: "movie".into(),
                    episode_group: None,
                }),
                additional_sources: None,
                scrape: None,
                mode: None,
                minimum_size_mib: None,
                category_folders: None,
                media_type_folder: None,
                skip_previously_organized: None,
                episodes: None,
                history_ids: None,
            })
            .await
            .unwrap();
        let [transfer] = review.transfers.as_slice() else {
            panic!("expected one transfer");
        };
        assert_eq!(transfer.request.target.name, format!("{title}.mkv"));
    }

    engine
        .scrape_remote_library_file(identified.file)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_confirmed_remote_episode_can_be_organized_after_rescan() {
    let server = MockServer::start().await;
    let remote_path = "/dav/Episode.S02E04%20%5Btmdb-42%5D%20%5Btmdb-43%5D.mkv";
    let xml = format!(
        r#"<d:multistatus xmlns:d="DAV:">
        <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        <d:response><d:href>{remote_path}</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;video&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        </d:multistatus>"#,
    );
    listing(&server, &xml).await;
    Mock::given(method("GET"))
        .and(path("/dav/Episode.S02E04%20[tmdb-42]%20[tmdb-43].mkv"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"video\"")
                .set_body_bytes(b"fixture mkv\n".to_vec()),
        )
        .expect(1)
        .mount(&server)
        .await;

    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_string_lossy().into_owned();
    settings.naming.tv = "TV/{{ title }}/{{ season_episode }}{{ fileExt }}".into();
    engine.save_settings(settings).unwrap();
    let config = connection(&engine, &server).config;
    let root_id = format!("webdav:{}", config.id);
    let scanned = engine.scan_remote_library(&root_id).await.unwrap();
    let [entry] = scanned.files.as_slice() else {
        panic!("expected one video");
    };
    assert!(entry.media.is_none());

    let selected = serde_json::from_value(json!({
        "id": 42, "kind": "tv", "title": "Reviewed Show", "original_title": "Reviewed Show",
        "year": "2025", "overview": "", "rating": 0
    }))
    .unwrap();
    let confirmed = engine
        .identify_remote_library_file(&entry.file, Some(selected))
        .await
        .unwrap();
    assert_eq!(confirmed.recognition.season, Some(2));
    assert_eq!(confirmed.recognition.episodes, [4]);
    let rescanned = engine.scan_remote_library(&root_id).await.unwrap();
    assert_eq!(rescanned.files[0].recognition.episodes, [4]);

    let target = StorageListRequest {
        root_id: "library".into(),
        path: String::new(),
        show_hidden: false,
    };
    let target_revision = engine.storage_list(target.clone()).unwrap().root.revision;
    let review = engine
        .review_storage_organization(StorageOrganizationRequest {
            source: rescanned.files[0].file.clone(),
            directory: false,
            target,
            target_revision,
            media: None,
            additional_sources: None,
            scrape: None,
            mode: None,
            minimum_size_mib: None,
            category_folders: None,
            media_type_folder: None,
            skip_previously_organized: None,
            episodes: None,
            history_ids: None,
        })
        .await
        .unwrap();
    let [transfer] = review.transfers.as_slice() else {
        panic!("expected one transfer");
    };
    assert_eq!(transfer.request.target.directory, "TV/Reviewed Show");
    assert_eq!(transfer.request.target.name, "S02E04.mkv");
    let job = engine
        .execute_storage_organization(review.id, true)
        .unwrap();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let latest = engine
                .db
                .get::<moviepilot_core::models::Job>("jobs", &job.id)
                .unwrap()
                .unwrap();
            if latest.state != "running" {
                break latest;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(completed.state, "completed", "{completed:?}");
    assert_eq!(
        std::fs::read(library.path().join("TV/Reviewed Show/S02E04.mkv")).unwrap(),
        b"fixture mkv\n"
    );
}

#[tokio::test]
async fn remote_library_groups_bluray_streams_and_keeps_the_matched_stream_on_rescan() {
    assert_bluray_sidecar_identifies_main_stream("movie.nfo").await;
}

#[tokio::test]
async fn remote_library_identifies_bluray_from_the_folder_sidecar() {
    assert_bluray_sidecar_identifies_main_stream("Film.2026.BluRay.nfo").await;
}

async fn assert_bluray_sidecar_identifies_main_stream(nfo_name: &str) {
    let server = MockServer::start().await;
    let movie = r#"<movie><title>Film</title><uniqueid type="tmdb">42</uniqueid></movie>"#;
    let disc = "/dav/Film.2026.BluRay/";
    let bdmv = format!("{disc}BDMV/");
    let stream = format!("{bdmv}STREAM/");
    let directory = |href: &str| {
        format!(
            r#"<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#
        )
    };
    let file = |href: &str, size: usize, tag: &str| {
        format!(
            r#"<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:getcontentlength>{size}</d:getcontentlength><d:getetag>&quot;{tag}&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#
        )
    };
    let page = |entries: Vec<String>| {
        format!(
            r#"<d:multistatus xmlns:d="DAV:">{}</d:multistatus>"#,
            entries.concat()
        )
    };
    let nfo = format!("{disc}{nfo_name}");
    for (href, entries) in [
        ("/dav/", vec![directory("/dav/"), directory(disc)]),
        (
            disc,
            vec![
                directory(disc),
                directory(&bdmv),
                file(&nfo, movie.len(), "nfo"),
            ],
        ),
        (&bdmv, vec![directory(&bdmv), directory(&stream)]),
    ] {
        Mock::given(method("PROPFIND"))
            .and(path(href))
            .respond_with(ResponseTemplate::new(207).set_body_string(page(entries)))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path(&nfo))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"nfo\"")
                .set_body_string(movie),
        )
        .expect(1)
        .mount(&server)
        .await;

    let profile = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let config = connection(&engine, &server).config;
    let root_id = format!("webdav:{}", config.id);
    for (bonus_size, bonus_tag) in [(10, "bonus"), (100, "larger-bonus")] {
        let listing = Mock::given(method("PROPFIND"))
            .and(path(&stream))
            .respond_with(ResponseTemplate::new(207).set_body_string(page(vec![
                directory(&stream),
                file(&format!("{stream}00001.m2ts"), 50, "main"),
                file(&format!("{stream}00002.m2ts"), bonus_size, bonus_tag),
            ])))
            .mount_as_scoped(&server)
            .await;
        let inventory = engine.scan_remote_library(&root_id).await.unwrap();
        let [entry] = inventory.files.as_slice() else {
            panic!("expected one representative stream");
        };
        assert!(entry.file.path.ends_with("00001.m2ts"));
        assert_eq!(entry.media.as_ref().map(|media| media.id), Some(42));
        drop(listing);
    }
}

#[tokio::test]
async fn remote_organization_uses_the_blu_ray_folder_sidecar() {
    let server = MockServer::start().await;
    let movie = r#"<movie><title>Verified Film</title><tmdbid>42</tmdbid></movie>"#;
    let disc = "/dav/Unsorted.2026/";
    let bdmv = format!("{disc}BDMV/");
    let stream = format!("{bdmv}STREAM/");
    let nfo = format!("{disc}Unsorted.2026.nfo");
    let video = format!("{stream}00001.m2ts");
    let directory = |href: &str| {
        format!(
            r#"<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#
        )
    };
    let file = |href: &str, size: usize| {
        format!(
            r#"<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:getcontentlength>{size}</d:getcontentlength><d:getetag>&quot;fixture&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#
        )
    };
    for (href, entries) in [
        ("/dav/", vec![directory("/dav/"), directory(disc)]),
        (
            disc,
            vec![directory(disc), directory(&bdmv), file(&nfo, movie.len())],
        ),
        (&bdmv, vec![directory(&bdmv), directory(&stream)]),
        (&stream, vec![directory(&stream), file(&video, 5)]),
    ] {
        Mock::given(method("PROPFIND"))
            .and(path(href))
            .respond_with(ResponseTemplate::new(207).set_body_string(format!(
                r#"<d:multistatus xmlns:d="DAV:">{}</d:multistatus>"#,
                entries.concat()
            )))
            .mount(&server)
            .await;
    }
    for (href, bytes) in [(nfo, movie.as_bytes()), (video, b"movie".as_slice())] {
        Mock::given(method("GET"))
            .and(path(href))
            .and(header("if-match", "\"fixture\""))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("etag", "\"fixture\"")
                    .set_body_bytes(bytes),
            )
            .mount(&server)
            .await;
    }
    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_string_lossy().into_owned();
    settings.naming.movie = "{{ title }}/{{ title }}{{ fileExt }}".into();
    engine.save_settings(settings).unwrap();
    let remote = connection(&engine, &server).config;
    let page = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: remote.id,
            path: String::new(),
        })
        .await
        .unwrap();
    let target = StorageListRequest {
        root_id: "library".into(),
        path: String::new(),
        show_hidden: false,
    };
    let target_revision = engine.storage_list(target.clone()).unwrap().root.revision;
    let review = engine
        .review_storage_organization(StorageOrganizationRequest {
            source: StorageFileDownloadRequest {
                root_id: page.root.id,
                root_revision: page.root.revision,
                path: page.entries[0].path.clone(),
                revision: page.entries[0].revision.clone(),
            },
            directory: true,
            target,
            target_revision,
            media: None,
            additional_sources: None,
            scrape: None,
            mode: None,
            minimum_size_mib: Some(1),
            category_folders: None,
            media_type_folder: None,
            skip_previously_organized: None,
            episodes: None,
            history_ids: None,
        })
        .await
        .unwrap();
    assert!(review.skipped_paths.is_empty(), "{review:?}");
    assert_eq!(review.transfers.len(), 1);
    assert_eq!(review.transfers[0].request.target.name, "Verified Film");
    let job = engine
        .execute_storage_organization(review.id, true)
        .unwrap();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let current = engine
                .db
                .get::<moviepilot_core::models::Job>("jobs", &job.id)
                .unwrap()
                .unwrap();
            if current.state != "running" {
                break current;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(completed.state, "completed", "{completed:?}");
    let destination = library.path().join("Verified Film");
    assert_eq!(
        std::fs::read(destination.join("BDMV/STREAM/00001.m2ts")).unwrap(),
        b"movie"
    );
    assert_eq!(
        std::fs::read_to_string(destination.join("Unsorted.2026.nfo")).unwrap(),
        movie
    );
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| request.method.as_str() != "DELETE"));
}

#[tokio::test]
async fn local_upload_streams_reviewed_bytes_and_never_replaces_webdav_target() {
    use moviepilot_core::storage_browser::{
        StorageFileDownloadRequest, StorageTransferMode, StorageTransferRequest,
        StorageTransferTarget,
    };
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .respond_with(ResponseTemplate::new(207).set_body_string(XML))
        .mount(&server)
        .await;
    let payload = b"reviewed upload\n";
    for (filename, status, delay) in [
        ("new.txt", 201, 0),
        ("race.txt", 412, 0),
        ("cancel.txt", 201, 5),
    ] {
        Mock::given(method("PUT"))
            .and(path(format!("/dav/{filename}")))
            .and(header("if-none-match", "*"))
            .and(header("content-length", payload.len().to_string()))
            .and(body_bytes(payload.to_vec()))
            .respond_with(
                ResponseTemplate::new(status).set_delay(std::time::Duration::from_secs(delay)),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    let directory = tempdir().unwrap();
    let library = directory.path().join("library");
    std::fs::create_dir(&library).unwrap();
    let source_path = library.join("source.txt");
    std::fs::write(&source_path, payload).unwrap();
    let engine = Engine::with_vault(
        &directory.path().join("profile"),
        Arc::new(MemoryVault::default()),
    )
    .unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into();
    engine.save_settings(settings).unwrap();
    let connection = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "Upload DAV".into(),
                kind: "webdav".into(),
                url: format!("{}/dav", server.uri()),
                base_path: String::new(),
                enabled: true,
            },
            None,
        )
        .unwrap();
    let page = engine
        .storage_list(StorageListRequest {
            root_id: "library".into(),
            path: String::new(),
            show_hidden: false,
        })
        .unwrap();
    let entry = page
        .entries
        .iter()
        .find(|entry| entry.name == "source.txt")
        .unwrap();
    let request = StorageTransferRequest {
        source: StorageFileDownloadRequest {
            root_id: page.root.id,
            root_revision: page.root.revision,
            path: entry.path.clone(),
            revision: entry.revision.clone(),
        },
        target: StorageTransferTarget {
            root_id: format!("webdav:{}", connection.config.id),
            root_revision: connection.config.revision,
            directory: String::new(),
            name: "new.txt".into(),
        },
        mode: StorageTransferMode::Copy,
    };
    let mut move_request = request.clone();
    move_request.mode = StorageTransferMode::Move;
    let move_review = engine
        .preview_storage_transfer(move_request.clone())
        .await
        .unwrap();
    assert!(matches!(
        move_review.request.mode,
        StorageTransferMode::Move
    ));
    let mut collision = request.clone();
    collision.target.name = "movie.txt".into();
    assert_eq!(
        engine
            .preview_storage_transfer(collision)
            .await
            .unwrap_err()
            .code,
        "storage_exists"
    );
    for (filename, expected) in [
        ("new.txt", "completed"),
        ("race.txt", "failed"),
        ("cancel.txt", "cancelled"),
    ] {
        let mut request = request.clone();
        request.target.name = filename.into();
        let review = engine.preview_storage_transfer(request).await.unwrap();
        assert_eq!(review.size, payload.len() as u64);
        let job = engine.execute_storage_transfer(review).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(8), async {
            if expected == "cancelled" {
                loop {
                    if server
                        .received_requests()
                        .await
                        .unwrap()
                        .iter()
                        .any(|request| {
                            request.method.as_str() == "PUT"
                                && request.url.path() == "/dav/cancel.txt"
                        })
                    {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
                engine.cancel_job(&job.id).unwrap();
            }
            loop {
                let current = engine
                    .db
                    .get::<moviepilot_core::models::Job>("jobs", &job.id)
                    .unwrap()
                    .unwrap();
                if !matches!(current.state.as_str(), "queued" | "pending" | "running") {
                    assert_eq!(current.state, expected, "{}", current.detail);
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(std::fs::read(&source_path).unwrap(), payload);
    }
    let review = engine.preview_storage_transfer(request).await.unwrap();
    std::fs::write(source_path, b"changed after review").unwrap();
    assert_eq!(
        engine
            .execute_storage_transfer(review)
            .await
            .unwrap_err()
            .code,
        "storage_changed"
    );
}

#[tokio::test]
async fn webdav_transfer_uses_conditional_server_side_copy_and_move() {
    use moviepilot_core::storage_browser::{
        StorageFileDownloadRequest, StorageTransferMode, StorageTransferRequest,
        StorageTransferTarget,
    };
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .respond_with(ResponseTemplate::new(207).set_body_string(XML))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/Movies/"))
        .respond_with(ResponseTemplate::new(207).set_body_string(r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/Movies/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#))
        .mount(&server)
        .await;
    let profile = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let connection = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "DAV".into(),
                kind: "webdav".into(),
                url: format!("{}/dav", server.uri()),
                base_path: String::new(),
                enabled: true,
            },
            None,
        )
        .unwrap();
    let page = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: connection.config.id,
            path: String::new(),
        })
        .await
        .unwrap();
    let entry = page
        .entries
        .iter()
        .find(|entry| entry.name == "movie.txt")
        .unwrap();
    for (mode, verb, status, state, name, encoded_name) in [
        (
            StorageTransferMode::Copy,
            "COPY",
            201,
            "completed",
            "new name.txt",
            "new%20name.txt",
        ),
        (
            StorageTransferMode::Move,
            "MOVE",
            412,
            "failed",
            "collision.txt",
            "collision.txt",
        ),
        (
            StorageTransferMode::Move,
            "MOVE",
            201,
            "completed",
            "moved.txt",
            "moved.txt",
        ),
    ] {
        Mock::given(method(verb))
            .and(path("/dav/movie.txt"))
            .and(header(
                "destination",
                format!("{}/dav/Movies/{encoded_name}", server.uri()),
            ))
            .and(header("overwrite", "F"))
            .and(header("if-match", "\"movie-r1\""))
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
            .mount(&server)
            .await;
        let request = StorageTransferRequest {
            source: StorageFileDownloadRequest {
                root_id: page.root.id.clone(),
                root_revision: page.root.revision.clone(),
                path: entry.path.clone(),
                revision: entry.revision.clone(),
            },
            target: StorageTransferTarget {
                root_id: page.root.id.clone(),
                root_revision: page.root.revision.clone(),
                directory: "Movies".into(),
                name: name.into(),
            },
            mode,
        };
        let mut collision = request.clone();
        collision.target.directory.clear();
        collision.target.name = entry.name.clone();
        assert_eq!(
            engine
                .preview_storage_transfer(collision)
                .await
                .unwrap_err()
                .code,
            "storage_exists"
        );
        let review = engine.preview_storage_transfer(request).await.unwrap();
        assert_eq!(review.size, 12);
        let job = engine.execute_storage_transfer(review).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(8), async {
            loop {
                let current = engine
                    .db
                    .get::<moviepilot_core::models::Job>("jobs", &job.id)
                    .unwrap()
                    .unwrap();
                if !matches!(current.state.as_str(), "queued" | "pending" | "running") {
                    assert_eq!(current.state, state, "{}", current.detail);
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn remote_transfer_copies_the_reviewed_file_into_the_library() {
    remote_copy(false, false).await;
}

#[tokio::test]
async fn remote_transfer_copies_the_reviewed_file_to_a_separate_webdav_connection() {
    remote_copy(true, false).await;
}

#[tokio::test]
async fn workflow_rejects_a_stale_review_then_copies_to_another_webdav_connection() {
    remote_copy(true, true).await;
}

#[tokio::test]
async fn workflow_scans_recognizes_and_previews_webdav_files_before_copying() {
    use moviepilot_core::models::{
        Workflow, WorkflowAction, WorkflowCondition, WorkflowDecision, WorkflowEdge, WorkflowJoin,
        WorkflowNode, WorkflowNodeState, WorkflowResolution, WorkflowRunState,
    };
    use moviepilot_core::storage_browser::StorageTransferReview;
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .respond_with(
            ResponseTemplate::new(207)
                .set_body_string(XML.replace("Movies", "Example.Show.2022.S02")),
        )
        .expect(5)
        .mount(&server)
        .await;
    let movies = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:href>/dav/Example.Show.2022.S02/</d:href>
        <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
      </d:response>
      <d:response><d:href>/dav/Example.Show.2022.S02/E02.mkv</d:href>
        <d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;movie-r1&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
      </d:response>
    </d:multistatus>"#;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/Example.Show.2022.S02/"))
        .respond_with(ResponseTemplate::new(207).set_body_string(movies))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/dav/Example.Show.2022.S02/E02.mkv"))
        .and(header("if-match", "\"movie-r1\""))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"movie-r1\"")
                .set_body_bytes(b"fixture mkv\n"),
        )
        .expect(3)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/tv"))
        .and(query_param("query", "Example Show"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page": 1, "total_pages": 1, "total_results": 2,
            "results": [
                {"id": 43, "name": "Example Show", "first_air_date": "2022-01-01"},
                {"id": 42, "name": "Example Show", "first_air_date": "2020-01-01"}
            ]
        })))
        .mount(&server)
        .await;
    for (id, premiere, season_date) in [
        (42, "2020-01-01", "2022-03-15"),
        (43, "2022-01-01", "2023-04-01"),
    ] {
        Mock::given(path(format!("/tv/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": id,
                "name": "Example Show",
                "first_air_date": premiere,
                "seasons": [{"id": id + 100, "season_number": 2, "episode_count": 4, "air_date": season_date}]
            })))
            .expect(1)
            .mount(&server)
            .await;
    }
    let profile = tempdir().unwrap();
    let library = profile.path().join("library");
    let destination = library.join("TV").join("Shows");
    std::fs::create_dir_all(&destination).unwrap();
    let engine = Engine::with_vault(
        &profile.path().join("profile"),
        Arc::new(MemoryVault::default()),
    )
    .unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.library_path = library.to_string_lossy().into();
    settings.naming.tv = "TV/Shows/{{title}}{{fileExt}}".into();
    settings.naming.unrecognized_tv = settings.naming.tv.clone();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "workflow-fixture").unwrap();
    let connection = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "DAV".into(),
                kind: "webdav".into(),
                url: format!("{}/dav", server.uri()),
                base_path: String::new(),
                enabled: true,
            },
            None,
        )
        .unwrap();
    let root_id = format!("webdav:{}", connection.config.id);
    let workflow = engine
        .save_workflow(Workflow {
            name: "Find remote videos".into(),
            nodes: vec![
                WorkflowNode {
                    id: "scan".into(),
                    name: "Scan".into(),
                    join: WorkflowJoin::All,
                    fail_policy: None,
                    timing: None,
                    action: WorkflowAction::ScanStorage {
                        request: Some(StorageListRequest {
                            root_id: root_id.clone(),
                            path: String::new(),
                            show_hidden: false,
                        }),
                    },
                    max_attempts: 1,
                    retry_delay_seconds: 0,
                    concurrency_key: None,
                    when: String::new(),
                    inputs: Default::default(),
                },
                WorkflowNode {
                    id: "recognize".into(),
                    name: "Identify".into(),
                    join: WorkflowJoin::All,
                    fail_policy: None,
                    timing: None,
                    action: WorkflowAction::RecognizeStorage { files: vec![] },
                    max_attempts: 1,
                    retry_delay_seconds: 0,
                    concurrency_key: None,
                    when: String::new(),
                    inputs: [("files".into(), "outputs['scan'].files".into())].into(),
                },
            ],
            edges: vec![WorkflowEdge {
                source: "scan".into(),
                target: "recognize".into(),
                condition: WorkflowCondition::Success,
            }],
            ..Default::default()
        })
        .unwrap();
    let result = engine.run_workflow(&workflow.id).await;
    let run = engine.workflow_runs().unwrap().remove(0);
    assert!(result.is_ok(), "{:?}", run.nodes);
    let output = &run.nodes[0].output.as_ref().unwrap().value;
    assert_eq!(output["files"].as_array().unwrap().len(), 1);
    let file = &output["files"][0];
    assert_eq!(file["path"], "Example.Show.2022.S02/E02.mkv");
    assert_eq!(file["root_id"], root_id);
    assert_eq!(file["root_revision"], connection.config.revision);
    let recognition = &run.nodes[1].output.as_ref().unwrap().value;
    assert_eq!(recognition["matches"][0]["file"], *file);
    assert_eq!(recognition["medias"][0]["id"], 42);
    assert_eq!(recognition["matches"][0]["season"], 2);
    assert_eq!(recognition["matches"][0]["episodes"], json!([2]));
    assert_eq!(recognition["unrecognized"], json!([]));
    let mut organization = workflow.clone();
    organization.id.clear();
    organization.name = "Copy remote video".into();
    organization.nodes[1].id = "preview".into();
    organization.nodes[1].action = WorkflowAction::PreviewStorageOrganization {
        files: vec![],
        target: None,
    };
    organization.nodes[1].inputs.insert(
        "target".into(),
        r#"{"root_id":"library","path":"","show_hidden":false}"#.into(),
    );
    organization.edges[0].target = "preview".into();
    organization.nodes.push(WorkflowNode {
        id: "copy".into(),
        name: "Copy".into(),
        action: WorkflowAction::TransferStorage {
            review: None,
            reviews: None,
        },
        inputs: [("reviews".into(), "outputs['preview'].reviews".into())].into(),
        ..workflow.nodes[1].clone()
    });
    organization.edges.push(WorkflowEdge {
        source: "preview".into(),
        target: "copy".into(),
        condition: WorkflowCondition::Success,
    });
    let organization = engine.save_workflow(organization).unwrap();
    let run_organization = || async {
        let job = engine.run_workflow(&organization.id).await.unwrap();
        engine
            .workflow_runs()
            .unwrap()
            .into_iter()
            .find(|run| run.id == job.id)
            .unwrap()
    };
    let copied = run_organization().await;
    let output = &copied.nodes[1].output.as_ref().unwrap().value;
    assert_eq!(
        output["reviews"][0]["request"]["target"]["name"], "Example Show.mkv",
        "{output}"
    );
    assert_eq!(output["unavailable"], json!([]));
    let transfer = &copied.nodes[2].output.as_ref().unwrap().value;
    assert_eq!(transfer["all_completed"], true);
    assert_eq!(transfer["transfers"][0]["state"], "completed");
    assert!(transfer["transfers"][0]["job_id"].is_string());
    let output_file = destination.join("Example Show.mkv");
    assert_eq!(std::fs::read(&output_file).unwrap(), b"fixture mkv\n");
    let collision = run_organization().await;
    let output = &collision.nodes[1].output.as_ref().unwrap().value;
    assert_eq!(output["reviews"], json!([]));
    assert_eq!(output["unavailable"], json!([]));
    assert_eq!(
        output["previously_organized"][0],
        copied.nodes[1].output.as_ref().unwrap().value["reviews"][0]["request"]["source"]
    );
    assert_eq!(
        collision.nodes[2].output.as_ref().unwrap().value["transfers"],
        json!([])
    );
    assert_eq!(std::fs::read(&output_file).unwrap(), b"fixture mkv\n");
    std::fs::remove_file(&output_file).unwrap();
    std::fs::remove_dir(&destination).unwrap();
    std::fs::remove_dir(library.join("TV")).unwrap();
    let mut preview_only = organization.clone();
    preview_only.id.clear();
    preview_only.name = "Preview missing directories".into();
    preview_only.nodes.pop();
    preview_only.edges.pop();
    let preview_only = engine.save_workflow(preview_only).unwrap();
    let job = engine.run_workflow(&preview_only.id).await.unwrap();
    let planned = engine
        .workflow_runs()
        .unwrap()
        .into_iter()
        .find(|run| run.id == job.id)
        .unwrap();
    let output = &planned.nodes[1].output.as_ref().unwrap().value;
    assert_eq!(
        output["reviews"][0]["request"]["target"]["directory"],
        "TV/Shows"
    );
    assert_eq!(output["reviews"][0]["organization_parent"], "");
    assert!(!library.join("TV").exists());
    let reviewed: StorageTransferReview =
        serde_json::from_value(output["reviews"][0].clone()).unwrap();
    let mut stale_item = reviewed.clone();
    stale_item.request.target.name = "Stale.mkv".into();
    stale_item.request.source.revision = "stale".into();
    let batch = engine
        .save_workflow(Workflow {
            name: "Copy reviewed batch with a stale file".into(),
            nodes: vec![WorkflowNode {
                action: WorkflowAction::TransferStorage {
                    review: None,
                    reviews: Some(vec![stale_item, reviewed.clone()]),
                },
                inputs: Default::default(),
                ..organization.nodes[2].clone()
            }],
            ..Default::default()
        })
        .unwrap();
    let job = engine.run_workflow(&batch.id).await.unwrap();
    let partial = engine
        .workflow_runs()
        .unwrap()
        .into_iter()
        .find(|run| run.id == job.id)
        .unwrap();
    let result = &partial.nodes[0].output.as_ref().unwrap().value;
    assert_eq!(result["all_completed"], false);
    assert_eq!(
        result["transfers"][0],
        json!({"index":0,"job_id":null,"state":"failed","error_code":"storage_changed"})
    );
    assert_eq!(result["transfers"][1]["state"], "completed");
    assert!(result["transfers"][1]["job_id"].is_string());
    assert_eq!(std::fs::read(&output_file).unwrap(), b"fixture mkv\n");
    assert!(!destination.join("Stale.mkv").exists());
    let error = engine
        .execute_storage_transfer(reviewed.clone())
        .await
        .unwrap_err();
    assert_eq!(error.code, "storage_exists");
    let created = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for (depth, directory) in ["/archive/", "/archive/TV/", "/archive/TV/Shows/"]
        .into_iter()
        .enumerate()
    {
        let created = created.clone();
        Mock::given(method("PROPFIND")).and(path(directory)).respond_with(move |_: &wiremock::Request| {
            let count = created.load(std::sync::atomic::Ordering::SeqCst);
            if count < depth {
                return ResponseTemplate::new(404);
            }
            let collection = |href: &str| format!(r#"<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#);
            let mut entries = collection(directory);
            if count > depth && depth < 2 {
                entries.push_str(&collection(["/archive/TV/", "/archive/TV/Shows/"][depth]));
            }
            ResponseTemplate::new(207).set_body_string(format!(r#"<d:multistatus xmlns:d="DAV:">{entries}</d:multistatus>"#))
        }).mount(&server).await;
    }
    for (depth, directory) in ["/archive/TV/", "/archive/TV/Shows/"]
        .into_iter()
        .enumerate()
    {
        let created = created.clone();
        Mock::given(method("MKCOL"))
            .and(path(directory))
            .respond_with(move |_: &wiremock::Request| {
                let advanced = created
                    .compare_exchange(
                        depth,
                        depth + 1,
                        std::sync::atomic::Ordering::SeqCst,
                        std::sync::atomic::Ordering::SeqCst,
                    )
                    .is_ok();
                ResponseTemplate::new(if advanced { 201 } else { 409 })
            })
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("PUT"))
        .and(path("/archive/TV/Shows/Example%20Show.mkv"))
        .and(header("if-none-match", "*"))
        .and(body_bytes(b"fixture mkv\n".to_vec()))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;
    let archive = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "Archive".into(),
                url: format!("{}/archive", server.uri()),
                ..connection.config.clone()
            },
            None,
        )
        .unwrap();
    let mut remote_preview = preview_only.clone();
    remote_preview.id.clear();
    remote_preview.name = "Preview remote destination".into();
    remote_preview.nodes[1].inputs.insert(
        "target".into(),
        json!({"root_id":format!("webdav:{}", archive.config.id), "path":""}).to_string(),
    );
    let remote_preview = engine.save_workflow(remote_preview).unwrap();
    let preview_job = engine.run_workflow(&remote_preview.id).await.unwrap();
    let planned_remote = engine
        .workflow_runs()
        .unwrap()
        .into_iter()
        .find(|run| run.id == preview_job.id)
        .unwrap();
    let remote_result = &planned_remote.nodes[1].output.as_ref().unwrap().value;
    assert_eq!(remote_result["unavailable"], json!([]));
    assert_eq!(remote_result["reviews"][0]["organization_parent"], "");
    assert_eq!(created.load(std::sync::atomic::Ordering::SeqCst), 0);
    let remote_review = serde_json::from_value(remote_result["reviews"][0].clone()).unwrap();
    let remote_job = engine
        .execute_storage_transfer(remote_review)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let job = engine
                .db
                .get::<moviepilot_core::models::Job>("jobs", &remote_job.id)
                .unwrap()
                .unwrap();
            if job.state != "running" {
                assert_eq!(job.state, "completed", "{:?}", job);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(created.load(std::sync::atomic::Ordering::SeqCst), 2);
    let stale = engine
        .save_workflow(Workflow {
            name: "Preview stale video".into(),
            nodes: vec![WorkflowNode {
                action: WorkflowAction::PreviewStorageOrganization {
                    files: vec![StorageFileDownloadRequest {
                        revision: "stale".into(),
                        ..serde_json::from_value(file.clone()).unwrap()
                    }],
                    target: Some(StorageListRequest {
                        root_id: "library".into(),
                        path: String::new(),
                        show_hidden: false,
                    }),
                },
                inputs: Default::default(),
                ..workflow.nodes[1].clone()
            }],
            ..Default::default()
        })
        .unwrap();
    let _ = engine.run_workflow(&stale.id).await;
    let stale_run = engine
        .workflow_runs()
        .unwrap()
        .into_iter()
        .find(|run| run.workflow_id == stale.id)
        .unwrap();
    assert_eq!(
        stale_run.nodes[0].error_code.as_deref(),
        Some("storage_changed")
    );
    assert!(stale_run.nodes[0].output.is_none());
    std::fs::rename(&library, profile.path().join("former-library")).unwrap();
    std::fs::create_dir(&library).unwrap();
    let error = engine.execute_storage_transfer(reviewed).await.unwrap_err();
    assert_eq!(error.code, "storage_changed");
    assert!(!library.join("TV").exists());
    let prior_results = result.clone();
    let mut checkpoint = partial;
    checkpoint.state = WorkflowRunState::Running;
    checkpoint.finished_at = None;
    checkpoint.nodes[0].state = WorkflowNodeState::Running;
    checkpoint.nodes[0].output = None;
    engine
        .db
        .put("workflow_runs", &checkpoint.id, &checkpoint)
        .unwrap();
    drop(engine);
    let restored = Engine::with_vault(
        &profile.path().join("profile"),
        Arc::new(MemoryVault::default()),
    )
    .unwrap();
    let interrupted = restored
        .workflow_runs()
        .unwrap()
        .into_iter()
        .find(|run| run.id == checkpoint.id)
        .unwrap();
    assert_eq!(interrupted.state, WorkflowRunState::Interrupted);
    restored
        .resume_workflow(
            &checkpoint.id,
            vec![WorkflowDecision {
                node_id: checkpoint.nodes[0].node_id.clone(),
                resolution: WorkflowResolution::Retry,
            }],
        )
        .unwrap();
    let resumed = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let run = restored
                .workflow_runs()
                .unwrap()
                .into_iter()
                .find(|run| run.id == checkpoint.id)
                .unwrap();
            if !matches!(
                run.state,
                WorkflowRunState::Queued | WorkflowRunState::Running
            ) {
                break run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(resumed.state, WorkflowRunState::Completed);
    assert_eq!(
        resumed.nodes[0].output.as_ref().unwrap().value,
        prior_results
    );
    assert!(!library.join("TV").exists());
    server.verify().await;
}

#[tokio::test]
async fn workflow_creates_and_preserves_webdav_nfo_with_conditional_put() {
    workflow_webdav_nfo(false, false).await;
}

#[tokio::test]
async fn workflow_writes_the_matched_episode_in_webdav_nfo() {
    workflow_webdav_nfo(true, true).await;
}

#[tokio::test]
async fn workflow_scrapes_episodes_from_the_show_nfo_alone() {
    workflow_webdav_nfo(true, false).await;
}

async fn workflow_webdav_nfo(tv: bool, episode_sidecar: bool) {
    use moviepilot_core::models::{Workflow, WorkflowAction, WorkflowJoin, WorkflowNode};
    let server = MockServer::start().await;
    let movie_nfo =
        r#"<movie><title>Example Film</title><uniqueid type="tmdb">42</uniqueid></movie>"#;
    let (stem, kind, metadata, expected) = if tv {
        (
            if episode_sidecar { "Unsorted" } else { "E02" },
            "tv",
            json!({"id":42,"name":"Example Film","first_air_date":"2022-01-01","poster_path":"/show.jpg","backdrop_path":"/show-backdrop.jpg"}),
            "<episodegroup>collection</episodegroup>",
        )
    } else {
        (
            "Unsorted",
            "movie",
            json!({"id":42,"title":"Example Film","release_date":"2022-01-01"}),
            "<title>Example Film</title>",
        )
    };
    let listing = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:href>/dav/</d:href>
        <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
      </d:response>
      <d:response><d:href>/dav/Example.Film.2022.mkv</d:href>
        <d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;movie-r1&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
      </d:response></d:multistatus>"#;
    let mut listing = listing.replace("Example.Film.2022", stem);
    {
        let suffix = if tv { "thumb" } else { "poster" };
        let image = format!(
            r#"<d:response><d:href>/dav/{stem}-{suffix}.jpg</d:href><d:propstat><d:prop><d:getcontentlength>24</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#
        );
        listing = listing.replace("</d:multistatus>", &format!("{image}</d:multistatus>"));
    }
    let directory = if tv {
        "/dav/Example.Film.2022/Season%201/"
    } else {
        "/dav/"
    };
    if tv {
        listing = listing.replace("/dav/", directory);
        let episode = "<episodedetails><season>1</season><episode>2</episode></episodedetails>";
        let episode_path = format!("{directory}{stem}.nfo");
        let show = r#"<tvshow><title>Example Film</title><tmdbid>42</tmdbid><episodegroup>collection</episodegroup></tvshow>"#;
        let show_path = "/dav/Example.Film.2022/tvshow.nfo";
        let nfo_entry = |path: &str, len| {
            format!(
                r#"<d:response><d:href>{path}</d:href><d:propstat><d:prop><d:getcontentlength>{len}</d:getcontentlength><d:getetag>&quot;tv-nfo&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#
            )
        };
        if episode_sidecar {
            listing = listing.replace(
                "</d:multistatus>",
                &format!(
                    "{}</d:multistatus>",
                    nfo_entry(&episode_path, episode.len())
                ),
            );
        }
        listing = listing.replace("</d:multistatus>", &format!(r#"<d:response><d:href>{directory}poster.jpg</d:href><d:propstat><d:prop><d:getcontentlength>24</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#));
        let show_folder = r#"<d:multistatus xmlns:d="DAV:">
          <d:response><d:href>/dav/Example.Film.2022/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
          <d:response><d:href>/dav/Example.Film.2022/poster.jpg</d:href><d:propstat><d:prop><d:getcontentlength>24</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
          <d:response><d:href>/dav/Example.Film.2022/fanart.jpg</d:href><d:propstat><d:prop><d:getcontentlength>24</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
          <d:response><d:href>/dav/Example.Film.2022/season01-poster.jpg</d:href><d:propstat><d:prop><d:getcontentlength>24</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        </d:multistatus>"#.replace("</d:multistatus>", &format!("{}</d:multistatus>", nfo_entry(show_path, show.len())));
        Mock::given(method("PROPFIND"))
            .and(path("/dav/Example.Film.2022/"))
            .respond_with(ResponseTemplate::new(207).set_body_string(show_folder))
            .mount(&server)
            .await;
        for (target, body) in [(episode_path.as_str(), episode), (show_path, show)] {
            if target == episode_path && !episode_sidecar {
                continue;
            }
            Mock::given(method("GET"))
                .and(path(target))
                .and(header("if-match", "\"tv-nfo\""))
                .respond_with(
                    ResponseTemplate::new(200)
                        .insert_header("etag", "\"tv-nfo\"")
                        .set_body_string(body),
                )
                .expect(2)
                .mount(&server)
                .await;
        }
    } else {
        let sidecar = format!(
            r#"<d:response><d:href>/dav/movie.nfo</d:href><d:propstat><d:prop><d:getcontentlength>{}</d:getcontentlength><d:getetag>&quot;movie-nfo&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#,
            movie_nfo.len()
        );
        listing = listing.replace("</d:multistatus>", &format!("{sidecar}</d:multistatus>"));
        Mock::given(method("GET"))
            .and(path("/dav/movie.nfo"))
            .and(header("if-match", "\"movie-nfo\""))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("etag", "\"movie-nfo\"")
                    .set_body_string(movie_nfo),
            )
            .expect(2)
            .mount(&server)
            .await;
    }
    Mock::given(method("PROPFIND"))
        .and(path(directory))
        .respond_with(ResponseTemplate::new(207).set_body_string(listing))
        .mount(&server)
        .await;
    Mock::given(path(format!("/search/{kind}")))
        .and(query_param("query", "Example Film"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"page":1,"total_pages":1,"total_results":1,
            "results":[metadata.clone()]})),
        )
        .mount(&server)
        .await;
    Mock::given(path(format!("/{kind}/42")))
        .respond_with(ResponseTemplate::new(200).set_body_json(metadata))
        .mount(&server)
        .await;
    if tv {
        Mock::given(path("/tv/42/episode_groups"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"id":42,"results":[{"id":"collection","name":"Collection","type":3,"group_count":1,"episode_count":2}]}),
            ))
            .mount(&server)
            .await;
        Mock::given(path("/tv/episode_group/collection"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"id":"collection","name":"Collection","type":3,"group_count":1,"episode_count":2,"show_id":42,
                    "groups":[{"id":"group-season","name":"Collected Season","order":1,"episodes":[
                        {"id":43,"season_number":4,"episode_number":5,"order":0,"name":"First Episode"},
                        {"id":44,"season_number":4,"episode_number":6,"order":1,"name":"Second Episode","still_path":"/episode.jpg"}
                    ]}]}),
            ))
            .expect(2)
            .mount(&server)
            .await;
    } else {
        Mock::given(path("/fanart/movies/42"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "movieposter": [{"url":"https://assets.fanart.tv/poster.jpg","lang":"en","likes":"1"}]
            })))
            .expect(1..=2)
            .mount(&server).await;
    }
    for status in [201, 412] {
        let destination = if tv { "season".into() } else { stem.to_owned() };
        Mock::given(method("PUT"))
            .and(path(format!("{directory}{destination}.nfo")))
            .and(header("if-none-match", "*"))
            .and(body_string_contains(expected))
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
            .up_to_n_times(1)
            .mount(&server)
            .await;
        if tv && !episode_sidecar {
            Mock::given(method("PUT"))
                .and(path(format!("{directory}{stem}.nfo")))
                .and(header("if-none-match", "*"))
                .and(body_string_contains("<episode>2</episode>"))
                .and(body_string_contains(expected))
                .respond_with(ResponseTemplate::new(status))
                .expect(1)
                .up_to_n_times(1)
                .mount(&server)
                .await;
        }
    }
    let profile = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.fanart_enable = !tv;
    settings.fanart_url = format!("{}/fanart", server.uri());
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "workflow-fixture").unwrap();
    engine
        .set_secret("fanart_api_key", "fixture-fanart")
        .unwrap();
    let connection = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "DAV".into(),
                kind: "webdav".into(),
                url: format!("{}/dav", server.uri()),
                base_path: String::new(),
                enabled: true,
            },
            None,
        )
        .unwrap();
    let listed = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: connection.config.id,
            path: if tv {
                "Example.Film.2022/Season 1".into()
            } else {
                String::new()
            },
        })
        .await
        .unwrap();
    let video = listed
        .entries
        .iter()
        .find(|entry| entry.path.ends_with(".mkv"))
        .unwrap();
    let workflow = engine
        .save_workflow(Workflow {
            name: "Save NFO".into(),
            nodes: vec![WorkflowNode {
                id: "scrape".into(),
                name: "Scrape".into(),
                join: WorkflowJoin::All,
                fail_policy: None,
                timing: None,
                action: WorkflowAction::ScrapeWebdav {
                    artwork: true,
                    files: vec![StorageFileDownloadRequest {
                        root_id: listed.root.id,
                        root_revision: listed.root.revision,
                        path: video.path.clone(),
                        revision: video.revision.clone(),
                    }],
                },
                max_attempts: 1,
                retry_delay_seconds: 0,
                concurrency_key: None,
                when: String::new(),
                inputs: Default::default(),
            }],
            ..Default::default()
        })
        .unwrap();
    for (created, preserved) in [(1, 0), (0, 1)] {
        let job = engine.run_workflow(&workflow.id).await.unwrap();
        let run = engine
            .workflow_runs()
            .unwrap()
            .into_iter()
            .find(|run| run.id == job.id)
            .unwrap();
        let output = &run.nodes[0].output.as_ref().unwrap().value;
        let written = if tv && !episode_sidecar { 2 } else { 1 };
        assert_eq!(output["created"], created * written);
        assert_eq!(
            output["preserved"],
            if tv {
                preserved * written + if episode_sidecar { 5 } else { 4 }
            } else {
                preserved + 1
            }
        );
        assert_eq!(output["unresolved"], json!([]));
        assert_eq!(output["files"].as_array().unwrap().len(), 1);
        assert_eq!(output["music_failures"], json!([]));
        assert_eq!(output["music_scraped"], json!([]));
    }
    server.verify().await;
    assert!(!server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .any(|request| request.method.as_str() == "GET"
            && request.url.path().starts_with("/dav/")
            && !request.url.path().ends_with(".nfo")));
}

async fn remote_copy(to_webdav: bool, through_workflow: bool) {
    use moviepilot_core::models::{
        Workflow, WorkflowAction, WorkflowJoin, WorkflowNode, WorkflowRunState,
    };
    use moviepilot_core::storage_browser::{
        StorageFileDownloadRequest, StorageTransferMode, StorageTransferRequest,
        StorageTransferTarget,
    };
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .respond_with(ResponseTemplate::new(207).set_body_string(XML))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/dav/movie.txt"))
        .and(header("if-match", "\"movie-r1\""))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"movie-r1\"")
                .set_body_bytes(b"movie notes\n"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let profile = tempdir().unwrap();
    let library = profile.path().join("library");
    std::fs::create_dir(&library).unwrap();
    let engine = Engine::with_vault(
        &profile.path().join("profile"),
        Arc::new(MemoryVault::default()),
    )
    .unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into();
    engine.save_settings(settings).unwrap();
    let connection = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "DAV".into(),
                kind: "webdav".into(),
                url: format!("{}/dav", server.uri()),
                base_path: String::new(),
                enabled: true,
            },
            None,
        )
        .unwrap();
    let page = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: connection.config.id,
            path: String::new(),
        })
        .await
        .unwrap();
    let entry = page
        .entries
        .into_iter()
        .find(|entry| entry.name == "movie.txt")
        .unwrap();
    let target_server = MockServer::start().await;
    let target_id = if to_webdav {
        Mock::given(method("PROPFIND"))
            .and(path("/dav/"))
            .respond_with(ResponseTemplate::new(207).set_body_string(XML))
            .mount(&target_server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/dav/copied.txt"))
            .and(header("if-none-match", "*"))
            .and(body_bytes(b"movie notes\n".to_vec()))
            .respond_with(ResponseTemplate::new(201))
            .expect(1)
            .mount(&target_server)
            .await;
        let target = engine
            .save_storage_connection(
                StorageConnectionConfig {
                    id: String::new(),
                    revision: String::new(),
                    name: "Archive DAV".into(),
                    kind: "webdav".into(),
                    url: format!("{}/dav", target_server.uri()),
                    base_path: String::new(),
                    enabled: true,
                },
                None,
            )
            .unwrap();
        format!("webdav:{}", target.config.id)
    } else {
        "library".into()
    };
    let destination = engine
        .storage_roots()
        .unwrap()
        .into_iter()
        .find(|root| root.id == target_id)
        .unwrap();
    let request = StorageTransferRequest {
        source: StorageFileDownloadRequest {
            root_id: page.root.id,
            root_revision: page.root.revision,
            path: entry.path,
            revision: entry.revision,
        },
        target: StorageTransferTarget {
            root_id: destination.id,
            root_revision: destination.revision,
            directory: String::new(),
            name: "copied.txt".into(),
        },
        mode: StorageTransferMode::Copy,
    };
    let mut move_request = request.clone();
    move_request.mode = StorageTransferMode::Move;
    let move_preview = engine.preview_storage_transfer(move_request.clone()).await;
    if to_webdav {
        assert_eq!(move_preview.unwrap_err().code, "storage_transfer_source");
    } else {
        assert!(matches!(
            move_preview.unwrap().request.mode,
            StorageTransferMode::Move
        ));
    }
    let review = engine.preview_storage_transfer(request).await.unwrap();
    let job_id = if through_workflow {
        let mut stale = review.clone();
        stale.revision = "stale".into();
        let mut job_id = None;
        for (review, expected) in [(stale, false), (review, true)] {
            let workflow = engine
                .save_workflow(Workflow {
                    name: "Copy reviewed archive file".into(),
                    nodes: vec![WorkflowNode {
                        id: "archive".into(),
                        name: "Archive".into(),
                        action: WorkflowAction::TransferStorage {
                            review: None,
                            reviews: None,
                        },
                        join: WorkflowJoin::All,
                        fail_policy: None,
                        timing: None,
                        max_attempts: 1,
                        retry_delay_seconds: 0,
                        concurrency_key: None,
                        when: String::new(),
                        inputs: [("review".into(), serde_json::to_string(&review).unwrap())].into(),
                    }],
                    ..Default::default()
                })
                .unwrap();
            let result = engine.run_workflow(&workflow.id).await;
            let run = engine
                .workflow_runs()
                .unwrap()
                .into_iter()
                .find(|run| run.workflow_id == workflow.id)
                .unwrap();
            if expected {
                result.unwrap();
                assert_eq!(run.state, WorkflowRunState::Completed);
                job_id = Some(
                    run.nodes[0].output.as_ref().unwrap().value["job_id"]
                        .as_str()
                        .unwrap()
                        .to_owned(),
                );
            } else {
                assert_eq!(run.state, WorkflowRunState::Failed);
                assert_eq!(run.nodes[0].error_code.as_deref(), Some("storage_changed"));
            }
        }
        job_id.unwrap()
    } else {
        engine.execute_storage_transfer(review).await.unwrap().id
    };
    tokio::time::timeout(std::time::Duration::from_secs(8), async {
        loop {
            let status = engine
                .db
                .get::<moviepilot_core::models::Job>("jobs", &job_id)
                .unwrap()
                .unwrap();
            if !matches!(status.state.as_str(), "queued" | "pending" | "running") {
                assert_eq!(status.state, "completed", "{}", status.detail);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    if to_webdav {
        assert!(!library.join("copied.txt").exists());
        let source_requests = server.received_requests().await.unwrap();
        assert!(source_requests
            .iter()
            .all(|request| matches!(request.method.as_str(), "PROPFIND" | "GET")));
    } else {
        assert_eq!(
            std::fs::read(library.join("copied.txt")).unwrap(),
            b"movie notes\n"
        );
    }
}

#[tokio::test]
async fn alist_go_pages_at_the_configured_root_and_downloads_without_forwarding_the_login_token() {
    let server = MockServer::start().await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    let saved = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "AListGo NAS".into(),
                kind: "alistgo".into(),
                url: format!("{}/media", server.uri()),
                base_path: "Filme 电影".into(),
                enabled: true,
            },
            Some(StorageConnectionCredentials {
                username: "reader".into(),
                password: password.clone(),
            }),
        )
        .unwrap();
    Mock::given(method("POST"))
        .and(path("/media/api/auth/login"))
        .and(body_json(json!({"username":"reader","password":password})))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"code":200,"data":{"token":"login-token"}})),
        )
        .expect(8)
        .mount(&server)
        .await;
    for (page, item) in [
        (
            1,
            json!({"name":"clip.txt","is_dir":false,"size":5,"modified":"2026-11-23T00:00:00Z"}),
        ),
        (2, json!({"name":"Folder","is_dir":true,"size":0})),
    ] {
        Mock::given(method("POST"))
            .and(path("/media/api/fs/list"))
            .and(header("authorization", "login-token"))
            .and(body_json(
                json!({"path":"/Filme 电影","page":page,"per_page":500,"refresh":false}),
            ))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"code":200,"data":{"content":[item],"total":2}})),
            )
            .expect(4)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/media/api/fs/get"))
        .and(header("authorization", "login-token"))
        .and(body_json(json!({"path":"/Filme 电影/clip.txt"})))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"code":200,"data":{"raw_url":"","sign":"fixture"}})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/media/d/Filme%20%E7%94%B5%E5%BD%B1/clip.txt"))
        .and(wiremock::matchers::query_param("sign", "fixture"))
        .and(wiremock::matchers::header_exists("accept-encoding"))
        .respond_with(ResponseTemplate::new(200).set_body_string("hello"))
        .expect(1)
        .mount(&server)
        .await;
    engine
        .test_storage_connection(&saved.config.id)
        .await
        .unwrap();
    let page = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: saved.config.id.clone(),
            path: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(page.root.id, format!("alistgo:{}", saved.config.id));
    assert!(!page.root.read_only);
    assert_eq!(page.entries[0].name, "Folder");
    assert_eq!(page.entries[1].name, "clip.txt");
    let file = engine
        .download_storage_remote_file(StorageRemoteFileDownloadRequest {
            connection_id: saved.config.id,
            path: "clip.txt".into(),
            revision: page.entries[1].revision.clone(),
        })
        .await
        .unwrap();
    assert_eq!(file.data, "aGVsbG8=");
    assert!(!server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .find(|request| request.method.as_str() == "GET")
        .unwrap()
        .headers
        .contains_key("authorization"));
    Mock::given(method("POST"))
        .and(path("/media/api/fs/list"))
        .and(header("authorization", "login-token"))
        .and(body_json(
            json!({"path":"/Filme 电影","page":1,"per_page":500,"refresh":true}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"code":200,"data":{"content":[
            {"name":"clip.txt","is_dir":false,"size":5,"modified":"2026-11-23T00:00:00Z"},
            {"name":"Folder","is_dir":true,"size":0}
        ],"total":2}}),
        ))
        .expect(5)
        .mount(&server)
        .await;
    for (route, body) in [
        ("mkdir", json!({"path":"/Filme 电影/New"})),
        (
            "rename",
            json!({"path":"/Filme 电影/clip.txt","name":"new.txt","overwrite":false,"follow_seed":false}),
        ),
        (
            "remove",
            json!({"dir":"/Filme 电影","names":["clip.txt"],"follow_seed":false}),
        ),
    ] {
        Mock::given(method("POST"))
            .and(path(format!("/media/api/fs/{route}")))
            .and(header("authorization", "login-token"))
            .and(body_json(body))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":200})))
            .expect(1)
            .mount(&server)
            .await;
    }
    let error = engine
        .create_storage_remote_directory(StorageCreateDirectoryRequest {
            root_id: page.root.id.clone(),
            root_revision: page.root.revision.clone(),
            path: String::new(),
            name: "folder".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code, "storage_exists");
    engine
        .create_storage_remote_directory(StorageCreateDirectoryRequest {
            root_id: page.root.id.clone(),
            root_revision: page.root.revision.clone(),
            path: String::new(),
            name: "New".into(),
        })
        .await
        .unwrap();
    engine
        .rename_storage_remote_entry(StorageRenameRequest {
            root_id: page.root.id.clone(),
            root_revision: page.root.revision.clone(),
            path: "clip.txt".into(),
            revision: page.entries[1].revision.clone(),
            name: "new.txt".into(),
        })
        .await
        .unwrap();
    let review = engine
        .preview_storage_remote_delete(StorageListRequest {
            root_id: page.root.id.clone(),
            path: "clip.txt".into(),
            show_hidden: false,
        })
        .await
        .unwrap();
    assert_eq!(review.files, 1);
    let deletion = engine
        .delete_storage_remote_entry(StorageDeleteRequest {
            root_id: page.root.id,
            root_revision: page.root.revision,
            path: review.path,
            revision: review.revision,
            confirmed: true,
        })
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let latest = engine
                .db
                .get::<moviepilot_core::models::Job>("jobs", &deletion.id)
                .unwrap()
                .unwrap();
            if !matches!(latest.state.as_str(), "queued" | "pending" | "running") {
                assert_eq!(latest.state, "completed");
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    server.verify().await;
}

#[tokio::test]
async fn alist_requires_the_server_to_proxy_external_downloads() {
    let server = MockServer::start().await;
    let external = MockServer::start().await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let saved = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "OpenList".into(),
                kind: "alist".into(),
                url: server.uri(),
                base_path: String::new(),
                enabled: true,
            },
            None,
        )
        .unwrap();
    Mock::given(method("POST")).and(path("/api/fs/list"))
        .and(body_json(json!({"path":"/","page":1,"per_page":500,"refresh":false})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":200,"data":{"content":[
            {"name":"direct.txt","is_dir":false,"size":5}, {"name":"redirect.txt","is_dir":false,"size":5}
        ],"total":2}})))
        .mount(&server).await;
    for (name, destination) in [
        ("direct.txt", format!("{}/file", external.uri())),
        ("redirect.txt", "/proxy/redirect".into()),
    ] {
        Mock::given(method("POST"))
            .and(path("/api/fs/get"))
            .and(body_json(json!({"path":format!("/{name}")})))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"code":200,"data":{"raw_url":destination}})),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/proxy/redirect"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{}/file", external.uri()).as_str()),
        )
        .expect(1)
        .mount(&server)
        .await;
    let page = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: saved.config.id.clone(),
            path: String::new(),
        })
        .await
        .unwrap();
    for entry in page.entries {
        let error = engine
            .download_storage_remote_file(StorageRemoteFileDownloadRequest {
                connection_id: saved.config.id.clone(),
                path: entry.path,
                revision: entry.revision,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, "storage_remote_proxy");
    }
    assert!(external.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn webdav_roots_list_and_download_with_vault_credentials() {
    let server = MockServer::start().await;
    let password = uuid::Uuid::new_v4().simple().to_string();
    let auth = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("user:{password}"))
    );
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .and(header("depth", "1"))
        .and(header("authorization", auth.as_str()))
        .respond_with(ResponseTemplate::new(207).set_body_string(XML))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/dav/movie.txt"))
        .and(header("authorization", auth.as_str()))
        .and(header("if-match", "\"movie-r1\""))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"movie-r1\"")
                .set_body_bytes(b"movie notes\n"),
        )
        .mount(&server)
        .await;

    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let saved = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "NAS".into(),
                kind: "webdav".into(),
                url: server.uri(),
                base_path: "dav".into(),
                enabled: true,
            },
            Some(StorageConnectionCredentials {
                username: "user".into(),
                password,
            }),
        )
        .unwrap();
    assert!(saved.credential_saved);
    let root = engine
        .storage_roots()
        .unwrap()
        .into_iter()
        .find(|root| matches!(root.kind, StorageRootKind::Remote))
        .unwrap();
    assert!(!root.read_only);
    assert!(root.path.ends_with("/dav"));

    let page = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: saved.config.id.clone(),
            path: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(page.entries.len(), 2);
    assert_eq!(page.entries[0].name, "Movies");
    let file = page
        .entries
        .iter()
        .find(|entry| entry.name == "movie.txt")
        .unwrap();

    let download = engine
        .download_storage_remote_file(StorageRemoteFileDownloadRequest {
            connection_id: saved.config.id,
            path: file.path.clone(),
            revision: file.revision.clone(),
        })
        .await
        .unwrap();
    assert_eq!(download.name, "movie.txt");
    assert_eq!(download.size, 12);
    assert_eq!(download.mime_type, "text/plain");
}

#[tokio::test]
async fn webdav_rejects_unsafe_targets_before_network() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let error = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "unsafe".into(),
                kind: "webdav".into(),
                url: "https://example.test/path?secret=1".into(),
                base_path: "../outside".into(),
                enabled: true,
            },
            None,
        )
        .unwrap_err();
    assert_eq!(error.code, "configuration");
}

fn connection(
    engine: &Engine,
    server: &MockServer,
) -> moviepilot_core::storage_browser::StorageConnection {
    engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "DAV".into(),
                kind: "webdav".into(),
                url: server.uri(),
                base_path: "dav".into(),
                enabled: true,
            },
            None,
        )
        .unwrap()
}

async fn listing(server: &MockServer, body: &str) {
    Mock::given(method("PROPFIND"))
        .respond_with(ResponseTemplate::new(207).set_body_string(body))
        .mount(server)
        .await;
}

async fn file_request(engine: &Engine, id: &str) -> StorageRemoteFileDownloadRequest {
    let entry = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: id.into(),
            path: String::new(),
        })
        .await
        .unwrap()
        .entries
        .into_iter()
        .find(|entry| entry.name == "movie.txt")
        .unwrap();
    StorageRemoteFileDownloadRequest {
        connection_id: id.into(),
        path: entry.path,
        revision: entry.revision,
    }
}

#[tokio::test]
async fn conditional_reads_reject_failed_preconditions_changed_response_tags_and_truncation() {
    for (status, etag, content) in [
        (412, "\"movie-r1\"", ""),
        (200, "\"movie-r2\"", "movie notes\n"),
        (200, "\"movie-r1\"", "short"),
    ] {
        let server = MockServer::start().await;
        listing(&server, XML).await;
        Mock::given(method("GET"))
            .and(header("if-match", "\"movie-r1\""))
            .respond_with(
                ResponseTemplate::new(status)
                    .insert_header("etag", etag)
                    .set_body_string(content),
            )
            .expect(1)
            .mount(&server)
            .await;
        let root = tempdir().unwrap();
        let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
        let saved = connection(&engine, &server);
        let request = file_request(&engine, &saved.config.id).await;
        assert_eq!(
            engine
                .download_storage_remote_file(request)
                .await
                .unwrap_err()
                .code,
            "storage_changed"
        );
    }
}

#[tokio::test]
async fn file_snapshot_is_rechecked_after_transfer_without_a_strong_validator() {
    for weak in [false, true] {
        let server = MockServer::start().await;
        let initial = if weak {
            XML.replace("&quot;movie-r1&quot;", "W/&quot;movie-r1&quot;")
        } else {
            XML.replace("<d:getetag>&quot;movie-r1&quot;</d:getetag>", "")
        };
        listing(&server, &initial).await;
        let root = tempdir().unwrap();
        let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
        let saved = connection(&engine, &server);
        let request = file_request(&engine, &saved.config.id).await;
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let reads = calls.clone();
        server.reset().await;
        Mock::given(method("PROPFIND"))
            .respond_with(move |_: &wiremock::Request| {
                let next = if reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    initial.clone()
                } else {
                    initial.replace(
                        "<d:getcontentlength>12</d:getcontentlength>",
                        "<d:getcontentlength>13</d:getcontentlength>",
                    )
                };
                ResponseTemplate::new(207).set_body_string(next)
            })
            .expect(2)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(|request: &wiremock::Request| !request.headers.contains_key("if-match"))
            .respond_with(ResponseTemplate::new(200).set_body_string("movie notes\n"))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(
            engine
                .download_storage_remote_file(request)
                .await
                .unwrap_err()
                .code,
            "storage_changed"
        );
    }
}

#[tokio::test]
async fn connection_changes_invalidate_listings_and_previously_reviewed_file_handles() {
    let server = MockServer::start().await;
    listing(&server, XML).await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut saved = connection(&engine, &server);
    let request = file_request(&engine, &saved.config.id).await;
    saved.config.name = "Changed DAV".into();
    engine
        .save_storage_connection(saved.config.clone(), None)
        .unwrap();
    assert_eq!(
        engine
            .download_storage_remote_file(request)
            .await
            .unwrap_err()
            .code,
        "storage_changed"
    );
    server.reset().await;
    Mock::given(method("PROPFIND"))
        .respond_with(
            ResponseTemplate::new(207)
                .set_body_string(XML)
                .set_delay(std::time::Duration::from_millis(100)),
        )
        .mount(&server)
        .await;
    let mut saved = engine.storage_connections().unwrap().remove(0);
    let job_engine = engine.clone();
    let id = saved.config.id.clone();
    let pending = tokio::spawn(async move {
        job_engine
            .storage_remote_list(StorageRemoteListRequest {
                connection_id: id,
                path: String::new(),
            })
            .await
    });
    // Observe actual admission of the request rather than relying on a timer.
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if !server.received_requests().await.unwrap().is_empty() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("The WebDAV request was not admitted");
    saved.config.enabled = false;
    engine.save_storage_connection(saved.config, None).unwrap();
    assert_eq!(
        pending.await.unwrap().unwrap_err().code,
        "storage_connection_changed"
    );
}

#[tokio::test]
async fn remote_previews_share_the_command_boundary_and_enforce_image_and_root_revisions() {
    let server = MockServer::start().await;
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(3, 2)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = png.into_inner();
    let xml = XML.replace("movie.txt", "cover.png").replace(
        "<d:getcontentlength>12</d:getcontentlength>",
        &format!("<d:getcontentlength>{}</d:getcontentlength>", png.len()),
    );
    listing(&server, &xml).await;
    Mock::given(method("GET"))
        .and(path("/dav/cover.png"))
        .and(header("if-match", "\"movie-r1\""))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"movie-r1\"")
                .set_body_bytes(png),
        )
        .expect(1)
        .mount(&server)
        .await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let saved = connection(&engine, &server);
    let page = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: saved.config.id,
            path: String::new(),
        })
        .await
        .unwrap();
    let file = page
        .entries
        .iter()
        .find(|entry| entry.name == "cover.png")
        .unwrap();
    let mut request = StorageImagePreviewRequest {
        root_id: page.root.id,
        root_revision: page.root.revision,
        path: file.path.clone(),
        revision: file.revision.clone(),
    };
    let result = engine
        .execute(
            moviepilot_core::commands::CommandRequest::PreviewStorageImage {
                request: request.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(result["mime_type"], "image/png");
    assert_eq!(result["width"], 3);
    assert_eq!(result["height"], 2);
    request.root_revision = "stale".into();
    assert_eq!(
        engine
            .preview_storage_remote_image(request)
            .await
            .unwrap_err()
            .code,
        "storage_changed"
    );
}

#[tokio::test]
async fn failed_properties_and_non_dav_responses_do_not_pass_connection_tests() {
    for (status, body) in [
        (200, "<html>Login</html>".to_owned()),
        (
            207,
            XML.replace("HTTP/1.1 200 OK", "HTTP/1.1 403 Forbidden"),
        ),
        (207, "<multistatus></multistatus>".to_owned()),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("PROPFIND"))
            .respond_with(ResponseTemplate::new(status).set_body_string(body))
            .mount(&server)
            .await;
        let root = tempdir().unwrap();
        let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
        let saved = connection(&engine, &server);
        assert!(engine
            .test_storage_connection(&saved.config.id)
            .await
            .is_err());
    }
}

#[tokio::test]
async fn encoded_root_segments_are_not_double_encoded_and_local_writes_ignore_remote_roots() {
    let server = MockServer::start().await;
    let xml = XML.replace("/dav", "/my%20dav/dav");
    Mock::given(method("PROPFIND"))
        .and(path("/my%20dav/dav/"))
        .respond_with(ResponseTemplate::new(207).set_body_string(xml))
        .expect(1)
        .mount(&server)
        .await;
    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(MemoryVault::default())).unwrap();
    let saved = connection(&engine, &server);
    let mut config = saved.config;
    config.url = format!("{}/my%20dav", server.uri());
    let saved = engine.save_storage_connection(config, None).unwrap();
    assert_eq!(
        engine
            .storage_remote_list(StorageRemoteListRequest {
                connection_id: saved.config.id,
                path: String::new()
            })
            .await
            .unwrap()
            .entries
            .len(),
        2
    );
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_string_lossy().into();
    engine.save_settings(settings).unwrap();
    std::fs::write(library.path().join("before.txt"), "kept").unwrap();
    let page = engine
        .storage_list(moviepilot_core::storage_browser::StorageListRequest {
            root_id: "library".into(),
            path: String::new(),
            show_hidden: false,
        })
        .unwrap();
    let file = &page.entries[0];
    engine
        .rename_storage_entry(moviepilot_core::storage_browser::StorageRenameRequest {
            root_id: page.root.id,
            root_revision: page.root.revision,
            path: file.path.clone(),
            revision: file.revision.clone(),
            name: "after.txt".into(),
        })
        .unwrap();
    assert!(library.path().join("after.txt").is_file());
}

#[tokio::test]
async fn missing_remote_vault_items_do_not_block_local_browsing_or_rename() {
    let server = MockServer::start().await;
    let profile = tempdir().unwrap();
    let library = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(profile.path(), vault.clone()).unwrap();
    let saved = connection(&engine, &server);
    let password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .save_storage_connection(
            saved.config,
            Some(StorageConnectionCredentials {
                username: "user".into(),
                password,
            }),
        )
        .unwrap();
    vault.0.lock().unwrap().clear();
    assert!(!engine.storage_connections().unwrap()[0].credential_saved);
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_string_lossy().into();
    engine.save_settings(settings).unwrap();
    std::fs::write(library.path().join("before.txt"), "kept").unwrap();
    let page = engine
        .storage_list(moviepilot_core::storage_browser::StorageListRequest {
            root_id: "library".into(),
            path: String::new(),
            show_hidden: false,
        })
        .unwrap();
    let file = &page.entries[0];
    engine
        .rename_storage_entry(moviepilot_core::storage_browser::StorageRenameRequest {
            root_id: page.root.id,
            root_revision: page.root.revision,
            path: file.path.clone(),
            revision: file.revision.clone(),
            name: "after.txt".into(),
        })
        .unwrap();
    assert!(library.path().join("after.txt").is_file());
}

#[tokio::test]
async fn webdav_mkdir_rename_and_delete_honor_revisions_and_overwrite_guards() {
    let server = MockServer::start().await;
    listing(&server, XML).await;
    Mock::given(method("MKCOL"))
        .and(path("/dav/Shows/"))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("MOVE"))
        .and(path("/dav/movie.txt"))
        .and(header("overwrite", "F"))
        .and(header("if-match", "\"movie-r1\""))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/dav/movie.txt"))
        .and(header("if-match", "\"movie-r1\""))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let saved = connection(&engine, &server);
    let remote = engine
        .storage_roots()
        .unwrap()
        .into_iter()
        .find(|root| matches!(root.kind, StorageRootKind::Remote))
        .unwrap();
    engine
        .create_storage_remote_directory(StorageCreateDirectoryRequest {
            root_id: remote.id.clone(),
            root_revision: remote.revision.clone(),
            path: String::new(),
            name: "Shows".into(),
        })
        .await
        .unwrap();
    let page = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: saved.config.id.clone(),
            path: String::new(),
        })
        .await
        .unwrap();
    let file = page
        .entries
        .iter()
        .find(|entry| entry.name == "movie.txt")
        .unwrap();
    engine
        .rename_storage_remote_entry(StorageRenameRequest {
            root_id: remote.id.clone(),
            root_revision: remote.revision.clone(),
            path: file.path.clone(),
            revision: file.revision.clone(),
            name: "notes.txt".into(),
        })
        .await
        .unwrap();
    let review = engine
        .preview_storage_remote_delete(StorageListRequest {
            root_id: remote.id.clone(),
            path: file.path.clone(),
            show_hidden: true,
        })
        .await
        .unwrap();
    assert_eq!((review.files, review.directories), (1, 0));
    let job = engine
        .delete_storage_remote_entry(StorageDeleteRequest {
            root_id: remote.id,
            root_revision: remote.revision,
            path: review.path,
            revision: review.revision,
            confirmed: true,
        })
        .unwrap();
    let mut completed = false;
    for _ in 0..50 {
        let latest = engine
            .db
            .get::<moviepilot_core::models::Job>("jobs", &job.id)
            .unwrap()
            .unwrap();
        if !matches!(latest.state.as_str(), "queued" | "pending" | "running") {
            assert_eq!(latest.state, "completed");
            completed = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(completed, "remote deletion job did not complete");
    server.verify().await;
}

#[tokio::test]
async fn webdav_mkdir_rejects_existing_collections_without_overwrite() {
    let server = MockServer::start().await;
    listing(&server, XML).await;
    Mock::given(method("MKCOL"))
        .and(path("/dav/Movies/"))
        .respond_with(ResponseTemplate::new(405))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let saved = connection(&engine, &server);
    let remote = engine
        .storage_roots()
        .unwrap()
        .into_iter()
        .find(|root| matches!(root.kind, StorageRootKind::Remote))
        .unwrap();
    assert_eq!(
        engine
            .create_storage_remote_directory(StorageCreateDirectoryRequest {
                root_id: format!("webdav:{}", saved.config.id),
                root_revision: remote.revision,
                path: String::new(),
                name: "Movies".into(),
            })
            .await
            .unwrap_err()
            .code,
        "storage_exists"
    );
}

#[tokio::test]
async fn oversized_files_fail_before_transfer_and_invalid_images_are_not_previewed() {
    let server = MockServer::start().await;
    listing(
        &server,
        &XML.replace(
            "<d:getcontentlength>12</d:getcontentlength>",
            "<d:getcontentlength>17825792</d:getcontentlength>",
        ),
    )
    .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let saved = connection(&engine, &server);
    let request = file_request(&engine, &saved.config.id).await;
    assert_eq!(
        engine
            .download_storage_remote_file(request)
            .await
            .unwrap_err()
            .code,
        "storage_download_size"
    );
    server.verify().await;
    server.reset().await;
    listing(&server, &XML.replace("movie.txt", "not-an-image.png")).await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("movie notes\n"))
        .expect(1)
        .mount(&server)
        .await;
    let page = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: saved.config.id,
            path: String::new(),
        })
        .await
        .unwrap();
    let entry = page
        .entries
        .iter()
        .find(|entry| entry.name == "not-an-image.png")
        .unwrap();
    let request = StorageImagePreviewRequest {
        root_id: page.root.id,
        root_revision: page.root.revision,
        path: entry.path.clone(),
        revision: entry.revision.clone(),
    };
    assert_eq!(
        engine
            .preview_storage_remote_image(request)
            .await
            .unwrap_err()
            .code,
        "storage_image"
    );
}
