//! Album completion requires current, measured publications or an explicit
//! current server policy. Download acceptance alone never archives a subscription.
#[path = "common/music_processing.rs"]
mod fixture;
#[path = "common/fjall.rs"]
mod fjall;

use fixture::*;
use fjall::{collection_len, events_with_prefix};
use moviepilot_core::{
    db::WriteFailure,
    media_server::connections::MediaServerConfig,
    models::WorkflowEventKind,
    models::{
        DownloadTask, DownloadTaskState, FeishuRecipientType, Job, Notification,
        NotificationChannelConfig, NotificationChannelKind,
    },
    music::{processing::MusicProcessingState, subscriptions::*, tagging::MusicTagPolicy},
    Engine, Result,
};
use serde_json::{json, Value};
use std::{fs, time::Duration};
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, ResponseTemplate,
};

fn config() -> MusicSubscriptionConfig {
    MusicSubscriptionConfig {
        enabled: true,
        query: "private subscription query".into(),
        ..Default::default()
    }
}

fn save(f: &Fixture, config: MusicSubscriptionConfig) -> MusicSubscription {
    f.engine
        .save_music_subscription(MusicSubscriptionRequest {
            id: None,
            expected_revision: None,
            target_id: f.target.id.clone(),
            config,
        })
        .unwrap()
}

fn edit(
    f: &Fixture,
    sub: &MusicSubscription,
    config: MusicSubscriptionConfig,
) -> MusicSubscription {
    f.engine
        .save_music_subscription(MusicSubscriptionRequest {
            id: Some(sub.id.clone()),
            expected_revision: Some(sub.revision.clone()),
            target_id: sub.target.id.clone(),
            config,
        })
        .unwrap()
}

fn history(engine: &Engine) -> MusicSubscriptionHistoryPage {
    engine
        .music_subscription_history(&MusicSubscriptionHistoryRequest {
            page: 1,
            query: String::new(),
        })
        .unwrap()
}

fn progress(f: &Fixture) -> MusicSubscriptionProgress {
    f.engine.music_subscription_progress().unwrap().remove(0)
}

async fn reconcile(f: &Fixture) -> Result<u32> {
    // The processing job reaches its terminal record immediately before its
    // worker releases the shared scheduler permits. Wait only for that release.
    for _ in 0..400 {
        match f.engine.reconcile_music_subscription_completions() {
            Err(error) if error.code == "busy" => {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            result => return result,
        }
    }
    panic!("completion processing did not release its scheduler permits")
}

async fn publish(f: &Fixture) -> String {
    let task = f.completed(&f.source).await;
    f.enable(MusicTagPolicy::MissingOnly);
    let processed = f.process(&task).await;
    assert_eq!(
        processed.state,
        MusicProcessingState::Completed,
        "{:?}",
        processed.error_code
    );
    task
}

async fn stopped(engine: &Engine, id: &str) -> Job {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let job: Job = engine.db.get("jobs", id).unwrap().unwrap();
            if !matches!(job.state.as_str(), "queued" | "running") {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("fixture job did not settle")
}

fn completion_events(f: &Fixture) -> usize {
    events_with_prefix(&f.engine.db, "music_subscription_completed:")
}

fn completion_notifications(f: &Fixture) -> Vec<Notification> {
    f.engine
        .db
        .list::<Notification>("notifications")
        .unwrap()
        .into_iter()
        .filter(|notice| notice.id.starts_with("music-subscription-completed:"))
        .collect()
}

#[tokio::test]
async fn verified_completion_is_durable_atomic_idempotent_and_preserves_the_acquisition_ledger() {
    let mut f = Fixture::new(2, 2).await;
    let sub = save(&f, config());
    let task = f.completed(&f.source).await;
    assert_eq!(reconcile(&f).await.unwrap(), 0);
    assert_eq!(history(&f.engine).total, 0);
    assert_eq!(progress(&f).coverage.unwrap().present_tracks, 0);

    f.enable(MusicTagPolicy::MissingOnly);
    assert_eq!(
        f.process(&task).await.state,
        MusicProcessingState::Completed
    );
    assert_eq!(progress(&f).state, MusicSubscriptionState::Complete);
    // Reading progress must never perform the archive side effect.
    assert_eq!(f.engine.music_subscriptions().unwrap().len(), 1);

    let search = f.engine.start_music_subscription_search(&sub.id).unwrap();
    match f.engine.reconcile_music_subscription_completions() {
        Ok(count) => assert_eq!(count, 0, "a queued search owns this album"),
        Err(error) => assert_eq!(error.code, "busy"),
    }
    assert_eq!(history(&f.engine).total, 0);
    assert_eq!(f.engine.music_subscriptions().unwrap().len(), 1);
    assert_eq!(stopped(&f.engine, &search.id).await.state, "completed");
    tokio::time::timeout(Duration::from_secs(3), async {
        while progress(&f).active_job_id.is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let runs = f.engine.music_subscription_runs(Some(&sub.id), 1).unwrap();
    assert_eq!(runs.total, 1);
    let acquisitions = f.engine.db.list::<Value>("music_acquisitions").unwrap();
    let receipts = f
        .engine
        .db
        .list::<Value>("music_organization_destinations")
        .unwrap();
    assert!(!acquisitions.is_empty() && receipts.len() == 2);

    assert_eq!(reconcile(&f).await.unwrap(), 1);
    let record = history(&f.engine).items.remove(0);
    assert!(f.engine.music_subscriptions().unwrap().is_empty());
    assert_eq!(
        record.basis,
        MusicSubscriptionCompletionBasis::VerifiedLocal
    );
    assert_eq!(record.subscription.id, sub.id);
    assert_eq!(
        record.subscription.config.query,
        "private subscription query"
    );
    assert_eq!(record.progress.coverage.as_ref().unwrap().present_tracks, 2);
    assert!(record.progress.quality.as_ref().unwrap().policy_satisfied);
    assert!(record.restored_at.is_none());
    assert_eq!(completion_events(&f), 1);
    let notifications = completion_notifications(&f);
    assert_eq!(notifications.len(), 1);
    assert_eq!(
        notifications[0].id,
        format!("music-subscription-completed:{}", record.id)
    );
    let event_id = format!("music_subscription_completed:{}", record.id);
    let (event, payload_value) = f
        .engine
        .db
        .scan_events_after(0, None, usize::MAX)
        .unwrap()
        .into_iter()
        .find(|(event, _)| event.event_id == event_id)
        .map(|(event, payload)| (event, payload.unwrap()))
        .unwrap();
    assert_eq!(event.kind, WorkflowEventKind::SubscriptionCompleted);
    assert_eq!(event.subject_id, record.id);
    assert_eq!(
        payload_value,
        json!({
            "subscription": {
                "id":sub.id,"kind":"music",
                "album":{"id":sub.target.album.id,"title":sub.target.album.title,"artist_name":sub.target.album.artist_name},
                "release":{"id":sub.target.release.id,"title":sub.target.release.title},
                "audio_policy":sub.config.audio_policy,"allow_upgrades":false,
                "upgrade_until_score":null,"server_policy":null
            },
            "completion":{
                "id":record.id,"basis":"verified_local","total_tracks":2,"verified_tracks":2,
                "reported_present":null,"exact_edition_present":null,"completed_at":record.completed_at
            }
        }),
        "only the declared public payload may reach plugins, including on Windows where serialized paths escape backslashes"
    );
    for private in [
        "private subscription query".to_string(),
        "fixture-secret".to_string(),
        f.server.uri(),
        f.source.to_string_lossy().into_owned(),
        f.destination.to_string_lossy().into_owned(),
    ] {
        assert!(
            !payload_value.to_string().contains(&private),
            "leaked {private}"
        );
    }
    assert_eq!(reconcile(&f).await.unwrap(), 0);
    assert_eq!(completion_events(&f), 1);
    assert_eq!(
        f.engine.db.list::<Value>("music_acquisitions").unwrap(),
        acquisitions
    );
    assert_eq!(
        f.engine
            .db
            .list::<Value>("music_organization_destinations")
            .unwrap(),
        receipts
    );
    assert_eq!(
        serde_json::to_value(f.engine.music_subscription_runs(Some(&sub.id), 1).unwrap()).unwrap(),
        serde_json::to_value(runs).unwrap()
    );
    assert!(f.download(&task).organized_at.is_some());
    f.unchanged_sources();

    f.reopen();
    assert!(f.engine.music_subscriptions().unwrap().is_empty());
    assert_eq!(history(&f.engine).items[0].id, record.id);
    assert_eq!(reconcile(&f).await.unwrap(), 0);
    assert_eq!(completion_notifications(&f).len(), 1);
}

#[tokio::test]
async fn restore_is_confirmed_revisioned_paused_repeatable_and_delete_keeps_media_and_events() {
    let mut f = Fixture::new(2, 2).await;
    let sub = save(&f, config());
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(401))
        .with_priority(1)
        .up_to_n_times(1)
        .expect(1)
        .mount(&f.server)
        .await;
    let failed_search = f.engine.start_music_subscription_search(&sub.id).unwrap();
    assert_eq!(stopped(&f.engine, &failed_search.id).await.state, "failed");
    let task = publish(&f).await;
    assert_eq!(reconcile(&f).await.unwrap(), 1);
    let record = history(&f.engine).items.remove(0);
    assert!(record.subscription.last_run.is_some());
    assert!(record.subscription.last_error.is_some());
    let publications = f
        .engine
        .db
        .list::<Value>("music_organization_destinations")
        .unwrap();
    let published_files: Vec<_> = publications
        .iter()
        .map(|publication| {
            let path = publication["path"].as_str().unwrap().to_owned();
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();
    assert!(!published_files.is_empty());
    for (confirmed, revision, code) in [
        (
            false,
            record.revision.as_str(),
            "music_subscription_history_confirmation",
        ),
        (true, "stale", "music_subscription_history_changed"),
    ] {
        assert_eq!(
            f.engine
                .restore_music_subscription_history(&record.id, revision, confirmed)
                .unwrap_err()
                .code,
            code
        );
        assert!(f.engine.music_subscriptions().unwrap().is_empty());
    }
    let restored = f
        .engine
        .restore_music_subscription_history(&record.id, &record.revision, true)
        .unwrap();
    assert_eq!(restored.id, sub.id);
    assert_ne!(restored.revision, sub.revision);
    assert!(!restored.config.enabled);
    assert!(restored.last_run.is_none() && restored.last_error.is_none());
    assert_eq!(restored.config.query, sub.config.query);
    assert_eq!(restored.target.id, sub.target.id);
    assert_eq!(progress(&f).state, MusicSubscriptionState::Paused);
    assert_eq!(reconcile(&f).await.unwrap(), 0);
    let updated = history(&f.engine).items.remove(0);
    assert_ne!(updated.revision, record.revision);
    assert!(updated.restored_at.is_some());
    assert_eq!(updated.completed_at, record.completed_at);
    assert_eq!(
        serde_json::to_value(&updated.progress).unwrap(),
        serde_json::to_value(&record.progress).unwrap()
    );
    assert_eq!(
        f.engine
            .restore_music_subscription_history(&record.id, &record.revision, true)
            .unwrap_err()
            .code,
        "music_subscription_history_changed"
    );
    assert_eq!(
        f.engine
            .restore_music_subscription_history(&updated.id, &updated.revision, true)
            .unwrap_err()
            .code,
        "music_subscription_restore_conflict"
    );
    assert_eq!(
        serde_json::to_value(f.engine.music_subscriptions().unwrap()).unwrap(),
        serde_json::to_value([&restored]).unwrap(),
        "stale requests and duplicate restoration must preserve the active subscription"
    );
    assert_eq!(
        serde_json::to_value(history(&f.engine).items).unwrap(),
        serde_json::to_value([&updated]).unwrap(),
        "rejected restoration must preserve the latest history revision"
    );

    f.engine
        .delete_music_subscription(&restored.id, &restored.revision)
        .unwrap();
    let again = f
        .engine
        .restore_music_subscription_history(&updated.id, &updated.revision, true)
        .unwrap();
    assert!(!again.config.enabled);
    assert_ne!(again.revision, restored.revision);
    let latest = history(&f.engine).items.remove(0);
    assert_ne!(latest.revision, updated.revision);
    assert_eq!(
        f.engine
            .delete_music_subscription_history(&latest.id, &latest.revision, false)
            .unwrap_err()
            .code,
        "music_subscription_history_confirmation"
    );
    assert_eq!(
        f.engine
            .delete_music_subscription_history(&latest.id, &updated.revision, true)
            .unwrap_err()
            .code,
        "music_subscription_history_changed"
    );
    assert_eq!(
        serde_json::to_value(history(&f.engine).items).unwrap(),
        serde_json::to_value([&latest]).unwrap()
    );
    assert_eq!(
        f.engine.music_subscriptions().unwrap()[0].revision,
        again.revision
    );
    f.engine
        .delete_music_subscription_history(&latest.id, &latest.revision, true)
        .unwrap();
    assert_eq!(history(&f.engine).total, 0);
    assert_eq!(
        f.engine
            .delete_music_subscription_history(&latest.id, &latest.revision, true)
            .unwrap_err()
            .code,
        "music_subscription_history_not_found"
    );
    assert_eq!(
        f.engine
            .restore_music_subscription_history(&latest.id, &latest.revision, true)
            .unwrap_err()
            .code,
        "music_subscription_history_not_found"
    );
    assert_eq!(
        f.engine.music_subscriptions().unwrap()[0].revision,
        again.revision
    );
    assert_eq!(completion_events(&f), 1);
    assert_eq!(completion_notifications(&f).len(), 1);
    assert_eq!(f.download(&task).state, DownloadTaskState::Completed);
    assert_eq!(
        f.engine
            .db
            .list::<Value>("music_organization_destinations")
            .unwrap(),
        publications
    );
    for (path, bytes) in &published_files {
        assert_eq!(fs::read(path).unwrap(), *bytes);
    }
    f.unchanged_sources();
    f.reopen();
    assert_eq!(history(&f.engine).total, 0);
    assert!(!f.engine.music_subscriptions().unwrap()[0].config.enabled);
}

#[tokio::test]
async fn paused_audio_policy_and_upgrade_cutoff_are_independent_completion_guards() {
    let f = Fixture::new(2, 2).await;
    let mut settings = config();
    settings.enabled = false;
    let mut sub = save(&f, settings);
    publish(&f).await;
    assert_eq!(reconcile(&f).await.unwrap(), 0);
    assert_eq!(progress(&f).state, MusicSubscriptionState::Paused);

    let mut settings = sub.config.clone();
    settings.enabled = true;
    settings.audio_policy.min_bit_depth = Some(24);
    sub = edit(&f, &sub, settings);
    let measured = progress(&f).quality.unwrap();
    assert_eq!(measured.measured_tracks, 2);
    assert!(!measured.policy_satisfied);
    assert_eq!(reconcile(&f).await.unwrap(), 0);

    let mut settings = sub.config.clone();
    settings.audio_policy.min_bit_depth = None;
    settings.allow_upgrades = true;
    settings.upgrade_until_score = None;
    sub = edit(&f, &sub, settings);
    let state = progress(&f);
    let score = state.quality.unwrap().lowest_score.unwrap();
    assert!((1..100).contains(&score));
    assert_eq!(state.state, MusicSubscriptionState::Upgrading);
    assert_eq!(reconcile(&f).await.unwrap(), 0, "blank cutoff means 100");

    let mut settings = sub.config.clone();
    settings.upgrade_until_score = Some(score + 1);
    sub = edit(&f, &sub, settings);
    assert_eq!(reconcile(&f).await.unwrap(), 0);
    let mut settings = sub.config.clone();
    settings.upgrade_until_score = Some(score);
    edit(&f, &sub, settings);
    assert_eq!(progress(&f).state, MusicSubscriptionState::Complete);
    assert_eq!(reconcile(&f).await.unwrap(), 1);
    assert_eq!(
        history(&f.engine).items[0].basis,
        MusicSubscriptionCompletionBasis::VerifiedLocal
    );
}

#[tokio::test]
async fn incomplete_catalog_never_completes_from_all_listed_tracks_or_a_completed_download() {
    let f = Fixture::new(2, 3).await;
    save(&f, config());
    let task = f.completed(&f.source).await;
    f.enable(MusicTagPolicy::MissingOnly);
    assert_eq!(f.process(&task).await.state, MusicProcessingState::Review);
    let coverage = progress(&f).coverage.unwrap();
    assert!(!coverage.catalog_complete && !coverage.complete);
    assert_eq!(reconcile(&f).await.unwrap(), 0);
    assert_eq!(history(&f.engine).total, 0);
    assert_eq!(f.engine.music_subscriptions().unwrap().len(), 1);
    f.unchanged_sources();
}

#[tokio::test]
async fn changed_missing_receipt_or_catalog_context_invalidates_previous_completion_evidence() {
    for mutation in ["bytes", "missing", "receipt", "endpoint"] {
        let f = Fixture::new(1, 1).await;
        save(&f, config());
        publish(&f).await;
        assert_eq!(progress(&f).state, MusicSubscriptionState::Complete);
        match mutation {
            "bytes" => {
                let path = f.destination.join("One.flac");
                let mut bytes = fs::read(&path).unwrap();
                *bytes.last_mut().unwrap() ^= 0x1;
                fs::write(path, bytes).unwrap();
            }
            "missing" => fs::remove_file(f.destination.join("One.flac")).unwrap(),
            "receipt" => {
                let receipt = f
                    .engine
                    .db
                    .list::<Value>("music_organization_destinations")
                    .unwrap()
                    .remove(0);
                f.engine
                    .db
                    .delete(
                        "music_organization_destinations",
                        receipt["id"].as_str().unwrap(),
                    )
                    .unwrap();
            }
            "endpoint" => {
                let mut settings = f.engine.settings().unwrap();
                settings.musicbrainz_url = format!("{}/different/ws/2", f.server.uri());
                f.engine.save_settings(settings).unwrap();
            }
            _ => unreachable!(),
        }
        assert_eq!(reconcile(&f).await.unwrap(), 0, "{mutation}");
        assert_eq!(history(&f.engine).total, 0, "{mutation}");
        assert_eq!(f.engine.music_subscriptions().unwrap().len(), 1);
        assert_eq!(completion_events(&f), 0);
    }
}

#[tokio::test]
async fn pending_and_uncertain_attempts_block_archive_even_with_complete_local_receipts() {
    let f = Fixture::new(2, 2).await;
    save(&f, config());
    let task = publish(&f).await;
    assert_eq!(progress(&f).state, MusicSubscriptionState::Complete);
    for state in [
        DownloadTaskState::Awaiting,
        DownloadTaskState::Uncertain,
        DownloadTaskState::Untracked,
    ] {
        f.engine
            .db
            .update::<DownloadTask>("download_tasks", &task, |task| task.state = state)
            .unwrap();
        assert_eq!(
            progress(&f).active_task_ids.as_slice(),
            std::slice::from_ref(&task)
        );
        assert_eq!(reconcile(&f).await.unwrap(), 0);
        assert_eq!(history(&f.engine).total, 0);
    }
    f.engine
        .db
        .update::<DownloadTask>("download_tasks", &task, |task| {
            task.state = DownloadTaskState::Completed
        })
        .unwrap();
    assert_eq!(reconcile(&f).await.unwrap(), 1);
}

#[tokio::test]
async fn durable_queued_or_running_searches_prevent_completion_until_recovery() {
    let mut f = Fixture::new(1, 1).await;
    let sub = save(&f, config());
    publish(&f).await;
    // Model a persisted reservation from the previous process before it began
    // external I/O. No fabricated media evidence is used for this reservation.
    let mut run = MusicSubscriptionRun {
        id: "interrupted-fixture-run".into(),
        subscription_id: sub.id.clone(),
        revision: sub.revision.clone(),
        trigger: MusicSubscriptionTrigger::Scheduled,
        state: MusicSubscriptionRunState::Queued,
        subscription: sub.clone(),
        created_at: sub.created_at.clone(),
        started_at: None,
        finished_at: None,
        search_id: None,
        considered: 0,
        baseline_fingerprint: None,
        baseline_highest_score: None,
        upgrade: false,
        submitted_task_ids: vec![],
        error_code: None,
    };
    for state in [
        MusicSubscriptionRunState::Queued,
        MusicSubscriptionRunState::Running,
    ] {
        run.state = state;
        f.engine
            .db
            .put("music_subscription_runs", &run.id, &run)
            .unwrap();
        assert_eq!(reconcile(&f).await.unwrap(), 0);
    }
    f.reopen();
    assert_eq!(reconcile(&f).await.unwrap(), 1);
    assert_eq!(
        f.engine
            .music_subscription_runs(Some(&sub.id), 1)
            .unwrap()
            .items[0]
            .state,
        MusicSubscriptionRunState::Interrupted
    );
}

#[tokio::test]
async fn archive_transaction_failure_rolls_back_history_plugin_payload_notification_and_removal() {
    let f = Fixture::new(1, 1).await;
    let sub = save(&f, config());
    publish(&f).await;
    f.engine
        .save_notification_channel(
            NotificationChannelConfig {
                id: String::new(),
                name: "Completion fixture".into(),
                kind: NotificationChannelKind::Desktop,
                endpoint: String::new(),
                target: String::new(),
                enabled: true,
                levels: vec!["success".into()],
                timeout_seconds: 3,
                feishu_recipient_type: FeishuRecipientType::ChatId,
            },
            None,
        )
        .unwrap();
    let payloads = f.engine.db.payload_count().unwrap();
    for failure in [
        WriteFailure {
            reject_put: Some(("notifications".into(), None)),
            ..Default::default()
        },
        WriteFailure {
            reject_put: Some(("notification_deliveries".into(), None)),
            ..Default::default()
        },
        WriteFailure {
            reject_delete: Some(("music_subscriptions".into(), None)),
            ..Default::default()
        },
    ] {
        f.engine.db.inject_failure(Some(failure));
        assert_eq!(reconcile(&f).await.unwrap_err().code, "database");
        assert_eq!(history(&f.engine).total, 0);
        assert_eq!(completion_events(&f), 0);
        assert!(completion_notifications(&f).is_empty());
        assert!(f
            .engine
            .db
            .list::<Value>("notification_deliveries")
            .unwrap()
            .is_empty());
        assert_eq!(f.engine.music_subscriptions().unwrap()[0].id, sub.id);
        assert_eq!(f.engine.db.payload_count().unwrap(), payloads);
        f.engine.db.inject_failure(None);
    }
    assert_eq!(reconcile(&f).await.unwrap(), 1);
    assert_eq!(completion_events(&f), 1);
    assert_eq!(
        f.engine
            .db
            .list::<Value>("notification_deliveries")
            .unwrap()
            .len(),
        1
    );
}

async fn server_album(f: &Fixture, edition: Option<&str>) -> String {
    let instance = f
        .engine
        .save_media_server_connection(
            MediaServerConfig {
                id: String::new(),
                revision: String::new(),
                name: "Fixture music server".into(),
                kind: "jellyfin".into(),
                url: f.server.uri(),
                enabled: true,
                sync_enabled: true,
                sync_interval_minutes: 30,
                sync_libraries: vec![],
                scan_paths: None,
            },
            Some("private-server-key".into()),
        )
        .unwrap();
    Mock::given(method("GET")).and(path("/Library/VirtualFolders")).and(header("X-Emby-Token", "private-server-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"ItemId":"music","Name":"Music","CollectionType":"music","Locations":["/music"]}])))
        .mount(&f.server).await;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .and(header("X-Emby-Token", "private-server-key"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&f.server)
        .await;
    for (kind, items) in [
        (
            "MusicAlbum",
            vec![
                json!({"Id":"album","Type":"MusicAlbum","Name":"Fixture Album","AlbumArtist":"Fixture Artist","AlbumArtists":[{"Name":"Fixture Artist"}],"ChildCount":2,"ProviderIds":{"MusicBrainzAlbum":edition,"MusicBrainzReleaseGroup":GROUP},"Path":"/remote/private/server/album"}),
            ],
        ),
        ("Audio", vec![]),
    ] {
        Mock::given(method("GET"))
            .and(path("/Items"))
            .and(query_param("ParentId", "music"))
            .and(query_param("IncludeItemTypes", kind))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"TotalRecordCount":items.len(),"Items":items})),
            )
            .mount(&f.server)
            .await;
    }
    assert_eq!(sync_server(f, &instance.config.id).await.state, "completed");
    instance.config.id
}

async fn sync_server(f: &Fixture, server: &str) -> Job {
    let job = f.engine.start_server_library_sync_on(Some(server)).unwrap();
    let job = stopped(&f.engine, &job.id).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while f
            .engine
            .server_library_status_on(Some(server))
            .unwrap()
            .syncing
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    job
}

#[tokio::test]
async fn explicit_server_album_or_edition_policy_archives_remote_basis_without_local_quality() {
    for (policy, edition) in [
        (MusicServerPolicy::Album, None),
        (MusicServerPolicy::Edition, Some(EDITION)),
    ] {
        let mut f = Fixture::new(2, 2).await;
        server_album(&f, edition).await;
        let mut settings = config();
        settings.server_policy = Some(policy);
        save(&f, settings);
        let remote = progress(&f);
        assert_eq!(remote.state, MusicSubscriptionState::Available);
        assert_eq!(remote.coverage.unwrap().present_tracks, 0);
        assert_eq!(remote.quality.unwrap().measured_tracks, 0);
        assert_eq!(reconcile(&f).await.unwrap(), 1);
        let record = history(&f.engine).items.remove(0);
        assert_eq!(record.basis, MusicSubscriptionCompletionBasis::MediaServer);
        assert_eq!(record.progress.coverage.unwrap().present_tracks, 0);
        assert!(!record.progress.quality.unwrap().policy_satisfied);
        assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
        f.reopen();
        assert_eq!(
            history(&f.engine).items[0].basis,
            MusicSubscriptionCompletionBasis::MediaServer
        );
    }
}

#[tokio::test]
async fn scheduler_archives_an_available_album_before_searching_after_restart() {
    let mut f = Fixture::new(2, 2).await;
    server_album(&f, Some(EDITION)).await;
    let mut settings = config();
    settings.server_policy = Some(MusicServerPolicy::Edition);
    settings.source = moviepilot_core::models::SubscriptionSource::Search;
    let subscription = save(&f, settings);
    f.reopen();
    assert_eq!(history(&f.engine).total, 0);

    let scheduler = tokio::spawn(f.engine.clone().run_scheduler());
    let archived = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Some(record) = history(&f.engine).items.into_iter().next() {
                return record;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    scheduler.abort();
    let _ = scheduler.await;

    let record = archived.expect("scheduler did not archive the album");
    assert_eq!(record.subscription.id, subscription.id);
    assert_eq!(record.basis, MusicSubscriptionCompletionBasis::MediaServer);
    assert!(f.engine.music_subscriptions().unwrap().is_empty());
    assert_eq!(
        f.engine
            .music_subscription_runs(Some(&subscription.id), 1)
            .unwrap()
            .total,
        0
    );
    assert_eq!(completion_events(&f), 1);
    assert_eq!(completion_notifications(&f).len(), 1);
}

#[tokio::test]
async fn unknown_edition_upgrades_stale_configuration_and_failed_sync_cannot_archive_remote_reports(
) {
    let f = Fixture::new(2, 2).await;
    let server = server_album(&f, None).await;
    let mut settings = config();
    settings.server_policy = Some(MusicServerPolicy::Edition);
    let mut sub = save(&f, settings);
    assert_eq!(progress(&f).state, MusicSubscriptionState::Searching);
    assert_eq!(reconcile(&f).await.unwrap(), 0);

    let mut settings = sub.config.clone();
    settings.server_policy = Some(MusicServerPolicy::Album);
    settings.allow_upgrades = true;
    sub = edit(&f, &sub, settings);
    assert_eq!(progress(&f).state, MusicSubscriptionState::Review);
    assert_eq!(
        progress(&f).error_code.as_deref(),
        Some("music_server_quality_unverified")
    );
    assert_eq!(reconcile(&f).await.unwrap(), 0);

    let mut settings = sub.config.clone();
    settings.allow_upgrades = false;
    edit(&f, &sub, settings);
    assert_eq!(progress(&f).state, MusicSubscriptionState::Available);
    let mut instance = f
        .engine
        .media_server_connections()
        .unwrap()
        .into_iter()
        .find(|instance| instance.config.id == server)
        .unwrap();
    instance.config.sync_libraries = vec!["music".into()];
    f.engine
        .save_media_server_connection(instance.config, None)
        .unwrap();
    assert_eq!(reconcile(&f).await.unwrap(), 0);
    assert_eq!(
        progress(&f).error_code.as_deref(),
        Some("server_inventory_stale")
    );

    Mock::given(path("/Library/VirtualFolders"))
        .respond_with(ResponseTemplate::new(401))
        .with_priority(1)
        .mount(&f.server)
        .await;
    let job = f
        .engine
        .start_server_library_sync_on(Some(&server))
        .unwrap();
    assert_eq!(stopped(&f.engine, &job.id).await.state, "failed");
    assert_eq!(reconcile(&f).await.unwrap(), 0);
    assert_eq!(history(&f.engine).total, 0);
    assert_eq!(f.engine.music_subscriptions().unwrap().len(), 1);
}

#[tokio::test]
async fn stale_or_failed_participating_server_blocks_even_fully_verified_local_completion() {
    let f = Fixture::new(2, 2).await;
    let server = server_album(&f, Some(EDITION)).await;
    let mut settings = config();
    settings.server_policy = Some(MusicServerPolicy::Edition);
    save(&f, settings);
    publish(&f).await;
    assert_eq!(progress(&f).state, MusicSubscriptionState::Complete);

    let snapshot_id = format!("{server}:snapshot");
    let snapshot: Value = f
        .engine
        .db
        .get("server_library", &snapshot_id)
        .unwrap()
        .unwrap();
    f.engine
        .db
        .update::<Value>("server_library", &snapshot_id, |snapshot| {
            snapshot["status"]["synced_at"] = json!("2000-01-01T00:00:00Z");
        })
        .unwrap();
    let stale = progress(&f);
    assert_eq!(stale.state, MusicSubscriptionState::Error);
    assert!(stale.coverage.unwrap().complete && stale.quality.unwrap().policy_satisfied);
    assert!(!stale.server_presence.unwrap().current);
    assert_eq!(reconcile(&f).await.unwrap(), 0);
    f.engine
        .db
        .put("server_library", &snapshot_id, &snapshot)
        .unwrap();
    assert_eq!(progress(&f).state, MusicSubscriptionState::Complete);

    // A recent successful snapshot cannot conceal a newer failed sync of the
    // same unchanged connection. That failure must hold local completion too.
    Mock::given(path("/Library/VirtualFolders"))
        .respond_with(ResponseTemplate::new(401))
        .with_priority(1)
        .up_to_n_times(1)
        .expect(1)
        .mount(&f.server)
        .await;
    assert_eq!(sync_server(&f, &server).await.state, "failed");
    let failed = progress(&f);
    assert_eq!(failed.state, MusicSubscriptionState::Error);
    assert!(!failed.server_presence.unwrap().current);
    assert_eq!(reconcile(&f).await.unwrap(), 0);
    assert_eq!(history(&f.engine).total, 0);
    assert_eq!(completion_events(&f), 0);
    assert_eq!(sync_server(&f, &server).await.state, "completed");
    assert_eq!(progress(&f).state, MusicSubscriptionState::Complete);
    assert_eq!(reconcile(&f).await.unwrap(), 1);
    assert_eq!(
        history(&f.engine).items[0].basis,
        MusicSubscriptionCompletionBasis::VerifiedLocal
    );
}

#[tokio::test]
async fn history_search_paging_and_query_validation_use_frozen_album_artist_and_release() {
    let f = Fixture::new(1, 1).await;
    save(&f, config());
    publish(&f).await;
    assert_eq!(reconcile(&f).await.unwrap(), 1);
    let original = history(&f.engine).items.remove(0);
    // Clone one genuinely verified frozen record to exercise the list contract;
    // no clone is used to authorize a completion or restoration.
    for index in 0..31 {
        let mut record = original.clone();
        record.id = format!("paging-record-{index:02}");
        record.subscription.target.album.title = format!("Frozen 夜曲 {index:02}");
        record.subscription.target.album.artist_name = "History Artist".into();
        record.subscription.target.release.title = "Deluxe Edition".into();
        record.completed_at = format!("2026-01-{:02}T12:00:00Z", index % 28 + 1);
        f.engine
            .db
            .put("music_subscription_history", &record.id, &record)
            .unwrap();
    }
    let query = |page, query: &str| {
        f.engine
            .music_subscription_history(&MusicSubscriptionHistoryRequest {
                page,
                query: query.into(),
            })
    };
    let first = query(1, "history artist").unwrap();
    let second = query(2, "history artist").unwrap();
    assert_eq!(first.total, 31);
    assert_eq!(first.pages, 2);
    assert_eq!(first.items.len(), 30);
    assert_eq!(second.items.len(), 1);
    assert!(!first
        .items
        .iter()
        .any(|record| record.id == second.items[0].id));
    assert!(first
        .items
        .windows(2)
        .all(|records| (&records[0].completed_at, &records[0].id)
            >= (&records[1].completed_at, &records[1].id)));
    assert_eq!(query(1, "夜曲 00").unwrap().total, 1);
    assert_eq!(query(1, "deluxe EDITION").unwrap().total, 31);
    assert_eq!(query(1, "private subscription query").unwrap().total, 0);
    assert_eq!(query(3, "history artist").unwrap().items.len(), 0);
    let empty = query(1, "no match").unwrap();
    assert_eq!((empty.total, empty.pages), (0, 1));
    for text in ["x".repeat(160), "夜".repeat(160), "🎵".repeat(160)] {
        assert_eq!(query(1, &text).unwrap().total, 0);
    }
    for (page, text) in [
        (0, "".into()),
        (1_000_001, "".into()),
        (1, "x".repeat(161)),
        (1, "夜".repeat(161)),
        (1, "🎵".repeat(161)),
        (1, "invalid\nquery".into()),
    ] {
        assert_eq!(
            query(page, &text).unwrap_err().code,
            "music_subscription_history_query"
        );
    }
    assert_eq!(
        collection_len(&f.engine.db, "music_subscription_history"),
        32
    );
}
