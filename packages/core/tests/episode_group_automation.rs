//! Alternate orderings must retain independent identities and acquisition coverage.
use chrono::Utc;
use moviepilot_core::{
    automation, media_server::connections::MediaServerConfig, models::*, recognize, vault::Vault,
    Engine, Result,
};
use serde_json::{json, Value};
use std::{path::Path, sync::Arc, time::Duration};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const GROUP: &str = "5eb730dfca7ec6001f7beb51";
const OTHER: &str = "5eb730dfca7ec6001f7beb52";

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("episode-group-fixture-secret".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}
fn engine(root: &Path) -> Arc<Engine> {
    Engine::with_vault(root, Arc::new(TestVault)).unwrap()
}
fn subscription(group: Option<&str>) -> Subscription {
    serde_json::from_value(json!({
        "id":"", "media":{
            "id":42,"kind":"tv","title":"A Show","original_title":"A Show",
            "year":"2026","overview":"","poster":null,"backdrop":null,"rating":8,
            "episode_group":group
        },
        "query":"A Show","min_seeders":0,"required":"","excluded":"",
        "interval_minutes":60,"enabled":true,"last_run":null,
        "season":1,"end_episode":1,"episode_policy":"manual"
    }))
    .unwrap()
}
fn acquisition(group: Option<&str>) -> SubscriptionAcquisition {
    let recognition = recognize::recognize("A.Show.S01E01.1080p.WEB-DL");
    SubscriptionAcquisition {
        id: "fixture".into(),
        subscription_id: "tv:42:1".into(),
        media_id: 42,
        media_kind: "tv".into(),
        episode_group: group.map(str::to_owned),
        release_id: "fixture".into(),
        release_title: "A.Show.S01E01.1080p.WEB-DL".into(),
        scope: AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![1],
        },
        recognition,
        state: AcquisitionState::Submitted,
        error_code: None,
        created_at: Utc::now().to_rfc3339(),
        download_task_id: None,
    }
}

#[test]
fn aired_and_grouped_subscriptions_coexist_remain_live_and_survive_restart() {
    let root = tempdir().unwrap();
    let app = engine(root.path());
    for group in [None, Some(GROUP), Some(OTHER)] {
        let mut sub = subscription(group);
        if group.is_some() {
            sub.media.episode_order_revision = Some("a".repeat(64));
        }
        app.save_subscription(sub).unwrap();
    }
    let subscriptions = app.subscriptions().unwrap();
    let mut ids: Vec<_> = subscriptions.iter().map(|sub| sub.id.clone()).collect();
    ids.sort();
    assert_eq!(
        ids,
        vec![
            "tv:42:1".to_owned(),
            format!("tv:42:1:g:{GROUP}"),
            format!("tv:42:1:g:{OTHER}")
        ]
    );
    assert!(subscriptions
        .iter()
        .all(|sub| sub.media.episode_order_revision.is_none()));
    let mut changed = subscriptions
        .into_iter()
        .find(|sub| sub.media.episode_group.as_deref() == Some(GROUP))
        .unwrap();
    changed.media.episode_group = Some(OTHER.into());
    assert_eq!(
        app.save_subscription(changed).unwrap_err().code,
        "subscription_identity"
    );
    drop(app);
    let restored = engine(root.path());
    assert_eq!(restored.subscriptions().unwrap().len(), 3);
}

#[test]
fn grouped_subscriptions_require_an_explicit_tv_season() {
    let mut sub = subscription(Some(GROUP));
    sub.season = None;
    assert_eq!(
        automation::validate_subscription(&sub).unwrap_err().code,
        "subscription_policy"
    );
    sub.season = Some(1);
    sub.media.kind = "movie".into();
    assert_eq!(
        automation::validate_subscription(&sub).unwrap_err().code,
        "episode_group_validation"
    );
}

#[test]
fn acquired_pending_and_legacy_records_never_cross_episode_orderings() {
    let mut sub = subscription(Some(GROUP));
    sub.id = "tv:42:1".into();
    for state in [
        AcquisitionState::Submitted,
        AcquisitionState::Pending,
        AcquisitionState::Uncertain,
    ] {
        for group in [None, Some(OTHER), Some(GROUP)] {
            let mut record = acquisition(group);
            record.state = state.clone();
            assert_eq!(
                automation::eligible(
                    &sub,
                    &record.recognition,
                    &record.scope,
                    std::slice::from_ref(&record)
                ),
                group != Some(GROUP),
                "matching subscription IDs must still respect episode ordering"
            );
            record.scope = AcquisitionScope::Legacy;
            assert_eq!(
                automation::subscription_done(&sub, &[record]),
                group == Some(GROUP)
            );
        }
    }
}

#[tokio::test]
async fn live_file_and_acquisition_coverage_respect_group_provenance() {
    let root = tempdir().unwrap();
    let app = engine(root.path());
    for group in [None, Some(GROUP), Some(OTHER)] {
        app.save_subscription(subscription(group)).unwrap();
    }
    let library = root.path().join("library");
    std::fs::create_dir(&library).unwrap();
    let video = library.join("A.Show.S01E01.1080p.WEB-DL.mkv");
    std::fs::write(&video, b"fixture video").unwrap();
    let mut settings = app.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    app.save_settings(settings).unwrap();
    let mut item: LibraryItem = serde_json::from_value(json!({
        "id":"file","media":subscription(None).media,
        "path":video.to_string_lossy(),"added_at":Utc::now().to_rfc3339(),
        "recognition":recognize::recognize("A.Show.S01E01.1080p.WEB-DL"),
        "availability":"present"
    }))
    .unwrap();
    app.db.put("library", &item.id, &item).unwrap();
    let record = acquisition(Some(GROUP));
    app.db
        .put("subscription_acquisitions", &record.id, &record)
        .unwrap();
    for progress in app.subscription_progress().await.unwrap() {
        match progress.subscription_id.as_str() {
            "tv:42:1" => assert_eq!((progress.acquired, progress.available), (1, 1)),
            id if id.ends_with(GROUP) => {
                assert_eq!((progress.acquired, progress.available), (1, 0));
            }
            _ => assert_eq!((progress.acquired, progress.available), (0, 0)),
        }
    }
    item.media.episode_group = Some(OTHER.into());
    app.db.put("library", &item.id, &item).unwrap();
    for progress in app.subscription_progress().await.unwrap() {
        assert_eq!(
            progress.available,
            u32::from(progress.subscription_id.ends_with(OTHER))
        );
    }
}

async fn group_metadata(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/tv/42/episode_groups"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"results":[{
                "id":GROUP,"name":"Story order","description":"Cross-season story",
                "type":5,"group_count":1,"episode_count":2
            }]
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/tv/episode_group/{GROUP}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":GROUP,"name":"Story order","description":"Cross-season story",
            "type":5,"group_count":1,"episode_count":2,"groups":[{
                "id":"story-main","order":1,"name":"Main story","episodes":[
                    {"id":204,"show_id":42,"season_number":2,"episode_number":4,
                     "name":"Story begins","air_date":"2000-01-01","runtime":40},
                    {"id":103,"show_id":42,"season_number":1,"episode_number":3,
                     "name":"Story continues","air_date":"2000-01-02","runtime":50}
                ]
            }]
        })))
        .mount(server)
        .await;
}

async fn download_services(app: &Engine, server: &MockServer) {
    let mut settings = app.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    app.save_settings(settings).unwrap();
    group_metadata(server).await;
    let hash = "a".repeat(40);
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "guid":hash,"title":"A.Show.S01E01.1080p.WEB-DL","size":1024,
            "downloadUrl":format!("magnet:?xt=urn:btih:{hash}"),
            "indexer":"Fixture","seeders":10,"protocol":"torrent"
        }])))
        .mount(server)
        .await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .insert_header("set-cookie", "SID=test; Path=/"),
        )
        .mount(server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn subscription_search_records_group_coordinates_and_pins_accepted_downloads() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let app = engine(root.path());
    download_services(&app, &server).await;
    app.save_subscription(subscription(Some(GROUP))).unwrap();
    app.run_subscriptions(true).await.unwrap();
    let acquisitions = app.acquisitions().unwrap();
    assert_eq!(acquisitions.len(), 1);
    assert_eq!(acquisitions[0].episode_group.as_deref(), Some(GROUP));
    assert_eq!(acquisitions[0].state, AcquisitionState::Submitted);
    assert_eq!(
        acquisitions[0].scope,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![1]
        }
    );
    let tasks = app.download_history().unwrap().tasks;
    assert_eq!(tasks.len(), 1);
    let media = tasks[0].media.as_ref().unwrap();
    assert_eq!(media.episode_group.as_deref(), Some(GROUP));
    assert_eq!(media.episode_order_revision.as_ref().unwrap().len(), 64);
    assert!(app.subscriptions().unwrap()[0]
        .media
        .episode_order_revision
        .is_none());
    drop(app);
    let app = engine(root.path());
    assert_eq!(
        app.download_history().unwrap().tasks[0]
            .media
            .as_ref()
            .unwrap()
            .episode_order_revision,
        media.episode_order_revision
    );
}

#[tokio::test]
async fn metadata_and_calendar_use_group_numbers_and_original_episode_dates() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let app = engine(root.path());
    let mut settings = app.settings().unwrap();
    settings.tmdb_url = server.uri();
    app.save_settings(settings).unwrap();
    group_metadata(&server).await;
    let mut sub = subscription(Some(GROUP));
    sub.episode_policy = EpisodePolicy::Metadata;
    sub.end_episode = None;
    app.save_subscription(sub).unwrap();
    let id = app.subscriptions().unwrap()[0].id.clone();
    let metadata = app.refresh_subscription_metadata(&id).await.unwrap();
    assert_eq!(
        metadata
            .episodes
            .iter()
            .map(|ep| ep.episode)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(metadata.episodes[0].air_date.as_deref(), Some("2000-01-01"));
    assert_eq!(metadata.episodes[1].air_date.as_deref(), Some("2000-01-02"));
    let page = app
        .subscription_calendar(&SubscriptionCalendarRequest {
            start: "2000-01-01".into(),
            end: "2000-01-02".into(),
            subscription_id: Some(id.clone()),
            media_kind: None,
            include_paused: true,
            page: 1,
        })
        .await
        .unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].episodes[0].title, "Story begins");
    assert_eq!(page.items[0].episodes[0].season, 1);
    assert_eq!(page.items[0].episodes[0].episode, 1);
    assert_eq!(page.items[1].episodes[0].episode, 2);
    assert_eq!(page.items[1].runtime_minutes, Some(50));
    assert_eq!(app.subscription_progress().await.unwrap()[0].total, Some(2));
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| !request.url.path().contains("/season/")));
    drop(app);
    let app = engine(root.path());
    assert_eq!(app.subscription_progress().await.unwrap()[0].total, Some(2));
}

#[test]
fn subscription_shares_preserve_groups_without_exporting_pinned_revisions() {
    let root = tempdir().unwrap();
    let app = engine(root.path());
    for group in [None, Some(GROUP), Some(OTHER)] {
        app.save_subscription(subscription(group)).unwrap();
    }
    let mut pinned = app
        .subscriptions()
        .unwrap()
        .into_iter()
        .find(|sub| sub.media.episode_group.as_deref() == Some(GROUP))
        .unwrap();
    pinned.media.episode_order_revision = Some("b".repeat(64));
    app.db.put("subscriptions", &pinned.id, &pinned).unwrap();
    let mut shared: Value = serde_json::from_str(&app.export_subscriptions().unwrap()).unwrap();
    assert!(shared["subscriptions"]
        .as_array()
        .unwrap()
        .iter()
        .all(|sub| sub["media"]["episode_order_revision"].is_null()));
    // Imported content must not trust another profile's local snapshot hash.
    shared["subscriptions"][1]["media"]["episode_order_revision"] = json!("c".repeat(64));
    let target_root = tempdir().unwrap();
    let target = engine(target_root.path());
    target.save_subscription(subscription(None)).unwrap();
    let payload = serde_json::to_string(&shared).unwrap();
    let preview = target.preview_subscription_import(&payload).unwrap();
    assert_eq!((preview.new_count, preview.duplicate_count), (2, 1));
    assert!(preview.entries.iter().all(|entry| entry
        .subscription
        .media
        .episode_order_revision
        .is_none()));
    assert_eq!(target.import_subscriptions(&payload).unwrap().imported, 2);
    assert_eq!(target.subscriptions().unwrap().len(), 3);
}

#[tokio::test]
async fn unmarked_server_inventory_is_not_a_group_coverage_source() {
    let root = tempdir().unwrap();
    let app = engine(root.path());
    app.save_media_server_connection(
        MediaServerConfig {
            id: String::new(),
            revision: String::new(),
            name: "Aired inventory".into(),
            kind: "jellyfin".into(),
            url: "http://127.0.0.1:1".into(),
            enabled: true,
            sync_enabled: true,
            sync_interval_minutes: 30,
            sync_libraries: vec![],
            scan_paths: None,
        },
        Some("fixture-token".into()),
    )
    .unwrap();
    app.save_subscription(subscription(None)).unwrap();
    app.save_subscription(subscription(Some(GROUP))).unwrap();
    for progress in app.subscription_progress().await.unwrap() {
        if progress.subscription_id.ends_with(GROUP) {
            assert_eq!(progress.acquired, 0);
            assert_eq!(progress.state, SubscriptionProgressState::Searching);
            assert!(progress.error_code.is_none());
        } else {
            assert_eq!(
                progress.error_code.as_deref(),
                Some("server_inventory_stale")
            );
        }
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
async fn stopped(app: &Engine, id: &str) -> WorkflowRun {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let run: WorkflowRun = app.db.get("workflow_runs", id).unwrap().unwrap();
            if !matches!(
                run.state,
                WorkflowRunState::Running | WorkflowRunState::Queued
            ) {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn workflow_filters_and_subscription_batches_keep_distinct_episode_orderings() {
    let root = tempdir().unwrap();
    let app = engine(root.path());
    let medias: Vec<_> = [None, Some(GROUP), Some(OTHER), Some(GROUP)]
        .into_iter()
        .map(|group| subscription(group).media)
        .collect();
    let filter = node(
        "filter",
        WorkflowAction::FilterMedia {
            medias,
            filter: WorkflowMediaFilter::default(),
        },
    );
    let mut add = node(
        "add",
        WorkflowAction::AddSubscriptions {
            medias: vec![],
            policy: WorkflowSubscriptionPolicy::default(),
        },
    );
    add.inputs
        .insert("medias".into(), "outputs.filter.medias".into());
    let flow = app
        .save_workflow(Workflow {
            id: "episode-orderings".into(),
            name: "Episode orderings".into(),
            nodes: vec![filter, add],
            edges: vec![WorkflowEdge {
                source: "filter".into(),
                target: "add".into(),
                condition: WorkflowCondition::Success,
            }],
            ..Default::default()
        })
        .unwrap();
    for expected_created in [3, 0] {
        let run = app.start_workflow(&flow.id).unwrap();
        let complete = stopped(&app, &run.id).await;
        assert_eq!(complete.state, WorkflowRunState::Completed, "{complete:?}");
        assert_eq!(complete.nodes[0].output.as_ref().unwrap().value["count"], 3);
        assert_eq!(
            complete.nodes[1].output.as_ref().unwrap().value["created"],
            expected_created
        );
    }
    assert_eq!(app.subscriptions().unwrap().len(), 3);
}

#[tokio::test]
async fn workflow_missing_only_downloads_do_not_reuse_aired_coverage() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let app = engine(root.path());
    download_services(&app, &server).await;
    let aired = acquisition(None);
    app.db
        .put("subscription_acquisitions", &aired.id, &aired)
        .unwrap();
    let search = node(
        "search",
        WorkflowAction::SearchResources {
            request: WorkflowResourceSearch {
                medias: vec![subscription(Some(GROUP)).media],
                match_media: false,
                ..Default::default()
            },
        },
    );
    let mut download = node(
        "download",
        WorkflowAction::DownloadResources {
            resources: vec![],
            policy: WorkflowDownloadPolicy {
                only_missing: true,
                season: Some(1),
                end_episode: Some(1),
                ..Default::default()
            },
        },
    );
    download
        .inputs
        .insert("resources".into(), "outputs.search.resources".into());
    let flow = app
        .save_workflow(Workflow {
            id: "group-missing-download".into(),
            name: "Group missing download".into(),
            nodes: vec![search, download],
            edges: vec![WorkflowEdge {
                source: "search".into(),
                target: "download".into(),
                condition: WorkflowCondition::Success,
            }],
            ..Default::default()
        })
        .unwrap();
    let run = app.start_workflow(&flow.id).unwrap();
    let complete = stopped(&app, &run.id).await;
    assert_eq!(complete.state, WorkflowRunState::Completed, "{complete:?}");
    let tasks = app.download_history().unwrap().tasks;
    assert_eq!(tasks.len(), 1);
    assert_eq!(
        tasks[0].media.as_ref().unwrap().episode_group.as_deref(),
        Some(GROUP)
    );
    let acquisitions = app.acquisitions().unwrap();
    let grouped = acquisitions
        .iter()
        .find(|record| record.episode_group.as_deref() == Some(GROUP))
        .unwrap();
    assert!(grouped
        .subscription_id
        .ends_with(&format!("tv:42:1:g:{GROUP}")));
    assert_eq!(grouped.state, AcquisitionState::Submitted);
}

#[tokio::test]
async fn workflow_search_and_filter_preserve_order_context_and_conflicting_download_batch_is_atomic(
) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let app = engine(root.path());
    let mut settings = app.settings().unwrap();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    app.save_settings(settings).unwrap();
    let rows: Vec<_> = ['a', 'b']
        .into_iter()
        .map(|letter| {
            let hash = letter.to_string().repeat(40);
            json!({"guid":hash,"title":"A.Show.S01E01.1080p.WEB-DL","size":1024,
            "downloadUrl":format!("magnet:?xt=urn:btih:{hash}"),"indexer":"Fixture",
            "seeders":if letter == 'a' { 20 } else { 10 },"protocol":"torrent"})
        })
        .collect();
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows))
        .mount(&server)
        .await;
    let search = node(
        "search",
        WorkflowAction::SearchResources {
            request: WorkflowResourceSearch {
                medias: vec![subscription(None).media, subscription(Some(GROUP)).media],
                match_media: false,
                ..Default::default()
            },
        },
    );
    let mut filter = node(
        "filter",
        WorkflowAction::FilterResources {
            resources: vec![],
            filter: WorkflowResourceFilter {
                per_media: true,
                limit: 1,
                ..Default::default()
            },
        },
    );
    filter
        .inputs
        .insert("resources".into(), "outputs.search.resources".into());
    let mut download = node(
        "download",
        WorkflowAction::DownloadResources {
            resources: vec![],
            policy: WorkflowDownloadPolicy::default(),
        },
    );
    download
        .inputs
        .insert("resources".into(), "outputs.filter.resources".into());
    let flow = app
        .save_workflow(Workflow {
            id: "conflicting-order-batch".into(),
            name: "Conflicting order batch".into(),
            nodes: vec![search, filter, download],
            edges: vec![
                WorkflowEdge {
                    source: "search".into(),
                    target: "filter".into(),
                    condition: WorkflowCondition::Success,
                },
                WorkflowEdge {
                    source: "filter".into(),
                    target: "download".into(),
                    condition: WorkflowCondition::Success,
                },
            ],
            ..Default::default()
        })
        .unwrap();
    let run = app.start_workflow(&flow.id).unwrap();
    let complete = stopped(&app, &run.id).await;
    assert_eq!(complete.state, WorkflowRunState::Failed, "{complete:?}");
    assert_eq!(complete.nodes[0].output.as_ref().unwrap().value["count"], 4);
    assert_eq!(complete.nodes[1].output.as_ref().unwrap().value["count"], 2);
    assert_eq!(
        complete.nodes[2].error_code.as_deref(),
        Some("download_order_conflict")
    );
    assert!(app.download_history().unwrap().tasks.is_empty());
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| request.url.path() == "/api/v1/search"));
}
