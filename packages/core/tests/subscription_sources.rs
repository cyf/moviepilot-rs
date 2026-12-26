use moviepilot_core::{
    automation, models::*, providers::SiteProvider, sites::DirectSite, vault::Vault, AppError,
    Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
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
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
#[tokio::test]
async fn movie_search_uses_the_release_year_to_disambiguate_same_title_results() {
    let fixture = Fixture::new().await;
    let mut yearless = release('a');
    yearless["title"] = json!("A.Film.2160p.WEB-DL");
    let mut remake = release('b');
    remake["title"] = json!("A.Film.2022.2160p.WEB-DL");
    let mut festival = release('c');
    festival["title"] = json!("A.Film.2025.1080p.WEB-DL");
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![yearless, remake, festival]))
        .mount(&fixture.server)
        .await;
    fixture.save(subscription());

    fixture.engine.run_subscriptions(true).await.unwrap();
    fixture.engine.run_subscriptions(true).await.unwrap();
    assert_eq!(fixture.posts().await, 1);
    let tasks = fixture.engine.download_history().unwrap().tasks;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].release_title, "A.Film.2025.1080p.WEB-DL");
}

#[tokio::test]
async fn tv_subscription_retries_original_title_for_missing_episodes() {
    let fixture = Fixture::new().await;
    let tracker = MockServer::start().await;
    let site = fixture
        .engine
        .save_site(
            SiteConfig {
                name: "M-Team".into(),
                url: tracker.uri(),
                kind: SiteKind::Mtorrent,
                ..Default::default()
            },
            Some("fixture-key"),
        )
        .unwrap();
    let mut sub = subscription();
    sub.media.kind = "tv".into();
    sub.media.title = "本地剧名".into();
    sub.media.original_title = "Original Show".into();
    sub.query = sub.media.title.clone();
    sub.season = Some(2);
    sub.start_episode = 2;
    sub.end_episode = Some(3);
    sub.source_policy.site_ids = Some(vec![site.config.id]);
    fixture.save(sub);

    for (title, rows) in [
        (
            "本地剧名",
            vec![json!({
                "id": 1, "name": "本地剧名.2026.S01E03.1080p.WEB-DL",
                "size": 1024, "status": {"seeders": 10}
            })],
        ),
        ("Original Show", Vec::new()),
    ] {
        Mock::given(method("POST"))
            .and(path("/api/torrent/search"))
            .and(wiremock::matchers::body_partial_json(json!({
                "keyword": title, "categories": ["403", "402", "435", "438", "404", "405"]
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "code": "0", "data": {"data": rows, "pageNumber": 1, "totalPages": 1}
            })))
            .expect(1)
            .mount(&tracker)
            .await;
    }
    let mut localized = release('a');
    localized["guid"] = json!("localized-episode");
    localized["title"] = json!("本地剧名.2026.S02E02.1080p.WEB-DL");
    Mock::given(path("/api/v1/search"))
        .and(wiremock::matchers::query_param("query", "本地剧名"))
        .respond_with(ResponseTemplate::new(200).set_body_json([localized]))
        .expect(1)
        .mount(&fixture.server)
        .await;
    let mut episode = release('b');
    episode["title"] = json!("Original.Show.2026.S02E03.1080p.WEB-DL");
    Mock::given(path("/api/v1/search"))
        .and(wiremock::matchers::query_param("query", "Original Show"))
        .respond_with(ResponseTemplate::new(200).set_body_json([episode]))
        .expect(1)
        .mount(&fixture.server)
        .await;

    fixture.engine.run_subscriptions(true).await.unwrap();
    assert_eq!(fixture.posts().await, 2);
    let records = fixture.engine.acquisitions().unwrap();
    assert_eq!(records.len(), 2);
    for episode in [2, 3] {
        assert!(records.iter().any(|record| record.scope
            == AcquisitionScope::Episodes {
                season: 2,
                episodes: vec![episode],
            }));
    }
    fixture.server.verify().await;
    tracker.verify().await;
}

#[tokio::test]
async fn movie_search_prefers_explicit_tmdb_identity_over_title_and_year() {
    let fixture = Fixture::new().await;
    let mut wrong = release('a');
    wrong["title"] = json!("A.Film.2026.2160p.[tmdbid-43].WEB-DL");
    let mut conflicting = release('b');
    conflicting["title"] = json!("A.Film.2026.2160p.[tmdbid-42].{tmdb-43}.WEB-DL");
    let mut identified = release('c');
    identified["title"] = json!("Alternate.Name.1080p.WEB-DL");
    let mut series = release('d');
    series["title"] = json!("A.Film.2026.2160p.{[type=tv;tmdbid=42]}.WEB-DL");
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![
            wrong,
            conflicting,
            series,
            identified,
        ]))
        .mount(&fixture.server)
        .await;
    let mut sub = subscription();
    sub.custom_words = vec!["Alternate => Alternate{[type=movie;tmdbid=42]}".into()];
    fixture.save(sub);

    fixture.engine.run_subscriptions(true).await.unwrap();
    fixture.engine.run_subscriptions(true).await.unwrap();
    assert_eq!(fixture.posts().await, 1);
    let task = fixture.engine.download_history().unwrap().tasks.remove(0);
    assert_eq!(task.release_title, "Alternate.Name.1080p.WEB-DL");
}

#[tokio::test]
async fn categorized_unit3d_search_keeps_paging_after_a_page_without_movies() {
    use moviepilot_core::commands::CommandRequest;
    use wiremock::matchers::{header, query_param};

    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    let site = fixture
        .engine
        .save_site(
            SiteConfig {
                name: "UNIT3D".into(),
                url: server.uri(),
                kind: SiteKind::Unit3d,
                max_pages: 2,
                ..Default::default()
            },
            Some("fixture-token"),
        )
        .unwrap();
    for (page, body) in [
        (
            "1",
            json!({
                "data": [
                    {"id": 1, "attributes": {"name": "Film Series S01E02", "category": "TV Shows"}},
                    {"id": 2, "attributes": {"name": "Film Soundtrack", "category": "Music"}}
                ],
                "links": {"next": "/api/torrents/filter?page=2"}
            }),
        ),
        (
            "2",
            json!({
                "data": [
                    {"id": 3, "attributes": {"name": "Film 2026 1080p", "category": "Movies"}},
                    {"id": 4, "attributes": {"name": "Film Live", "category": "Music"}}
                ],
                "links": {"next": null}
            }),
        ),
    ] {
        Mock::given(path("/api/torrents/filter"))
            .and(header("Authorization", "Bearer fixture-token"))
            .and(query_param("name", "Film"))
            .and(query_param("page", page))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&server)
            .await;
    }
    for (page, expected_titles, next_sites) in [
        (0, json!([]), json!([site.config.id])),
        (1, json!(["Film 2026 1080p"]), json!([])),
    ] {
        let result = fixture
            .engine
            .execute(CommandRequest::SearchResourcesWithQuery {
                query: ResourceQuery::Categorized {
                    query: "Film".into(),
                    kind: ResourceMediaKind::Movie,
                },
                site_ids: Some(vec![site.config.id.clone()]),
                include_prowlarr: Some(false),
                page: Some(page),
            })
            .await
            .unwrap();
        assert_eq!(result["failures"], json!([]));
        assert_eq!(result["next_site_ids"], next_sites);
        let titles = result["releases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|release| &release["title"])
            .collect::<Vec<_>>();
        assert_eq!(json!(titles), expected_titles);
    }
}

#[tokio::test]
async fn unit3d_subscription_uses_imdb_description_and_promotion_together() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    let site = fixture
        .engine
        .save_site(
            SiteConfig {
                name: "UNIT3D".into(),
                url: server.uri(),
                kind: SiteKind::Unit3d,
                ..Default::default()
            },
            Some("fixture-token"),
        )
        .unwrap();
    Mock::given(path("/api/torrents/filter"))
        .and(wiremock::matchers::query_param("imdbId", "0000042"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                {"id":1,"attributes":{"name":"A.Film.2026.2160p.WEB-DL","category":"Movies","imdb_id":43,"seeders":10,"description":"Original audio","freeleech":"70%"}},
                {"id":2,"attributes":{"name":"Alternate.Name.1080p.WEB-DL","category":"Movies","imdb_id":42,"seeders":10,"description":"<p>Original <b>audio</b></p>","freeleech":"70%","double_upload":true}},
                {"id":3,"attributes":{"name":"Another.Name.2160p.WEB-DL","category":"Movies","imdb_id":0,"seeders":10}},
                {"id":4,"attributes":{"name":"Alternate.Name.2160p.WEB-DL","category":"Movies","imdb_id":42,"seeders":10,"description":"Dubbed audio","freeleech":"70%"}},
                {"id":5,"attributes":{"name":"Alternate.Name.2160p.WEB-DL","category":"Movies","imdb_id":42,"seeders":10,"description":"Original audio","freeleech":"50%"}},
                {"id":6,"attributes":{"name":"Alternate.Name.2160p.BluRay","category":"TV Shows","imdb_id":42,"seeders":10,"description":"Original audio","freeleech":"70%"}},
                {"id":7,"attributes":{"name":"Alternate.Name.2160p.Remux","category":"Music","imdb_id":42,"seeders":10,"description":"Original audio","freeleech":"70%"}},
                {"id":8,"attributes":{"name":"Custom.Category.720p.WEB-DL","category":"Archive","imdb_id":42,"seeders":10}}
            ]
        })))
        .expect(2)
        .mount(&server)
        .await;
    let provider = DirectSite::new(site.config.clone(), Some("fixture-token".into())).unwrap();
    let page = provider
        .search_query_page(
            &ResourceQuery::Imdb {
                id: "tt0000042".into(),
                kind: ResourceMediaKind::Movie,
            },
            0,
        )
        .await
        .unwrap();
    assert_eq!(page.releases[1].attributes.upload_volume_factor, Some(2.0));
    assert_eq!(page.releases[2].attributes.upload_volume_factor, None);
    assert_eq!(page.releases.len(), 6);
    assert_eq!(page.releases[5].title, "Custom.Category.720p.WEB-DL");
    Mock::given(path("/api/torrents/2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data":{"attributes":{"download_link":format!("{}/download/2", server.uri())}}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/download/2"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(
            b"d4:infod6:lengthi5e4:name15:A.Film.2026.mkv12:piece lengthi16e6:pieces20:12345678901234567890ee",
        ))
        .expect(1)
        .mount(&server)
        .await;
    let mut sub = subscription();
    sub.media.imdb_id = Some("tt0000042".into());
    sub.search_imdb = true;
    sub.quality.rule_groups = vec!["unit3d_movies".into()];
    fixture
        .engine
        .save_release_rule_catalog(ReleaseRuleCatalog {
            rules: vec![ReleaseRule {
                id: "original_audio".into(),
                name: "Original audio".into(),
                fields: vec![ReleaseMatchField::Description],
                required: "Original audio".into(),
                download_volume_factor: Some(0.3),
                ..Default::default()
            }],
            groups: vec![ReleaseRuleGroup {
                id: "unit3d_movies".into(),
                name: "UNIT3D movies".into(),
                expression: "original_audio".into(),
                ..Default::default()
            }],
            ..Default::default()
        })
        .unwrap();
    sub.source_policy.site_ids = Some(vec![site.config.id]);
    sub.source_policy.include_prowlarr = false;
    fixture.save(sub);

    fixture.engine.run_subscriptions(true).await.unwrap();

    assert_eq!(fixture.posts().await, 1);
    let tasks = fixture.engine.download_history().unwrap().tasks;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].release_title, "Alternate.Name.1080p.WEB-DL");
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
}

#[tokio::test]
async fn imdb_subscription_search_preserves_custom_fallback_and_deduplicates_downloads() {
    for (saved_id, resolved_id, expected_query, expected_type) in [
        (Some("tt0000042"), None, "{imdbid:tt0000042}", "movie"),
        (None, Some("tt0000042"), "{imdbid:tt0000042}", "movie"),
        (None, None, "Custom 原片名", "search"),
    ] {
        let fixture = Fixture::new().await;
        let mut settings = fixture.engine.settings().unwrap();
        settings.tmdb_url = fixture.server.uri();
        fixture.engine.save_settings(settings).unwrap();
        fixture
            .engine
            .set_secret("tmdb_token", "isolated-token")
            .unwrap();
        Mock::given(path("/movie/42"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"id":42,"title":"A Film","imdb_id":resolved_id})),
            )
            .expect(if saved_id.is_some() { 0 } else { 1 })
            .mount(&fixture.server)
            .await;
        Mock::given(path("/api/v1/search"))
            .and(wiremock::matchers::query_param("query", expected_query))
            .and(wiremock::matchers::query_param("type", expected_type))
            .respond_with(ResponseTemplate::new(200).set_body_json(vec![release('a')]))
            .mount(&fixture.server)
            .await;
        let mut sub = subscription();
        sub.search_imdb = true;
        sub.media.imdb_id = saved_id.map(str::to_owned);
        sub.query = "Custom 原片名".into();
        let sub = fixture.save(sub);
        fixture.engine.run_subscriptions(true).await.unwrap();
        fixture.engine.run_subscriptions(true).await.unwrap();
        assert_eq!(fixture.posts().await, 1);
        let reopened = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
        let saved = reopened.subscriptions().unwrap().remove(0);
        assert!(saved.search_imdb);
        assert_eq!(saved.query, sub.query);
        assert_eq!(reopened.download_history().unwrap().tasks.len(), 1);
        let jobs = reopened.db.list::<Job>("jobs").unwrap();
        assert!(
            jobs.iter()
                .all(|job| matches!(job.state.as_str(), "completed" | "skipped")),
            "{:?}",
            jobs.iter()
                .map(|job| (&job.id, &job.kind, &job.state, &job.detail))
                .collect::<Vec<_>>()
        );
    }
}

#[tokio::test]
async fn imdb_subscription_metadata_failures_edits_and_cancellation_never_query_or_submit() {
    for mode in ["authentication", "malformed", "changed", "cancelled"] {
        let fixture = Fixture::new().await;
        let mut settings = fixture.engine.settings().unwrap();
        settings.tmdb_url = fixture.server.uri();
        fixture.engine.save_settings(settings).unwrap();
        fixture
            .engine
            .set_secret("tmdb_token", "isolated-token")
            .unwrap();
        let mut sub = subscription();
        sub.search_imdb = true;
        let sub = fixture.save(sub);
        let weak = Arc::downgrade(&fixture.engine);
        let sub_id = sub.id.clone();
        Mock::given(path("/movie/42"))
            .respond_with(move |_: &wiremock::Request| {
                if mode == "changed" {
                    let e = weak.upgrade().unwrap();
                    let mut sub = e.subscriptions().unwrap().remove(0);
                    sub.enabled = false;
                    e.save_subscription(sub).unwrap();
                }
                if mode == "authentication" { return ResponseTemplate::new(401); }
                ResponseTemplate::new(200).set_body_json(json!({"id":42,"title":"A Film","imdb_id":if mode=="malformed" {"bad-id"}else{"tt0000042"}}))
                    .set_delay(if mode=="cancelled" {Duration::from_secs(2)}else{Duration::ZERO})
            }).expect(1).mount(&fixture.server).await;
        if mode == "cancelled" {
            let job = fixture.engine.start_subscription_search(&sub_id).unwrap();
            fixture.wait_request("/movie/42").await;
            fixture.engine.cancel_job(&job.id).unwrap();
            tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    if fixture
                        .engine
                        .db
                        .get::<Job>("jobs", &job.id)
                        .unwrap()
                        .unwrap()
                        .state
                        == "cancelled"
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
        } else {
            fixture.engine.run_subscriptions(true).await.unwrap();
            fixture.error(match mode {
                "malformed" => "metadata_response",
                "changed" => "subscription_changed",
                _ => mode,
            });
        }
        let requests = fixture.server.received_requests().await.unwrap();
        assert!(!requests.iter().any(|r| r.url.path() == "/api/v1/search"));
        assert_eq!(fixture.posts().await, 0);
        assert!(fixture.engine.download_history().unwrap().tasks.is_empty());
    }
}

fn subscription() -> Subscription {
    serde_json::from_value(json!({"id":"", "media":{"id":42,"kind":"movie","title":"A Film","original_title":"A Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8},"query":"A Film","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null})).unwrap()
}
fn release(digit: char) -> Value {
    json!({"guid":"private-guid", "title":"A.Film.2026.1080p.WEB-DL", "downloadUrl":format!("magnet:?xt=urn:btih:{}",digit.to_string().repeat(40)),"size":1024,"seeders":10,"protocol":"torrent","indexer":"Fixture"})
}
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
        engine.save_settings(settings).unwrap();
        engine
            .set_secret("prowlarr_key", "fixture-indexer")
            .unwrap();
        let password = uuid::Uuid::new_v4().simple().to_string();
        engine
            .set_secret("qbittorrent_password", &password)
            .unwrap();
        for (endpoint, body) in [
            ("/api/v2/auth/login", "Ok."),
            ("/api/v2/torrents/add", "Ok."),
            ("/api/v2/torrents/info", "[]"),
        ] {
            Mock::given(path(endpoint))
                .respond_with(ResponseTemplate::new(200).set_body_string(body))
                .mount(&server)
                .await;
        }
        Self {
            root,
            server,
            engine,
            vault,
        }
    }
    async fn search(&self, delay: Duration) {
        Mock::given(path("/api/v1/search"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(vec![release('a')])
                    .set_delay(delay),
            )
            .mount(&self.server)
            .await;
    }
    fn save(&self, sub: Subscription) -> Subscription {
        self.engine.save_subscription(sub).unwrap();
        self.engine.subscriptions().unwrap().remove(0)
    }
    async fn posts(&self) -> usize {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == "/api/v2/torrents/add")
            .count()
    }
    fn error(&self, code: &str) {
        assert!(self.engine.db.list::<Job>("jobs").unwrap().iter().any(|job| matches!(&job.localized_detail,Some(LocalizedMessage::Error{code:value,..}) if value == code)), "missing job error {code}");
    }
    async fn feed(&self, name: &str, digit: char, delay: Duration) -> RssFeed {
        let url = format!("{}/{}?passkey=private-feed-key", self.server.uri(), name);
        Mock::given(path(format!("/{name}"))).respond_with(ResponseTemplate::new(200).set_body_string(format!("<rss><channel><item><title>A.Film.2026.1080p.WEB-DL</title><enclosure url=\"magnet:?xt=urn:btih:{}\"/><seeders>10</seeders></item></channel></rss>",digit.to_string().repeat(40))).set_delay(delay)).mount(&self.server).await;
        self.engine
            .save_rss_feed(
                RssFeed {
                    id: String::new(),
                    revision: String::new(),
                    name: name.into(),
                    enabled: true,
                    interval_minutes: 5,
                    last_run: None,
                    last_error: None,
                    auth_saved: false,
                },
                Some(&url),
            )
            .unwrap();
        self.engine
            .rss_feeds()
            .unwrap()
            .into_iter()
            .find(|feed| feed.name == name)
            .unwrap()
    }
    async fn wait_request(&self, endpoint: &str) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if self
                    .server
                    .received_requests()
                    .await
                    .unwrap()
                    .iter()
                    .any(|request| request.url.path() == endpoint)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
}

#[test]
fn defaults_preserve_existing_sources_and_explicit_empty_modes_are_validated() {
    let mut sub = subscription();
    assert_eq!(sub.source_policy, SubscriptionSourcePolicy::default());
    let workflow: WorkflowSubscriptionPolicy = serde_json::from_value(json!({})).unwrap();
    assert_eq!(workflow.source_policy, sub.source_policy);
    sub.source_policy.site_ids = Some(vec![]);
    sub.source_policy.include_prowlarr = false;
    assert_eq!(
        automation::validate_subscription(&sub).unwrap_err().code,
        "subscription_sources"
    );
    sub.source = SubscriptionSource::Rss;
    automation::validate_subscription(&sub).unwrap();
    sub.source_policy.rss_feed_ids = Some(vec![]);
    assert_eq!(
        automation::validate_subscription(&sub).unwrap_err().code,
        "subscription_sources"
    );
    for ids in [
        vec!["".into()],
        vec![" padded ".into()],
        vec!["same".into(), "same".into()],
        vec!["x".repeat(129)],
        (0..101).map(|id| id.to_string()).collect(),
    ] {
        sub.source_policy.rss_feed_ids = Some(ids);
        assert_eq!(
            automation::validate_subscription(&sub).unwrap_err().code,
            "subscription_sources"
        );
    }
}

#[tokio::test]
async fn explicit_prowlarr_selection_never_contacts_unselected_sites_and_survives_restart() {
    let fixture = Fixture::new().await;
    fixture.search(Duration::ZERO).await;
    let site_server = MockServer::start().await;
    fixture
        .engine
        .save_site(
            SiteConfig {
                name: "Unselected".into(),
                url: site_server.uri(),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let mut sub = subscription();
    sub.source_policy.site_ids = Some(vec![]);
    let saved = fixture.save(sub);
    let engine = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    assert_eq!(
        engine.subscriptions().unwrap()[0].source_policy,
        saved.source_policy
    );
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(fixture.posts().await, 1);
    assert!(site_server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn selected_site_retains_page_one_when_partial_results_are_allowed() {
    let fixture = Fixture::new().await;
    let site_server = MockServer::start().await;
    let unused = MockServer::start().await;
    let site = fixture
        .engine
        .save_site(
            SiteConfig {
                name: "Selected".into(),
                url: site_server.uri(),
                max_pages: 2,
                ..Default::default()
            },
            Some("fixture-cookie"),
        )
        .unwrap();
    fixture
        .engine
        .save_site(
            SiteConfig {
                name: "Other".into(),
                url: unused.uri(),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    Mock::given(path("/torrents.php"))
        .and(wiremock::matchers::query_param("page", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<table class="torrents">
            <tr><td class="colhead">Name</td><td class="colhead">Size</td>
                <td class="colhead"><img alt="Seeders" src="seeders.gif"></td></tr>
            <tr><td><a href="details.php?id=1" title="A Film 2026 1080p WEB-DL">A Film</a>
                <a href="download.php?id=1">Download</a></td><td>1 GiB</td><td>10</td></tr>
            </table><a href="?page=1">Next</a>"#,
        ))
        .expect(2)
        .mount(&site_server)
        .await;
    Mock::given(path("/torrents.php"))
        .and(wiremock::matchers::query_param("page", "1"))
        .respond_with(ResponseTemplate::new(404))
        .expect(2)
        .mount(&site_server)
        .await;
    Mock::given(path("/download.php"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(
            b"d4:infod6:lengthi5e4:name15:A.Film.2026.mkv12:piece lengthi16e6:pieces20:12345678901234567890ee",
        ))
        .expect(1)
        .mount(&site_server)
        .await;
    let mut sub = subscription();
    sub.source_policy.site_ids = Some(vec![site.config.id]);
    sub.source_policy.include_prowlarr = false;
    sub.source_policy.allow_partial = false;
    let mut sub = fixture.save(sub);
    fixture.engine.run_subscriptions(true).await.unwrap();
    fixture.error("subscription_search_incomplete");
    assert_eq!(fixture.posts().await, 0);

    sub.source_policy.allow_partial = true;
    fixture.save(sub);
    fixture.engine.run_subscriptions(true).await.unwrap();
    assert_eq!(fixture.posts().await, 1);
    assert!(unused.received_requests().await.unwrap().is_empty());
    assert!(!fixture
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .any(|request| request.url.path() == "/api/v1/search"));
}

#[tokio::test]
async fn strict_search_refuses_partial_results_and_opt_in_uses_only_successful_sources() {
    let fixture = Fixture::new().await;
    fixture.search(Duration::ZERO).await;
    let bad = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&bad)
        .await;
    let site = fixture
        .engine
        .save_site(
            SiteConfig {
                name: "Unavailable".into(),
                url: bad.uri(),
                ..Default::default()
            },
            Some("fixture-cookie"),
        )
        .unwrap();
    let mut sub = subscription();
    sub.source_policy.site_ids = Some(vec![site.config.id]);
    sub.source_policy.allow_partial = false;
    let mut sub = fixture.save(sub);
    fixture.engine.run_subscriptions(true).await.unwrap();
    fixture.error("subscription_search_incomplete");
    assert_eq!(fixture.posts().await, 0);
    assert!(fixture.engine.acquisitions().unwrap().is_empty());
    let page = fixture
        .engine
        .execute(
            moviepilot_core::commands::CommandRequest::SubscriptionActivity {
                id: sub.id.clone(),
                history: false,
                before: None,
            },
        )
        .await
        .unwrap();
    let sources = &page["searches"][0]["subscription_search"]["sources"];
    assert_eq!(sources[0]["name"], "Prowlarr");
    assert_eq!(sources[0]["state"], "completed");
    assert_eq!(sources[0]["candidates"], 1);
    assert_eq!(sources[1]["name"], "Unavailable");
    assert_eq!(sources[1]["state"], "failed");
    assert_eq!(sources[1]["error_code"], "authentication");
    sub.source_policy.allow_partial = true;
    fixture.save(sub);
    fixture.engine.run_subscriptions(true).await.unwrap();
    assert_eq!(fixture.posts().await, 1);
    assert!(fixture.engine.db.list::<Notification>("notifications").unwrap().iter().any(|notice|matches!(&notice.localized_message,Some(LocalizedMessage::Error{code,..}) if code=="subscription_search_partial")));
}

#[tokio::test]
async fn strict_search_rejects_result_limits_before_any_submission() {
    let fixture = Fixture::new().await;
    let tracker = MockServer::start().await;
    let site = fixture
        .engine
        .save_site(
            SiteConfig {
                name: "Limited tracker".into(),
                url: tracker.uri(),
                kind: SiteKind::TorrentLeech,
                ..Default::default()
            },
            Some("fixture-cookie"),
        )
        .unwrap();
    let rows: Vec<_> = (1..=100)
        .map(|id| json!({"fid":id,"filename":"A.Film.2026.torrent","name":"A Film 2026 1080p WEB-DL","size":1024,"seeders":10,"categoryID":8}))
        .collect();
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "torrentList": rows, "numFound": 150
        })))
        .mount(&tracker)
        .await;
    let mut sub = subscription();
    sub.source_policy.site_ids = Some(vec![site.config.id]);
    sub.source_policy.include_prowlarr = false;
    sub.source_policy.allow_partial = false;
    fixture.save(sub);
    fixture.engine.run_subscriptions(true).await.unwrap();
    fixture.error("subscription_search_incomplete");
    assert_eq!(fixture.posts().await, 0);
    assert_eq!(tracker.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn partial_site_budget_deferral_resumes_only_unfinished_sites_without_repeating_success() {
    exercise_deferred_subscription(false).await;
}

#[tokio::test]
async fn strict_search_waits_and_rechecks_every_source_after_restart() {
    let fixture = Fixture::new().await;
    fixture.search(Duration::ZERO).await;
    let tracker = MockServer::start().await;
    let site = fixture
        .engine
        .save_site(
            SiteConfig {
                name: "Cooling".into(),
                url: tracker.uri(),
                ..Default::default()
            },
            Some("fixture-cookie"),
        )
        .unwrap();
    Mock::given(path("/torrents.php"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&tracker)
        .await;
    let failed = fixture.engine.search_resources("A Film").await.unwrap();
    assert_eq!(failed.failures[0].code, "authentication");

    let mut sub = subscription();
    sub.source_policy.allow_partial = false;
    sub.source_policy.site_ids = Some(vec![site.config.id.clone()]);
    fixture.save(sub);
    fixture.engine.run_subscriptions(true).await.unwrap();
    assert_eq!(fixture.posts().await, 0);
    let mut job = fixture
        .engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .into_iter()
        .find(|job| job.kind == "subscription" && job.state == "queued")
        .unwrap();
    let search = job.subscription_search.as_mut().unwrap();
    assert_eq!(search.pending_site_ids, Some(vec![site.config.id.clone()]));
    assert!(search.deferred_until.is_some());
    search.deferred_until = Some("2000-01-01T00:00:00Z".into());
    fixture.engine.db.put("jobs", &job.id, &job).unwrap();

    let mut budget: Value = fixture
        .engine
        .db
        .get("site_search_budgets", &site.config.id)
        .unwrap()
        .unwrap();
    budget["next_allowed_at"] = json!(0);
    fixture
        .engine
        .db
        .put("site_search_budgets", &site.config.id, &budget)
        .unwrap();
    Mock::given(path("/torrents.php"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<table class="torrents"><tr><td class="colhead">Name</td>
            <td class="colhead">Size</td><td class="colhead">Seeders</td></tr></table>"#,
        ))
        .with_priority(1)
        .expect(1)
        .mount(&tracker)
        .await;
    let reopened = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    reopened.resume_subscription_searches().await.unwrap();
    let finished = reopened.db.get::<Job>("jobs", &job.id).unwrap().unwrap();
    assert_eq!(finished.state, "completed");
    let sources = finished.subscription_search.unwrap().sources;
    assert_eq!(sources.len(), 2);
    assert!(sources
        .iter()
        .all(|source| source.state == SearchSourceState::Completed));
    assert_eq!(fixture.posts().await, 1);
}

#[tokio::test]
async fn stop_search_cancels_a_deferred_tracker_and_survives_restart() {
    exercise_deferred_subscription(true).await;
}

async fn exercise_deferred_subscription(cancel: bool) {
    let fixture = Fixture::new().await;
    let mut unmatched = release('a');
    unmatched["title"] = json!("Other.Film.2026.1080p.WEB-DL");
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![unmatched]))
        .mount(&fixture.server)
        .await;
    let cooling = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/torrents.php"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&cooling)
        .await;
    let site = fixture
        .engine
        .save_site(
            SiteConfig {
                name: "Cooling".into(),
                url: cooling.uri(),
                ..Default::default()
            },
            Some("fixture-cookie"),
        )
        .unwrap();
    let mut sub = subscription();
    sub.source_policy.allow_partial = true;
    let saved = fixture.save(sub);
    let failed = fixture.engine.search_resources("A Film").await.unwrap();
    assert_eq!(failed.failures[0].code, "authentication");

    fixture.engine.run_subscriptions(true).await.unwrap();
    assert_eq!(fixture.posts().await, 0);
    let prowlarr_requests = fixture
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path() == "/api/v1/search")
        .count();
    let deferred_job = fixture
        .engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .into_iter()
        .find(|job| job.kind == "subscription" && job.state == "queued")
        .unwrap();
    let context = deferred_job.subscription_search.as_ref().unwrap();
    assert_eq!(
        context.pending_site_ids.as_deref(),
        Some(&[site.config.id.clone()][..])
    );
    assert!(context.deferred_until.is_some());
    assert_eq!(context.sources.len(), 2);
    assert_eq!(context.sources[0].state, SearchSourceState::Deferred);
    assert_eq!(context.sources[0].retry_at, context.deferred_until);
    assert_eq!(context.sources[1].name, "Prowlarr");
    assert_eq!(context.sources[1].candidates, Some(1));
    assert!(matches!(
        deferred_job.localized_detail,
        Some(LocalizedMessage::SubscriptionSearchDeferred { sites: 1, .. })
    ));

    if cancel {
        let batch = fixture
            .engine
            .cancel_subscription_search_batch(context.batch_id.as_deref().unwrap())
            .unwrap();
        assert_eq!(batch.state, "cancelled");
        assert_eq!(batch.cancelled_count, 1);
        assert!(batch.resume_cursor.is_none());
        let reopened = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
        reopened.resume_subscription_searches().await.unwrap();
        let job = reopened
            .db
            .get::<Job>("jobs", &deferred_job.id)
            .unwrap()
            .unwrap();
        assert_eq!(job.state, "cancelled");
        let search = job.subscription_search.unwrap();
        assert!(search.pending_site_ids.is_none());
        assert!(search.deferred_until.is_none());
        assert_eq!(fixture.posts().await, 0);
        return;
    }

    let mut budget: Value = fixture
        .engine
        .db
        .get("site_search_budgets", &site.config.id)
        .unwrap()
        .unwrap();
    budget["next_allowed_at"] = json!(chrono::Utc::now().timestamp() + 3600);
    fixture
        .engine
        .db
        .put("site_search_budgets", &site.config.id, &budget)
        .unwrap();
    let mut job = deferred_job;
    job.subscription_search.as_mut().unwrap().deferred_until = Some("2000-01-01T00:00:00Z".into());
    fixture.engine.db.put("jobs", &job.id, &job).unwrap();

    {
        let reopened = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
        reopened.resume_subscription_searches().await.unwrap();
        let waiting = reopened.db.get::<Job>("jobs", &job.id).unwrap().unwrap();
        assert_eq!(waiting.state, "queued");
        let context = waiting.subscription_search.unwrap();
        assert_eq!(context.pending_site_ids, Some(vec![site.config.id.clone()]));
        assert_ne!(
            context.deferred_until,
            job.subscription_search.as_ref().unwrap().deferred_until
        );
    }

    budget["next_allowed_at"] = json!(0);
    fixture
        .engine
        .db
        .put("site_search_budgets", &site.config.id, &budget)
        .unwrap();
    fixture.engine.db.put("jobs", &job.id, &job).unwrap();
    Mock::given(method("GET"))
        .and(path("/torrents.php"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(
                "<table class=\"torrents\"><tr><td class=\"colhead\">Name</td><td class=\"colhead\">Size</td><td class=\"colhead\"><img alt=\"Seeders\" src=\"seeders.gif\"></td></tr></table>",
            ),
        )
        .with_priority(1)
        .expect(1)
        .mount(&cooling)
        .await;

    let reopened = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    reopened.resume_subscription_searches().await.unwrap();
    let finished = reopened.db.get::<Job>("jobs", &job.id).unwrap().unwrap();
    assert_eq!(finished.state, "completed");
    let sources = &finished.subscription_search.as_ref().unwrap().sources;
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].state, SearchSourceState::Completed);
    assert_eq!(sources[0].candidates, Some(0));
    assert_eq!(sources[0].retry_at, None);
    assert_eq!(sources[1].name, "Prowlarr");
    assert_eq!(sources[1].candidates, Some(1));
    assert_eq!(
        finished
            .subscription_search
            .as_ref()
            .unwrap()
            .pending_site_ids,
        None
    );
    assert_eq!(
        cooling
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == "/torrents.php")
            .count(),
        2
    );
    assert_eq!(
        fixture
            .server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == "/api/v1/search")
            .count(),
        prowlarr_requests
    );
    assert_eq!(fixture.posts().await, 0);
    assert_eq!(
        finished.subscription_search.unwrap().subscription_id,
        saved.id
    );
}

#[tokio::test]
async fn paused_or_removed_selected_sites_never_fall_back_to_prowlarr() {
    let fixture = Fixture::new().await;
    fixture.search(Duration::ZERO).await;
    let mut site = fixture
        .engine
        .save_site(
            SiteConfig {
                name: "Paused".into(),
                url: fixture.server.uri(),
                enabled: false,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let mut sub = subscription();
    sub.source_policy.site_ids = Some(vec![site.config.id.clone()]);
    fixture.save(sub);
    fixture.engine.run_subscriptions(true).await.unwrap();
    fixture.error("site_changed");
    site.config.enabled = true;
    fixture.engine.save_site(site.config.clone(), None).unwrap();
    fixture.engine.delete_site(&site.config.id).unwrap();
    fixture.engine.run_subscriptions(true).await.unwrap();
    assert_eq!(fixture.posts().await, 0);
    assert!(fixture.server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn pausing_a_selected_site_during_login_blocks_even_a_prowlarr_candidate() {
    let fixture = Fixture::new().await;
    fixture.search(Duration::ZERO).await;
    let tracker = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&tracker)
        .await;
    let mut site = fixture
        .engine
        .save_site(
            SiteConfig {
                name: "Selected".into(),
                url: tracker.uri(),
                ..Default::default()
            },
            Some("fixture-cookie"),
        )
        .unwrap();
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .set_delay(Duration::from_millis(250)),
        )
        .with_priority(1)
        .mount(&fixture.server)
        .await;
    let mut sub = subscription();
    sub.source_policy.site_ids = Some(vec![site.config.id.clone()]);
    fixture.save(sub);
    let engine = fixture.engine.clone();
    let running = tokio::spawn(async move { engine.run_subscriptions(true).await });
    fixture.wait_request("/api/v2/auth/login").await;
    site.config.enabled = false;
    fixture.engine.save_site(site.config, None).unwrap();
    running.await.unwrap().unwrap();
    fixture.error("site_changed");
    assert_eq!(fixture.posts().await, 0);
    assert_eq!(
        fixture.engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Failed
    );
}

#[tokio::test]
async fn rss_routes_only_selected_feeds_and_deduplicates_after_restart() {
    let fixture = Fixture::new().await;
    let allowed = fixture.feed("allowed", 'a', Duration::ZERO).await;
    fixture.feed("excluded", 'b', Duration::ZERO).await;
    let mut sub = subscription();
    sub.source = SubscriptionSource::Rss;
    sub.source_policy.rss_feed_ids = Some(vec![allowed.id]);
    fixture.save(sub);
    fixture.engine.run_rss(true).await.unwrap();
    let engine = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    engine.run_rss(true).await.unwrap();
    assert_eq!(fixture.posts().await, 1);
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    assert_eq!(
        engine.download_history().unwrap().tasks[0]
            .info_hash
            .as_deref(),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    assert!(!serde_json::to_string(&engine.rss_feeds().unwrap())
        .unwrap()
        .contains("private-feed-key"));
}

#[tokio::test]
async fn unavailable_selected_feed_blocks_other_feeds_without_expanding_scope() {
    let fixture = Fixture::new().await;
    let mut chosen = fixture.feed("chosen", 'a', Duration::ZERO).await;
    let other = fixture.feed("other", 'b', Duration::ZERO).await;
    let mut sub = subscription();
    sub.source = SubscriptionSource::Rss;
    sub.source_policy.rss_feed_ids = Some(vec![chosen.id.clone(), other.id]);
    fixture.save(sub);
    chosen.enabled = false;
    fixture.engine.save_rss_feed(chosen.clone(), None).unwrap();
    fixture.engine.run_rss(true).await.unwrap();
    fixture.error("subscription_feed_unavailable");
    fixture.engine.delete_rss_feed(&chosen.id).unwrap();
    fixture.engine.run_rss(true).await.unwrap();
    assert_eq!(fixture.posts().await, 0);
}

#[tokio::test]
async fn changed_feed_during_fetch_cannot_submit_or_update_new_feed_timestamp() {
    let fixture = Fixture::new().await;
    let feed = fixture
        .feed("delayed", 'a', Duration::from_millis(250))
        .await;
    let mut sub = subscription();
    sub.source = SubscriptionSource::Rss;
    sub.source_policy.rss_feed_ids = Some(vec![feed.id.clone()]);
    fixture.save(sub);
    let engine = fixture.engine.clone();
    let running = tokio::spawn(async move { engine.run_rss(true).await });
    fixture.wait_request("/delayed").await;
    fixture.engine.save_rss_feed(feed.clone(), None).unwrap();
    running.await.unwrap().unwrap();
    fixture.error("subscription_feed_changed");
    assert_eq!(fixture.posts().await, 0);
    let updated = fixture.engine.rss_feeds().unwrap().remove(0);
    assert_ne!(updated.revision, feed.revision);
    assert!(updated.last_run.is_none());
}

#[tokio::test]
async fn feed_change_during_downloader_login_is_rechecked_before_the_write() {
    let fixture = Fixture::new().await;
    let feed = fixture.feed("before-login", 'a', Duration::ZERO).await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .set_delay(Duration::from_millis(250)),
        )
        .with_priority(1)
        .mount(&fixture.server)
        .await;
    let mut sub = subscription();
    sub.source = SubscriptionSource::Rss;
    sub.source_policy.rss_feed_ids = Some(vec![feed.id.clone()]);
    fixture.save(sub);
    let engine = fixture.engine.clone();
    let running = tokio::spawn(async move { engine.run_rss(true).await });
    fixture.wait_request("/api/v2/auth/login").await;
    fixture.engine.save_rss_feed(feed, None).unwrap();
    running.await.unwrap().unwrap();
    fixture.error("subscription_feed_changed");
    assert_eq!(fixture.posts().await, 0);
    let tasks = fixture.engine.download_history().unwrap().tasks;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].state, DownloadTaskState::Failed);
    assert!(!fixture
        .engine
        .db
        .has_claim(&format!("download:{}", tasks[0].release_id))
        .unwrap());
}

#[tokio::test]
async fn source_edits_during_search_cancel_old_candidates_and_preserve_new_schedule() {
    let fixture = Fixture::new().await;
    fixture.search(Duration::from_millis(250)).await;
    let mut sub = fixture.save(subscription());
    let engine = fixture.engine.clone();
    let running = tokio::spawn(async move { engine.run_subscriptions(true).await });
    fixture.wait_request("/api/v1/search").await;
    let started = fixture.engine.subscriptions().unwrap()[0]
        .last_run
        .clone()
        .unwrap();
    sub.source_policy.site_ids = Some(vec![]);
    fixture.save(sub);
    running.await.unwrap().unwrap();
    assert_eq!(fixture.posts().await, 0);
    let latest = fixture.engine.subscriptions().unwrap().remove(0);
    assert_eq!(latest.source_policy.site_ids, Some(vec![]));
    assert_eq!(latest.last_run.as_deref(), Some(started.as_str()));
}

#[tokio::test]
async fn cancelling_delayed_search_or_rss_stops_before_submissions() {
    for rss in [false, true] {
        let fixture = Fixture::new().await;
        let endpoint = if rss {
            let feed = fixture.feed("slow", 'a', Duration::from_secs(2)).await;
            let mut sub = subscription();
            sub.source = SubscriptionSource::Rss;
            sub.source_policy.rss_feed_ids = Some(vec![feed.id]);
            fixture.save(sub);
            "/slow"
        } else {
            fixture.search(Duration::from_secs(2)).await;
            fixture.save(subscription());
            "/api/v1/search"
        };
        let engine = fixture.engine.clone();
        let running = tokio::spawn(async move {
            if rss {
                engine.run_rss(true).await
            } else {
                engine.run_subscriptions(true).await
            }
        });
        fixture.wait_request(endpoint).await;
        let job = fixture
            .engine
            .db
            .list::<Job>("jobs")
            .unwrap()
            .into_iter()
            .find(|job| job.state == "running")
            .unwrap();
        fixture.engine.cancel_job(&job.id).unwrap();
        tokio::time::timeout(Duration::from_secs(1), running)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        fixture.error("cancelled");
        assert_eq!(fixture.posts().await, 0);
    }
}
