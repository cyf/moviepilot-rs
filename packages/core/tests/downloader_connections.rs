use moviepilot_core::{
    downloads::connections::*, models::*, vault::Vault, AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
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
            .filter(|v| !v.is_empty())
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing isolated credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn media() -> Media {
    serde_json::from_value(json!({"id":42,"kind":"movie","title":"A Film","original_title":"A Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8})).unwrap()
}
fn hash(n: u32) -> String {
    format!("{n:040x}")
}
fn config(name: &str, url: &str) -> DownloaderConfig {
    DownloaderConfig {
        id: String::new(),
        revision: String::new(),
        name: name.into(),
        kind: DownloaderKind::Qbittorrent,
        url: url.into(),
        username: format!("{name}-account"),
        enabled: true,
        download_directory: Some(format!("/{name}/电影")),
        path_mappings: vec![],
    }
}
fn torrent(n: u32, source: &str) -> Value {
    json!({"hash":hash(n),"name":"A.Film.2026.mkv","state":"uploading","progress":1.,"category":"moviepilot","tags":"","content_path":source,"size":5})
}
struct Fixture {
    root: TempDir,
    engine: Arc<Engine>,
    vault: Arc<MemoryVault>,
    a: MockServer,
    b: MockServer,
    first: DownloaderConfig,
    second: DownloaderConfig,
    first_password: String,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempdir().unwrap();
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        let a = MockServer::start().await;
        let b = MockServer::start().await;
        let mut settings = engine.settings().unwrap();
        settings.prowlarr_url = a.uri();
        settings.qbittorrent_url = a.uri();
        settings.qbittorrent_username = "legacy".into();
        settings.library_path = root.path().join("Library").to_string_lossy().into_owned();
        engine.save_settings(settings).unwrap();
        engine
            .set_secret("prowlarr_key", "isolated-indexer-secret")
            .unwrap();
        let legacy_password = uuid::Uuid::new_v4().simple().to_string();
        let first_password = uuid::Uuid::new_v4().simple().to_string();
        let second_password = uuid::Uuid::new_v4().simple().to_string();
        engine
            .set_secret("qbittorrent_password", &legacy_password)
            .unwrap();
        let first = engine
            .save_downloader_connection(config("First", &a.uri()), Some(first_password.clone()))
            .unwrap()
            .config;
        let second = engine
            .save_downloader_connection(config("Second", &b.uri()), Some(second_password.clone()))
            .unwrap()
            .config;
        for (server, expected, secret) in [
            (&a, "First-account", first_password.clone()),
            (&b, "Second-account", second_password.clone()),
        ] {
            let legacy_password = legacy_password.clone();
            Mock::given(path("/api/v2/auth/login"))
                .respond_with(move |r: &wiremock::Request| {
                    let fields = fields(r);
                    if fields.get("username").map(String::as_str) == Some("legacy") {
                        assert_eq!(fields.get("password").unwrap(), &legacy_password);
                    } else {
                        assert_eq!(fields.get("username").unwrap(), expected);
                        assert_eq!(fields.get("password").unwrap(), &secret);
                    }
                    ResponseTemplate::new(200).set_body_string("Ok.")
                })
                .mount(server)
                .await;
            Mock::given(path("/api/v2/torrents/add"))
                .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
                .mount(server)
                .await;
        }
        Self {
            root,
            engine,
            vault,
            a,
            b,
            first,
            second,
            first_password,
        }
    }
    async fn release(&self, n: u32) -> String {
        Mock::given(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"guid":format!("resource-{n}"),"title":"A.Film.2026.1080p.WEB-DL","downloadUrl":format!("magnet:?xt=urn:btih:{}",hash(n)),"protocol":"torrent","seeders":10,"size":1024,"indexer":"Fixture"}]))).up_to_n_times(1).mount(&self.a).await;
        self.engine.search("A Film").await.unwrap().remove(0).guid
    }
    async fn snapshot(&self, server: &MockServer, body: Value, status: u16) {
        Mock::given(path("/api/v2/torrents/info"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(server)
            .await;
    }
}
fn fields(request: &wiremock::Request) -> HashMap<String, String> {
    url::form_urlencoded::parse(&request.body)
        .into_owned()
        .collect()
}
async fn submissions(server: &MockServer) -> Vec<HashMap<String, String>> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api/v2/torrents/add")
        .map(fields)
        .collect()
}

async fn routed_site(
    f: &Fixture,
    server: &MockServer,
    name: &str,
    route: Option<&str>,
    n: u32,
) -> Site {
    for downloader in [&f.a, &f.b] {
        Mock::given(path("/api/v2/torrents/info"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .with_priority(10)
            .mount(downloader)
            .await;
    }
    let filename = format!("A.Film.2026.{n}.mkv");
    let metainfo = format!("d4:infod6:lengthi5e4:name{}:{filename}12:piece lengthi16e6:pieces20:12345678901234567890ee", filename.len());
    Mock::given(path("/torrents.php")).respond_with(ResponseTemplate::new(200).set_body_string(format!(r#"<table class="torrents"><tr><th>Name</th><th>Size</th><th>Seeders</th></tr><tr><td><a href="details.php?id={n}">A Film 2026 1080p WEB-DL</a><a href="download.php?id={n}">Download</a></td><td>5 B</td><td>12</td></tr></table>"#))).mount(server).await;
    Mock::given(path("/download.php"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(metainfo))
        .mount(server)
        .await;
    f.engine
        .save_site(
            SiteConfig {
                name: name.into(),
                url: server.uri(),
                downloader_id: route.map(str::to_owned),
                ..Default::default()
            },
            None,
        )
        .unwrap()
}

async fn site_release(f: &Fixture) -> String {
    f.engine
        .search_resources("A Film")
        .await
        .unwrap()
        .releases
        .into_iter()
        .find(|release| release.indexer == "Tracker")
        .unwrap()
        .guid
}

fn db_tree_contains(root: &std::path::Path, needle: &str) -> bool {
    let mut stack = vec![root.join("moviepilot.db")];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                for entry in entries.flatten() {
                    stack.push(entry.path());
                }
            }
        } else if let Ok(bytes) = std::fs::read(&path) {
            if String::from_utf8_lossy(&bytes).contains(needle) {
                return true;
            }
        }
    }
    false
}

#[tokio::test]
async fn site_routes_use_action_then_site_then_default_and_preserve_deduplication() {
    for scenario in ["site", "explicit", "legacy", "default", "site_legacy"] {
        let f = Fixture::new().await;
        f.engine.set_default_downloader(Some(&f.first.id)).unwrap();
        let route = match scenario {
            "default" => None,
            "site_legacy" => Some(LEGACY),
            _ => Some(f.second.id.as_str()),
        };
        routed_site(&f, &f.a, "Tracker", route, 81).await;
        let release = site_release(&f).await;
        let selection = match scenario {
            "explicit" => Some(f.first.id.as_str()),
            "legacy" => Some(LEGACY),
            _ => None,
        };
        let preview = f
            .engine
            .download_destination(&release, selection, None)
            .unwrap();
        let expected = match scenario {
            "site" => Some(f.second.id.as_str()),
            "legacy" | "site_legacy" => None,
            _ => Some(f.first.id.as_str()),
        };
        assert_eq!(preview.downloader_id, expected.unwrap_or(LEGACY));
        f.engine
            .submit_reviewed_on(&release, None, None, None, selection, &preview.fingerprint)
            .await
            .unwrap();
        let task = f.engine.download_history().unwrap().tasks.remove(0);
        assert_eq!(task.downloader_id.as_deref(), expected);
        assert_eq!(task.requested_directory, preview.requested_directory);
        assert_eq!(
            submissions(&f.a).await.len() + submissions(&f.b).await.len(),
            1
        );
        assert_eq!(
            submissions(&f.b).await.len(),
            usize::from(scenario == "site")
        );
        assert_eq!(
            f.engine
                .submit_on(&release, None, None, None, Some(&f.first.id))
                .await
                .unwrap_err()
                .code,
            "duplicate"
        );
        assert_eq!(
            submissions(&f.a).await.len() + submissions(&f.b).await.len(),
            1
        );
    }
}

#[tokio::test]
async fn site_references_validate_before_vault_writes_and_prevent_connection_deletion() {
    let f = Fixture::new().await;
    let mut site = routed_site(&f, &f.a, "Tracker", Some(&f.second.id), 82).await;
    assert_eq!(
        f.engine
            .delete_downloader_connection(&f.second.id, &f.second.revision)
            .unwrap_err()
            .code,
        "downloader_in_use"
    );
    site.config.downloader_id = Some(uuid::Uuid::new_v4().to_string());
    let secrets_before = f.vault.0.lock().unwrap().clone();
    assert_eq!(
        f.engine
            .save_site(site.config.clone(), Some("do-not-save"))
            .unwrap_err()
            .code,
        "downloader_missing"
    );
    assert_eq!(*f.vault.0.lock().unwrap(), secrets_before);
    site.config.downloader_id = Some("../invalid".into());
    assert_eq!(
        f.engine
            .save_site(site.config.clone(), None)
            .unwrap_err()
            .code,
        "downloader_missing"
    );
    let mut second = f.second.clone();
    second.enabled = false;
    let second = f
        .engine
        .save_downloader_connection(second, None)
        .unwrap()
        .config;
    site.config.downloader_id = Some(second.id.clone());
    assert_eq!(
        f.engine
            .save_site(site.config.clone(), None)
            .unwrap_err()
            .code,
        "downloader_disabled"
    );
    let release = site_release(&f).await;
    assert_eq!(
        f.engine.submit(&release, None).await.unwrap_err().code,
        "downloader_disabled"
    );
    assert!(submissions(&f.a).await.is_empty());
    assert!(submissions(&f.b).await.is_empty());
    site.config.downloader_id = None;
    f.engine.save_site(site.config, None).unwrap();
    f.engine
        .delete_downloader_connection(&second.id, &second.revision)
        .unwrap();
    let old: SiteConfig =
        serde_json::from_value(json!({"name":"Older site","url":f.a.uri()})).unwrap();
    assert!(old.downloader_id.is_none());
    assert_eq!(
        f.engine.submit(&release, None).await.unwrap_err().code,
        "site_changed"
    );
}

#[tokio::test]
async fn reviewed_destinations_reject_changed_routes_accounts_directories_and_forged_fingerprints()
{
    for change in [
        "default",
        "directory",
        "connection",
        "site",
        "forged",
        "unchanged",
    ] {
        let f = Fixture::new().await;
        f.engine.set_default_downloader(Some(&f.first.id)).unwrap();
        let mut site = routed_site(&f, &f.a, "Tracker", None, 83).await;
        let release = site_release(&f).await;
        let mut preview = f.engine.download_destination(&release, None, None).unwrap();
        match change {
            "default" => f.engine.set_default_downloader(Some(&f.second.id)).unwrap(),
            "connection" => {
                let mut config = f.first.clone();
                config.name = "Revised connection".into();
                f.engine.save_downloader_connection(config, None).unwrap();
            }
            "site" => {
                site.config.downloader_id = Some(f.second.id.clone());
                f.engine.save_site(site.config, None).unwrap();
            }
            "forged" => preview.fingerprint = "forged".into(),
            _ => {}
        }
        let directory = (change == "directory").then(|| "/different".into());
        let result = f
            .engine
            .submit_reviewed_on(&release, None, directory, None, None, &preview.fingerprint)
            .await;
        if change == "unchanged" {
            result.unwrap();
        } else {
            assert_eq!(
                result.unwrap_err().code,
                if change == "site" {
                    "site_changed"
                } else {
                    "download_destination_changed"
                }
            );
            assert!(f.engine.download_history().unwrap().tasks.is_empty());
        }
        assert_eq!(
            submissions(&f.a).await.len() + submissions(&f.b).await.len(),
            usize::from(change == "unchanged")
        );
    }
}

#[tokio::test]
async fn site_edits_during_downloader_authentication_stop_writes() {
    let f = Fixture::new().await;
    let mut site = routed_site(&f, &f.a, "Tracker", Some(&f.second.id), 84).await;
    let release = site_release(&f).await;
    site.config.downloader_id = Some(f.first.id.clone());
    let weak = Arc::downgrade(&f.engine);
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(move |_: &wiremock::Request| {
            weak.upgrade()
                .unwrap()
                .save_site(site.config.clone(), None)
                .unwrap();
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .with_priority(1)
        .mount(&f.b)
        .await;
    assert_eq!(
        f.engine.submit(&release, None).await.unwrap_err().code,
        "site_changed"
    );
    assert!(submissions(&f.a).await.is_empty());
    assert!(submissions(&f.b).await.is_empty());
    assert_eq!(
        f.engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Failed
    );
}

#[tokio::test]
async fn subscription_search_inherits_site_route_unless_explicitly_overridden() {
    for explicit in [false, true] {
        let f = Fixture::new().await;
        f.engine.set_default_downloader(Some(&f.first.id)).unwrap();
        let site = routed_site(&f, &f.a, "Tracker", Some(&f.second.id), 85).await;
        let sub: Subscription = serde_json::from_value(json!({"id":"","media":media(),"query":"A Film 2026","min_seeders":0,"required":"","excluded":"","enabled":true,"last_run":null,"downloader_id":explicit.then(||f.first.id.clone()),"source_policy":{"site_ids":[site.config.id],"include_prowlarr":false,"allow_partial":false,"rss_feed_ids":null}})).unwrap();
        f.engine.save_subscription(sub).unwrap();
        f.engine.run_subscriptions(true).await.unwrap();
        let task = f.engine.download_history().unwrap().tasks.remove(0);
        assert_eq!(
            task.downloader_id.as_ref(),
            Some(if explicit { &f.first.id } else { &f.second.id })
        );
        assert_eq!(
            submissions(&f.a).await.len() + submissions(&f.b).await.len(),
            1
        );
        f.engine.run_subscriptions(true).await.unwrap();
        assert_eq!(
            submissions(&f.a).await.len() + submissions(&f.b).await.len(),
            1
        );
    }
}

#[tokio::test]
async fn generated_rss_inherits_current_site_route_and_manual_replacement_detaches_it() {
    for mode in ["inherit", "explicit", "detached", "changed"] {
        let f = Fixture::new().await;
        f.engine.set_default_downloader(Some(&f.first.id)).unwrap();
        let site = routed_site(&f, &f.a, "Tracker", Some(&f.second.id), 86).await;
        let response = format!("<rss><channel><item><title>A.Film.2026.1080p.WEB-DL</title><enclosure url=\"magnet:?xt=urn:btih:{}\"/><seeders>10</seeders></item></channel></rss>",hash(86));
        let weak = Arc::downgrade(&f.engine);
        let mut changed_site = site.config.clone();
        changed_site.downloader_id = Some(f.first.id.clone());
        Mock::given(path("/rss"))
            .respond_with(move |_: &wiremock::Request| {
                if mode == "changed" {
                    weak.upgrade()
                        .unwrap()
                        .save_site(changed_site.clone(), None)
                        .unwrap();
                }
                ResponseTemplate::new(200).set_body_string(response.clone())
            })
            .mount(&f.a)
            .await;
        let feed: RssFeed = serde_json::from_value(json!({"id":"","revision":"","name":"Generated","enabled":true,"interval_minutes":15,"last_run":null,"last_error":null})).unwrap();
        f.engine
            .save_rss_feed(feed, Some(&format!("{}/rss", f.a.uri())))
            .unwrap();
        let feed = f.engine.rss_feeds().unwrap().remove(0);
        f.engine
            .db
            .put(
                "site_rss",
                &site.config.id,
                &json!({"site_id":site.config.id,"site_revision":site.revision,"feed_id":feed.id}),
            )
            .unwrap();
        if mode == "detached" {
            f.engine
                .save_rss_feed(feed, Some(&format!("{}/rss", f.a.uri())))
                .unwrap();
        }
        let sub:Subscription=serde_json::from_value(json!({"id":"","media":media(),"query":"A Film 2026","min_seeders":0,"required":"","excluded":"","enabled":true,"last_run":null,"source":"rss","downloader_id":(mode=="explicit").then(||f.first.id.clone())})).unwrap();
        f.engine.save_subscription(sub).unwrap();
        f.engine.run_rss(true).await.unwrap();
        if mode == "changed" {
            assert!(f.engine.download_history().unwrap().tasks.is_empty());
            assert_eq!(
                f.engine.rss_feeds().unwrap()[0].last_error.as_deref(),
                Some("site_changed")
            );
        } else {
            let task = f.engine.download_history().unwrap().tasks.remove(0);
            assert_eq!(
                task.downloader_id.as_ref(),
                Some(if mode == "inherit" {
                    &f.second.id
                } else {
                    &f.first.id
                })
            );
            let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
            restarted.run_rss(true).await.unwrap();
        }
        assert_eq!(
            submissions(&f.a).await.len() + submissions(&f.b).await.len(),
            usize::from(mode != "changed")
        );
    }
}

#[tokio::test]
async fn workflow_batches_route_each_site_and_recover_without_cross_instance_replay() {
    for change in ["default", "mixed", "connection", "site"] {
        let f = Fixture::new().await;
        f.engine.set_default_downloader(Some(&f.first.id)).unwrap();
        let first_site = routed_site(
            &f,
            &f.a,
            "First tracker",
            if change == "mixed" {
                None
            } else {
                Some(&f.first.id)
            },
            87,
        )
        .await;
        let mut second_site = routed_site(&f, &f.b, "Second tracker", Some(&f.second.id), 88).await;
        let search = node(
            "search",
            WorkflowAction::SearchResources {
                request: WorkflowResourceSearch {
                    query: "A Film".into(),
                    site_ids: Some(vec![first_site.config.id, second_site.config.id.clone()]),
                    include_prowlarr: false,
                    ..Default::default()
                },
            },
        );
        let mut download = node(
            "download",
            WorkflowAction::DownloadResources {
                resources: vec![],
                policy: Default::default(),
            },
        );
        download
            .inputs
            .insert("resources".into(), "outputs.search.resources".into());
        let workflow = f
            .engine
            .save_workflow(Workflow {
                name: "Two site routes".into(),
                nodes: vec![search, download],
                edges: vec![WorkflowEdge {
                    source: "search".into(),
                    target: "download".into(),
                    condition: WorkflowCondition::Success,
                }],
                ..Default::default()
            })
            .unwrap();
        let run = f.engine.start_workflow(&workflow.id).unwrap();
        let mut completed = stopped(&f.engine, &run.id).await;
        assert_eq!(
            completed.state,
            WorkflowRunState::Completed,
            "{completed:?}"
        );
        assert_eq!(submissions(&f.a).await.len(), 1);
        assert_eq!(submissions(&f.b).await.len(), 1);
        assert_eq!(f.engine.download_history().unwrap().tasks.len(), 2);
        completed.state = WorkflowRunState::Running;
        completed.finished_at = None;
        completed.nodes[1].state = WorkflowNodeState::Running;
        completed.nodes[1].finished_at = None;
        completed.nodes[1].output = None;
        f.engine
            .db
            .put("workflow_runs", &completed.id, &completed)
            .unwrap();
        match change {
            "default" => f.engine.set_default_downloader(Some(&f.second.id)).unwrap(),
            "mixed" => {}
            "connection" => {
                let mut connection = f.second.clone();
                connection.name = "Edited".into();
                f.engine
                    .save_downloader_connection(connection, None)
                    .unwrap();
            }
            "site" => {
                second_site.config.downloader_id = Some(f.first.id.clone());
                f.engine.save_site(second_site.config, None).unwrap();
            }
            _ => unreachable!(),
        }
        let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
        restarted
            .resume_workflow(
                &run.id,
                vec![WorkflowDecision {
                    node_id: "download".into(),
                    resolution: WorkflowResolution::Retry,
                }],
            )
            .unwrap();
        let resumed = stopped(&restarted, &run.id).await;
        if change == "default" || change == "mixed" {
            assert_eq!(resumed.state, WorkflowRunState::Completed)
        } else {
            assert_eq!(
                resumed.nodes[1].error_code.as_deref(),
                Some(if change == "site" {
                    "site_changed"
                } else {
                    "download_connection_changed"
                })
            );
        }
        assert_eq!(submissions(&f.a).await.len(), 1);
        assert_eq!(submissions(&f.b).await.len(), 1);
    }
}

#[tokio::test]
async fn manual_default_explicit_and_legacy_routes_isolate_credentials_and_keep_global_deduplication(
) {
    let f = Fixture::new().await;
    f.engine.set_default_downloader(Some(&f.second.id)).unwrap();
    let r1 = f.release(1).await;
    f.engine.submit(&r1, Some(media())).await.unwrap();
    let r2 = f.release(2).await;
    f.engine
        .submit_on(&r2, Some(media()), None, None, Some(&f.first.id))
        .await
        .unwrap();
    let r3 = f.release(3).await;
    f.engine
        .submit_on(
            &r3,
            None,
            Some("/legacy/override".into()),
            None,
            Some(LEGACY),
        )
        .await
        .unwrap();
    assert_eq!(submissions(&f.b).await[0]["savepath"], "/Second/电影");
    let a = submissions(&f.a).await;
    assert_eq!(a.len(), 2);
    assert_eq!(a[0]["savepath"], "/First/电影");
    assert_eq!(a[1]["savepath"], "/legacy/override");
    let tasks = f.engine.download_history().unwrap().tasks;
    for (release, id) in [
        (&r1, Some(&f.second.id)),
        (&r2, Some(&f.first.id)),
        (&r3, None),
    ] {
        assert_eq!(
            tasks
                .iter()
                .find(|t| &t.release_id == release)
                .unwrap()
                .downloader_id
                .as_ref(),
            id
        );
    }
    assert_eq!(
        f.engine
            .submit_on(&r1, None, None, None, Some(&f.first.id))
            .await
            .unwrap_err()
            .code,
        "duplicate"
    );
    assert_eq!(submissions(&f.a).await.len(), 2);
    let body = serde_json::to_string(&f.engine.downloader_connections().unwrap()).unwrap();
    assert!(!body.contains("isolated-"));
    assert!(!db_tree_contains(f.root.path(), &f.first_password));
}

#[tokio::test]
async fn reconciliation_survives_default_changes_restart_and_partial_provider_failures() {
    let f = Fixture::new().await;
    let r1 = f.release(1).await;
    f.engine
        .submit_on(&r1, None, None, None, Some(&f.first.id))
        .await
        .unwrap();
    let r2 = f.release(2).await;
    f.engine
        .submit_on(&r2, None, None, None, Some(&f.second.id))
        .await
        .unwrap();
    let r3 = f.release(3).await;
    f.engine
        .submit_on(&r3, None, None, None, Some(LEGACY))
        .await
        .unwrap();
    f.engine.set_default_downloader(Some(&f.second.id)).unwrap();
    f.snapshot(
        &f.a,
        json!([
            torrent(1, "/remote/one.mkv"),
            torrent(3, "/remote/legacy.mkv")
        ]),
        200,
    )
    .await;
    f.snapshot(&f.b, json!({}), 503).await;
    let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert!(restarted.reconcile_downloads().await.is_err());
    let history = restarted.download_history().unwrap();
    assert!(history.monitor.unwrap().error_code.is_some());
    assert_eq!(
        history
            .tasks
            .iter()
            .find(|t| t.release_id == r1)
            .unwrap()
            .state,
        DownloadTaskState::Completed
    );
    assert_eq!(
        history
            .tasks
            .iter()
            .find(|t| t.release_id == r3)
            .unwrap()
            .state,
        DownloadTaskState::Completed
    );
    assert_eq!(
        history
            .tasks
            .iter()
            .find(|t| t.release_id == r2)
            .unwrap()
            .state,
        DownloadTaskState::Awaiting
    );
    assert_eq!(submissions(&f.a).await.len(), 2);
    assert_eq!(submissions(&f.b).await.len(), 1);
}

#[tokio::test]
async fn completion_organization_and_removal_use_the_saved_instance_after_the_default_changes() {
    let f = Fixture::new().await;
    let source = f.root.path().join("First downloads");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("A.Film.2026.mkv"), b"video").unwrap();
    let mut first = f.first.clone();
    first.path_mappings = vec![PathMapping {
        remote: "/remote".into(),
        local: source.to_string_lossy().into_owned(),
    }];
    let first = f
        .engine
        .save_downloader_connection(first, None)
        .unwrap()
        .config;
    let r = f.release(1).await;
    f.engine
        .submit_on(&r, Some(media()), None, None, Some(&first.id))
        .await
        .unwrap();
    f.engine.set_default_downloader(Some(&f.second.id)).unwrap();
    f.snapshot(&f.a, json!([torrent(1, "/remote/A.Film.2026.mkv")]), 200)
        .await;
    f.engine.reconcile_downloads().await.unwrap();
    let plan = f
        .engine
        .preview_organization_on(&hash(1), media(), Some(&first.id))
        .await
        .unwrap();
    assert_eq!(plan.entries.len(), 1);
    assert!(plan.entries[0].source.contains("First downloads"));
    f.engine.execute_organization(&plan.id).await.unwrap();
    assert_eq!(
        std::fs::read(source.join("A.Film.2026.mkv")).unwrap(),
        b"video"
    );
    let preview = f
        .engine
        .preview_download_removal_on(&hash(1), Some(&first.id))
        .await
        .unwrap();
    assert_eq!(preview.downloader_id.as_deref(), Some(first.id.as_str()));
    f.engine.set_default_downloader(None).unwrap();
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/delete"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&f.a)
        .await;
    let result = f
        .engine
        .confirm_download_removal(&preview.id, false, true, false)
        .await
        .unwrap();
    assert_eq!(result.downloader_id, Some(first.id));
    assert!(f.b.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn editing_credentials_is_revisioned_and_cannot_send_a_saved_password_to_a_new_account() {
    let f = Fixture::new().await;
    let mut changed = f.first.clone();
    changed.url = f.b.uri();
    assert_eq!(
        f.engine
            .save_downloader_connection(changed.clone(), None)
            .unwrap_err()
            .code,
        "downloader_credential_target"
    );
    let new_password = uuid::Uuid::new_v4().simple().to_string();
    let saved = f
        .engine
        .save_downloader_connection(changed, Some(new_password.clone()))
        .unwrap();
    assert!(saved.credential_saved);
    assert_eq!(
        f.engine
            .save_downloader_connection(f.first.clone(), None)
            .unwrap_err()
            .code,
        "downloader_changed"
    );
    assert!(!f
        .vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|v| v == &f.first_password));
    let mut duplicate = config("sECoNd", &f.a.uri());
    assert_eq!(
        f.engine
            .save_downloader_connection(duplicate.clone(), None)
            .unwrap_err()
            .code,
        "downloader_name"
    );
    duplicate.name = "Invalid".into();
    duplicate.url = "https://user:password@host.invalid".into();
    assert!(f
        .engine
        .save_downloader_connection(duplicate, None)
        .is_err());
    f.engine.set_default_downloader(Some(&f.second.id)).unwrap();
    let mut disabled = f.second.clone();
    disabled.enabled = false;
    assert_eq!(
        f.engine
            .save_downloader_connection(disabled, None)
            .unwrap_err()
            .code,
        "downloader_default"
    );
    assert_eq!(
        f.engine
            .delete_downloader_connection(&f.second.id, &f.second.revision)
            .unwrap_err()
            .code,
        "downloader_in_use"
    );
    f.engine.set_default_downloader(None).unwrap();
    f.engine
        .delete_downloader_connection(&saved.config.id, &saved.config.revision)
        .unwrap();
    assert!(!f
        .vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|v| v == &new_password));
}

#[tokio::test]
async fn edited_or_disabled_connections_never_observe_another_account_for_existing_tasks() {
    let f = Fixture::new().await;
    let r = f.release(1).await;
    f.engine
        .submit_on(&r, None, None, None, Some(&f.first.id))
        .await
        .unwrap();
    let mut changed = f.first.clone();
    changed.url = f.b.uri();
    let updated_password = uuid::Uuid::new_v4().simple().to_string();
    let changed = f
        .engine
        .save_downloader_connection(changed, Some(updated_password))
        .unwrap()
        .config;
    f.engine.reconcile_downloads().await.unwrap();
    assert_eq!(
        f.engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::ConnectionChanged
    );
    assert!(f.b.received_requests().await.unwrap().is_empty());
    let mut disabled = changed.clone();
    disabled.enabled = false;
    let disabled = f
        .engine
        .save_downloader_connection(disabled, None)
        .unwrap()
        .config;
    let new_release = f.release(2).await;
    assert_eq!(
        f.engine
            .submit_on(&new_release, None, None, None, Some(&disabled.id))
            .await
            .unwrap_err()
            .code,
        "downloader_disabled"
    );
    assert_eq!(
        f.engine
            .delete_downloader_connection(&disabled.id, &disabled.revision)
            .unwrap_err()
            .code,
        "downloader_in_use"
    );
    assert!(f.b.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn subscription_search_routes_to_its_connection_instead_of_the_default() {
    let f = Fixture::new().await;
    f.engine.set_default_downloader(Some(&f.first.id)).unwrap();
    let release = f.release(1).await;
    // Reinstall the search response consumed by the initial manual search.
    let _ = release;
    Mock::given(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"guid":"subscription-resource","title":"A.Film.2026.1080p.WEB-DL","downloadUrl":format!("magnet:?xt=urn:btih:{}",hash(1)),"protocol":"torrent","seeders":10,"size":1024,"indexer":"Fixture"}]))).mount(&f.a).await;
    let sub:Subscription=serde_json::from_value(json!({"id":"","media":media(),"query":"A Film 2026","min_seeders":0,"required":"","excluded":"","enabled":true,"last_run":null,"downloader_id":f.second.id,"download_directory":"/subscription/电影"})).unwrap();
    f.engine.save_subscription(sub).unwrap();
    f.engine.run_subscriptions(true).await.unwrap();
    assert!(submissions(&f.a).await.is_empty());
    assert_eq!(submissions(&f.b).await[0]["savepath"], "/subscription/电影");
    assert_eq!(
        f.engine.download_history().unwrap().tasks[0]
            .downloader_id
            .as_ref(),
        Some(&f.second.id)
    );
    assert_eq!(
        f.engine
            .delete_downloader_connection(&f.second.id, &f.second.revision)
            .unwrap_err()
            .code,
        "downloader_in_use"
    );
}

fn node(id: &str, action: WorkflowAction) -> WorkflowNode {
    WorkflowNode {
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
    }
}
async fn stopped(engine: &Engine, id: &str) -> WorkflowRun {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let run: WorkflowRun = engine.db.get("workflow_runs", id).unwrap().unwrap();
            if !matches!(
                run.state,
                WorkflowRunState::Running | WorkflowRunState::Queued
            ) {
                return run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn workflow_routes_and_recovery_keep_the_accepted_instance_and_reject_changed_defaults() {
    for explicit in [true, false] {
        let f = Fixture::new().await;
        f.engine.set_default_downloader(Some(&f.first.id)).unwrap();
        Mock::given(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"guid":"workflow-resource","title":"A.Film.2026.1080p.WEB-DL","downloadUrl":format!("magnet:?xt=urn:btih:{}",hash(1)),"protocol":"torrent","seeders":10,"size":1024,"indexer":"Fixture"}]))).mount(&f.a).await;
        let search = node(
            "search",
            WorkflowAction::SearchResources {
                request: WorkflowResourceSearch {
                    query: "A Film".into(),
                    ..Default::default()
                },
            },
        );
        let mut download = node(
            "download",
            WorkflowAction::DownloadResources {
                resources: vec![],
                policy: WorkflowDownloadPolicy {
                    downloader_id: explicit.then(|| f.second.id.clone()),
                    ..Default::default()
                },
            },
        );
        download
            .inputs
            .insert("resources".into(), "outputs.search.resources".into());
        let workflow = f
            .engine
            .save_workflow(Workflow {
                name: "Routed workflow".into(),
                nodes: vec![search, download],
                edges: vec![WorkflowEdge {
                    source: "search".into(),
                    target: "download".into(),
                    condition: WorkflowCondition::Success,
                }],
                ..Default::default()
            })
            .unwrap();
        let run = f.engine.start_workflow(&workflow.id).unwrap();
        let mut completed = stopped(&f.engine, &run.id).await;
        assert_eq!(completed.state, WorkflowRunState::Completed);
        let expected = if explicit { &f.second } else { &f.first };
        assert_eq!(
            f.engine.download_history().unwrap().tasks[0]
                .downloader_id
                .as_ref(),
            Some(&expected.id)
        );
        // Model termination after the provider accepted the task but before node completion was committed.
        completed.state = WorkflowRunState::Running;
        completed.finished_at = None;
        completed.nodes[1].state = WorkflowNodeState::Running;
        completed.nodes[1].finished_at = None;
        completed.nodes[1].output = None;
        f.engine
            .db
            .put("workflow_runs", &completed.id, &completed)
            .unwrap();
        f.engine.set_default_downloader(Some(&f.second.id)).unwrap();
        let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
        restarted
            .resume_workflow(
                &run.id,
                vec![WorkflowDecision {
                    node_id: "download".into(),
                    resolution: WorkflowResolution::Retry,
                }],
            )
            .unwrap();
        let resumed = stopped(&restarted, &run.id).await;
        if explicit {
            assert_eq!(resumed.state, WorkflowRunState::Completed);
        } else {
            assert_eq!(
                resumed.nodes[1].error_code.as_deref(),
                Some("download_connection_changed")
            );
        }
        assert_eq!(
            submissions(&f.a).await.len() + submissions(&f.b).await.len(),
            1
        );
    }
}

#[tokio::test]
async fn configuration_changes_during_authentication_fail_before_submission() {
    let f = Fixture::new().await;
    let mut changed = f.second.clone();
    changed.name = "Edited while connecting".into();
    let weak = Arc::downgrade(&f.engine);
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(move |_: &wiremock::Request| {
            weak.upgrade()
                .unwrap()
                .save_downloader_connection(changed.clone(), None)
                .unwrap();
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .with_priority(1)
        .up_to_n_times(1)
        .mount(&f.b)
        .await;
    let r = f.release(1).await;
    assert_eq!(
        f.engine
            .submit_on(&r, None, None, None, Some(&f.second.id))
            .await
            .unwrap_err()
            .code,
        "download_connection_changed"
    );
    assert!(submissions(&f.b).await.is_empty());
    let task = &f.engine.download_history().unwrap().tasks[0];
    assert_eq!(task.downloader_id.as_ref(), Some(&f.second.id));
    assert_eq!(task.state, DownloadTaskState::Failed);
}

#[tokio::test]
async fn rss_subscriptions_keep_their_instance_and_do_not_resubmit_after_restart() {
    let f = Fixture::new().await;
    f.engine.set_default_downloader(Some(&f.first.id)).unwrap();
    let sub:Subscription=serde_json::from_value(json!({"id":"","media":media(),"query":"A Film 2026","min_seeders":0,"required":"","excluded":"","enabled":true,"last_run":null,"source":"rss","downloader_id":f.second.id})).unwrap();
    f.engine.save_subscription(sub).unwrap();
    Mock::given(path("/rss")).respond_with(ResponseTemplate::new(200).set_body_string(format!("<rss><channel><item><title>A.Film.2026.1080p.WEB-DL</title><enclosure url=\"magnet:?xt=urn:btih:{}\"/><seeders>10</seeders></item></channel></rss>",hash(1)))).mount(&f.a).await;
    let feed:RssFeed=serde_json::from_value(json!({"id":"","revision":"","name":"Feed","enabled":true,"interval_minutes":15,"last_run":null,"last_error":null})).unwrap();
    f.engine
        .save_rss_feed(feed, Some(&format!("{}/rss", f.a.uri())))
        .unwrap();
    f.engine.run_rss(true).await.unwrap();
    assert!(submissions(&f.a).await.is_empty());
    assert_eq!(submissions(&f.b).await[0]["savepath"], "/Second/电影");
    f.engine.set_default_downloader(None).unwrap();
    let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    restarted.run_rss(true).await.unwrap();
    assert_eq!(submissions(&f.b).await.len(), 1);
    assert_eq!(
        restarted.subscriptions().unwrap()[0].downloader_id.as_ref(),
        Some(&f.second.id)
    );
}

#[tokio::test]
async fn automatic_organization_resolves_the_task_mapping_independently_of_the_default() {
    let f = Fixture::new().await;
    let source = f.root.path().join("Automatic first");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("A.Film.2026.mkv"), b"original video").unwrap();
    let mut first = f.first.clone();
    first.path_mappings = vec![PathMapping {
        remote: "/remote".into(),
        local: source.to_string_lossy().into_owned(),
    }];
    let first = f
        .engine
        .save_downloader_connection(first, None)
        .unwrap()
        .config;
    let mut settings = f.engine.settings().unwrap();
    settings.postprocessing.enabled = true;
    f.engine.save_settings(settings).unwrap();
    let release = f.release(1).await;
    f.engine
        .submit_on(&release, Some(media()), None, None, Some(&first.id))
        .await
        .unwrap();
    f.snapshot(&f.a, json!([torrent(1, "/remote/A.Film.2026.mkv")]), 200)
        .await;
    f.engine.set_default_downloader(Some(&f.second.id)).unwrap();
    f.engine.reconcile_downloads().await.unwrap();
    f.engine.schedule_postprocessing().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let records = f.engine.postprocess_tasks().unwrap();
            if let Some(record) = records.first() {
                if matches!(
                    record.state,
                    PostprocessState::Completed | PostprocessState::Review
                ) {
                    assert_eq!(
                        record.state,
                        PostprocessState::Completed,
                        "{:?}",
                        record.error_code
                    );
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let task = &f.engine.download_history().unwrap().tasks[0];
    assert!(task.organized_at.is_some());
    assert_eq!(task.library_item_ids.len(), 1);
    assert_eq!(
        std::fs::read(source.join("A.Film.2026.mkv")).unwrap(),
        b"original video"
    );
    assert!(f.b.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn workflow_created_subscriptions_preserve_the_explicit_instance() {
    let f = Fixture::new().await;
    let workflow = f
        .engine
        .save_workflow(Workflow {
            name: "Subscriptions".into(),
            nodes: vec![node(
                "create",
                WorkflowAction::AddSubscriptions {
                    medias: vec![media()],
                    policy: WorkflowSubscriptionPolicy {
                        downloader_id: Some(f.second.id.clone()),
                        ..Default::default()
                    },
                },
            )],
            ..Default::default()
        })
        .unwrap();
    let run = f.engine.start_workflow(&workflow.id).unwrap();
    let completed = stopped(&f.engine, &run.id).await;
    assert_eq!(completed.state, WorkflowRunState::Completed);
    assert_eq!(
        f.engine.subscriptions().unwrap()[0].downloader_id.as_ref(),
        Some(&f.second.id)
    );
}

#[tokio::test]
async fn failed_configuration_commits_keep_old_credentials_and_restart_cleans_uncommitted_keys() {
    let f = Fixture::new().await;
    let uncommitted_password = uuid::Uuid::new_v4().simple().to_string();
    f.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("downloader_connections".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        f.engine
            .save_downloader_connection(f.first.clone(), Some(uncommitted_password.clone()))
            .unwrap_err()
            .code,
        "database"
    );
    assert_eq!(
        f.engine
            .downloader_connections()
            .unwrap()
            .instances
            .iter()
            .find(|v| v.config.id == f.first.id)
            .unwrap()
            .config
            .revision,
        f.first.revision
    );
    assert!(f
        .vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|v| v == &f.first_password));
    assert!(f
        .vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|v| v == &uncommitted_password));
    let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert!(!f
        .vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|v| v == &uncommitted_password));
    assert!(f
        .vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|v| v == &f.first_password));
    let instances = restarted.downloader_connections().unwrap().instances;
    assert!(
        instances
            .iter()
            .find(|v| v.config.id == f.first.id)
            .unwrap()
            .credential_saved
    );
}

#[tokio::test]
async fn batch_download_control_keeps_partial_outcomes_and_validates_the_selection() {
    let f = Fixture::new().await;
    let accepted = hash(1);
    let rejected = hash(2);
    let expected = accepted.clone();
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/stop"))
        .respond_with(move |request: &wiremock::Request| {
            if fields(request).get("hashes") == Some(&expected) {
                ResponseTemplate::new(200)
            } else {
                ResponseTemplate::new(500).set_body_string("rejected")
            }
        })
        .mount(&f.a)
        .await;

    let result = f
        .engine
        .batch_control_downloads(
            &[accepted.clone(), rejected.clone()],
            "pause",
            Some(&f.first.id),
        )
        .await
        .unwrap();
    assert_eq!(result.action, "pause");
    assert_eq!(result.requested, 2);
    assert_eq!(result.succeeded, vec![accepted]);
    assert_eq!(result.failures.len(), 1);
    assert_eq!(result.failures[0].hash, rejected);
    assert!(!result.failures[0].error_code.is_empty());
    assert!(f.b.received_requests().await.unwrap().is_empty());

    let duplicate = f
        .engine
        .batch_control_downloads(&[hash(3), hash(3)], "resume", None)
        .await
        .unwrap_err();
    assert_eq!(duplicate.code, "download_batch_duplicate");
    let oversized = (0..101).map(hash).collect::<Vec<_>>();
    let oversized = f
        .engine
        .batch_control_downloads(&oversized, "resume", None)
        .await
        .unwrap_err();
    assert_eq!(oversized.code, "download_batch_limit");
    let unsupported = f
        .engine
        .batch_control_downloads(&[hash(4)], "delete", None)
        .await
        .unwrap_err();
    assert_eq!(unsupported.code, "validation");
}

#[tokio::test]
async fn queue_priority_actions_use_the_named_qbittorrent_connection() {
    let f = Fixture::new().await;
    for operation in ["topPrio", "increasePrio", "decreasePrio", "bottomPrio"] {
        Mock::given(method("POST"))
            .and(path(format!("/api/v2/torrents/{operation}")))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&f.a)
            .await;
    }
    let hash = hash(9);
    for action in [
        DownloadQueueAction::Top,
        DownloadQueueAction::Up,
        DownloadQueueAction::Down,
        DownloadQueueAction::Bottom,
    ] {
        f.engine
            .control_download_queue(&hash, action, Some(&f.first.id))
            .await
            .unwrap();
    }
    let actions =
        f.a.received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path().contains("Prio"))
            .map(|request| {
                (
                    request.url.path().to_owned(),
                    fields(request).get("hashes").cloned(),
                )
            })
            .collect::<Vec<_>>();
    assert_eq!(
        actions,
        vec![
            ("/api/v2/torrents/topPrio".into(), Some(hash.clone())),
            ("/api/v2/torrents/increasePrio".into(), Some(hash.clone())),
            ("/api/v2/torrents/decreasePrio".into(), Some(hash.clone())),
            ("/api/v2/torrents/bottomPrio".into(), Some(hash)),
        ]
    );
    assert!(f.b.received_requests().await.unwrap().is_empty());
}
