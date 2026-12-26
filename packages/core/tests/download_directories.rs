use moviepilot_core::{
    downloads::directory,
    models::*,
    providers::{client, DownloadProvider, Qbittorrent},
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing isolated fixture secret"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn media() -> Media {
    serde_json::from_value(json!({"id":42,"kind":"movie","title":"A Film","original_title":"A Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8})).unwrap()
}
fn subscription(directory: Option<&str>) -> Subscription {
    serde_json::from_value(json!({"id":"","media":media(),"query":"A Film 2026","min_seeders":0,"required":"","excluded":"","enabled":true,"last_run":null,"download_directory":directory})).unwrap()
}
const HASH: &str = "1111111111111111111111111111111111111111";
struct Fixture {
    root: TempDir,
    server: MockServer,
    engine: Arc<Engine>,
    vault: Arc<MemoryVault>,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.prowlarr_url = server.uri();
        settings.qbittorrent_url = server.uri();
        settings.library_path = root.path().join("Library").to_string_lossy().into_owned();
        engine.save_settings(settings).unwrap();
        engine
            .set_secret("prowlarr_key", "isolated-indexer-secret")
            .unwrap();
        let password = uuid::Uuid::new_v4().simple().to_string();
        engine
            .set_secret("qbittorrent_password", &password)
            .unwrap();
        Mock::given(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&server)
            .await;
        Mock::given(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"guid":"private-guid","title":"A.Film.2026.1080p.WEB-DL","downloadUrl":format!("magnet:?xt=urn:btih:{HASH}"),"protocol":"torrent","size":1024,"seeders":10,"indexer":"Fixture"}]))).mount(&server).await;
        Self {
            root,
            server,
            engine,
            vault,
        }
    }
    fn default_directory(&self, directory: Option<&str>) {
        let mut s = self.engine.settings().unwrap();
        s.download_directory = directory.map(str::to_owned);
        self.engine.save_settings(s).unwrap();
    }
    async fn release(&self) -> String {
        self.engine.search("A Film").await.unwrap().remove(0).guid
    }
    async fn accept(&self, count: u64) {
        Mock::given(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .expect(count)
            .mount(&self.server)
            .await;
    }
    async fn fields(&self) -> HashMap<String, String> {
        let requests = self.server.received_requests().await.unwrap();
        let request = requests
            .iter()
            .find(|r| r.url.path() == "/api/v2/torrents/add")
            .unwrap();
        url::form_urlencoded::parse(&request.body)
            .into_owned()
            .collect()
    }
}

#[test]
fn remote_paths_are_validated_independently_of_the_desktop_platform() {
    for path in [
        "/",
        "/remote/电影 & TV/",
        r"C:\Downloads\电影",
        "D:/Downloads/TV",
        r"\\server\media\downloads",
        "//server/share/downloads",
        r#"/Media/quotes";commas,$literal/back\slash"#,
    ] {
        directory::validate(Some(path)).unwrap();
    }
    directory::validate(None).unwrap();
    for path in [
        "",
        "relative/path",
        "~/downloads",
        "C:relative",
        r"\rooted",
        "/remote/../private",
        "/remote/./files",
        r"/remote/..\private",
        "//server",
        r"\\server\",
        " /downloads",
        "/downloads ",
        "/downloads\nnext",
        "/downloads\0next",
        r"\\?\C:\Downloads",
        "C:/other:drive",
    ] {
        assert_eq!(
            directory::validate(Some(path)).unwrap_err().code,
            "download_directory",
            "{path:?}"
        );
    }
    assert!(directory::validate(Some(&format!("/{}", "a".repeat(4096)))).is_err());
    let old: Subscription = serde_json::from_value({
        let mut v = serde_json::to_value(subscription(None)).unwrap();
        v.as_object_mut().unwrap().remove("download_directory");
        v
    })
    .unwrap();
    assert!(old.download_directory.is_none());
    assert!(WorkflowSubscriptionPolicy::default()
        .download_directory
        .is_none());
    assert!(WorkflowDownloadPolicy::default()
        .download_directory
        .is_none());
}

#[tokio::test]
async fn manual_requests_inherit_or_override_defaults_and_journal_before_the_external_write() {
    for (default, custom, expected) in [
        (None, None, None),
        (Some("/global/电影"), None, Some("/global/电影")),
        (
            Some("/global/电影"),
            Some(r"D:\Custom & Media"),
            Some(r"D:\Custom & Media"),
        ),
    ] {
        let f = Fixture::new().await;
        f.default_directory(default);
        let weak = Arc::downgrade(&f.engine);
        let expected = expected.map(str::to_owned);
        let expected_before = expected.clone();
        Mock::given(path("/api/v2/torrents/add"))
            .respond_with(move |request: &wiremock::Request| {
                let e = weak.upgrade().unwrap();
                let task = e.download_history().unwrap().tasks.remove(0);
                assert_eq!(task.requested_directory, expected_before);
                assert_eq!(task.state, DownloadTaskState::Submitting);
                let fields: HashMap<String, String> = url::form_urlencoded::parse(&request.body)
                    .into_owned()
                    .collect();
                assert_eq!(fields.get("savepath"), expected_before.as_ref());
                assert_eq!(
                    fields.get("autoTMM").map(String::as_str),
                    expected_before.as_ref().map(|_| "false")
                );
                ResponseTemplate::new(200).set_body_string("Ok.")
            })
            .expect(1)
            .mount(&f.server)
            .await;
        let release = f.release().await;
        let response=f.engine.execute(serde_json::from_value(json!({"type":"submit","args":{"release_id":release,"media":media(),"download_directory":custom}})).unwrap()).await.unwrap();
        assert_eq!(response["state"], "completed");
        f.default_directory(Some("/future-only"));
        let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
        let task = restarted.download_history().unwrap().tasks.remove(0);
        assert_eq!(task.requested_directory, expected);
        assert!(!serde_json::to_string(&task).unwrap().contains("isolated-"));
    }
}

#[tokio::test]
async fn invalid_directories_fail_before_creating_an_intent_or_contacting_the_downloader() {
    let f = Fixture::new().await;
    let release = f.release().await;
    let mut settings = f.engine.settings().unwrap();
    settings.download_directory = Some("../private".into());
    assert_eq!(
        f.engine.save_settings(settings).unwrap_err().code,
        "download_directory"
    );
    assert_eq!(
        f.engine
            .save_subscription(subscription(Some("../private")))
            .unwrap_err()
            .code,
        "download_directory"
    );
    assert_eq!(
        f.engine
            .submit_to(&release, Some(media()), Some("../private".into()))
            .await
            .unwrap_err()
            .code,
        "download_directory"
    );
    assert!(f.engine.download_history().unwrap().tasks.is_empty());
    assert!(!f
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .any(|r| r.url.path().starts_with("/api/v2/")));
    assert!(f.engine.settings().unwrap().download_directory.is_none());
}

#[tokio::test]
async fn qbit_torrent_files_apply_the_same_directory_and_disable_automatic_torrent_management() {
    let server = MockServer::start().await;
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    let bytes=b"d4:infod6:lengthi5e4:name15:A.Film.2026.mkv12:piece lengthi16e6:pieces20:12345678901234567890ee";
    let release:Release=serde_json::from_value(json!({"guid":"opaque","title":"A Film","indexer":"Fixture","download_url":"","size":5,"seeders":1,"protocol":"torrent","info_hash":moviepilot_core::torrent::info_hash(bytes).unwrap()})).unwrap();
    let provider = Qbittorrent {
        client: client().unwrap(),
        base: server.uri(),
    };
    provider
        .submit_torrent(
            &release,
            bytes,
            "moviepilot-fixture",
            Some("/remote/电影 & TV"),
        )
        .await
        .unwrap();
    let request = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.url.path() == "/api/v2/torrents/add")
        .unwrap();
    let body = String::from_utf8_lossy(&request.body);
    assert!(body.contains("name=\"savepath\"\r\n\r\n/remote/电影 & TV"));
    assert!(body.contains("name=\"autoTMM\"\r\n\r\nfalse"));
    assert!(body.contains("name=\"category\"\r\n\r\nmoviepilot"));
}

#[tokio::test]
async fn subscription_search_and_rss_use_the_saved_override_and_preserve_it_across_restart() {
    for source in [SubscriptionSource::Search, SubscriptionSource::Rss] {
        let f = Fixture::new().await;
        f.default_directory(Some("/global"));
        f.accept(1).await;
        let mut sub = subscription(Some("/per-title/电影"));
        sub.source = source.clone();
        f.engine.save_subscription(sub).unwrap();
        if source == SubscriptionSource::Rss {
            Mock::given(path("/rss")).respond_with(ResponseTemplate::new(200).set_body_string(format!("<rss><channel><item><title>A.Film.2026.1080p.WEB-DL</title><enclosure url=\"magnet:?xt=urn:btih:{HASH}\"/><seeders>10</seeders></item></channel></rss>"))).mount(&f.server).await;
            let feed:RssFeed=serde_json::from_value(json!({"id":"","revision":"","name":"Feed","enabled":true,"interval_minutes":15,"last_run":null,"last_error":null})).unwrap();
            f.engine
                .save_rss_feed(feed, Some(&format!("{}/rss", f.server.uri())))
                .unwrap();
            f.engine.run_rss(true).await.unwrap();
        } else {
            f.engine.run_subscriptions(true).await.unwrap();
        }
        assert_eq!(
            f.fields().await.get("savepath").map(String::as_str),
            Some("/per-title/电影")
        );
        let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
        assert_eq!(
            restarted.subscriptions().unwrap()[0]
                .download_directory
                .as_deref(),
            Some("/per-title/电影")
        );
        assert_eq!(
            restarted.download_history().unwrap().tasks[0]
                .requested_directory
                .as_deref(),
            Some("/per-title/电影")
        );
        if source == SubscriptionSource::Rss {
            restarted.run_rss(true).await.unwrap();
        } else {
            restarted.run_subscriptions(true).await.unwrap();
        }
        assert_eq!(restarted.acquisitions().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn configuration_changes_during_login_only_block_when_the_effective_directory_changes() {
    for explicit in [false, true] {
        let f = Fixture::new().await;
        f.default_directory(Some("/before"));
        f.accept(u64::from(explicit)).await;
        Mock::given(path("/api/v2/auth/login"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string("Ok.")
                    .set_delay(Duration::from_millis(200)),
            )
            .with_priority(1)
            .mount(&f.server)
            .await;
        let release = f.release().await;
        let e = f.engine.clone();
        let pending = tokio::spawn(async move {
            e.submit_to(
                &release,
                Some(media()),
                explicit.then(|| "/explicit".into()),
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if f.server
                    .received_requests()
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.url.path() == "/api/v2/auth/login")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        f.default_directory(Some("/after"));
        let result = pending.await.unwrap();
        if explicit {
            result.unwrap();
            assert_eq!(f.fields().await.get("savepath").unwrap(), "/explicit");
        } else {
            assert_eq!(result.unwrap_err().code, "download_destination_changed");
            let task = &f.engine.download_history().unwrap().tasks[0];
            assert_eq!(task.state, DownloadTaskState::Failed);
            assert_eq!(task.requested_directory.as_deref(), Some("/before"));
            assert!(!f
                .engine
                .db
                .has_claim(&format!("download:{}", task.release_id))
                .unwrap());
        }
    }
}

#[tokio::test]
async fn changed_defaults_do_not_relocate_existing_tasks_and_organization_uses_observed_paths() {
    let f = Fixture::new().await;
    f.default_directory(Some("/remote/original"));
    f.accept(1).await;
    let release = f.release().await;
    f.engine.submit(&release, Some(media())).await.unwrap();
    let task = f.engine.download_history().unwrap().tasks.remove(0);
    f.default_directory(Some("/remote/future"));
    Mock::given(path("/api/v2/torrents/info")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"hash":HASH,"name":"A Film","state":"uploading","progress":1,"category":"moviepilot","tags":task.reference,"content_path":"/remote/original/A.Film.2026.mkv"}]))).mount(&f.server).await;
    f.engine.reconcile_downloads().await.unwrap();
    let task = f.engine.download_history().unwrap().tasks.remove(0);
    assert_eq!(task.state, DownloadTaskState::Completed);
    assert_eq!(
        task.requested_directory.as_deref(),
        Some("/remote/original")
    );
    assert_eq!(
        f.engine
            .preview_organization(HASH, media())
            .await
            .unwrap_err()
            .code,
        "path_mapping"
    );
    let files = f.root.path().join("Completed");
    std::fs::create_dir(&files).unwrap();
    let source = files.join("A.Film.2026.mkv");
    std::fs::write(&source, b"source-video").unwrap();
    let mut settings = f.engine.settings().unwrap();
    settings.path_mappings = vec![PathMapping {
        remote: "/remote/original".into(),
        local: files.to_string_lossy().into_owned(),
    }];
    f.engine.save_settings(settings).unwrap();
    let plan = f.engine.preview_organization(HASH, media()).await.unwrap();
    assert!(!plan.entries.is_empty());
    f.engine.execute_organization(&plan.id).await.unwrap();
    assert_eq!(
        std::fs::read(&plan.entries[0].destination).unwrap(),
        b"source-video"
    );
    assert_eq!(std::fs::read(source).unwrap(), b"source-video");
}
