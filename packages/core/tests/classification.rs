use moviepilot_core::{
    classification::{
        evaluate, evaluate_music,
        types::{ClassificationPreviewRequest, MusicClassificationSubject},
        validate,
    },
    models::*,
    providers::MetadataProvider,
    vault::Vault,
    Engine, Result,
};
use serde_json::{json, Value};
use std::{path::Path, sync::Arc, time::Duration};
use tempfile::tempdir;
use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

#[derive(Default)]
struct TestVault(std::sync::Mutex<std::collections::HashMap<String, String>>);
impl Vault for TestVault {
    fn get(&self, key: &str) -> Result<String> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .unwrap_or_else(|| "isolated-fixture".into()))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn media() -> Media {
    serde_json::from_value(json!({"id":42,"kind":"movie","title":"A Film","original_title":"A Film","original_language":"zh","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8,"facts":{"countries":["cn"],"genre_keys":["animation"],"adult":false,"runtime":90}})).unwrap()
}
fn compare(field: &str, operator: &str, value: Value) -> ClassificationCondition {
    serde_json::from_value(
        json!({"kind":"compare","field":field,"operator":operator,"value":value}),
    )
    .unwrap()
}
fn policy() -> ClassificationPolicy {
    serde_json::from_value(json!({"version":1,"revision":"","enabled":true,"category_folders":true,"fetch_missing_metadata":false,
        "categories":[
            {"id":"animation","name":"Animation","media_kind":"movie","path":["Animation"],"enabled":true,"labels":["family"]},
            {"id":"films","name":"Films","media_kind":"movie","path":["Films"],"enabled":true,"labels":[]},
            {"id":"series","name":"Series","media_kind":"tv","path":["Series"],"enabled":true,"labels":[]}],
        "rules":[
            {"id":"animated","name":"Animated films","kind":"category","enabled":true,"media_kinds":["movie"],"when":{"kind":"compare","field":"media.genre_keys","operator":"contains_any","value":["animation"]},"category_id":"animation","labels":["animated"]},
            {"id":"local","name":"Local titles","kind":"label","enabled":true,"media_kinds":["movie","tv"],"when":{"kind":"compare","field":"media.countries","operator":"contains_any","value":["CN"]},"category_id":null,"labels":["family","local"]}],
        "fallbacks":{"movie":"films","tv":"series"},"aliases":{}})).unwrap()
}

fn music_subject() -> MusicClassificationSubject {
    MusicClassificationSubject {
        source: "musicbrainz".into(),
        id: "22222222-2222-4222-8222-222222222222".into(),
        title: "Fixture Album".into(),
        entity_type: "album".into(),
        album_type: Some("Album".into()),
        secondary_types: vec!["Compilation".into()],
        genres: vec!["rock".into(), "pop".into()],
        tags: vec!["favorite".into()],
        artists: vec!["Fixture Artist".into()],
        artist_country: Some("GB".into()),
        release_status: Some("Official".into()),
    }
}

#[test]
fn music_categories_rules_and_aliases_use_dedicated_facts() {
    let mut p = policy();
    p.categories.push(ClassificationCategory {
        id: "rock".into(),
        name: "Rock".into(),
        media_kind: "music".into(),
        path: vec!["Music".into(), "Rock".into()],
        enabled: true,
        labels: vec!["music".into()],
    });
    p.fallbacks.insert("music".into(), "rock".into());
    p.rules.push(ClassificationRule {
        id: "music-rule".into(),
        name: "Rock albums".into(),
        kind: ClassificationRuleKind::Category,
        enabled: true,
        media_kinds: vec!["music".into()],
        sources: vec!["musicbrainz".into()],
        when: ClassificationCondition::All {
            conditions: vec![
                compare("music.entity_type", "equals", json!("album")),
                compare("music.genres", "contains_any", json!(["rock"])),
                compare("music.release_status", "equals", json!("Official")),
            ],
        },
        category_id: Some("rock".into()),
        labels: vec!["guitar".into()],
    });
    validate(&p).unwrap();
    let result = evaluate_music(&p, &music_subject(), None).unwrap();
    assert_eq!(result.snapshot.facts.entity_id, music_subject().id);
    assert_eq!(result.snapshot.facts.media_kind, "music");
    let effective = result.snapshot.effective.as_ref().unwrap();
    assert_eq!(effective.category_id, "rock");
    assert_eq!(effective.path, ["Music", "Rock"]);
    assert_eq!(result.snapshot.labels, ["music", "guitar"]);
    assert!(result.snapshot.missing_fields.is_empty());

    p.rules.last_mut().unwrap().sources = vec!["tmdb".into()];
    assert!(validate(&p).is_err());
}

#[tokio::test]
async fn classification_preview_accepts_music_without_a_tmdb_identity() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    let mut policy = policy();
    policy.categories.push(ClassificationCategory {
        id: "music".into(),
        name: "Music".into(),
        media_kind: "music".into(),
        path: vec!["Music".into()],
        enabled: true,
        labels: vec![],
    });
    policy.fallbacks.insert("music".into(), "music".into());
    let preview = engine
        .preview_classification(&ClassificationPreviewRequest {
            policy,
            media: None,
            music: Some(music_subject()),
            category_id: None,
            fetch_metadata: true,
        })
        .await
        .unwrap();
    assert_eq!(preview.snapshot.facts.entity_id, music_subject().id);
    assert_eq!(preview.snapshot.effective.unwrap().category_id, "music");
}
#[test]
fn ordered_categories_labels_fallbacks_and_manual_selection_keep_provenance() {
    let mut p = policy();
    let mut later = p.rules[0].clone();
    later.id = "later".into();
    later.category_id = Some("films".into());
    p.rules.push(later);
    let result = evaluate(&p, &media(), None).unwrap();
    assert_eq!(result.snapshot.effective.unwrap().category_id, "animation");
    assert_eq!(result.snapshot.labels, ["family", "animated", "local"]);
    assert_eq!(result.trace.len(), 2);
    let manual = evaluate(&p, &media(), Some("films")).unwrap().snapshot;
    assert_eq!(
        manual.recommended.unwrap().origin,
        ClassificationOrigin::Automatic
    );
    assert_eq!(
        manual.effective.unwrap().origin,
        ClassificationOrigin::Manual
    );
    let mut m = media();
    m.facts.genre_keys = Some(vec![]);
    assert_eq!(
        evaluate(&p, &m, None)
            .unwrap()
            .snapshot
            .effective
            .unwrap()
            .origin,
        ClassificationOrigin::Fallback
    );
    p.enabled = false;
    assert!(evaluate(&p, &m, None).unwrap().snapshot.effective.is_none());
    assert!(evaluate(&p, &m, Some("animation"))
        .unwrap()
        .snapshot
        .effective
        .is_some());
    assert_eq!(
        evaluate(&p, &m, Some("series")).unwrap_err().code,
        "classification_category"
    );
}
#[test]
fn typed_operators_cover_strings_numbers_booleans_and_lists() {
    let cases = [
        ("media.title", "equals", json!("A Film")),
        ("media.title", "not_equals", json!("Other")),
        ("media.title", "in", json!(["A Film"])),
        ("media.title", "not_in", json!(["Other"])),
        ("media.title", "contains", json!("Film")),
        ("media.title", "starts_with", json!("A")),
        ("media.title", "ends_with", json!("Film")),
        ("media.year", "gt", json!(2025)),
        ("media.year", "gte", json!(2026)),
        ("media.year", "lt", json!(2027)),
        ("media.year", "lte", json!(2026)),
        ("media.year", "between", json!([2020, 2030])),
        ("media.year", "equals", json!(2026.0)),
        ("media.year", "in", json!([2026.0])),
        ("media.adult", "is_false", Value::Null),
        ("media.adult", "not_equals", json!(true)),
        (
            "media.genre_keys",
            "contains_any",
            json!(["animation", "drama"]),
        ),
        ("media.genre_keys", "contains_all", json!(["animation"])),
        ("media.genre_keys", "contains_none", json!(["horror"])),
        ("media.runtime", "exists", Value::Null),
        ("media.networks", "not_exists", Value::Null),
    ];
    for (field, op, value) in cases {
        let mut p = policy();
        p.rules.truncate(1);
        p.rules[0].when = compare(field, op, value);
        assert!(
            evaluate(&p, &media(), None).unwrap().trace[0].matched,
            "{field} {op}"
        );
    }
    let mut p = policy();
    p.rules[0].when = compare("media.adult", "is_true", Value::Null);
    let mut m = media();
    m.facts.adult = Some(true);
    assert!(evaluate(&p, &m, None).unwrap().trace[0].matched);
    p.rules[0].when = compare("media.year", "contains", json!("2026"));
    assert!(validate(&p).is_err());
    p.rules[0].when = compare("media.year", "between", json!([2030, 2020]));
    assert!(validate(&p).is_err());
    p.rules[0].when = compare("media.year", "in", json!(["2026"]));
    assert!(validate(&p).is_err());
}
#[test]
fn nested_conditions_distinguish_unknown_from_empty_and_short_circuit() {
    let mut p = policy();
    p.rules.truncate(1);
    p.rules[0].when = ClassificationCondition::Not {
        condition: Box::new(compare("media.networks", "contains_any", json!(["Studio"]))),
    };
    let result = evaluate(&p, &media(), None).unwrap();
    assert!(!result.trace[0].matched);
    assert_eq!(
        result.snapshot.missing_fields,
        [ClassificationField::Networks]
    );
    let mut m = media();
    m.facts.networks = Some(vec![]);
    assert!(evaluate(&p, &m, None).unwrap().trace[0].matched);
    p.rules[0].when = ClassificationCondition::Any {
        conditions: vec![
            compare("media.year", "equals", json!(2026)),
            compare("media.networks", "exists", Value::Null),
        ],
    };
    let result = evaluate(&p, &media(), None).unwrap();
    assert!(result.trace[0].matched);
    assert_eq!(result.trace[0].conditions.len(), 1);
    assert!(result.snapshot.missing_fields.is_empty());
    p.rules[0].when = ClassificationCondition::All {
        conditions: vec![
            compare("media.year", "equals", json!(2025)),
            compare("media.networks", "exists", Value::Null),
        ],
    };
    assert_eq!(
        evaluate(&p, &media(), None).unwrap().trace[0]
            .conditions
            .len(),
        1
    );
    p.rules[0].when = compare("media.networks", "not_exists", Value::Null);
    assert!(evaluate(&p, &media(), None)
        .unwrap()
        .snapshot
        .missing_fields
        .is_empty());
}
#[test]
fn aliases_apply_to_actual_and_expected_facts_without_modifying_identity() {
    let mut p = policy();
    p.aliases.insert(
        ClassificationField::GenreKeys,
        [("动画".into(), "animation".into())].into(),
    );
    p.rules[0].when = compare("media.genre_keys", "contains_all", json!(["动画"]));
    let result = evaluate(&p, &media(), None).unwrap();
    assert!(result.trace[0].matched);
    assert_eq!(
        result.snapshot.facts.values[&ClassificationField::Title],
        "A Film"
    );
}
#[test]
fn policies_reject_unsafe_paths_stale_references_and_unbounded_conditions() {
    for path in ["..", "CON", "a/b", "a\\b", "trailing.", " leading", "x:y"] {
        let mut p = policy();
        p.categories[0].path = vec![path.into()];
        assert!(validate(&p).is_err(), "{path}");
    }
    let mut p = policy();
    p.categories[1].path = vec!["animation".into()];
    assert!(validate(&p).is_err());
    p = policy();
    p.categories[0].enabled = false;
    assert!(validate(&p).is_err());
    p = policy();
    p.rules[0].category_id = Some("missing".into());
    assert!(validate(&p).is_err());
    p = policy();
    for _ in 0..14 {
        p.rules[0].when = ClassificationCondition::Not {
            condition: Box::new(p.rules[0].when.clone()),
        };
    }
    assert!(validate(&p).is_err());
    p = policy();
    p.rules[0].when = ClassificationCondition::All {
        conditions: vec![compare("media.year", "equals", json!(2026)); 65],
    };
    assert!(validate(&p).is_err());
}
#[test]
fn optimistic_policy_history_survives_restart_and_keeps_accepted_versions() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    let saved = engine.save_classification_policy(policy()).unwrap();
    assert_eq!(
        engine
            .save_classification_policy(policy())
            .unwrap_err()
            .code,
        "classification_changed"
    );
    let first = saved.policy.revision.clone();
    let mut p = saved.policy;
    for i in 0..12 {
        p.categories[0].name = format!("Animation {i}");
        p = engine.save_classification_policy(p).unwrap().policy;
    }
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    let library = engine.classification_library().unwrap();
    assert_eq!(library.state.history.len(), 10);
    let accepted: ClassificationPolicy = engine
        .db
        .get("classification_policies", &first)
        .unwrap()
        .unwrap();
    assert_eq!(accepted.categories[0].name, "Animation");
    let mut rollback = library.state.history[0].clone();
    rollback.revision = library.state.policy.revision;
    assert_ne!(
        engine
            .save_classification_policy(rollback)
            .unwrap()
            .policy
            .revision,
        p.revision
    );
}
async fn setup(root: &Path, server: &MockServer) -> Arc<Engine> {
    let engine = Engine::with_vault(root, Arc::new(TestVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.library_path = root.join("Library").to_string_lossy().into();
    engine.save_settings(settings).unwrap();
    Mock::given(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"guid":"one","title":"A.Film.2026.1080p.WEB-DL","indexer":"Fixture","downloadUrl":"magnet:?xt=urn:btih:1111111111111111111111111111111111111111","protocol":"torrent","size":100,"seeders":10}]))).mount(server).await;
    engine
}
#[tokio::test]
async fn rich_metadata_supplies_canonical_genres_countries_and_regional_ratings() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server).await;
    Mock::given(path("/movie/42")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":42,"title":"A Film","release_date":"2026-01-01","genres":[{"id":16,"name":"动画"}],"production_countries":[{"iso_3166_1":"CN"}],"production_companies":[],"adult":false,"runtime":90,"release_dates":{"results":[{"iso_3166_1":"US","release_dates":[{"certification":"PG"}]},{"iso_3166_1":"CN","release_dates":[{"certification":"全年龄"}]}]}}))).mount(&server).await;
    let metadata = moviepilot_core::providers::Tmdb {
        client: reqwest::Client::new(),
        base: server.uri(),
        token: "isolated-fixture".into(),
    }
    .rich_details(42, "movie", "zh-Hans")
    .await
    .unwrap();
    assert_eq!(metadata.media.facts.genre_keys.unwrap(), ["animation"]);
    assert_eq!(
        metadata.media.facts.content_rating.as_deref(),
        Some("全年龄")
    );
    assert_eq!(metadata.media.facts.countries.unwrap(), ["CN"]);
    assert_eq!(metadata.media.facts.companies, Some(vec![]));
    assert!(metadata.media.facts.networks.is_none());
    let mut p = policy();
    p.fetch_missing_metadata = true;
    let mut m = media();
    m.facts.genre_keys = None;
    assert_eq!(
        engine
            .preview_classification(&ClassificationPreviewRequest {
                policy: p,
                media: Some(m),
                music: None,
                category_id: None,
                fetch_metadata: true
            })
            .await
            .unwrap()
            .snapshot
            .effective
            .unwrap()
            .category_id,
        "animation"
    );
    let mut p = policy();
    p.rules[0].when = ClassificationCondition::All {
        conditions: vec![
            compare("media.year", "gte", json!(2020)),
            compare("media.content_rating", "equals", json!("PG")),
        ],
    };
    let mut m = media();
    m.year.clear();
    m.original_language = Some(String::new());
    m.facts.content_rating = Some(String::new());
    let preview = engine
        .preview_classification(&ClassificationPreviewRequest {
            policy: p,
            media: Some(m),
            music: None,
            category_id: None,
            fetch_metadata: true,
        })
        .await
        .unwrap();
    assert!(preview.trace[0].matched);
    assert_eq!(
        preview.snapshot.facts.values[&ClassificationField::Year],
        2026
    );
}
#[tokio::test]
async fn category_edits_during_authentication_fail_before_external_writes() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server).await;
    engine.save_classification_policy(policy()).unwrap();
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .set_delay(Duration::from_millis(400)),
        )
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let release = engine.search("A Film").await.unwrap().remove(0).guid;
    let running = engine.clone();
    let work = tokio::spawn(async move { running.submit(&release, Some(media())).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .any(|r| r.url.path() == "/api/v2/auth/login")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let mut p = engine.classification_library().unwrap().state.policy;
    p.categories[0].path = vec!["Changed".into()];
    engine.save_classification_policy(p).unwrap();
    assert_eq!(
        work.await.unwrap().unwrap_err().code,
        "classification_changed"
    );
    assert_eq!(
        engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Failed
    );
}
#[tokio::test]
async fn unidentified_accepted_downloads_use_original_policy_after_history_pruning_and_restart() {
    for identified in [false, true] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = setup(root.path(), &server).await;
        let first = engine.save_classification_policy(policy()).unwrap().policy;
        Mock::given(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&server)
            .await;
        Mock::given(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .expect(1)
            .mount(&server)
            .await;
        let release = engine.search("A Film").await.unwrap().remove(0).guid;
        engine
            .submit(&release, identified.then(media))
            .await
            .unwrap();
        let task = engine.download_history().unwrap().tasks.remove(0);
        assert_eq!(
            task.classification_policy_revision.as_deref(),
            Some(first.revision.as_str())
        );
        let source = root.path().join("A.Film.2026.1080p.mkv");
        std::fs::write(&source, b"source-video").unwrap();
        Mock::given(path("/api/v2/torrents/info")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"hash":"1111111111111111111111111111111111111111","name":"A Film","state":"uploading","progress":1,"category":"moviepilot","tags":task.reference,"content_path":source}]))).mount(&server).await;
        engine.reconcile_downloads().await.unwrap();
        let mut p = first;
        for i in 0..12 {
            p.categories[0].path = vec![format!("Changed{i}")];
            p = engine.save_classification_policy(p).unwrap().policy;
        }
        drop(engine);
        let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
        let plan = engine
            .preview_organization("1111111111111111111111111111111111111111", media())
            .await
            .unwrap();
        assert!(plan.entries[0].destination.contains("Animation"));
        assert!(!plan.entries[0].destination.contains("Changed"));
        engine.execute_organization(&plan.id).await.unwrap();
        assert_eq!(std::fs::read(&source).unwrap(), b"source-video");
        assert_eq!(
            engine.db.list::<LibraryItem>("library").unwrap()[0]
                .classification
                .as_ref()
                .unwrap()
                .effective
                .as_ref()
                .unwrap()
                .category_id,
            "animation"
        );
    }
}

fn subscription(category: Option<&str>) -> Subscription {
    serde_json::from_value(json!({"id":"","media":media(),"category_id":category,"query":"A Film","min_seeders":0,"required":"","excluded":"","enabled":true,"last_run":null})).unwrap()
}
#[tokio::test]
async fn subscription_and_rss_overrides_keep_recommendation_and_deduplicate_after_restart() {
    for rss in [false, true] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = setup(root.path(), &server).await;
        engine.save_classification_policy(policy()).unwrap();
        Mock::given(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&server)
            .await;
        Mock::given(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .expect(1)
            .mount(&server)
            .await;
        let mut sub = subscription(Some("films"));
        if rss {
            sub.source = SubscriptionSource::Rss;
            Mock::given(path("/rss")).respond_with(ResponseTemplate::new(200).set_body_string("<rss><channel><item><title>A.Film.2026.1080p.WEB-DL</title><enclosure url=\"magnet:?xt=urn:btih:1111111111111111111111111111111111111111\"/></item></channel></rss>")).mount(&server).await;
            let feed = serde_json::from_value(json!({"id":"","name":"Fixture","enabled":true,"interval_minutes":15,"last_run":null,"last_error":null})).unwrap();
            engine
                .save_rss_feed(feed, Some(&format!("{}/rss", server.uri())))
                .unwrap();
        }
        engine.save_subscription(sub).unwrap();
        if rss {
            engine.run_rss(true).await.unwrap();
        } else {
            engine.run_subscriptions(true).await.unwrap();
        }
        let task = engine.download_history().unwrap().tasks.remove(0);
        let snapshot = task.classification.unwrap();
        assert_eq!(snapshot.recommended.unwrap().category_id, "animation");
        assert_eq!(snapshot.effective.unwrap().category_id, "films");
        if !rss {
            let reopened = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
            reopened.run_subscriptions(true).await.unwrap();
            assert_eq!(reopened.download_history().unwrap().tasks.len(), 1);
        }
    }
}
#[tokio::test]
async fn failed_or_cancelled_metadata_preflight_creates_no_submission_intents() {
    for cancel in [false, true] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = setup(root.path(), &server).await;
        let mut p = policy();
        p.fetch_missing_metadata = true;
        engine.save_classification_policy(p).unwrap();
        let mut sub = subscription(None);
        sub.media.facts.genre_keys = None;
        engine.save_subscription(sub).unwrap();
        Mock::given(path("/movie/42"))
            .respond_with(if cancel {
                ResponseTemplate::new(200)
                    .set_body_json(json!({"id":42,"title":"A Film"}))
                    .set_delay(Duration::from_secs(3))
            } else {
                ResponseTemplate::new(401)
            })
            .mount(&server)
            .await;
        Mock::given(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let running = engine.clone();
        let work = tokio::spawn(async move { running.run_subscriptions(true).await });
        if cancel {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if server
                        .received_requests()
                        .await
                        .unwrap()
                        .iter()
                        .any(|r| r.url.path() == "/movie/42")
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            for job in engine
                .db
                .list::<Job>("jobs")
                .unwrap()
                .into_iter()
                .filter(|j| j.state == "running")
            {
                engine.cancel_job(&job.id).unwrap();
            }
        }
        tokio::time::timeout(Duration::from_secs(2), work)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(engine.download_history().unwrap().tasks.is_empty());
        assert!(engine.acquisitions().unwrap().is_empty());
        assert!(engine.db.list::<Job>("jobs").unwrap().iter().any(|j| j
            .subscription_search
            .as_ref()
            .is_some_and(|s| s.error_code.as_deref()
                == Some(if cancel {
                    "cancelled"
                } else {
                    "authentication"
                }))));
    }
}
#[tokio::test]
async fn naming_routes_categories_once_and_library_identification_does_not_move_files() {
    use moviepilot_core::commands::CommandRequest;
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server).await;
    engine.save_classification_policy(policy()).unwrap();
    let mut request = NamingPreviewRequest {
        media: media(),
        filename: "A.Film.2026.1080p.mkv".into(),
        multiple_files: false,
        rules: NamingRules::default(),
    };
    let rendered = engine
        .execute(CommandRequest::PreviewNaming {
            request: request.clone(),
        })
        .await
        .unwrap();
    assert!(rendered.as_str().unwrap().starts_with("Movies/Animation/"));
    request.rules.movie = "{{ category }}/{{ title }}{{ fileExt }}".into();
    assert_eq!(
        engine
            .execute(CommandRequest::PreviewNaming {
                request: request.clone()
            })
            .await
            .unwrap(),
        "Animation/A Film.mkv"
    );
    let mut p = engine.classification_library().unwrap().state.policy;
    p.category_folders = false;
    engine.save_classification_policy(p).unwrap();
    request.rules = NamingRules::default();
    assert!(!engine
        .execute(CommandRequest::PreviewNaming { request })
        .await
        .unwrap()
        .as_str()
        .unwrap()
        .contains("Animation"));
    let library = root.path().join("Library");
    std::fs::create_dir_all(&library).unwrap();
    let source = library.join("Original.mkv");
    std::fs::write(&source, b"source-video").unwrap();
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id":42,"title":"A Film","release_date":"2026-01-01","genre_ids":[16]}),
        ))
        .mount(&server)
        .await;
    engine.scan_library().await.unwrap();
    let file = engine.library_inventory().unwrap().files.remove(0);
    let item = engine
        .identify_library_file(&file.id, 42, "movie", None, vec![])
        .await
        .unwrap();
    assert_eq!(
        Path::new(&item.path),
        std::fs::canonicalize(&source).unwrap()
    );
    assert_eq!(std::fs::read(&source).unwrap(), b"source-video");
    assert_eq!(
        item.classification.unwrap().effective.unwrap().category_id,
        "animation"
    );
}
