use chrono::{Duration, Utc};
use moviepilot_core::{models::*, recognize, vault::Vault, AppError, Engine, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration as Wait,
};
use tempfile::tempdir;
use wiremock::{
    matchers::{path, query_param},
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
            .ok_or_else(|| AppError::new("credentials", "Fixture credential missing"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn sub(id: u32, kind: &str, season: Option<u32>) -> Subscription {
    serde_json::from_value(json!({"id":"","media":{"id":id,"kind":kind,"title":format!("Title {id}"),"original_title":"","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8},"query":"Title","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null,"season":season})).unwrap()
}
async fn setup(root: &Path, server: &MockServer, vault: Arc<MemoryVault>) -> Arc<Engine> {
    let engine = Engine::with_vault(root, vault).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "fixture").unwrap();
    engine
}
fn request() -> SubscriptionCalendarRequest {
    SubscriptionCalendarRequest {
        start: "2026-10-01".into(),
        end: "2026-10-31".into(),
        subscription_id: None,
        media_kind: None,
        include_paused: true,
        page: 1,
    }
}
fn season(number: u32, episodes: &[(u32, Option<&str>)]) -> Value {
    json!({"id":100+number,"season_number":number,"name":"Season","episodes":episodes.iter().map(|(n,d)|json!({"id":1000+n,"season_number":number,"episode_number":n,"name":format!("Episode {n}"),"air_date":d,"runtime":45})).collect::<Vec<_>>()})
}
fn seed(engine: &Engine, subscription: &Subscription, episodes: Value, release: Option<&str>) {
    engine.db.put("subscription_calendar",&subscription.id,&json!({"subscription_id":subscription.id,"episodes":episodes,"release_date":release,"runtime_minutes":100,"refreshed_at":Utc::now().to_rfc3339(),"attempted_at":Utc::now().to_rfc3339(),"error_code":null,"language":"zh-Hans"})).unwrap();
}
fn ep(season: u32, episode: u32, date: Option<&str>) -> Value {
    json!({"season":season,"episode":episode,"title":format!("Episode {episode}"),"air_date":date,"runtime_minutes":45})
}
async fn finished(engine: &Engine, id: &str) -> Job {
    tokio::time::timeout(Wait::from_secs(10), async {
        loop {
            let job = engine.db.get::<Job>("jobs", id).unwrap().unwrap();
            if job.state != "running" {
                return job;
            }
            tokio::time::sleep(Wait::from_millis(10)).await
        }
    })
    .await
    .expect("Calendar job did not finish")
}
async fn wait_request(server: &MockServer, expected: &str) {
    tokio::time::timeout(Wait::from_secs(5), async {
        loop {
            if server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .any(|v| v.url.path() == expected)
            {
                return;
            }
            tokio::time::sleep(Wait::from_millis(10)).await
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn refreshes_movies_and_manual_tv_in_saved_language_without_changing_automation() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    let mut tv = sub(42, "tv", Some(1));
    tv.start_episode = 2;
    tv.end_episode = Some(3);
    tv.enabled = false;
    engine.save_subscription(tv).unwrap();
    engine.save_subscription(sub(7, "movie", None)).unwrap();
    let before = serde_json::to_value(engine.subscriptions().unwrap()).unwrap();
    Mock::given(path("/movie/7"))
        .and(query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id":7,"title":"A Film","release_date":"2026-10-05","runtime":100}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/tv/42/season/1"))
        .and(query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(season(
            1,
            &[
                (1, Some("2026-10-05")),
                (2, Some("2026-10-05")),
                (3, None),
                (4, Some("2026-10-06")),
            ],
        )))
        .expect(1)
        .mount(&server)
        .await;
    let job = engine.start_calendar_refresh(None).unwrap();
    assert_eq!(finished(&engine, &job.id).await.state, "completed");
    let page = engine.subscription_calendar(&request()).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.undated, 1);
    assert_eq!(page.days[0].releases, 2);
    assert_eq!(page.days[0].titles.len(), 2);
    let event = page.items.iter().find(|v| v.media.kind == "tv").unwrap();
    assert_eq!(event.episodes[0].episode, 2);
    assert_eq!(event.episodes[0].title, "Episode 2");
    assert_eq!(event.runtime_minutes, Some(45));
    assert!(!event.enabled);
    assert_eq!(
        serde_json::to_value(engine.subscriptions().unwrap()).unwrap(),
        before
    );
    assert!(engine.acquisitions().unwrap().is_empty());
    let mut active = request();
    active.include_paused = false;
    assert_eq!(
        engine.subscription_calendar(&active).await.unwrap().total,
        1
    );
    drop(engine);
    let reopened = Engine::with_vault(dir.path(), vault).unwrap();
    assert_eq!(
        reopened
            .subscription_calendar(&request())
            .await
            .unwrap()
            .total,
        2
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn all_seasons_include_specials_group_exact_same_day_episodes_and_keep_unknown_dates_unknown()
{
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::default()).await;
    engine.save_subscription(sub(42, "tv", None)).unwrap();
    Mock::given(path("/tv/42")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":42,"name":"Show","seasons":[{"id":100,"season_number":0,"episode_count":1},{"id":102,"season_number":2,"episode_count":3}]}))).mount(&server).await;
    for (number, episodes) in [
        (0, vec![(1, Some("2026-10-05"))]),
        (
            2,
            vec![(1, Some("2026-10-05")), (3, Some("2026-10-05")), (4, None)],
        ),
    ] {
        Mock::given(path(format!("/tv/42/season/{number}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(season(number, &episodes)))
            .mount(&server)
            .await;
    }
    let job = engine.start_calendar_refresh(None).unwrap();
    assert_eq!(finished(&engine, &job.id).await.state, "completed");
    let page = engine.subscription_calendar(&request()).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.days[0].releases, 3);
    assert_eq!(page.undated, 1);
    assert_eq!(page.items[0].season, Some(0));
    assert_eq!(
        page.items[1]
            .episodes
            .iter()
            .map(|v| v.episode)
            .collect::<Vec<_>>(),
        [1, 3]
    );
    assert_eq!(page.items[1].runtime_minutes, Some(90));
}

#[tokio::test]
async fn metadata_refresh_shares_rich_calendar_and_legacy_catalogs_remain_readable() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::default()).await;
    let mut tv = sub(42, "tv", Some(1));
    tv.episode_policy = EpisodePolicy::Metadata;
    engine.save_subscription(tv).unwrap();
    engine.db.put("subscription_metadata","tv:42:1",&json!({"subscription_id":"tv:42:1","episodes":[{"episode":1,"air_date":"2026-10-05"}],"refreshed_at":Utc::now().to_rfc3339(),"attempted_at":Utc::now().to_rfc3339(),"error_code":null})).unwrap();
    let fallback = engine.subscription_calendar(&request()).await.unwrap();
    assert_eq!(fallback.total, 1);
    assert!(fallback.refresh_needed);
    assert!(fallback.items[0].episodes[0].title.is_empty());
    Mock::given(path("/tv/42/season/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(season(
            1,
            &[(1, Some("2026-10-05")), (3, Some("2026-10-05"))],
        )))
        .expect(1)
        .mount(&server)
        .await;
    let job = engine.start_calendar_refresh(Some("tv:42:1")).unwrap();
    assert_eq!(finished(&engine, &job.id).await.state, "completed");
    let page = engine.subscription_calendar(&request()).await.unwrap();
    assert_eq!(page.items[0].episodes.len(), 2);
    assert_eq!(page.items[0].episodes[0].title, "Episode 1");
    assert!(!page.refresh_needed);
    assert_eq!(
        engine.subscription_progress().await.unwrap()[0].total,
        Some(2)
    );
    engine.delete_subscription("tv:42:1").unwrap();
    assert!(engine
        .db
        .get::<Value>("subscription_calendar", "tv:42:1")
        .unwrap()
        .is_none());
    assert!(engine
        .db
        .get::<Value>("subscription_metadata", "tv:42:1")
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn dates_filters_leap_boundaries_and_paging_are_validated_without_network() {
    let dir = tempdir().unwrap();
    let engine = Engine::with_vault(dir.path(), Arc::new(MemoryVault::default())).unwrap();
    for (start, end) in [
        ("2026-02-29", "2026-03-01"),
        ("2026-2-01", "2026-03-01"),
        ("1869-12-31", "1870-01-01"),
        ("2201-01-01", "2201-01-02"),
        ("2026-10-02", "2026-10-01"),
        ("2026-01-01", "2026-04-04"),
    ] {
        let mut r = request();
        r.start = start.into();
        r.end = end.into();
        assert_eq!(
            engine.subscription_calendar(&r).await.unwrap_err().code,
            "calendar_date"
        );
    }
    let mut r = request();
    r.page = 0;
    assert!(engine.subscription_calendar(&r).await.is_err());
    r.page = 1;
    r.media_kind = Some("episode".into());
    assert!(engine.subscription_calendar(&r).await.is_err());
    r.media_kind = None;
    r.start = "2024-02-29".into();
    r.end = "2024-03-01".into();
    assert_eq!(engine.subscription_calendar(&r).await.unwrap().total, 0);
    let mut tv = sub(42, "tv", Some(1));
    tv.episode_policy = EpisodePolicy::Manual;
    engine.save_subscription(tv).unwrap();
    let tv = engine.subscriptions().unwrap().remove(0);
    let episodes = (1..=60)
        .map(|n| {
            ep(
                1,
                n,
                Some(
                    &(chrono::NaiveDate::from_ymd_opt(2026, 9, 1).unwrap()
                        + Duration::days(n as i64 - 1))
                    .to_string(),
                ),
            )
        })
        .collect::<Vec<_>>();
    seed(&engine, &tv, json!(episodes), None);
    r.start = "2026-09-01".into();
    r.end = "2026-10-31".into();
    let first = engine.subscription_calendar(&r).await.unwrap();
    assert_eq!(first.total, 60);
    assert_eq!(first.items.len(), 50);
    assert_eq!(first.days.len(), 60);
    assert_eq!(first.pages, 2);
    r.page = 999;
    let last = engine.subscription_calendar(&r).await.unwrap();
    assert_eq!(last.items.len(), 10);
    assert_eq!(last.page, 2);
    assert_eq!(last.days.len(), 60);
    r.subscription_id = Some("other".into());
    assert_eq!(engine.subscription_calendar(&r).await.unwrap().total, 0);
}

#[tokio::test]
async fn failed_refresh_keeps_successful_dates_and_other_titles_continue() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::default()).await;
    engine.save_subscription(sub(42, "tv", Some(1))).unwrap();
    engine.save_subscription(sub(7, "movie", None)).unwrap();
    let tv = engine
        .subscriptions()
        .unwrap()
        .into_iter()
        .find(|v| v.media.kind == "tv")
        .unwrap();
    seed(&engine, &tv, json!([ep(1, 1, Some("2026-10-05"))]), None);
    Mock::given(path("/tv/42/season/1"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(path("/movie/7"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id":7,"title":"Film","release_date":"2026-10-06"})),
        )
        .mount(&server)
        .await;
    let job = engine.start_calendar_refresh(None).unwrap();
    assert_eq!(finished(&engine, &job.id).await.state, "failed");
    let page = engine.subscription_calendar(&request()).await.unwrap();
    assert_eq!(page.total, 2);
    assert!(
        page.items
            .iter()
            .find(|v| v.media.kind == "tv")
            .unwrap()
            .stale
    );
    assert!(page.issues.iter().any(|v| v.code == "authentication"));
    assert!(!page.refresh_needed);
}

#[tokio::test]
async fn availability_checks_actual_files_and_quality_separately_from_submissions() {
    let dir = tempdir().unwrap();
    let engine = Engine::with_vault(dir.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut tv = sub(42, "tv", Some(1));
    tv.quality.allow_upgrades = true;
    tv.quality.upgrade_until = 2160;
    engine.save_subscription(tv).unwrap();
    let tv = engine.subscriptions().unwrap().remove(0);
    seed(
        &engine,
        &tv,
        json!([ep(1, 1, Some("2026-10-05")), ep(1, 2, Some("2026-10-05"))]),
        None,
    );
    let acquisition = SubscriptionAcquisition {
        episode_group: None,
        id: "submitted".into(),
        subscription_id: tv.id.clone(),
        media_id: 42,
        media_kind: "tv".into(),
        release_id: "release".into(),
        release_title: "Title.S01E01.2160p".into(),
        scope: AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![1],
        },
        recognition: recognize::recognize("Title.S01E01.2160p"),
        state: AcquisitionState::Submitted,
        error_code: None,
        created_at: Utc::now().to_rfc3339(),
        download_task_id: None,
    };
    engine
        .db
        .put("subscription_acquisitions", &acquisition.id, &acquisition)
        .unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = dir.path().to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    let video = dir.path().join("Title.S01E02.1080p.mkv");
    std::fs::write(&video, b"video").unwrap();
    let item = LibraryItem {
        location: None,
        classification: None,
        id: "video".into(),
        media: tv.media.clone(),
        path: video.to_string_lossy().into_owned(),
        added_at: Utc::now().to_rfc3339(),
        recognition: Some(recognize::recognize("Title.S01E02.1080p")),
        availability: LibraryAvailability::Present,
        checked_at: None,
    };
    engine.db.put("library", &item.id, &item).unwrap();
    let event = engine
        .subscription_calendar(&request())
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(event.acquired, 2);
    assert_eq!(event.available, 1);
    assert_eq!(event.upgrades, 1);
    assert_eq!(event.availability, CalendarAvailability::Partial);
    std::fs::remove_file(video).unwrap();
    let event = engine
        .subscription_calendar(&request())
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(event.available, 0);
    assert_eq!(event.acquired, 1);
    assert_eq!(event.availability, CalendarAvailability::Missing);
    let mut settings = engine.settings().unwrap();
    settings.media_server_sync_enabled = true;
    settings.media_server_url = "http://127.0.0.1:9".into();
    engine.save_settings(settings).unwrap();
    let page = engine.subscription_calendar(&request()).await.unwrap();
    assert_eq!(page.items[0].availability, CalendarAvailability::Unknown);
    assert!(!page.issues.is_empty());
}

#[tokio::test]
async fn cancellation_interrupts_read_and_keeps_prior_snapshots_and_automation_gate() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::default()).await;
    engine.save_subscription(sub(42, "tv", Some(1))).unwrap();
    let tv = engine.subscriptions().unwrap().remove(0);
    seed(&engine, &tv, json!([ep(1, 1, Some("2026-10-05"))]), None);
    let before = engine
        .db
        .get::<Value>("subscription_calendar", &tv.id)
        .unwrap();
    Mock::given(path("/tv/42/season/1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(season(1, &[(2, Some("2026-10-06"))]))
                .set_delay(Wait::from_secs(2)),
        )
        .mount(&server)
        .await;
    let job = engine.start_calendar_refresh(None).unwrap();
    wait_request(&server, "/tv/42/season/1").await;
    assert_eq!(
        engine.start_calendar_refresh(None).unwrap_err().code,
        "busy"
    );
    engine.cancel_job(&job.id).unwrap();
    assert_eq!(finished(&engine, &job.id).await.state, "cancelled");
    assert_eq!(
        engine
            .db
            .get::<Value>("subscription_calendar", &tv.id)
            .unwrap(),
        before
    );
    assert!(engine.acquisitions().unwrap().is_empty());
}

#[tokio::test]
async fn late_refresh_cannot_overwrite_edits_or_recreated_subscriptions() {
    for recreate in [false, true] {
        let dir = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = setup(dir.path(), &server, Arc::default()).await;
        engine.save_subscription(sub(42, "tv", Some(1))).unwrap();
        Mock::given(path("/tv/42/season/1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(season(1, &[(1, Some("2026-10-05"))]))
                    .set_delay(Wait::from_millis(300)),
            )
            .mount(&server)
            .await;
        let job = engine.start_calendar_refresh(None).unwrap();
        wait_request(&server, "/tv/42/season/1").await;
        if recreate {
            engine.delete_subscription("tv:42:1").unwrap();
            engine.save_subscription(sub(42, "tv", Some(1))).unwrap();
        } else {
            let mut tv = engine.subscriptions().unwrap().remove(0);
            tv.start_episode = 2;
            engine.save_subscription(tv).unwrap();
        }
        assert_eq!(finished(&engine, &job.id).await.state, "failed");
        assert!(engine
            .db
            .get::<Value>("subscription_calendar", "tv:42:1")
            .unwrap()
            .is_none());
    }
}

#[tokio::test]
async fn invalid_cached_dates_are_isolated_and_missing_stale_and_undated_titles_are_explicit() {
    let dir = tempdir().unwrap();
    let engine = Engine::with_vault(dir.path(), Arc::new(MemoryVault::default())).unwrap();
    for id in 1..=4 {
        engine.save_subscription(sub(id, "movie", None)).unwrap();
    }
    let titles = engine.subscriptions().unwrap();
    for tv in &titles {
        match tv.media.id {
            1 => seed(&engine, tv, json!([]), Some("2026-02-30")),
            2 => seed(&engine, tv, json!([]), None),
            3 => {
                seed(&engine, tv, json!([]), Some("2026-10-05"));
                let mut snapshot = engine
                    .db
                    .get::<Value>("subscription_calendar", &tv.id)
                    .unwrap()
                    .unwrap();
                snapshot["refreshed_at"] = json!((Utc::now() - Duration::hours(25)).to_rfc3339());
                engine
                    .db
                    .put("subscription_calendar", &tv.id, &snapshot)
                    .unwrap();
            }
            _ => (),
        }
    }
    let page = engine.subscription_calendar(&request()).await.unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.undated, 1);
    assert!(page.refresh_needed);
    for code in ["calendar_date", "calendar_stale", "calendar_missing"] {
        assert!(page.issues.iter().any(|v| v.code == code));
    }
    assert!(page.items[0].stale);
}

#[tokio::test]
async fn restart_marks_running_calendar_job_interrupted_and_retains_cached_dates() {
    let dir = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(dir.path(), vault.clone()).unwrap();
    engine.save_subscription(sub(7, "movie", None)).unwrap();
    let tv = engine.subscriptions().unwrap().remove(0);
    seed(&engine, &tv, json!([]), Some("2026-10-05"));
    engine.db.put("jobs","interrupted",&json!({"id":"interrupted","kind":"subscription_calendar","title":"Calendar","state":"running","detail":"","created_at":Utc::now().to_rfc3339(),"finished_at":null,"localized_detail":null})).unwrap();
    drop(engine);
    let reopened = Engine::with_vault(dir.path(), vault).unwrap();
    assert_eq!(
        reopened
            .db
            .get::<Job>("jobs", "interrupted")
            .unwrap()
            .unwrap()
            .state,
        "interrupted"
    );
    assert_eq!(
        reopened
            .subscription_calendar(&request())
            .await
            .unwrap()
            .total,
        1
    );
}
