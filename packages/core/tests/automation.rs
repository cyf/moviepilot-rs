use moviepilot_core::{
    automation, models::*, providers, recognize, rss, vault::Vault, AppError, Engine, Result,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tempfile::tempdir;
use wiremock::{
    matchers::{body_string_contains, header, method, path},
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
            .ok_or_else(|| AppError::new("credentials", "Missing credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        let mut entries = self.0.lock().unwrap();
        if value.is_empty() {
            entries.remove(key);
        } else {
            entries.insert(key.into(), value.into());
        }
        Ok(())
    }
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

fn priority_catalog(engine: &Engine, expression: &str) -> ReleaseRuleCatalog {
    let mut catalog = engine.release_rule_library().unwrap().catalog;
    catalog.groups = vec![ReleaseRuleGroup {
        id: "preferred".into(),
        name: "Preferred".into(),
        expression: expression.into(),
        media_kind: None,
        category_id: None,
    }];
    engine.save_release_rule_catalog(catalog).unwrap()
}

fn category_priorities(engine: &Engine) {
    let policy: ClassificationPolicy = serde_json::from_value(serde_json::json!({
        "version":1,"revision":"","enabled":true,"category_folders":true,"fetch_missing_metadata":false,"rules":[],"aliases":{},
        "categories":[
            {"id":"series","name":"Series","media_kind":"tv","enabled":true,"path":["Series"],"labels":[]},
            {"id":"other","name":"Other","media_kind":"tv","enabled":true,"path":["Other"],"labels":[]}],
        "fallbacks":{"tv":"series"}
    })).unwrap();
    engine.save_classification_policy(policy).unwrap();
    let mut catalog = priority_catalog(engine, "H264 > H265");
    let mut category = catalog.groups[0].clone();
    category.id = "series".into();
    category.name = "Series".into();
    category.media_kind = Some("tv".into());
    category.category_id = Some("series".into());
    category.expression = "H265 > H264".into();
    catalog.groups.push(category);
    engine.save_release_rule_catalog(catalog).unwrap();
}

#[tokio::test]
async fn search_and_rss_rank_by_effective_category_and_preserve_accepted_facts_after_restart() {
    for rss in [false, true] {
        for manual in [false, true] {
            let root = tempdir().unwrap();
            let server = MockServer::start().await;
            let vault = Arc::new(MemoryVault::default());
            let e = setup(root.path(), &server, vault.clone()).await;
            category_priorities(&e);
            let mut sub = subscription();
            sub.quality.rule_groups = vec!["preferred".into(), "series".into()];
            sub.quality.allow_upgrades = true;
            if rss {
                sub.source = SubscriptionSource::Rss;
            }
            if manual {
                sub.category_id = Some("other".into());
            }
            e.save_subscription(sub).unwrap();
            let titles = [
                "A.Show.S01E01.1080p.WEB-DL.H264",
                "A.Show.S01E01.2160p.WEB-DL.H265",
            ];
            Mock::given(path("/api/v1/search"))
                .respond_with(ResponseTemplate::new(200).set_body_json(vec![
                    wire_release(titles[0], &"a".repeat(40)),
                    wire_release(titles[1], &"b".repeat(40)),
                ]))
                .mount(&server)
                .await;
            if rss {
                let xml = format!(
                    r#"<rss><channel><item><title>{}</title><seeders>10</seeders><enclosure url="magnet:?xt=urn:btih:{}"/></item><item><title>{}</title><seeders>10</seeders><enclosure url="magnet:?xt=urn:btih:{}"/></item></channel></rss>"#,
                    titles[0],
                    "a".repeat(40),
                    titles[1],
                    "b".repeat(40)
                );
                Mock::given(path("/category-feed"))
                    .respond_with(ResponseTemplate::new(200).set_body_string(xml))
                    .mount(&server)
                    .await;
                let feed = serde_json::from_value(serde_json::json!({"id":"","name":"Categories","enabled":true,"interval_minutes":15,"last_run":null,"last_error":null})).unwrap();
                e.save_rss_feed(feed, Some(&format!("{}/category-feed", server.uri())))
                    .unwrap();
            }
            Mock::given(path("/api/v2/torrents/add"))
                .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
                .expect(1)
                .mount(&server)
                .await;
            if rss {
                e.run_rss(true).await.unwrap();
            } else {
                e.run_subscriptions(true).await.unwrap();
            }
            let records = e.acquisitions().unwrap();
            assert_eq!(records.len(), 1);
            let category = if manual { "other" } else { "series" };
            assert_eq!(
                records[0]
                    .recognition
                    .rule_facts
                    .as_ref()
                    .unwrap()
                    .category_id
                    .as_deref(),
                Some(category)
            );
            assert!(records[0]
                .release_title
                .contains(if manual { "H264" } else { "H265" }));
            let task = e.download_history().unwrap().tasks.remove(0);
            assert_eq!(
                task.classification.unwrap().effective.unwrap().category_id,
                category
            );
            let mut policy = e.classification_library().unwrap().state.policy;
            policy.fallbacks.insert("tv".into(), "other".into());
            e.save_classification_policy(policy).unwrap();
            drop(e);
            let e = Engine::with_vault(root.path(), vault).unwrap();
            if rss {
                e.run_rss(true).await.unwrap();
            } else {
                e.run_subscriptions(true).await.unwrap();
            }
            // Old priority uses its accepted Series category, so a new, lower-quality H264
            // cannot become an upgrade solely because the current fallback changed.
            let records = e.acquisitions().unwrap();
            assert_eq!(records.len(), 1);
            assert_eq!(
                records[0]
                    .recognition
                    .rule_facts
                    .as_ref()
                    .unwrap()
                    .category_id
                    .as_deref(),
                Some(category)
            );
        }
    }
}

#[tokio::test]
async fn removed_categories_do_not_silently_skip_selected_release_groups() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let e = setup(root.path(), &server, Arc::new(MemoryVault::default())).await;
    category_priorities(&e);
    let mut sub = subscription();
    sub.quality.rule_groups = vec!["series".into()];
    e.save_subscription(sub.clone()).unwrap();
    let mut p = e.classification_library().unwrap().state.policy;
    p.categories.retain(|c| c.id != "series");
    p.fallbacks.insert("tv".into(), "other".into());
    e.save_classification_policy(p).unwrap();
    assert_eq!(
        e.save_subscription(sub).unwrap_err().code,
        "rule_category_missing"
    );
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![wire_release(
            "A.Show.S01E01.1080p.WEB-DL.H265",
            &"a".repeat(40),
        )]))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    e.run_subscriptions(true).await.unwrap();
    assert!(e.acquisitions().unwrap().is_empty());
    assert!(e.download_history().unwrap().tasks.is_empty());
    assert!(e.db.list::<Job>("jobs").unwrap().iter().any(|j| matches!(&j.localized_detail, Some(LocalizedMessage::Error { code, .. }) if code == "rule_category_missing")));
}

#[tokio::test]
async fn release_age_is_checked_again_after_delayed_downloader_authentication() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let mut c = priority_catalog(&engine, "1080P");
    c.rules.push(ReleaseRule {
        id: "recent".into(),
        name: "Recent".into(),
        max_age_minutes: Some(0.),
        ..Default::default()
    });
    c.groups[0].expression = "recent & 1080P".into();
    engine.save_release_rule_catalog(c).unwrap();
    let mut sub = subscription();
    sub.quality.rule_groups = vec!["preferred".into()];
    engine.save_subscription(sub).unwrap();
    Mock::given(path("/api/v1/search"))
        .respond_with(|_: &wiremock::Request| {
            let mut row = wire_release("A.Show.S01E01.1080p.WEB-DL", &"a".repeat(40));
            row["publishDate"] = serde_json::json!((chrono::Utc::now()
                - chrono::Duration::seconds(58))
            .to_rfc3339());
            ResponseTemplate::new(200).set_body_json(vec![row])
        })
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .insert_header("set-cookie", "SID=test; Path=/")
                .set_delay(std::time::Duration::from_millis(2500)),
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
    engine.run_subscriptions(true).await.unwrap();
    let records = engine.acquisitions().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].state, AcquisitionState::Failed);
    assert_eq!(
        records[0].error_code.as_deref(),
        Some("rule_conditions_changed")
    );
    assert_eq!(
        engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Failed
    );
}

#[tokio::test]
async fn expired_historical_promotions_do_not_create_false_priority_upgrades_after_restart() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    priority_catalog(&engine, "FREE > 1080P | 4K");
    let mut sub = subscription();
    sub.quality.rule_groups = vec!["preferred".into()];
    sub.quality.allow_upgrades = true;
    engine.save_subscription(sub).unwrap();
    let mut row = wire_release("A.Show.S01E01.1080p.WEB-DL", &"a".repeat(40));
    row["indexerFlags"] = serde_json::json!(["freeleech"]);
    let listing = Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![row]))
        .mount_as_scoped(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    let mut acquired = engine.acquisitions().unwrap().remove(0);
    let instant = chrono::Utc::now() - chrono::Duration::hours(2);
    let facts = acquired.recognition.rule_facts.as_mut().unwrap();
    facts.evaluated_at = Some(instant.to_rfc3339());
    facts.attributes.promotion_expires_at =
        Some((instant + chrono::Duration::hours(1)).to_rfc3339());
    engine
        .db
        .put("subscription_acquisitions", &acquired.id, &acquired)
        .unwrap();
    drop(listing);
    drop(engine);
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![wire_release(
            "A.Show.S01E01.2160p.WEB-DL",
            &"b".repeat(40),
        )]))
        .mount(&server)
        .await;
    let engine = Engine::with_vault(dir.path(), vault).unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
}

#[tokio::test]
async fn priority_rules_rank_and_upgrade_with_saved_facts_and_recheck_after_catalog_edits() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    priority_catalog(&engine, "H265 > H264");
    let mut sub = subscription();
    sub.quality.rule_groups = vec!["preferred".into()];
    sub.quality.allow_upgrades = true;
    engine.save_subscription(sub).unwrap();
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![
            wire_release("A.Show.S01E01.2160p.WEB-DL.H264", &"a".repeat(40)),
            wire_release("A.Show.S01E01.1080p.WEB-DL.H265", &"b".repeat(40)),
        ]))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(2)
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    let records = engine.acquisitions().unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0].release_title.contains("H265"));
    assert_eq!(
        records[0].recognition.rule_priority.as_ref().unwrap().score,
        100
    );
    let facts = serde_json::to_string(records[0].recognition.rule_facts.as_ref().unwrap()).unwrap();
    assert!(
        !facts.contains("passkey")
            && !facts.contains("magnet:")
            && !facts.contains("tracker.invalid")
    );
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    priority_catalog(&engine, "H264 > H265");
    drop(engine);
    let engine = Engine::with_vault(dir.path(), vault).unwrap();
    engine.run_subscriptions(true).await.unwrap();
    let records = engine.acquisitions().unwrap();
    assert_eq!(records.len(), 2);
    assert!(records
        .iter()
        .any(|record| record.release_title.contains("H264")));
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 2);
}

#[tokio::test]
async fn editing_catalog_during_downloader_authentication_prevents_external_submission() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    priority_catalog(&engine, "1080P");
    let mut sub = subscription();
    sub.quality.rule_groups = vec!["preferred".into()];
    engine.save_subscription(sub).unwrap();
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![wire_release(
            "A.Show.S01E01.1080p.WEB-DL",
            &"a".repeat(40),
        )]))
        .mount(&server)
        .await;
    let started = Arc::new(AtomicBool::new(false));
    let marker = started.clone();
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(move |_: &wiremock::Request| {
            marker.store(true, Ordering::SeqCst);
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .insert_header("set-cookie", "SID=test; Path=/")
                .set_delay(std::time::Duration::from_millis(200))
        })
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let runner = engine.clone();
    let task = tokio::spawn(async move { runner.run_subscriptions(true).await });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !started.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    priority_catalog(&engine, "4K");
    task.await.unwrap().unwrap();
    let records = engine.acquisitions().unwrap();
    assert_eq!(records[0].state, AcquisitionState::Failed);
    assert_eq!(
        records[0].error_code.as_deref(),
        Some("rule_catalog_changed")
    );
    assert_eq!(
        engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Failed
    );
}

#[tokio::test]
async fn deleted_groups_fail_saved_subscriptions_without_expanding_search_matches() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let saved = priority_catalog(&engine, "1080P");
    let mut sub = subscription();
    sub.quality.rule_groups = vec!["preferred".into()];
    engine.save_subscription(sub.clone()).unwrap();
    engine
        .save_release_rule_catalog(ReleaseRuleCatalog {
            revision: saved.revision,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        engine.save_subscription(sub).unwrap_err().code,
        "rule_group_missing"
    );
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![wire_release(
            "A.Show.S01E01.1080p.WEB-DL",
            &"a".repeat(40),
        )]))
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    assert!(engine.acquisitions().unwrap().is_empty());
    assert!(engine.download_history().unwrap().tasks.is_empty());
    assert!(engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .iter()
        .any(|job| job.state == "failed"));
}

fn subscription() -> Subscription {
    serde_json::from_value(serde_json::json!({
    "id":"tv:42:1","media":{"id":42,"kind":"tv","title":"A Show","original_title":"A Show","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8.0},
    "query":"A Show 2026","min_seeders":1,"required":"","excluded":"CAM","interval_minutes":60,"enabled":true,"last_run":null,"season":1,"end_episode":2,
})).unwrap()
}
fn release(title: &str, hash: &str) -> Release {
    Release {
        attributes: Default::default(),
        guid: hash.into(),
        title: title.into(),
        indexer: "Test".into(),
        description: String::new(),
        labels: vec![],
        download_url: format!("magnet:?xt=urn:btih:{hash}"),
        size: 1024.,
        seeders: 10,
        protocol: "torrent".into(),
        info_hash: None,
    }
}
fn record(sub: &Subscription, title: &str) -> SubscriptionAcquisition {
    let recognition = recognize::recognize(title);
    let scope = automation::scope(sub, &recognition).unwrap();
    SubscriptionAcquisition {
        episode_group: None,
        id: "one".into(),
        subscription_id: sub.id.clone(),
        media_id: sub.media.id,
        media_kind: sub.media.kind.clone(),
        release_id: "one".into(),
        release_title: title.into(),
        scope,
        recognition,
        state: AcquisitionState::Submitted,
        error_code: None,
        created_at: "2026-10-20T00:00:00Z".into(),
        download_task_id: None,
    }
}
async fn setup(
    root: &std::path::Path,
    server: &MockServer,
    vault: Arc<MemoryVault>,
) -> Arc<Engine> {
    let engine = Engine::with_vault(root, vault).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.qbittorrent_username = "admin".into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("prowlarr_key", "indexer-key").unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .set_secret("qbittorrent_password", &password)
        .unwrap();
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .insert_header("set-cookie", "SID=test; Path=/"),
        )
        .mount(server)
        .await;
    engine
}
fn wire_release(title: &str, hash: &str) -> serde_json::Value {
    serde_json::json!({"guid":format!("https://tracker.invalid/release?passkey=private-{hash}"),"title":title,"downloadUrl":format!("magnet:?xt=urn:btih:{hash}"),"indexer":"Test","size":1024,"seeders":10,"protocol":"torrent"})
}

#[tokio::test]
async fn movie_search_resolves_missing_imdb_id_before_submitting_a_duplicate() {
    avoids_duplicate_after_external_id_import("movie", MetadataProviderKind::Imdb).await;
}

#[tokio::test]
async fn tv_search_resolves_missing_imdb_id_before_querying_for_covered_episodes() {
    avoids_duplicate_after_external_id_import("tv", MetadataProviderKind::Imdb).await;
}

#[tokio::test]
async fn tv_search_uses_tvdb_only_library_coverage_before_querying_indexers() {
    avoids_duplicate_after_external_id_import("tv", MetadataProviderKind::Tvdb).await;
}

async fn avoids_duplicate_after_external_id_import(kind: &str, provider: MetadataProviderKind) {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let library = dir.path().join("Media");
    std::fs::create_dir(&library).unwrap();
    let mut sub = subscription();
    let (video, release_title, metadata) = if kind == "tv" {
        let show = library.join("A Show");
        std::fs::create_dir(&show).unwrap();
        let (id_element, external_ids) = if provider == MetadataProviderKind::Tvdb {
            (
                "<tvdbid>1234</tvdbid>",
                serde_json::json!({"tvdb_id": 1234}),
            )
        } else {
            (
                "<imdbid>tt1234567</imdbid>",
                serde_json::json!({"imdb_id": "tt1234567"}),
            )
        };
        std::fs::write(
            show.join("tvshow.nfo"),
            format!("<tvshow><title>A Show</title>{id_element}</tvshow>"),
        )
        .unwrap();
        sub.end_episode = Some(1);
        (
            show.join("A.Show.S01E01.mkv"),
            "A.Show.2026.S01E01.1080p.WEB-DL",
            serde_json::json!({"id":42,"name":"A Show","first_air_date":"2026-01-01","external_ids":external_ids}),
        )
    } else {
        let video = library.join("A Film.mkv");
        std::fs::write(
            video.with_extension("nfo"),
            "<movie><title>A Film</title><imdbid>tt1234567</imdbid><year>2026</year></movie>",
        )
        .unwrap();
        sub.id = "movie:42".into();
        sub.media.kind = "movie".into();
        sub.media.title = "A Film".into();
        sub.media.original_title = "A Film".into();
        sub.query = "A Film 2026".into();
        sub.season = None;
        sub.end_episode = None;
        (
            video,
            "A.Film.2026.1080p.WEB-DL",
            serde_json::json!({"id":42,"title":"A Film","release_date":"2026-01-01","imdb_id":"tt1234567"}),
        )
    };
    std::fs::write(&video, b"media").unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.library_auto_import_nfo = true;
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "metadata-token").unwrap();
    assert_eq!(engine.scan_library().await.unwrap().unidentified, 0);

    engine.save_subscription(sub).unwrap();
    Mock::given(path(format!("/{kind}/42")))
        .respond_with(ResponseTemplate::new(200).set_body_json(metadata))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/v1/search"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(vec![wire_release(release_title, &"a".repeat(40))]),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;

    engine.run_subscriptions(true).await.unwrap();
    assert!(engine.acquisitions().unwrap().is_empty());
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| request.url.path() != "/api/v1/search"));
    assert_eq!(
        engine.subscription_progress().await.unwrap()[0].available,
        1
    );
    let saved = engine.subscriptions().unwrap().remove(0).media;
    if provider == MetadataProviderKind::Tvdb {
        assert_eq!(saved.facts.tvdb_id, Some(1234));
    } else {
        assert_eq!(saved.imdb_id.as_deref(), Some("tt1234567"));
    }

    std::fs::remove_file(video).unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
}

#[tokio::test]
async fn library_coverage_uses_actual_files_even_before_a_reconciliation_scan() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let library = dir.path().join("Media");
    std::fs::create_dir(&library).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    let sub = subscription();
    engine.save_subscription(sub.clone()).unwrap();
    let video_path = library.join("A.Show.S01E01E02.1080p.WEB-DL.mkv");
    std::fs::write(&video_path, b"video").unwrap();
    // Scans store canonical paths; insert the item the same way.
    let canonical_video = std::fs::canonicalize(&video_path).unwrap();
    let item = LibraryItem {
        location: None,
        classification: None,
        id: "existing".into(),
        media: sub.media.clone(),
        path: canonical_video.to_string_lossy().into_owned(),
        added_at: "2026-10-20T00:00:00Z".into(),
        recognition: Some(recognize::recognize("A.Show.S01E01E02.1080p.WEB-DL")),
        availability: LibraryAvailability::Present,
        checked_at: None,
    };
    engine.db.put("library", &item.id, &item).unwrap();
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![wire_release(
            "A.Show.S01E01E02.1080p.WEB-DL",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        )]))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    assert!(engine.acquisitions().unwrap().is_empty());
    std::fs::remove_file(&video_path).unwrap();
    // Stored "present" state must not indefinitely suppress replacement of a missing file.
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
}

#[test]
fn bracketed_release_keeps_the_title_and_technical_metadata_together() {
    let name = "[The.Last.Train.2026.1080p.BluRay.x264-GROUP][中文字幕][末班车][4.5 GB]";
    let movie = recognize::recognize(name);
    assert_eq!(movie.title, "The Last Train");
    assert_eq!(movie.year, Some(2026));
    assert_eq!(movie.resolution, 1080);
    assert_eq!(movie.source, ReleaseSource::Bluray);
    assert_eq!(movie.video_codec.as_deref(), Some("x264"));
    assert_eq!(movie.release_group.as_deref(), Some("GROUP"));

    let mut sub = subscription();
    sub.media.kind = "movie".into();
    sub.media.title = "The Last Train".into();
    sub.media.original_title = sub.media.title.clone();
    sub.season = None;
    assert_eq!(
        automation::scope(&sub, &movie),
        Some(AcquisitionScope::Movie)
    );

    let episode = recognize::recognize("[A.Show.2026.S01E02.1080p.WEB-DL][03][中文字幕]");
    assert_eq!(episode.title, "A Show");
    assert_eq!(episode.season, Some(1));
    assert_eq!(episode.episodes, [2]);

    let separate = recognize::recognize("[A Show][2026][1080p][02]");
    assert_eq!(separate.title, "A Show");
    assert_eq!(separate.episodes, [2]);
}

#[test]
fn release_recognition_covers_episode_ranges_sources_and_identifiers() {
    for (name, season, episodes) in [
        (
            "[Group] A.Show.2026.S01E02-E04.1080p.WEB-DL",
            1,
            vec![2, 3, 4],
        ),
        ("A Show S02E02E04 2160p BluRay REMUX", 2, vec![2, 4]),
        ("A Show 1x02-04 720p HDTV", 1, vec![2, 3, 4]),
        ("三体 第十二季第03-04集 1080p WEB-DL", 12, vec![3, 4]),
        ("A.Show.S01.1080p.WEB-DL", 1, vec![]),
        ("[Subs] A Show - 05v2 [1080p]", 0, vec![5]),
        ("A Show EP05-EP07 1080p", 0, vec![5, 6, 7]),
        ("三体 第05集 1080p", 0, vec![5]),
        ("A.Show.S01E01.CD1.1080p", 1, vec![1]),
    ] {
        let value = recognize::recognize(name);
        assert_eq!(value.season, (season > 0).then_some(season), "{name}");
        assert_eq!(value.episodes, episodes, "{name}");
        if season == 0 {
            assert!(!value.title.contains("05"), "{name} title {}", value.title);
        }
        if name.contains("CD1") {
            assert_eq!(value.part.as_deref(), Some("CD1"), "{name}");
            assert!(!value.title.to_lowercase().contains("cd"), "{name}");
        }
    }
    let mut season_two = subscription();
    season_two.season = Some(2);
    assert!(automation::scope(
        &season_two,
        &recognize::recognize("[Subs] A Show - 05 1080p")
    )
    .is_none());
    let mut season_one = subscription();
    season_one.end_episode = None;
    assert_eq!(
        automation::scope(
            &season_one,
            &recognize::recognize("[Subs] A Show - 05 1080p")
        ),
        Some(AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![5]
        })
    );
    let hdr = recognize::recognize("A.Show.S01E01.2160p.HDR.DV.mkv");
    assert_eq!(hdr.effect.as_deref(), Some("HDR DV"));
    assert_eq!(hdr.title, "A Show");
    assert_eq!(
        recognize::recognize("Movie.2024.DoVi.1080p.mkv")
            .effect
            .as_deref(),
        Some("DV")
    );
    assert_eq!(
        recognize::recognize("A.Show.2020.3D.BluRay.mkv")
            .effect
            .as_deref(),
        Some("3D")
    );
    let technical = recognize::recognize(
        "[LoliHouse] A.Show.S01E02.2026.2160p.WEB-DL.DTS-HD.MA.H.265.10bit-NTb.mkv",
    );
    assert_eq!(technical.title, "A Show");
    assert_eq!(technical.year, Some(2026));
    assert_eq!(technical.season, Some(1));
    assert_eq!(technical.episodes, vec![2]);
    assert_eq!(technical.resolution, 2160);
    assert_eq!(technical.source, ReleaseSource::Webdl);
    assert_eq!(technical.release_group.as_deref(), Some("LoliHouse@NTb"));
    assert_eq!(technical.video_codec.as_deref(), Some("H265 10bit"));
    assert_eq!(technical.audio_codec.as_deref(), Some("DTS-HD MA"));
    assert!(technical.web_source.is_none());
    let streamed = recognize::recognize("A.Film.2026.2160p.NF.WEB-DL.60FPS");
    assert_eq!(streamed.title, "A Film");
    assert_eq!(streamed.web_source.as_deref(), Some("Netflix"));
    assert_eq!(streamed.fps, Some(60));
    assert_eq!(streamed.source, ReleaseSource::Webdl);
    assert_eq!(
        recognize::recognize("Movie.2024.DSNP.WEBRip")
            .web_source
            .as_deref(),
        Some("Disney+")
    );
    assert_eq!(
        recognize::recognize("Show.2020.ATVP.WEB-DL")
            .web_source
            .as_deref(),
        Some("Apple TV+")
    );
    assert!(recognize::recognize("Movie.2024.1080p.BluRay.AMZN")
        .web_source
        .is_none());
    let audio_tail = recognize::recognize("Movie.2024.WEB-DL.DTS-HD.MA");
    assert_eq!(audio_tail.audio_codec.as_deref(), Some("DTS-HD MA"));
    assert!(audio_tail.web_source.is_none());
    assert_eq!(
        recognize::recognize("Movie.2024.1080p.BluRay-FRDS")
            .release_group
            .as_deref(),
        Some("FRDS")
    );
    assert_eq!(
        recognize::recognize("Show.S01.1080p-织梦字幕组")
            .release_group
            .as_deref(),
        Some("织梦字幕组")
    );
    assert!(recognize::recognize("Lee.2024.1080p")
        .release_group
        .is_none());
    let mut aliased = subscription();
    aliased.media.kind = "movie".into();
    aliased.media.title = "The Three-Body Problem".into();
    aliased.media.original_title = "San Ti".into();
    aliased.media.aliases = vec!["三体".into()];
    aliased.season = None;
    assert_eq!(
        automation::scope(&aliased, &recognize::recognize("三體.2026.1080p.WEB-DL")),
        Some(AcquisitionScope::Movie)
    );
    assert!(automation::scope(&aliased, &recognize::recognize("三體.1990.1080p.WEB-DL")).is_none());
    assert!(automation::scope(&aliased, &recognize::recognize("Other.Show.2026.1080p")).is_none());
    assert!(recognize::recognize("Movie.2024.1080p").fps.is_none());
    let encoded = recognize::recognize("Movie.2024.1080p.BluRay.x264.AAC.5.1-GROUP");
    assert_eq!(encoded.title, "Movie");
    assert_eq!(encoded.video_codec.as_deref(), Some("x264"));
    assert_eq!(encoded.audio_codec.as_deref(), Some("AAC 5.1"));
    assert_eq!(encoded.release_group.as_deref(), Some("GROUP"));
    assert_eq!(
        recognize::recognize("Movie.2024.2160p.WEB-DL.TrueHD.Atmos.DDP5.1")
            .audio_codec
            .as_deref(),
        Some("TrueHD Atmos DDP 5.1")
    );
    assert!(recognize::recognize("Movie.2024.WEB-DL")
        .release_group
        .is_none());
    assert!(recognize::recognize("Spider-Man").release_group.is_none());
    assert!(recognize::recognize("A.Show.S01E02-E04.1080p")
        .release_group
        .is_none());
    let value = recognize::recognize("A.Show.2026.S01E02.1080p.WEB-DL.REPACK");
    assert_eq!(value.title, "A Show");
    assert_eq!(value.year, Some(2026));
    assert_eq!(value.source, ReleaseSource::Webdl);
    assert!(value.proper);
    let title = recognize::recognize("4Kids.Webdlers.S01E01");
    assert_eq!(title.resolution, 0);
    assert_eq!(title.source, ReleaseSource::Unknown);
    assert_eq!(title.title, "4Kids Webdlers");
    let hex = "0000000000000000000000000000000000000000";
    assert_eq!(
        recognize::info_hash(&release("A Show", hex)).as_deref(),
        Some(hex)
    );
    assert_eq!(
        recognize::info_hash(&release("A Show", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")).as_deref(),
        Some(hex)
    );
    assert!(recognize::info_hash(&release("A Show", "invalid")).is_none());
    assert_eq!(recognize::recognize("1917.2019.1080p.BluRay").title, "1917");
    for malformed in [
        "A.Show.S01E04-E02.1080p",
        "A.Show.S01-S03.1080p",
        "A.Show.S01E9999.1080p",
    ] {
        assert!(
            automation::scope(&subscription(), &recognize::recognize(malformed)).is_none(),
            "{malformed}"
        );
    }
}
#[test]
fn policy_rejects_wrong_titles_and_only_upgrades_uncovered_or_lower_quality_episodes() {
    let mut sub = subscription();
    let existing = record(&sub, "A.Show.S01E01.1080p.WEB-DL");
    for wrong in [
        "Another.Show.S01E02.1080p.WEB-DL",
        "A.Show.2020.S01E02.1080p.WEB-DL",
        "A.Show.S02E02.1080p.WEB-DL",
        "A.Show.S01E03.1080p.WEB-DL",
    ] {
        assert!(
            automation::scope(&sub, &recognize::recognize(wrong)).is_none(),
            "{wrong}"
        );
    }
    let candidate = recognize::recognize("A.Show.S01E01.2160p.WEB-DL");
    let scope = automation::scope(&sub, &candidate).unwrap();
    assert!(!automation::eligible(
        &sub,
        &candidate,
        &scope,
        std::slice::from_ref(&existing)
    ));
    sub.quality.allow_upgrades = true;
    sub.quality.upgrade_until = 2160;
    assert!(automation::eligible(
        &sub,
        &candidate,
        &scope,
        std::slice::from_ref(&existing)
    ));
    let upgraded = record(&sub, "A.Show.S01E01.2160p.WEB-DL");
    assert!(!automation::eligible(
        &sub,
        &recognize::recognize("A.Show.S01E01.2160p.REMUX"),
        &scope,
        &[upgraded]
    ));
    let mut uncertain = existing;
    uncertain.state = AcquisitionState::Uncertain;
    assert!(!automation::eligible(
        &sub,
        &candidate,
        &scope,
        &[uncertain]
    ));
    sub.quality.min_resolution = 1080;
    sub.quality.max_resolution = 2160;
    sub.quality.sources = vec![ReleaseSource::Webdl];
    assert!(!automation::matches(&release("A.Show.S01E02.720p.WEB-DL", "a"), &sub).unwrap());
    assert!(!automation::matches(&release("A.Show.S01E02.1080p.HDTV", "a"), &sub).unwrap());
    assert!(automation::matches(&release("A.Show.S01E02.1080p.WEB-DL", "a"), &sub).unwrap());
}

#[tokio::test]
async fn uncertain_downloader_writes_stay_blocked_across_restart_until_reviewed() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    engine.save_subscription(subscription()).unwrap();
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![wire_release(
            "A.Show.S01E01.1080p.WEB-DL",
            "1111111111111111111111111111111111111111",
        )]))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    let acquired = engine.acquisitions().unwrap().remove(0);
    assert_eq!(acquired.state, AcquisitionState::Uncertain);
    drop(engine);
    let engine = Engine::with_vault(dir.path(), vault).unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    engine.resolve_acquisition(&acquired.id, true).unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(
        engine.acquisitions().unwrap()[0].state,
        AcquisitionState::Submitted
    );
}

#[tokio::test]
async fn pausing_a_subscription_during_a_search_prevents_submission_and_stays_paused() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    engine.save_subscription(subscription()).unwrap();
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_millis(150))
                .set_body_json(vec![wire_release(
                    "A.Show.S01E01.1080p.WEB-DL",
                    "1111111111111111111111111111111111111111",
                )]),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let runner = engine.clone();
    let task = tokio::spawn(async move { runner.run_subscriptions(true).await });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while engine.db.list::<Job>("jobs").unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut changed = subscription();
    changed.enabled = false;
    engine.save_subscription(changed).unwrap();
    task.await.unwrap().unwrap();
    assert!(!engine.subscriptions().unwrap()[0].enabled);
    assert!(engine.acquisitions().unwrap().is_empty());
}

#[tokio::test]
async fn cancellation_preserves_an_accepted_episode_and_stops_before_the_next_submission() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    engine.save_subscription(subscription()).unwrap();
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![
            wire_release(
                "A.Show.S01E01.1080p.WEB-DL",
                "1111111111111111111111111111111111111111",
            ),
            wire_release(
                "A.Show.S01E02.1080p.WEB-DL",
                "2222222222222222222222222222222222222222",
            ),
        ]))
        .mount(&server)
        .await;
    let submitted = Arc::new(AtomicBool::new(false));
    let marker = submitted.clone();
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(move |_: &wiremock::Request| {
            marker.store(true, Ordering::Relaxed);
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .set_delay(std::time::Duration::from_millis(150))
        })
        .expect(1)
        .mount(&server)
        .await;
    let runner = engine.clone();
    let task = tokio::spawn(async move { runner.run_subscriptions(true).await });
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !submitted.load(Ordering::Relaxed) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let job = engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .into_iter()
        .find(|j| j.kind == "subscription")
        .unwrap();
    engine.cancel_job(&job.id).unwrap();
    task.await.unwrap().unwrap();
    let acquired = engine.acquisitions().unwrap();
    assert_eq!(acquired.len(), 1);
    assert_eq!(acquired[0].state, AcquisitionState::Submitted);
    assert_eq!(
        engine
            .db
            .get::<Job>("jobs", &job.id)
            .unwrap()
            .unwrap()
            .state,
        "cancelled"
    );
}

#[test]
fn complete_packs_and_overlapping_subscriptions_share_episode_coverage() {
    let sub = subscription();
    let acquired = record(&sub, "A.Show.S01.1080p.WEB-DL");
    assert!(automation::subscription_done(
        &sub,
        std::slice::from_ref(&acquired)
    ));
    let mut overlapping = sub.clone();
    overlapping.id = "tv:42".into();
    overlapping.season = None;
    let release = recognize::recognize("A.Show.S01E01.1080p.WEB-DL");
    assert!(!automation::eligible(
        &overlapping,
        &release,
        &automation::scope(&overlapping, &release).unwrap(),
        std::slice::from_ref(&acquired)
    ));
    let mut subset = sub.clone();
    subset.start_episode = 2;
    assert_eq!(
        automation::scope(&subset, &acquired.recognition),
        Some(AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![2]
        })
    );
    let directory = tempdir().unwrap();
    let video = directory.path().join("A.Show.S01E01-E02.1080p.WEB-DL.mkv");
    std::fs::write(&video, b"video").unwrap();
    let plan =
        moviepilot_core::organize::preview(&video, &directory.path().join("library"), &sub.media)
            .unwrap();
    assert!(plan.entries[0].destination.ends_with("S01E01E02.mkv"));
}

#[test]
fn migration_backfills_media_identity_and_preserves_legacy_subscription_defaults() {
    let dir = tempdir().unwrap();
    let db = moviepilot_core::db::Database::open(&dir.path().join("moviepilot.db")).unwrap();
    let sub = subscription();
    let mut body = serde_json::to_value(&sub).unwrap();
    for key in [
        "source",
        "season",
        "start_episode",
        "end_episode",
        "quality",
    ] {
        body.as_object_mut().unwrap().remove(key);
    }
    db.put("subscriptions", &sub.id, &body).unwrap();
    let mut old = serde_json::to_value(record(&sub, "A.Show.S01E01.1080p.WEB-DL")).unwrap();
    old.as_object_mut().unwrap().remove("media_id");
    old.as_object_mut().unwrap().remove("media_kind");
    db.put("subscription_acquisitions", "one", &old).unwrap();
    drop(db);
    for _ in 0..2 {
        let engine = Engine::with_vault(dir.path(), Arc::new(MemoryVault::default())).unwrap();
        let sub = engine.subscriptions().unwrap().remove(0);
        assert_eq!(sub.start_episode, 1);
        assert_eq!(sub.source, SubscriptionSource::Search);
        assert!(!sub.quality.allow_upgrades);
        let records = engine.acquisitions().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].state, AcquisitionState::Submitted);
        assert_eq!(records[0].subscription_id, sub.id);
    }
}

#[test]
fn legacy_tv_review_only_covers_the_confirmed_episode_range() {
    let dir = tempdir().unwrap();
    let engine = Engine::with_vault(dir.path(), Arc::new(MemoryVault::default())).unwrap();
    let sub = subscription();
    engine.save_subscription(sub.clone()).unwrap();
    let mut legacy = record(&sub, "A.Show.S01E01.1080p.WEB-DL");
    legacy.scope = AcquisitionScope::Legacy;
    legacy.state = AcquisitionState::Uncertain;
    engine
        .db
        .put("subscription_acquisitions", &legacy.id, &legacy)
        .unwrap();
    engine
        .resolve_acquisition_with_scope(
            &legacy.id,
            true,
            Some(AcquisitionScope::Episodes {
                season: 1,
                episodes: vec![1],
            }),
        )
        .unwrap();
    let records = engine.acquisitions().unwrap();
    assert!(!automation::subscription_done(&sub, &records));
    let next = recognize::recognize("A.Show.S01E02.1080p.WEB-DL");
    assert!(automation::eligible(
        &sub,
        &next,
        &automation::scope(&sub, &next).unwrap(),
        &records
    ));
}
#[tokio::test]
async fn episode_tracking_survives_restart_and_accepts_an_upgrade_without_resubmitting_other_episodes(
) {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    let mut sub = subscription();
    sub.quality.allow_upgrades = true;
    sub.quality.upgrade_until = 2160;
    engine.save_subscription(sub).unwrap();
    let a = "1111111111111111111111111111111111111111";
    let b = "2222222222222222222222222222222222222222";
    let c = "3333333333333333333333333333333333333333";
    let data = Arc::new(Mutex::new(vec![
        wire_release("A.Show.S01E01.1080p.WEB-DL", a),
        wire_release("A.Show.S01E02.1080p.WEB-DL", b),
        wire_release(
            "Wrong.Show.S01E02.2160p.REMUX",
            "4444444444444444444444444444444444444444",
        ),
    ]));
    let response = data.clone();
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(move |_: &wiremock::Request| {
            ResponseTemplate::new(200).set_body_json(response.lock().unwrap().clone())
        })
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(3)
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 2);
    drop(engine);
    let engine = Engine::with_vault(dir.path(), vault.clone()).unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 2);
    data.lock()
        .unwrap()
        .push(wire_release("A.Show.S01E01.2160p.WEB-DL", c));
    engine.run_subscriptions(true).await.unwrap();
    engine.run_subscriptions(true).await.unwrap();
    let acquired = engine.acquisitions().unwrap();
    assert_eq!(acquired.len(), 3);
    assert!(acquired
        .iter()
        .all(|a| a.state == AcquisitionState::Submitted));
    let password = vault
        .0
        .lock()
        .unwrap()
        .get("qbittorrent_password")
        .unwrap()
        .clone();
    assert!(!db_tree_contains(dir.path(), "private-"));
    assert!(!db_tree_contains(dir.path(), &password));
}
#[test]
fn rss_parser_handles_namespaces_cdata_entities_and_rejects_unbounded_or_unsafe_xml() {
    let xml=br#"<rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><item><title><![CDATA[A & Show S01E01 1080p WEB-DL]]></title><guid>private-guid</guid><enclosure url="/download?id=1&amp;key=secret" type="application/x-bittorrent" length="2048"/><torznab:attr name="seeders" value="12"/><torznab:attr name="infohash" value="1111111111111111111111111111111111111111"/></item></channel></rss>"#;
    let parsed = rss::parse(xml, "https://tracker.invalid/rss?passkey=private", "Test").unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].title, "A & Show S01E01 1080p WEB-DL");
    assert_eq!(
        parsed[0].download_url,
        "https://tracker.invalid/download?id=1&key=secret"
    );
    assert_eq!(parsed[0].seeders, 12);
    assert_eq!(parsed[0].size, 2048.);
    for invalid in [
        b"<!DOCTYPE rss [<!ENTITY x SYSTEM 'file:///secret'>]><rss/>".as_slice(),
        b"<rss><channel>",
        b"<html/>",
        b"<rss><item></rss>",
    ] {
        assert!(rss::parse(invalid, "https://tracker.invalid/rss", "Test").is_err());
    }
    assert!(rss::parse(
        &vec![b'x'; 4 * 1024 * 1024 + 1],
        "https://tracker.invalid/rss",
        "Test"
    )
    .is_err());
    assert!(rss::validate_url("file:///secret").is_err());
    assert!(rss::validate_url("https://user:password@tracker.invalid/rss").is_err());
}
#[test]
fn torrent_feeds_use_entry_metadata_and_preserve_reported_sizes() {
    let rss_feed = br#"<rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>
        <item><title>A Film 2026 1080p</title>
        <torznab:attr name="size" value="2147483648"/>
        <enclosure url="/release.torrent" type="Application/X-BitTorrent; charset=binary"/>
        <enclosure url="/other.torrent" type="application/x-bittorrent" length="10"/>
        </item></channel></rss>"#;
    let base = "https://tracker.invalid/feed";
    let releases = rss::parse(rss_feed, base, "Fixture").unwrap();
    assert_eq!(
        releases[0].download_url,
        "https://tracker.invalid/release.torrent"
    );
    assert_eq!(releases[0].size, 2147483648.0);

    let atom = br#"<feed xmlns="http://www.w3.org/2005/Atom"><entry>
        <title>A Show S01E02</title><id>episode-2</id>
        <summary type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml">
        <title>Preview clip</title><link href="/other.torrent" rel="enclosure"/>
        </div></summary>
        <link href="/episode.mkv" rel="enclosure" type="video/x-matroska"/>
        <link href="/episode.torrent" rel="enclosure" type="application/x-bittorrent" length="4096"/>
        </entry></feed>"#;
    let releases = rss::parse(atom, base, "Fixture").unwrap();
    assert_eq!(releases[0].title, "A Show S01E02");
    assert_eq!(releases[0].guid, "episode-2");
    assert!(releases[0].description.contains("Preview clip"));
    assert_eq!(
        releases[0].download_url,
        "https://tracker.invalid/episode.torrent"
    );
    assert_eq!(releases[0].size, 4096.0);
}

#[tokio::test]
async fn rss_and_search_share_hash_deduplication_and_feed_urls_stay_in_the_vault() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    let mut sub = subscription();
    sub.source = SubscriptionSource::Both;
    engine.save_subscription(sub).unwrap();
    let hash = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(vec![wire_release("A.Show.S01E01.1080p.WEB-DL", hash)]),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .and(body_string_contains("category=moviepilot"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/feed")).respond_with(ResponseTemplate::new(200).set_body_string(format!(r#"<rss><channel><item><title>A.Show.S01E01.1080p.WEB-DL</title><guid>https://private.invalid/?secret=guid-secret</guid><enclosure url="magnet:?xt=urn:btih:{hash}"/><seeders>10</seeders></item><item><title>A.Show.S01E02.1080p.WEB-DL</title><enclosure url="magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"/><seeders>10</seeders></item></channel></rss>"#))).expect(2).mount(&server).await;
    engine
        .save_rss_feed(
            RssFeed {
                revision: String::new(),
                id: String::new(),
                name: "Private feed".into(),
                enabled: true,
                interval_minutes: 5,
                last_run: None,
                last_error: None,
                auth_saved: false,
            },
            Some(&format!("{}/feed?apikey=feed-secret", server.uri())),
        )
        .unwrap();
    engine.run_subscriptions(true).await.unwrap();
    engine.run_rss(true).await.unwrap();
    engine.run_rss(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 2);
    let feeds = engine.rss_feeds().unwrap();
    assert!(feeds[0].last_run.is_some());
    assert!(feeds[0].last_error.is_none());
    assert!(!serde_json::to_string(&feeds)
        .unwrap()
        .contains("feed-secret"));
    assert!(!db_tree_contains(dir.path(), "feed-secret"));
    assert!(!db_tree_contains(dir.path(), "guid-secret"));
    let id = feeds[0].id.clone();
    engine.delete_rss_feed(&id).unwrap();
    assert!(vault.get(&format!("rss_url:{id}")).is_err());
}
#[test]
fn legacy_claims_and_interrupted_attempts_require_explicit_reconciliation() {
    let dir = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(dir.path(), vault.clone()).unwrap();
    let sub = subscription();
    engine.save_subscription(sub.clone()).unwrap();
    engine
        .db
        .claim(&format!("subscription:{}", sub.id))
        .unwrap();
    let mut pending = record(&sub, "A.Show.S01E01.1080p.WEB-DL");
    pending.state = AcquisitionState::Pending;
    engine
        .db
        .put("subscription_acquisitions", "one", &pending)
        .unwrap();
    drop(engine);
    let engine = Engine::with_vault(dir.path(), vault).unwrap();
    let records = engine.acquisitions().unwrap();
    assert_eq!(records.len(), 2);
    assert!(records
        .iter()
        .all(|a| a.state == AcquisitionState::Uncertain));
    assert!(automation::subscription_done(&sub, &records));
    assert_eq!(
        engine
            .resolve_acquisition(&format!("legacy:{}", sub.id), true)
            .unwrap_err()
            .code,
        "acquisition_scope"
    );
    engine
        .resolve_acquisition(&format!("legacy:{}", sub.id), false)
        .unwrap();
    engine.resolve_acquisition("one", true).unwrap();
    let records = engine.acquisitions().unwrap();
    assert!(!automation::subscription_done(&sub, &records));
    assert!(engine.resolve_acquisition("one", false).is_err());
}
#[tokio::test]
async fn feed_authentication_failure_is_persisted_without_exposing_its_url() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    Mock::given(method("GET"))
        .and(path("/feed"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    engine
        .save_rss_feed(
            RssFeed {
                revision: String::new(),
                id: String::new(),
                name: "Feed".into(),
                enabled: true,
                interval_minutes: 5,
                last_run: None,
                last_error: None,
                auth_saved: false,
            },
            Some(&format!("{}/feed?passkey=secret", server.uri())),
        )
        .unwrap();
    engine.run_rss(true).await.unwrap();
    assert_eq!(
        engine.rss_feeds().unwrap()[0].last_error.as_deref(),
        Some("authentication")
    );
    let jobs = engine.db.list::<Job>("jobs").unwrap();
    assert_eq!(jobs[0].state, "failed");
    assert!(!jobs[0].detail.contains("secret"));
    let error = rss::fetch(
        &providers::client().unwrap(),
        &format!("{}/missing?passkey=secret", server.uri()),
        "Feed",
        &[],
    )
    .await
    .unwrap_err();
    assert!(!error.message.contains("secret"));
}

#[tokio::test]
async fn feed_cookie_and_authorization_headers_are_sent_and_remain_private() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    Mock::given(method("GET"))
        .and(path("/secure-feed"))
        .and(header("cookie", "uid=42; pass=tracker-secret"))
        .and(header("authorization", "Bearer feed-token"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<rss><channel><item>
            <title>A.Show.S01E01.1080p.WEB-DL</title>
            <enclosure url="magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"/>
            <seeders>5</seeders>
            </item></channel></rss>"#,
        ))
        .expect(1)
        .mount(&server)
        .await;
    engine
        .save_rss_feed_with_auth(
            RssFeed {
                revision: String::new(),
                id: String::new(),
                name: "Secure feed".into(),
                enabled: true,
                interval_minutes: 5,
                last_run: None,
                last_error: None,
                auth_saved: false,
            },
            Some(&format!("{}/secure-feed", server.uri())),
            Some(&RssFeedAuth {
                cookie: Some("uid=42; pass=tracker-secret".into()),
                authorization: Some("Bearer feed-token".into()),
            }),
        )
        .unwrap();
    assert!(engine.rss_feeds().unwrap()[0].auth_saved);
    engine.run_rss(true).await.unwrap();
    let listed = engine.rss_feeds().unwrap();
    assert!(listed[0].auth_saved);
    assert!(listed[0].last_error.is_none());
    let feeds = serde_json::to_string(&listed).unwrap();
    assert!(!feeds.contains("tracker-secret"));
    assert!(!feeds.contains("feed-token"));
    let jobs = engine.db.list::<Job>("jobs").unwrap();
    assert_eq!(jobs[0].state, "completed");
    assert!(!jobs[0].detail.contains("tracker-secret"));
    let mut feed = listed.into_iter().next().unwrap();
    engine
        .save_rss_feed_with_auth(
            feed.clone(),
            None,
            Some(&RssFeedAuth {
                cookie: Some(String::new()),
                authorization: Some(String::new()),
            }),
        )
        .unwrap();
    feed = engine.rss_feeds().unwrap().remove(0);
    assert!(!feed.auth_saved);
}

#[tokio::test]
async fn regex_subscription_uses_source_metadata_and_keeps_rules_and_deduplication_after_restart() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    let mut sub = subscription();
    sub.text_match_mode = TextMatchMode::Regex;
    sub.required = r"(?=.*1080p)(?=.*国语)".into();
    sub.excluded = "加长版|CAM".into();
    engine.save_subscription(sub).unwrap();
    let mut accepted = wire_release("A.Show.S01E01.1080p.WEB-DL", &"a".repeat(40));
    accepted["description"] = serde_json::json!("<b>国语</b> 配音");
    let mut rejected = wire_release("A.Show.S01E02.1080p.WEB-DL", &"b".repeat(40));
    rejected["description"] = serde_json::json!("国语");
    rejected["labels"] = serde_json::json!(["加长版"]);
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![accepted, rejected]))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    assert_eq!(
        engine.acquisitions().unwrap()[0].recognition.episodes,
        vec![1]
    );
    drop(engine);
    let engine = Engine::with_vault(dir.path(), vault).unwrap();
    let saved = engine.subscriptions().unwrap().remove(0);
    assert_eq!(saved.text_match_mode, TextMatchMode::Regex);
    assert_eq!(saved.required, r"(?=.*1080p)(?=.*国语)");
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
}

#[tokio::test]
async fn filter_errors_reject_saves_and_whole_candidate_batches_before_downloader_calls() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let mut sub = subscription();
    sub.text_match_mode = TextMatchMode::Regex;
    sub.required = "[".into();
    assert_eq!(
        engine.save_subscription(sub.clone()).unwrap_err().code,
        "filter_required_regex"
    );
    assert!(engine.subscriptions().unwrap().is_empty());
    sub.required = ".*".into();
    engine.save_subscription(sub).unwrap();
    let good = wire_release("A.Show.S01E01.1080p.WEB-DL", &"a".repeat(40));
    let mut oversized = wire_release("A.Show.S01E02.1080p.WEB-DL", &"b".repeat(40));
    oversized["description"] = serde_json::json!("x".repeat(33000));
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![good, oversized]))
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    assert!(engine.acquisitions().unwrap().is_empty());
    assert!(engine.download_history().unwrap().tasks.is_empty());
    let jobs: Vec<Job> = engine.db.list("jobs").unwrap();
    assert!(jobs
        .iter()
        .any(|job| job.state == "failed" && job.detail.contains("32768")));
    assert!(!server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .any(|request| request.url.path().starts_with("/api/v2/")));
}

#[tokio::test]
async fn rss_regex_filters_description_and_labels_before_acquiring_episodes() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let mut sub = subscription();
    sub.source = SubscriptionSource::Rss;
    sub.text_match_mode = TextMatchMode::Regex;
    sub.required = "(?=.*国语)(?=.*中字)".into();
    sub.excluded = "加长版".into();
    engine.save_subscription(sub).unwrap();
    let feed: RssFeed = serde_json::from_value(serde_json::json!({"id":"","name":"Regex","enabled":true,"interval_minutes":15,"last_run":null,"last_error":null})).unwrap();
    engine
        .save_rss_feed(feed, Some(&format!("{}/feed", server.uri())))
        .unwrap();
    let xml = format!(
        r#"<rss><channel><item><title>A.Show.S01E01.1080p.WEB-DL</title><seeders>10</seeders><description>国语</description><category>中字</category><enclosure url="magnet:?xt=urn:btih:{}"/></item><item><title>A.Show.S01E02.1080p.WEB-DL</title><seeders>10</seeders><description>国语</description><category>中字 加长版</category><enclosure url="magnet:?xt=urn:btih:{}"/></item></channel></rss>"#,
        "a".repeat(40),
        "b".repeat(40)
    );
    Mock::given(path("/feed"))
        .respond_with(ResponseTemplate::new(200).set_body_string(xml))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    engine.run_rss(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    engine.run_rss(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
}

#[tokio::test]
async fn regex_runtime_limit_stops_a_subscription_before_submitting_an_earlier_matching_candidate()
{
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let mut sub = subscription();
    sub.text_match_mode = TextMatchMode::Regex;
    sub.required = r"(?=.*1080p)|^(a|aa)+\1$".into();
    sub.excluded.clear();
    engine.save_subscription(sub).unwrap();
    let accepted = wire_release("A.Show.S01E01.1080p.WEB-DL", &"a".repeat(40));
    let expensive = wire_release(&format!("{}!", "a".repeat(64)), &"b".repeat(40));
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(vec![accepted, expensive]))
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    assert!(engine.acquisitions().unwrap().is_empty());
    assert!(engine.download_history().unwrap().tasks.is_empty());
    let jobs: Vec<Job> = engine.db.list("jobs").unwrap();
    assert!(jobs.iter().any(|job| matches!(&job.localized_detail, Some(LocalizedMessage::Error { code, .. }) if code == "filter_match_limit")));
    assert!(!server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .any(|request| request.url.path().starts_with("/api/v2/")));
}
