use base64::Engine as _;
use moviepilot_core::{models::*, vault::Vault, workflows, Engine, Result};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tempfile::tempdir;
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("workflow-test-secret".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn workflow_subscriptions_report_unresolved_titles_without_losing_verified_matches() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.tvdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    let tmdb = media(42, "movie");
    let mut tvdb = tmdb.clone();
    tvdb.provider = MetadataProviderKind::Tvdb;
    tvdb.title = "Different provider title with the same number".into();
    tvdb.imdb_id = Some("tt0000042".into());
    for (endpoint, source) in [("/find/tt0000042", "imdb_id"), ("/find/42", "tvdb_id")] {
        Mock::given(path(endpoint))
            .and(query_param("external_source", source))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"movie_results": []})))
            .expect(2)
            .mount(&server)
            .await;
    }
    Mock::given(path("/movies/42/extended"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": { "id": 42, "name": "Different Provider Film", "year": 2026 }
        })))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(path("/search/movie"))
        .and(query_param("query", "Different Provider Film"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page": 1, "total_pages": 0, "total_results": 0, "results": []
        })))
        .expect(2)
        .mount(&server)
        .await;
    let filter = engine
        .save_workflow(flow(vec![node(
            "filter",
            WorkflowAction::FilterMedia {
                medias: vec![tmdb.clone(), tvdb.clone()],
                filter: WorkflowMediaFilter::default(),
            },
        )]))
        .unwrap();
    let run = engine.start_workflow(&filter.id).unwrap();
    let complete = stopped(&engine, &run.id).await;
    assert_eq!(complete.state, WorkflowRunState::Completed);
    let output = &complete.nodes[0].output.as_ref().unwrap().value;
    assert_eq!(output["count"], 2);
    assert_eq!(output["medias"][0]["provider"], "tmdb");
    assert_eq!(output["medias"][1]["provider"], "tvdb");
    let mut mixed = flow(vec![node(
        "subscribe",
        WorkflowAction::AddSubscriptions {
            medias: vec![tmdb, tvdb.clone()],
            policy: WorkflowSubscriptionPolicy::default(),
        },
    )]);
    mixed.id = "mixed-provider-batch".into();
    let mixed = engine.save_workflow(mixed).unwrap();
    let run = engine.start_workflow(&mixed.id).unwrap();
    let complete = stopped(&engine, &run.id).await;
    assert_eq!(complete.state, WorkflowRunState::Completed);
    let output = &complete.nodes[0].output.as_ref().unwrap().value;
    assert_eq!(output["created"], 1);
    assert_eq!(output["unresolved"][0]["provider"], "tvdb");
    assert_eq!(output["unresolved"][0]["id"], 42);
    let subscriptions = engine.subscriptions().unwrap();
    assert_eq!(subscriptions.len(), 1);
    assert_eq!(subscriptions[0].media.provider, MetadataProviderKind::Tmdb);

    let mut unresolved = flow(vec![node(
        "subscribe",
        WorkflowAction::AddSubscriptions {
            medias: vec![tvdb],
            policy: WorkflowSubscriptionPolicy::default(),
        },
    )]);
    unresolved.id = "unresolved-provider-batch".into();
    let unresolved = engine.save_workflow(unresolved).unwrap();
    let run = engine.start_workflow(&unresolved.id).unwrap();
    let failed = stopped(&engine, &run.id).await;
    assert_eq!(failed.state, WorkflowRunState::Failed);
    assert_eq!(
        failed.nodes[0].error_code.as_deref(),
        Some("workflow_media")
    );
    assert_eq!(engine.subscriptions().unwrap().len(), 1);
}

#[tokio::test]
async fn workflow_subscriptions_keep_the_season_from_a_matched_external_title() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    Mock::given(path("/find/tt0000042"))
        .and(query_param("external_source", "imdb_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tv_results": [{"id": 84, "name": "A Show", "first_air_date": "2024-01-01"}]
        })))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(path("/tv/84/season/2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 8402, "season_number": 2, "air_date": "2026-01-01",
            "episodes": [{"id": 840201, "season_number": 2, "episode_number": 1, "name": "Episode 1"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let mut external = media(42, "tv");
    external.provider = MetadataProviderKind::Douban;
    external.title = "A Show Season 2".into();
    external.imdb_id = Some("tt0000042".into());
    for (configured, expected) in [(None, 2), (Some(3), 3)] {
        let mut workflow = flow(vec![node(
            "subscribe",
            WorkflowAction::AddSubscriptions {
                medias: vec![external.clone()],
                policy: WorkflowSubscriptionPolicy {
                    season: configured,
                    enabled: false,
                    ..Default::default()
                },
            },
        )]);
        workflow.id = format!("subscribe-season-{expected}");
        let workflow = engine.save_workflow(workflow).unwrap();
        let run = engine.start_workflow(&workflow.id).unwrap();
        let complete = stopped(&engine, &run.id).await;
        assert_eq!(complete.state, WorkflowRunState::Completed, "{complete:?}");
        let subscriptions = engine.subscriptions().unwrap();
        assert!(subscriptions.iter().any(|sub| sub.media.id == 84
            && sub.media.provider == MetadataProviderKind::Tmdb
            && sub.season == Some(expected)));
        assert!(subscriptions.iter().all(|sub| sub.season.is_some()));
    }
}

#[tokio::test]
async fn imported_collection_workflow_creates_one_subscription_per_movie() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    Mock::given(path("/collection/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":7,"name":"A Series","parts":[
                {"id":42,"title":"First Film","release_date":"2025-01-01"},
                {"id":42,"title":"First Film","release_date":"2025-01-01"},
                {"id":43,"title":"Second Film","release_date":"2026-01-01"}
            ]
        })))
        .expect(2)
        .mount(&server)
        .await;
    let share = json!({
        "name":"Collection subscriptions",
        "actions":[
            {"id":"fetch","type":"FetchMediasAction","data":{"source_type":"api","api_path":"/api/v1/tmdb/collection/7"}},
            {"id":"add","type":"AddSubscribeAction"}
        ],
        "flows":[{"source":"fetch","target":"add"}]
    });
    let preview = engine.preview_workflow_import(&share.to_string()).unwrap();
    assert_eq!(preview.new_count, 1);
    let mut invalid = share.clone();
    invalid["actions"][0]["data"]["api_path"] = json!("/api/v1/tmdb/collection/7?token=invalid");
    assert!(engine
        .preview_workflow_import(&invalid.to_string())
        .is_err());
    engine.import_workflow_share(&share.to_string()).unwrap();
    let mut workflow = engine.workflows().unwrap().remove(0);
    assert!(!workflow.enabled);
    workflow.enabled = true;
    let workflow = engine.save_workflow(workflow).unwrap();
    for _ in 0..2 {
        let run = engine.start_workflow(&workflow.id).unwrap();
        let run = stopped(&engine, &run.id).await;
        assert_eq!(run.state, WorkflowRunState::Completed, "{run:?}");
    }
    let mut ids = engine
        .subscriptions()
        .unwrap()
        .into_iter()
        .map(|sub| sub.media.id)
        .collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids, [42, 43]);
}

#[tokio::test]
async fn collection_subscriptions_create_paused_matches_and_reject_removed_members() {
    use moviepilot_core::commands::CommandRequest;

    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    Mock::given(path("/collection/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":7,"name":"A Series","parts":[
                {"id":42,"title":"First Film"},
                {"id":43,"title":"Second Film"},
                {"id":44,"title":"New Film"}
            ]
        })))
        .mount(&server)
        .await;
    let command = |movie_ids| CommandRequest::SubscribeCollection { id: 7, movie_ids };
    let stale = engine.execute(command(vec![42, 45])).await.unwrap_err();
    assert_eq!(stale.code, "source_changed");
    assert!(engine.subscriptions().unwrap().is_empty());

    let created = engine.execute(command(vec![42, 43])).await.unwrap();
    assert_eq!(created["created"], 2);
    let mut subscriptions = engine.subscriptions().unwrap();
    subscriptions.sort_by_key(|subscription| subscription.media.id);
    assert_eq!(
        subscriptions
            .iter()
            .map(|sub| sub.media.id)
            .collect::<Vec<_>>(),
        [42, 43]
    );
    assert!(subscriptions.iter().all(|sub| !sub.enabled));
    subscriptions[0].required = "2160p".into();
    engine.save_subscription(subscriptions.remove(0)).unwrap();
    let repeated = engine.execute(command(vec![42, 43])).await.unwrap();
    assert_eq!(repeated["created"], 0);
    assert_eq!(repeated["existing"], 2);
    assert_eq!(
        engine
            .subscriptions()
            .unwrap()
            .iter()
            .find(|sub| sub.media.id == 42)
            .unwrap()
            .required,
        "2160p"
    );
    let current = engine.subscriptions().unwrap();
    let revisions = current
        .iter()
        .map(|sub| (sub.id.clone(), sub.revision.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut stale = revisions.clone();
    *stale.last_entry().unwrap().get_mut() = "stale".into();
    assert_eq!(
        engine
            .execute(CommandRequest::SetSubscriptionsEnabled {
                revisions: stale,
                enabled: true
            })
            .await
            .unwrap_err()
            .code,
        "subscription_changed"
    );
    assert!(engine
        .subscriptions()
        .unwrap()
        .iter()
        .all(|sub| !sub.enabled));
    assert_eq!(
        engine
            .execute(CommandRequest::SetSubscriptionsEnabled {
                revisions,
                enabled: true
            })
            .await
            .unwrap(),
        2
    );
    let resumed = engine.subscriptions().unwrap();
    assert!(resumed.iter().all(|sub| sub.enabled));
    assert_eq!(
        resumed
            .iter()
            .find(|sub| sub.media.id == 42)
            .unwrap()
            .required,
        "2160p"
    );
    let activity = engine
        .execute(CommandRequest::SubscriptionActivity {
            id: resumed[0].id.clone(),
            history: false,
            before: None,
        })
        .await
        .unwrap();
    assert!(activity["changes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|change| change["kind"] == "resumed"));

    let mut order_ids = resumed.iter().map(|sub| sub.id.clone()).collect::<Vec<_>>();
    order_ids.reverse();
    let saved_order = engine
        .execute(CommandRequest::SaveSubscriptionOrder {
            revision: String::new(),
            ids: order_ids.clone(),
        })
        .await
        .unwrap();
    assert_eq!(saved_order["ids"], json!(order_ids));
    let stale_order = engine
        .execute(CommandRequest::SaveSubscriptionOrder {
            revision: String::new(),
            ids: vec![],
        })
        .await
        .unwrap_err();
    assert_eq!(stale_order.code, "source_changed");
    let profile = engine.root.clone();
    drop(engine);
    let engine = Engine::with_vault(&profile, Arc::new(TestVault)).unwrap();
    assert_eq!(
        engine
            .execute(CommandRequest::SubscriptionOrder)
            .await
            .unwrap(),
        saved_order
    );

    let revisions = resumed
        .iter()
        .map(|sub| (sub.id.clone(), sub.revision.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut stale = revisions.clone();
    *stale.last_entry().unwrap().get_mut() = "stale".into();
    let delete = |revisions| CommandRequest::DeleteSubscriptions { revisions };
    let error = engine.execute(delete(stale)).await.unwrap_err();
    assert_eq!(error.code, "subscription_changed");
    assert_eq!(engine.subscriptions().unwrap().len(), 2);

    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: None,
            reject_delete: Some((
                "subscription_calendar".into(),
                Some(revisions.last_key_value().unwrap().0.clone()),
            )),
        }));
    assert_eq!(
        engine
            .execute(delete(revisions.clone()))
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert_eq!(engine.subscriptions().unwrap().len(), 2);
    engine.db.inject_failure(None);
    assert_eq!(engine.execute(delete(revisions)).await.unwrap(), 2);
    assert!(engine.subscriptions().unwrap().is_empty());
}

#[tokio::test]
async fn advanced_discovery_filters_drive_paged_workflow_subscriptions_and_survive_restart() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    for page in 1..=2 {
        Mock::given(path("/discover/movie"))
            .and(header("Authorization", "Bearer workflow-test-secret"))
            .and(query_param("language", "zh-CN"))
            .and(query_param("page", page.to_string()))
            .and(query_param("with_original_language", "zh"))
            .and(query_param("with_keywords", "12|34"))
            .and(query_param("watch_region", "CN"))
            .and(query_param("with_watch_providers", "8"))
            .and(query_param("vote_count.gte", "0"))
            .and(query_param("release_date.gte", "2026-01-01"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"page":page,"total_pages":2,"total_results":2,"results":[{"id":40+page,"title":format!("Filtered Film {page}"),"original_title":"Filtered Film","release_date":"2026-02-01","vote_average":8.0}]})))
            .expect(1).mount(&server).await;
    }
    let filters = BrowseFilters {
        original_language: Some("zh".into()),
        keyword_ids: vec![12, 34],
        keyword_match: BrowseMatch::Any,
        watch_region: Some("CN".into()),
        watch_provider_ids: vec![8],
        min_votes: Some(0),
        release_from: Some("2026-01-01".into()),
        ..Default::default()
    };
    let mut fetch = fetch();
    if let WorkflowAction::FetchMedia { request, .. } = &mut fetch.action {
        request.source = BrowseSource::Filtered;
        request.filters = Some(filters.clone());
    }
    let workflow = engine
        .save_workflow(flow(vec![fetch, add("fetch")]))
        .unwrap();
    let run = engine.start_workflow(&workflow.id).unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed);
    assert_eq!(run.nodes[0].output.as_ref().unwrap().value["pages_read"], 2);
    assert_eq!(engine.subscriptions().unwrap().len(), 2);
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let restored = engine
        .db
        .get::<WorkflowRun>("workflow_runs", &run.id)
        .unwrap()
        .unwrap();
    if let WorkflowAction::FetchMedia { request, .. } = &restored.definition.nodes[0].action {
        assert_eq!(request.filters.as_ref(), Some(&filters));
    } else {
        panic!("Saved workflow lost its filtered fetch action");
    }
    assert_eq!(engine.subscriptions().unwrap().len(), 2);
    let mut edited = restored.definition;
    if let WorkflowAction::FetchMedia { request, .. } = &mut edited.nodes[0].action {
        request.filters.as_mut().unwrap().min_rating = Some(11.0);
    }
    assert_eq!(
        engine.save_workflow(edited).unwrap_err().code,
        "browse_filters"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn workflow_subscription_categories_validate_the_whole_batch_before_creation() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    engine
        .save_classification_policy(ClassificationPolicy {
            categories: vec![ClassificationCategory {
                id: "movies".into(),
                name: "Movies".into(),
                media_kind: "movie".into(),
                path: vec!["Movies".into()],
                enabled: true,
                labels: vec![],
            }],
            ..Default::default()
        })
        .unwrap();
    let mut workflow = flow(vec![node(
        "add",
        WorkflowAction::AddSubscriptions {
            medias: vec![media(42, "movie"), media(43, "tv")],
            policy: WorkflowSubscriptionPolicy {
                category_id: Some("movies".into()),
                ..Default::default()
            },
        },
    )]);
    engine.save_workflow(workflow.clone()).unwrap();
    let run = engine.start_workflow(&workflow.id).unwrap();
    let failed = stopped(&engine, &run.id).await;
    assert_eq!(
        failed.nodes[0].error_code.as_deref(),
        Some("classification_category")
    );
    assert!(engine.subscriptions().unwrap().is_empty());
    if let WorkflowAction::AddSubscriptions { medias, .. } = &mut workflow.nodes[0].action {
        medias.pop();
    }
    workflow.id = "valid-category".into();
    workflow.revision = 0;
    engine.save_workflow(workflow.clone()).unwrap();
    let run = engine.start_workflow(&workflow.id).unwrap();
    assert_eq!(
        stopped(&engine, &run.id).await.state,
        WorkflowRunState::Completed
    );
    assert_eq!(
        engine.subscriptions().unwrap()[0].category_id.as_deref(),
        Some("movies")
    );
}
fn media(id: u32, kind: &str) -> Media {
    Media {
        episode_group: None,
        episode_order_revision: None,
        provider: Default::default(),
        imdb_id: None,
        facts: Default::default(),
        id,
        original_language: None,
        kind: kind.into(),
        title: format!("Film {id}"),
        original_title: format!("Film {id}"),
        aliases: Vec::new(),
        year: "2026".into(),
        overview: String::new(),
        poster: None,
        backdrop: None,
        rating: 8.0,
    }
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
fn flow(nodes: Vec<WorkflowNode>) -> Workflow {
    let edges = nodes
        .windows(2)
        .map(|pair| WorkflowEdge {
            source: pair[0].id.clone(),
            target: pair[1].id.clone(),
            condition: WorkflowCondition::Success,
        })
        .collect();
    Workflow {
        id: "media-flow".into(),
        name: "Film 42".into(),
        nodes,
        edges,
        ..Default::default()
    }
}
fn fetch() -> WorkflowNode {
    node(
        "fetch",
        WorkflowAction::FetchMedia {
            request: BrowseRequest::default(),
            max_pages: 2,
            max_items: 20,
        },
    )
}
fn filter() -> WorkflowNode {
    let mut value = node(
        "filter",
        WorkflowAction::FilterMedia {
            medias: vec![],
            filter: WorkflowMediaFilter {
                kind: Some("movie".into()),
                min_rating: Some(8.0),
                year: Some(2026),
            },
        },
    );
    value
        .inputs
        .insert("medias".into(), "outputs.fetch.medias".into());
    value
}
fn add(source: &str) -> WorkflowNode {
    let mut value = node(
        "add",
        WorkflowAction::AddSubscriptions {
            medias: vec![],
            policy: WorkflowSubscriptionPolicy::default(),
        },
    );
    value
        .inputs
        .insert("medias".into(), format!("outputs.{source}.medias"));
    value
}
async fn stopped(engine: &Engine, id: &str) -> WorkflowRun {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let run = engine
                .db
                .get::<WorkflowRun>("workflow_runs", id)
                .unwrap()
                .unwrap();
            if !matches!(
                run.state,
                WorkflowRunState::Queued | WorkflowRunState::Running
            ) {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}
fn output(run: &WorkflowRun, index: usize) -> &Value {
    &run.nodes[index].output.as_ref().unwrap().value
}
async fn catalog(engine: &Engine, server: &MockServer) {
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
}
fn row(id: u32, rating: f64, year: &str) -> Value {
    json!({"id":id,"title":format!("Film {id}"),"original_title":format!("Film {id}"),"vote_average":rating,"release_date":format!("{year}-01-01")})
}
fn page(number: u32, pages: u32, rows: Vec<Value>) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .set_body_json(json!({"page":number,"total_pages":pages,"total_results":10,"results":rows}))
}

#[tokio::test]
async fn workflow_source_selection_is_validated_saved_and_restored_with_created_subscriptions() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let policy = WorkflowSubscriptionPolicy {
        search_imdb: true,
        enabled: false,
        text_match_mode: TextMatchMode::Regex,
        required: "1080p|2160p".into(),
        excluded: "CAM".into(),
        source: SubscriptionSource::Both,
        download_directory: Some("/workflow/订阅".into()),
        source_policy: SubscriptionSourcePolicy {
            site_ids: Some(vec!["selected-site".into()]),
            include_prowlarr: false,
            allow_partial: false,
            rss_feed_ids: Some(vec!["selected-feed".into()]),
        },
        ..Default::default()
    };
    let action = WorkflowAction::AddSubscriptions {
        medias: vec![media(42, "tv"), media(43, "movie")],
        policy: policy.clone(),
    };
    engine
        .save_workflow(flow(vec![node("add", action)]))
        .unwrap();
    engine.run_workflow("media-flow").await.unwrap();
    let reopened = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let subscriptions = reopened.subscriptions().unwrap();
    assert_eq!(subscriptions.len(), 2);
    for sub in &subscriptions {
        assert!(sub.search_imdb);
        assert_eq!(sub.source_policy, policy.source_policy);
        assert_eq!(sub.download_directory, policy.download_directory);
        assert_eq!(sub.text_match_mode, TextMatchMode::Regex);
        assert_eq!(sub.required, "1080p|2160p");
        assert_eq!(sub.excluded, "CAM");
        assert_eq!(sub.source, SubscriptionSource::Both);
        assert!(!sub.enabled);
    }
    let mut invalid = policy;
    invalid.source_policy.site_ids = Some(vec![]);
    assert_eq!(
        reopened
            .save_workflow(flow(vec![node(
                "invalid",
                WorkflowAction::AddSubscriptions {
                    medias: vec![media(44, "movie")],
                    policy: invalid
                }
            )]))
            .unwrap_err()
            .code,
        "subscription_sources"
    );
}

#[tokio::test]
async fn workflow_complete_season_mode_is_validated_and_applies_only_to_tv() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let action = WorkflowAction::AddSubscriptions {
        medias: vec![media(42, "tv"), media(43, "movie")],
        policy: WorkflowSubscriptionPolicy {
            enabled: false,
            end_episode: Some(3),
            quality: QualityPolicy {
                allow_upgrades: true,
                full_season_upgrades: true,
                upgrade_until: 2160,
                ..Default::default()
            },
            ..Default::default()
        },
    };
    let workflow = engine
        .save_workflow(flow(vec![node("add", action)]))
        .unwrap();
    let started = engine.start_workflow(&workflow.id).unwrap();
    let run = stopped(&engine, &started.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed);
    let subscriptions = engine.subscriptions().unwrap();
    assert!(
        subscriptions
            .iter()
            .find(|sub| sub.media.kind == "tv")
            .unwrap()
            .quality
            .full_season_upgrades
    );
    assert!(
        !subscriptions
            .iter()
            .find(|sub| sub.media.kind == "movie")
            .unwrap()
            .quality
            .full_season_upgrades
    );
    let mut invalid = workflow;
    if let WorkflowAction::AddSubscriptions { policy, .. } = &mut invalid.nodes[0].action {
        policy.end_episode = None;
    }
    assert_eq!(
        engine.save_workflow(invalid).unwrap_err().code,
        "subscription_full_season_policy"
    );
}

#[tokio::test]
async fn workflow_reads_private_rss_and_refetches_before_submitting() {
    workflow_rss_download(false, false, false).await;
}

#[tokio::test]
async fn workflow_rss_matches_one_exact_media_and_skips_ambiguous_releases() {
    workflow_rss_download(true, false, false).await;
}

#[tokio::test]
async fn workflow_rss_timeout_prevents_resource_publication_and_submission() {
    workflow_rss_download(false, true, false).await;
}

#[tokio::test]
async fn workflow_rss_uses_the_configured_proxy_for_fetch_and_download_recheck() {
    workflow_rss_download(false, false, true).await;
}

#[tokio::test]
async fn workflow_rejects_a_refreshed_magnet_that_conflicts_with_the_feed_infohash() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(
        root.path(),
        Arc::new(FeedVault(
            json!({"url": format!("{}/feed", server.uri())}).to_string(),
            Default::default(),
        )),
    )
    .unwrap();
    let mut settings = engine.settings().unwrap();
    settings.qbittorrent_url = server.uri();
    engine.save_settings(settings).unwrap();
    let feed = RssFeed {
        id: "magnet-fixture".into(),
        revision: "rev".into(),
        name: "Fixture".into(),
        enabled: true,
        interval_minutes: 5,
        last_run: None,
        last_error: None,
        auth_saved: false,
    };
    engine.db.put("rss_feeds", &feed.id, &feed).unwrap();
    let saved_hash = "a".repeat(40);
    for link_hash in [&saved_hash, &"b".repeat(40)] {
        Mock::given(path("/feed"))
            .respond_with(ResponseTemplate::new(200).set_body_string(format!(
                r#"<rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><item>
                <title>Film.2026.1080p</title><guid>film</guid>
                <torznab:attr name="infohash" value="{saved_hash}"/>
                <enclosure url="magnet:?xt=urn:btih:{link_hash}" type="application/x-bittorrent"/>
                </item></channel></rss>"#
            )))
            .expect(1)
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(0)
        .mount(&server)
        .await;
    let mut download = node(
        "download",
        WorkflowAction::DownloadResources {
            resources: vec![],
            policy: Default::default(),
        },
    );
    download
        .inputs
        .insert("resources".into(), "outputs['rss'].resources".into());
    let workflow = engine
        .save_workflow(flow(vec![
            node(
                "rss",
                WorkflowAction::FetchRss {
                    feed_id: feed.id,
                    max_items: 1,
                    match_media: false,
                    request: Default::default(),
                },
            ),
            download,
        ]))
        .unwrap();
    let started = engine.start_workflow(&workflow.id).unwrap();
    let run = stopped(&engine, &started.id).await;
    assert_eq!(output(&run, 0)["count"], 1);
    assert_eq!(
        run.nodes[1].error_code.as_deref(),
        Some("torrent_identity"),
        "{run:?}"
    );
    assert!(engine.download_history().unwrap().tasks.is_empty());
    server.verify().await;
}

#[tokio::test]
async fn workflow_rss_keeps_distinct_imdb_identities_for_identical_release_titles() {
    for match_media in [false, true] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = Engine::with_vault(
            root.path(),
            Arc::new(FeedVault(
                json!({"url": format!("{}/feed", server.uri())}).to_string(),
                Default::default(),
            )),
        )
        .unwrap();
        let mut settings = engine.settings().unwrap();
        settings.qbittorrent_url = server.uri();
        settings.qbittorrent_username = "fixture".into();
        engine.save_settings(settings).unwrap();
        catalog(&engine, &server).await;
        let feed = RssFeed {
            id: "fixture".into(),
            revision: "rev".into(),
            name: "Fixture".into(),
            enabled: true,
            interval_minutes: 5,
            last_run: None,
            last_error: None,
            auth_saved: false,
        };
        engine.db.put("rss_feeds", &feed.id, &feed).unwrap();
        Mock::given(path("/feed"))
            .respond_with(ResponseTemplate::new(200).set_body_string(r#"<rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>
              <item><title>Unidentified.2026.1080p</title><guid>first</guid><torznab:attr name="imdb" value="tt0000042"/><enclosure url="magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" type="application/x-bittorrent"/></item>
              <item><title>Unidentified.2026.1080p</title><guid>second</guid><torznab:attr name="imdb" value="tt0000043"/><enclosure url="magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" type="application/x-bittorrent"/></item>
            </channel></rss>"#))
            .mount(&server).await;
        for id in [42, 43] {
            Mock::given(path(format!("/find/tt{id:07}")))
                .and(query_param("external_source", "imdb_id"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "movie_results":[row(id, 8.0, "2026")]
                })))
                .expect(1)
                .mount(&server)
                .await;
        }
        Mock::given(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&server)
            .await;
        Mock::given(path("/api/v2/torrents/info"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .expect(2)
            .mount(&server)
            .await;
        let mut download = node(
            "download",
            WorkflowAction::DownloadResources {
                resources: vec![],
                policy: WorkflowDownloadPolicy {
                    only_missing: true,
                    ..Default::default()
                },
            },
        );
        download
            .inputs
            .insert("resources".into(), "outputs['rss'].resources".into());
        let workflow = engine
            .save_workflow(flow(vec![
                node(
                    "rss",
                    WorkflowAction::FetchRss {
                        feed_id: feed.id,
                        max_items: 2,
                        match_media,
                        request: Default::default(),
                    },
                ),
                download,
            ]))
            .unwrap();
        let started = engine.start_workflow(&workflow.id).unwrap();
        let run = stopped(&engine, &started.id).await;
        assert_eq!(run.state, WorkflowRunState::Completed, "{run:?}");
        assert_eq!(output(&run, 0)["count"], 2);
        assert_eq!(output(&run, 1)["count"], 2);
        if match_media {
            assert_eq!(output(&run, 0)["resources"][0]["media"]["id"], 42);
            assert_eq!(output(&run, 0)["resources"][1]["media"]["id"], 43);
        }
        let mut media_ids = engine
            .download_history()
            .unwrap()
            .tasks
            .into_iter()
            .map(|task| task.media.unwrap().id)
            .collect::<Vec<_>>();
        media_ids.sort_unstable();
        assert_eq!(media_ids, [42, 43]);
        server.verify().await;
    }
}

struct FeedVault(String, std::sync::Mutex<Option<String>>);
impl Vault for FeedVault {
    fn get(&self, key: &str) -> Result<String> {
        if key == "http_proxy_password" {
            return self.1.lock().unwrap().clone().ok_or_else(|| {
                moviepilot_core::AppError::new("credentials", "Missing fixture password.")
            });
        }
        Ok(if key.starts_with("rss_url:") {
            self.0.clone()
        } else {
            "fixture-downloader".into()
        })
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        if key == "http_proxy_password" {
            *self.1.lock().unwrap() = Some(value.into());
        }
        Ok(())
    }
}

async fn workflow_rss_download(match_media: bool, time_out: bool, use_proxy: bool) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let feed_origin = if use_proxy {
        "http://feed.invalid".into()
    } else {
        server.uri()
    };
    let engine = Engine::with_vault(
        root.path(),
        Arc::new(FeedVault(
            json!({
                "url": format!("{feed_origin}/feed?key=private-url"),
                "headers": {"Cookie": "feed=private-cookie"}
            })
            .to_string(),
            Default::default(),
        )),
    )
    .unwrap();
    let mut settings = engine.settings().unwrap();
    settings.qbittorrent_url = server.uri();
    settings.qbittorrent_username = "fixture".into();
    settings.http_proxy_url = use_proxy.then(|| server.uri());
    settings.http_proxy_username = use_proxy.then(|| "fixture".into());
    engine.save_settings(settings).unwrap();
    let proxy_password = uuid::Uuid::new_v4().simple().to_string();
    let proxy_auth = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("fixture:{proxy_password}"))
    );
    if use_proxy {
        engine
            .set_secret("http_proxy_password", &proxy_password)
            .unwrap();
        assert!(engine.secret_status()["http_proxy_password"]);
    }
    catalog(&engine, &server).await;
    for (title, rows) in [
        ("第一部電影", vec![]),
        (
            "第一部电影",
            vec![json!({"id":42, "title":"第一部电影", "release_date":"2026-01-01"})],
        ),
        (
            "Film 42",
            vec![
                row(42, 8.0, "2026"),
                json!({
                    "id": 142, "title": "Film 42", "release_date": "2000-01-01"
                }),
            ],
        ),
        ("Film 43", vec![row(43, 8.0, "2026")]),
        (
            "第二部电影",
            vec![json!({
                "id": 143, "title": "第二部电影", "release_date": "2026-01-01"
            })],
        ),
    ] {
        Mock::given(path("/search/movie"))
            .and(query_param("query", title))
            .respond_with(page(1, 1, rows))
            .expect(usize::from(match_media) as u64)
            .mount(&server)
            .await;
    }
    let feed = RssFeed {
        id: "feed-fixture".into(),
        revision: "rev".into(),
        name: "Fixture feed".into(),
        enabled: true,
        interval_minutes: 5,
        last_run: None,
        last_error: None,
        auth_saved: false,
    };
    engine.db.put("rss_feeds", &feed.id, &feed).unwrap();
    let mut feed_match = Mock::given(path("/feed")).and(query_param("key", "private-url"));
    if use_proxy {
        feed_match = feed_match.and(header("proxy-authorization", proxy_auth.as_str()));
    }
    feed_match
        .and(header("cookie", "feed=private-cookie"))
        .and(header("content-type", "application/rss+xml"))
        .and(header("referer", "https://feeds.example.test/releases"))
        .and(header("user-agent", "Fixture Reader"))
        .respond_with(ResponseTemplate::new(200).set_delay(if time_out { Duration::from_secs(2) } else { Duration::ZERO }).set_body_string(r#"<rss version="2.0"><channel>
          <item><title>第一部電影 / Film 42 2026 1080p</title><guid>private-guid</guid><enclosure url="magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" length="42" type="application/x-bittorrent"/></item>
          <item><title>第二部电影 / Film 43 2026 1080p</title><guid>ambiguous</guid><enclosure url="magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" length="43" type="application/x-bittorrent"/></item>
          <item><title>Film.42.S01E01.S02E01.1080p</title><guid>multiple-seasons</guid><enclosure url="magnet:?xt=urn:btih:dddddddddddddddddddddddddddddddddddddddd" length="43" type="application/x-bittorrent"/></item>
          <item><title>Film.44.2026.1080p</title><guid>over-limit</guid><enclosure url="magnet:?xt=urn:btih:cccccccccccccccccccccccccccccccccccccccc" length="44" type="application/x-bittorrent"/></item>
        </channel></rss>"#)).expect(if time_out { 1 } else { 2 }).mount(&server).await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(u64::from(!time_out))
        .mount(&server)
        .await;
    let mut submit = node(
        "download",
        WorkflowAction::DownloadResources {
            resources: vec![],
            policy: Default::default(),
        },
    );
    submit
        .inputs
        .insert("resources".into(), "outputs['rss'].resources".into());
    let workflow = engine
        .save_workflow(flow(vec![
            node(
                "rss",
                WorkflowAction::FetchRss {
                    feed_id: feed.id.clone(),
                    max_items: if match_media { 3 } else { 1 },
                    match_media,
                    request: WorkflowRssRequest {
                        timeout_seconds: Some(if time_out { 1 } else { 5 }),
                        content_type: Some("application/rss+xml".into()),
                        referer: Some("https://feeds.example.test/releases".into()),
                        user_agent: Some("Fixture Reader".into()),
                        direct: !use_proxy,
                        use_proxy: use_proxy.then_some(true),
                    },
                },
            ),
            submit,
        ]))
        .unwrap();
    let started = engine.start_workflow(&workflow.id).unwrap();
    let run = stopped(&engine, &started.id).await;
    if time_out {
        assert_eq!(run.nodes[0].error_code.as_deref(), Some("rss_timeout"));
        assert!(run.nodes.iter().all(|node| node.output.is_none()));
        server.verify().await;
        return;
    }
    assert_eq!(run.state, WorkflowRunState::Completed, "{run:?}");
    assert_eq!(output(&run, 0)["count"], 1);
    assert_eq!(
        output(&run, 0)["unmatched"],
        if match_media { 2 } else { 0 }
    );
    assert_eq!(output(&run, 0)["limited"], true);
    assert_eq!(output(&run, 1)["count"], 1);
    let choice = &output(&run, 0)["resources"][0];
    if match_media {
        assert_eq!(choice["media"]["id"], 42);
    } else {
        assert!(choice["media"].is_null());
    }
    let saved: Value = engine
        .db
        .get("workflow_resources", choice["id"].as_str().unwrap())
        .unwrap()
        .unwrap();
    for payload in [serde_json::to_string(&run).unwrap(), saved.to_string()] {
        for secret in ["private-url", "private-cookie", "private-guid", "magnet:"] {
            assert!(!payload.contains(secret));
        }
    }
    if use_proxy {
        let mut settings = engine.settings().unwrap();
        settings.http_proxy_username = Some("different-user".into());
        engine.save_settings(settings).unwrap();
        assert!(!engine.secret_status()["http_proxy_password"]);
        let rejected = engine.start_workflow(&workflow.id).unwrap();
        let rejected = stopped(&engine, &rejected.id).await;
        assert_eq!(rejected.nodes[0].error_code.as_deref(), Some("credentials"));
    }
    server.verify().await;
}

#[tokio::test]
async fn missing_only_workflows_resolve_external_catalog_titles_before_downloading() {
    for (ambiguous, covered, mixed) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, false, true),
    ] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = Engine::with_vault(&root.path().join("profile"), Arc::new(TestVault)).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.tmdb_url = server.uri();
        settings.prowlarr_url = server.uri();
        settings.qbittorrent_url = server.uri();
        settings.qbittorrent_username = "fixture".into();
        let library = root.path().join("library");
        std::fs::create_dir(&library).unwrap();
        settings.library_path = library.to_string_lossy().into_owned();
        engine.save_settings(settings).unwrap();

        let mut external = media(42, "movie");
        external.imdb_id = Some("tt0000042".into());
        external.provider = MetadataProviderKind::Douban;
        let mut matches = vec![json!({"id": 84, "title": "Film 42", "release_date": "2026-01-01"})];
        if ambiguous {
            matches.push(json!({"id": 85, "title": "Film 42", "release_date": "2026-01-01"}));
        }
        Mock::given(path("/find/tt0000042"))
            .and(query_param("external_source", "imdb_id"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"movie_results": matches})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/api/v1/search"))
            .and(query_param("query", "Film 42 2026"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                "guid":"fixture-release", "title":"Film.42.2026.1080p.WEB-DL", "indexer":"Fixture",
                "downloadUrl":"magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "protocol":"torrent",
                "size":1024, "seeders":5
            }])))
            .expect(if ambiguous || covered { 1 } else { 2 })
            .mount(&server)
            .await;
        let mut medias = vec![external];
        if mixed {
            medias.push(media(43, "movie"));
            Mock::given(path("/api/v1/search"))
                .and(query_param("query", "Film 43 2026"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                    "guid":"verified-release", "title":"Film.43.2026.1080p.WEB-DL", "indexer":"Fixture",
                    "downloadUrl":"magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "protocol":"torrent",
                    "size":1024, "seeders":5
                }])))
                .expect(2)
                .mount(&server)
                .await;
        }
        Mock::given(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&server)
            .await;
        Mock::given(path("/api/v2/torrents/info"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .expect(u64::from(mixed || (!ambiguous && !covered)))
            .mount(&server)
            .await;
        if covered {
            let video = library.join("Film.42.2026.mkv");
            std::fs::write(&video, b"existing film").unwrap();
            let item: LibraryItem = serde_json::from_value(json!({
                "id": "existing", "media": media(84, "movie"), "path": video, "added_at": "2026-01-01"
            })).unwrap();
            engine.db.put("library", &item.id, &item).unwrap();
        }
        let mut download = node(
            "download",
            WorkflowAction::DownloadResources {
                resources: vec![],
                policy: WorkflowDownloadPolicy {
                    only_missing: true,
                    ..Default::default()
                },
            },
        );
        download
            .inputs
            .insert("resources".into(), "outputs['search'].resources".into());
        let workflow = engine
            .save_workflow(flow(vec![
                node(
                    "search",
                    WorkflowAction::SearchResources {
                        request: WorkflowResourceSearch {
                            medias,
                            ..Default::default()
                        },
                    },
                ),
                download,
            ]))
            .unwrap();
        let run = engine.start_workflow(&workflow.id).unwrap();
        let run = stopped(&engine, &run.id).await;
        assert_eq!(output(&run, 0)["count"], if mixed { 2 } else { 1 });
        let tasks = engine.download_history().unwrap().tasks;
        if mixed {
            assert_eq!(run.state, WorkflowRunState::Completed, "{run:?}");
            assert_eq!(tasks.len(), 1);
            assert_eq!(tasks[0].media.as_ref().unwrap().id, 43);
            let skipped = output(&run, 1)["skipped"].as_array().unwrap();
            assert_eq!(skipped.len(), 1);
            assert_eq!(skipped[0]["reason"], "unresolved_identity");
            assert_eq!(skipped[0]["media_id"], 42);
        } else if ambiguous {
            assert_eq!(run.state, WorkflowRunState::Failed);
            assert_eq!(
                run.nodes[1].error_code.as_deref(),
                Some("workflow_download_identity")
            );
            assert!(tasks.is_empty());
        } else {
            assert_eq!(run.state, WorkflowRunState::Completed, "{run:?}");
            let key = output(&run, 0)["resources"][0]["id"].as_str().unwrap();
            let matched: Media = engine
                .db
                .get("workflow_resource_media", key)
                .unwrap()
                .unwrap();
            assert_eq!(matched.id, 84);
            assert_eq!(matched.provider, MetadataProviderKind::Tmdb);
            if covered {
                assert!(tasks.is_empty());
            } else {
                assert_eq!(tasks.len(), 1);
                assert_eq!(tasks[0].media.as_ref().unwrap().id, 84);
            }
        }
        server.verify().await;
    }
}

#[tokio::test]
async fn workflow_search_and_download_match_the_air_year_of_a_later_season() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.qbittorrent_username = "fixture".into();
    engine.save_settings(settings).unwrap();
    Mock::given(path("/tv/42/season/2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 4202, "season_number": 2,
            "episodes": [{"id": 420203, "season_number": 2, "episode_number": 3, "name": "Episode 3", "air_date": "2027-01-01"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"guid":"season-release", "title":"A.Show.2027.S02E03.1080p.WEB-DL", "indexer":"Fixture",
             "downloadUrl":"magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "protocol":"torrent", "size":1024, "seeders":5},
            {"guid":"wrong-year", "title":"A.Show.2028.S02E03.1080p.WEB-DL", "indexer":"Fixture",
             "downloadUrl":"magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "protocol":"torrent", "size":1024, "seeders":5}
        ])))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    let mut series = media(42, "tv");
    series.title = "A Show".into();
    let mut download = node(
        "download",
        WorkflowAction::DownloadResources {
            resources: vec![],
            policy: WorkflowDownloadPolicy {
                only_missing: true,
                season: Some(2),
                ..Default::default()
            },
        },
    );
    download
        .inputs
        .insert("resources".into(), "outputs['search'].resources".into());
    let workflow = engine
        .save_workflow(flow(vec![
            node(
                "search",
                WorkflowAction::SearchResources {
                    request: WorkflowResourceSearch {
                        medias: vec![series],
                        season: Some(2),
                        ..Default::default()
                    },
                },
            ),
            download,
        ]))
        .unwrap();
    let run = engine.start_workflow(&workflow.id).unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed, "{run:?}");
    assert_eq!(output(&run, 0)["count"], 1);
    let tasks = engine.download_history().unwrap().tasks;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].release_title, "A.Show.2027.S02E03.1080p.WEB-DL");
    let acquisitions = engine.acquisitions().unwrap();
    assert_eq!(
        acquisitions[0].scope,
        AcquisitionScope::Episodes {
            season: 2,
            episodes: vec![3]
        }
    );
    server.verify().await;
}

#[tokio::test]
async fn workflow_downloads_episode_only_releases_in_aired_season_one() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    engine.save_settings(settings).unwrap();
    Mock::given(path("/search/tv"))
        .and(query_param("query", "A Show"))
        .respond_with(page(
            1,
            1,
            vec![json!({
                "id": 42, "name": "A Show", "first_air_date": "2026-01-01"
            })],
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"guid":"unnumbered-season", "title":"A.Show.2026.EP03.1080p.WEB-DL", "indexer":"Fixture",
             "downloadUrl":"magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "protocol":"torrent", "size":1024, "seeders":5},
            {"guid":"other-season", "title":"A.Show.2026.S02E03.1080p.WEB-DL", "indexer":"Fixture",
             "downloadUrl":"magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "protocol":"torrent", "size":1024, "seeders":5}
        ])))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    let mut download = node(
        "download",
        WorkflowAction::DownloadResources {
            resources: vec![],
            policy: WorkflowDownloadPolicy {
                only_missing: true,
                ..Default::default()
            },
        },
    );
    download
        .inputs
        .insert("resources".into(), "outputs['search'].resources".into());
    let workflow = engine
        .save_workflow(flow(vec![
            node(
                "search",
                WorkflowAction::SearchResources {
                    request: WorkflowResourceSearch {
                        query: "A Show".into(),
                        season: Some(1),
                        match_keyword_media: true,
                        ..Default::default()
                    },
                },
            ),
            download,
        ]))
        .unwrap();
    let run = engine.start_workflow(&workflow.id).unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed, "{run:?}");
    assert_eq!(output(&run, 0)["count"], 1);
    assert_eq!(
        engine.acquisitions().unwrap()[0].scope,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![3]
        }
    );
    server.verify().await;
}

#[tokio::test]
async fn catalog_filter_subscriptions_and_real_acquisition_share_application_services() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    catalog(&engine, &server).await;
    for (number, rows) in [
        (1, vec![row(42, 8.0, "2026"), row(43, 7.9, "2026")]),
        (2, vec![row(42, 8.0, "2026"), row(44, 9.0, "2025")]),
    ] {
        Mock::given(path("/trending/movie/week"))
            .and(query_param("page", number.to_string()))
            .and(query_param("language", "zh-CN"))
            .and(header("authorization", "Bearer workflow-test-secret"))
            .respond_with(page(number, 2, rows))
            .expect(1)
            .mount(&server)
            .await;
    }
    let mut settings = engine.settings().unwrap();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.qbittorrent_username = "admin".into();
    engine.save_settings(settings).unwrap();
    Mock::given(path("/api/v1/search")).and(query_param("query","Film 42")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{
        "guid":"https://tracker.invalid/r?secret=private","title":"Film.42.2026.1080p.WEB-DL","indexer":"Fixture","downloadUrl":"magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","protocol":"torrent","size":1024,"seeders":5
    }]))).expect(1).mount(&server).await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    let mut create = add("filter");
    if let WorkflowAction::AddSubscriptions { policy, .. } = &mut create.action {
        policy.quality.min_resolution = 1080;
        policy.required = "WEB-DL".into();
    }
    engine
        .save_workflow(flow(vec![
            fetch(),
            filter(),
            create,
            node("search", WorkflowAction::SearchSubscriptions),
        ]))
        .unwrap();
    engine.run_workflow("media-flow").await.unwrap();
    let run = engine.workflow_runs().unwrap().pop().unwrap();
    assert_eq!(output(&run, 0)["count"], 3);
    assert_eq!(output(&run, 0)["pages_read"], 2);
    assert_eq!(output(&run, 0)["truncated"], false);
    assert_eq!(output(&run, 1)["count"], 1);
    assert_eq!(output(&run, 2)["created"], 1);
    assert_eq!(output(&run, 2)["subscription_ids"], json!(["movie:42"]));
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    assert_eq!(
        engine.acquisitions().unwrap()[0].state,
        AcquisitionState::Submitted
    );
    assert!(!serde_json::to_string(&run)
        .unwrap()
        .contains("workflow-test-secret"));
    assert!(!serde_json::to_string(&run)
        .unwrap()
        .contains("secret=private"));
    server.verify().await;
}

#[test]
fn action_validation_rejects_bad_limits_media_filters_and_subscription_policy() {
    for action in [
        WorkflowAction::FetchMedia {
            request: BrowseRequest::default(),
            max_pages: 0,
            max_items: 20,
        },
        WorkflowAction::FetchMedia {
            request: BrowseRequest::default(),
            max_pages: 6,
            max_items: 20,
        },
        WorkflowAction::FetchMedia {
            request: BrowseRequest::default(),
            max_pages: 1,
            max_items: 101,
        },
        WorkflowAction::FilterMedia {
            medias: vec![],
            filter: WorkflowMediaFilter {
                kind: Some("music".into()),
                ..Default::default()
            },
        },
        WorkflowAction::FilterMedia {
            medias: vec![],
            filter: WorkflowMediaFilter {
                min_rating: Some(10.1),
                ..Default::default()
            },
        },
        WorkflowAction::AddSubscriptions {
            medias: vec![media(0, "movie")],
            policy: WorkflowSubscriptionPolicy::default(),
        },
        WorkflowAction::AddSubscriptions {
            medias: vec![],
            policy: WorkflowSubscriptionPolicy {
                interval_minutes: Some(1),
                ..Default::default()
            },
        },
    ] {
        assert!(workflows::validate_graph(&flow(vec![node("bad", action)])).is_err());
    }
}

#[test]
fn workflow_rss_request_rejects_invalid_timeout_and_headers() {
    for request in [
        WorkflowRssRequest {
            timeout_seconds: Some(0),
            ..Default::default()
        },
        WorkflowRssRequest {
            timeout_seconds: Some(121),
            ..Default::default()
        },
        WorkflowRssRequest {
            user_agent: Some("reader\r\ninvalid".into()),
            ..Default::default()
        },
        WorkflowRssRequest {
            referer: Some("https://tracker.example/feed?token=private".into()),
            ..Default::default()
        },
    ] {
        let action = WorkflowAction::FetchRss {
            feed_id: "feed".into(),
            max_items: 20,
            match_media: false,
            request,
        };
        let error = workflows::validate_graph(&flow(vec![node("rss", action)])).unwrap_err();
        assert_eq!(error.code, "workflow_rss_request");
    }
}

#[tokio::test]
async fn typed_request_filter_and_policy_bindings_validate_before_creating_any_subscription() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    catalog(&engine, &server).await;
    Mock::given(path("/search/movie"))
        .and(query_param("query", "Film 42"))
        .respond_with(page(1, 1, vec![row(42, 9.0, "2026")]))
        .expect(1)
        .mount(&server)
        .await;
    let mut source = fetch();
    source.inputs.insert(
        "request".into(),
        "{'kind':'movie','source':'search','query':run.name}".into(),
    );
    let mut select = filter();
    select
        .inputs
        .insert("filter".into(), "{'min_rating':9.0}".into());
    let mut create = add("filter");
    create.inputs.insert(
        "policy".into(),
        "{'source':'rss','enabled':false,'season':0,'custom_words':['Alias => Film 42']}".into(),
    );
    engine
        .save_workflow(flow(vec![source, select, create]))
        .unwrap();
    engine.run_workflow("media-flow").await.unwrap();
    let subscription = engine.subscriptions().unwrap().pop().unwrap();
    assert_eq!(subscription.source, SubscriptionSource::Rss);
    assert!(!subscription.enabled);
    assert_eq!(subscription.custom_words, ["Alias => Film 42"]);
    assert_eq!(subscription.season, None);
    let mut invalid = add("fetch");
    invalid.inputs.insert(
        "medias".into(),
        format!(
            "[{},{}]",
            serde_json::to_string(&media(50, "movie")).unwrap(),
            serde_json::to_string(&media(0, "movie")).unwrap()
        )
        .replace(":null", ":none"),
    );
    let mut value = flow(vec![invalid]);
    value.id = "invalid-input".into();
    engine.save_workflow(value).unwrap();
    engine.run_workflow("invalid-input").await.unwrap_err();
    let run = engine
        .workflow_runs()
        .unwrap()
        .into_iter()
        .find(|run| run.workflow_id == "invalid-input")
        .unwrap();
    assert_eq!(run.nodes[0].error_code.as_deref(), Some("workflow_input"));
    assert_eq!(engine.subscriptions().unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_batches_deduplicate_movies_and_tv_seasons_without_overwriting_existing_settings(
) {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let existing:Subscription=serde_json::from_value(json!({"id":"legacy-movie","media":media(42,"movie"),"query":"Custom query","min_seeders":9,"required":"remux","excluded":"cam","interval_minutes":90,"enabled":false,"last_run":"2026-10-20T00:00:00Z"})).unwrap();
    engine
        .db
        .put("subscriptions", "legacy-movie", &existing)
        .unwrap();
    for id in ["one", "two"] {
        let mut value = flow(vec![node(
            "add",
            WorkflowAction::AddSubscriptions {
                medias: vec![media(42, "movie"), media(42, "tv"), media(42, "movie")],
                policy: WorkflowSubscriptionPolicy {
                    season: Some(0),
                    end_episode: Some(3),
                    ..Default::default()
                },
            },
        )]);
        value.id = id.into();
        engine.save_workflow(value).unwrap();
    }
    let one = engine.start_workflow("one").unwrap();
    let two = engine.start_workflow("two").unwrap();
    let one = stopped(&engine, &one.id).await;
    let two = stopped(&engine, &two.id).await;
    assert_eq!(one.state, WorkflowRunState::Completed);
    assert_eq!(two.state, WorkflowRunState::Completed);
    assert_eq!(
        output(&one, 0)["created"].as_u64().unwrap() + output(&two, 0)["created"].as_u64().unwrap(),
        1
    );
    assert_eq!(output(&one, 0)["duplicates"], 1);
    assert_eq!(output(&two, 0)["duplicates"], 1);
    let current = engine
        .db
        .get::<Subscription>("subscriptions", "legacy-movie")
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(current).unwrap(),
        serde_json::to_value(existing).unwrap()
    );
    let tv = engine
        .db
        .get::<Subscription>("subscriptions", "tv:42:0")
        .unwrap()
        .unwrap();
    assert_eq!(tv.end_episode, Some(3));
    assert_eq!(tv.start_episode, 1);
}

#[tokio::test]
async fn database_batch_failure_rolls_back_every_insert_and_explicit_retry_creates_once() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("subscriptions".into(), Some("movie:43".into()))),
            ..Default::default()
        }));
    engine
        .save_workflow(flow(vec![node(
            "add",
            WorkflowAction::AddSubscriptions {
                medias: vec![media(42, "movie"), media(43, "movie")],
                policy: Default::default(),
            },
        )]))
        .unwrap();
    engine.run_workflow("media-flow").await.unwrap_err();
    assert!(engine.subscriptions().unwrap().is_empty());
    let run = engine.workflow_runs().unwrap().pop().unwrap();
    assert!(run.nodes[0].output.is_none());
    engine.db.inject_failure(None);
    engine
        .resume_workflow(
            &run.id,
            vec![WorkflowDecision {
                node_id: "add".into(),
                resolution: WorkflowResolution::Retry,
            }],
        )
        .unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed);
    assert_eq!(run.nodes[0].attempts, 2);
    assert_eq!(output(&run, 0)["created"], 2);
    assert_eq!(engine.subscriptions().unwrap().len(), 2);
}

#[tokio::test]
async fn partial_fetch_failure_and_cancellation_never_publish_partial_media_or_create_subscriptions(
) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    catalog(&engine, &server).await;
    Mock::given(query_param("page", "1"))
        .respond_with(page(1, 2, vec![row(42, 8.0, "2026")]))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(query_param("page", "2"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    engine
        .save_workflow(flow(vec![fetch(), add("fetch")]))
        .unwrap();
    engine.run_workflow("media-flow").await.unwrap_err();
    let run = engine.workflow_runs().unwrap().pop().unwrap();
    assert_eq!(run.nodes[0].error_code.as_deref(), Some("authentication"));
    assert!(run.nodes[0].output.is_none());
    assert!(engine.subscriptions().unwrap().is_empty());
    server.verify().await;
    server.reset().await;
    engine.abandon_workflow(&run.id).unwrap();
    Mock::given(method("GET"))
        .respond_with(page(1, 2, vec![row(42, 8.0, "2026")]).set_delay(Duration::from_secs(5)))
        .expect(1)
        .mount(&server)
        .await;
    let run = engine.start_workflow("media-flow").unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while server.received_requests().await.unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    engine.cancel_job(&run.id).unwrap();
    let run = tokio::time::timeout(Duration::from_secs(1), stopped(&engine, &run.id))
        .await
        .unwrap();
    assert_eq!(run.state, WorkflowRunState::Cancelled);
    assert!(engine.subscriptions().unwrap().is_empty());
    assert!(run.nodes[0].output.is_none());
}

#[tokio::test]
async fn bounded_fetch_reports_truncation_and_saved_media_is_reused_after_restart_review() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    catalog(&engine, &server).await;
    Mock::given(method("GET"))
        .respond_with(page(
            1,
            3,
            vec![
                row(42, 8.0, "2026"),
                row(43, 8.0, "2026"),
                row(44, 8.0, "2026"),
            ],
        ))
        .expect(1)
        .mount(&server)
        .await;
    let mut source = fetch();
    if let WorkflowAction::FetchMedia { max_items, .. } = &mut source.action {
        *max_items = 2;
    }
    engine
        .save_workflow(flow(vec![
            source,
            node("refresh", WorkflowAction::RefreshMediaServer),
            add("fetch"),
        ]))
        .unwrap();
    engine.run_workflow("media-flow").await.unwrap_err();
    let run = engine.workflow_runs().unwrap().pop().unwrap();
    assert_eq!(output(&run, 0)["count"], 2);
    assert_eq!(output(&run, 0)["pages_read"], 1);
    assert_eq!(output(&run, 0)["truncated"], true);
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    engine
        .resume_workflow(
            &run.id,
            vec![WorkflowDecision {
                node_id: "refresh".into(),
                resolution: WorkflowResolution::MarkSucceeded,
            }],
        )
        .unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed);
    assert_eq!(output(&run, 2)["created"], 2);
    assert_eq!(run.nodes[0].attempts, 1);
    server.verify().await;
}
