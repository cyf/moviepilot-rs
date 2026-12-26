use chrono::{Duration, Utc};
use moviepilot_core::{automation, models::*, recognize, vault::Vault, Engine, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration as StdDuration,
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
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .unwrap_or("fixture-secret".into()))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn subscription() -> Subscription {
    serde_json::from_value(json!({"id":"tv:42:1","media":{"id":42,"kind":"tv","title":"A Show","original_title":"A Show","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8},"query":"A Show","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null,"season":1,"end_episode":3,"quality":{"allow_upgrades":true,"full_season_upgrades":true,"upgrade_until":2160}})).unwrap()
}
fn release(title: &str, link: &str, digit: char) -> Value {
    json!({"guid":format!("private-provider-{digit}"),"title":title,"downloadUrl":link,"indexer":"Fixture","size":1024,"seeders":10,"protocol":"torrent"})
}
fn magnet(digit: char) -> String {
    format!("magnet:?xt=urn:btih:{}", digit.to_string().repeat(40))
}
fn torrent(files: &[(&str, u64)]) -> Vec<u8> {
    let entries: String = files
        .iter()
        .map(|(name, length)| format!("d6:lengthi{length}e4:pathl{}:{name}ee", name.len()))
        .collect();
    let pieces = "12345678901234567890".repeat(
        files
            .iter()
            .map(|(_, length)| length)
            .sum::<u64>()
            .div_ceil(16) as usize,
    );
    format!(
        "d4:infod5:filesl{entries}e4:name10:A.Show.S0112:piece lengthi16e6:pieces{}:{pieces}ee",
        pieces.len()
    )
    .into_bytes()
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
        settings.tmdb_url = server.uri();
        settings.prowlarr_url = server.uri();
        settings.qbittorrent_url = server.uri();
        settings.qbittorrent_username = "fixture".into();
        settings.library_path = root.path().to_string_lossy().into();
        engine.save_settings(settings).unwrap();
        engine.save_subscription(subscription()).unwrap();
        Mock::given(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&server)
            .await;
        Mock::given(path("/api/v2/torrents/info"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;
        Self {
            root,
            server,
            engine,
            vault,
        }
    }
    async fn search(&self, releases: Vec<Value>, submissions: u64) {
        Mock::given(path("/api/v1/search"))
            .respond_with(ResponseTemplate::new(200).set_body_json(releases))
            .mount(&self.server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .expect(submissions)
            .mount(&self.server)
            .await;
    }
    async fn catalog(&self, numbers: &[u32], future: bool) {
        let episodes: Vec<_> = numbers.iter().enumerate().map(|(index, number)| json!({"id":100+number,"season_number":1,"episode_number":number,"name":"Episode","air_date":(Utc::now().date_naive()+Duration::days(if future && index+1==numbers.len(){1}else{-1})).to_string()})).collect();
        Mock::given(path("/tv/42/season/1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"id":99,"season_number":1,"episodes":episodes})),
            )
            .mount(&self.server)
            .await;
    }
    async fn wait_for_read(&self) {
        for _ in 0..200 {
            if self
                .server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .any(|request| request.url.path() == "/pack")
            {
                return;
            }
            tokio::time::sleep(StdDuration::from_millis(10)).await;
        }
        panic!("Torrent read did not start");
    }
    fn acquisitions(&self) -> Vec<SubscriptionAcquisition> {
        self.engine.acquisitions().unwrap()
    }
    fn put_acquisition(&self, title: &str, scope: AcquisitionScope, state: AcquisitionState) {
        let record = SubscriptionAcquisition {
            episode_group: None,
            id: title.into(),
            subscription_id: "tv:42:1".into(),
            media_id: 42,
            media_kind: "tv".into(),
            release_id: title.into(),
            release_title: title.into(),
            scope,
            recognition: recognize::recognize(title),
            state,
            error_code: None,
            created_at: Utc::now().to_rfc3339(),
            download_task_id: None,
        };
        self.engine
            .db
            .put("subscription_acquisitions", &record.id, &record)
            .unwrap();
    }
}

#[test]
fn full_season_policy_requires_explicit_tv_scope_and_remains_off_for_legacy_settings() {
    let sub = subscription();
    let mut invalid = sub.clone();
    invalid.quality.allow_upgrades = false;
    assert_eq!(
        automation::validate_subscription(&invalid)
            .unwrap_err()
            .code,
        "subscription_full_season_policy"
    );
    invalid = sub.clone();
    invalid.season = None;
    assert!(automation::validate_subscription(&invalid).is_err());
    invalid = sub.clone();
    invalid.end_episode = None;
    assert!(automation::validate_subscription(&invalid).is_err());
    invalid = sub.clone();
    invalid.media.kind = "movie".into();
    assert!(automation::validate_subscription(&invalid).is_err());
    let mut tracked = sub.clone();
    tracked.episode_policy = EpisodePolicy::Metadata;
    tracked.end_episode = None;
    tracked.season = Some(0);
    automation::validate_subscription(&tracked).unwrap();
    let mut legacy = serde_json::to_value(&sub).unwrap();
    legacy["quality"]
        .as_object_mut()
        .unwrap()
        .remove("full_season_upgrades");
    assert!(
        !serde_json::from_value::<Subscription>(legacy)
            .unwrap()
            .quality
            .full_season_upgrades
    );
}

#[tokio::test]
async fn explicit_complete_ranges_skip_partial_wrong_season_and_ambiguous_releases() {
    let fixture = Fixture::new().await;
    let mut complete = release("A.Show.S01.1080p.WEB-DL", &magnet('5'), '5');
    complete["description"] = json!("第一季 第1至3集 不包含第二季");
    fixture
        .search(
            vec![
                release("A.Show.S01E01.2160p.WEB-DL", &magnet('1'), '1'),
                release("A.Show.S01E01-E02.2160p.WEB-DL", &magnet('2'), '2'),
                release(
                    "A Show 第 二 季 第 1 至 3 集 2160p WEB-DL",
                    &magnet('3'),
                    '3',
                ),
                release("A.Show.S01.S02.2160p.WEB-DL", &magnet('4'), '4'),
                release(
                    "A Show S01E01-E03 S02E01-E03 2160p WEB-DL",
                    &magnet('6'),
                    '6',
                ),
                release(
                    "A Show 第 一 季 第 1 至 3 集 Season 2 2160p WEB-DL",
                    &magnet('7'),
                    '7',
                ),
                complete,
            ],
            1,
        )
        .await;
    fixture.engine.run_subscriptions(true).await.unwrap();
    let acquisitions = fixture.acquisitions();
    assert_eq!(acquisitions.len(), 1);
    assert_eq!(
        acquisitions[0].scope,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![1, 2, 3]
        }
    );
    assert_eq!(acquisitions[0].recognition.resolution, 1080);
    let requests = fixture.server.received_requests().await.unwrap();
    assert!(requests
        .iter()
        .filter(|request| request.url.path() == "/api/v2/torrents/add")
        .all(
            |request| String::from_utf8_lossy(&request.body).contains(&'5'.to_string().repeat(40))
        ));
}

#[tokio::test]
async fn incomplete_and_unverifiable_packs_do_not_hide_a_complete_lower_ranked_candidate() {
    let fixture = Fixture::new().await;
    let bytes = torrent(&[
        ("A.Show.S01E01.mkv", 1),
        ("A.Show.S01E03.srt", 1),
        ("sample.S01E02.mkv", 1),
        ("A.Show.S01E03.mkv", 0),
    ]);
    Mock::given(path("/pack"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes))
        .expect(1)
        .mount(&fixture.server)
        .await;
    fixture
        .search(
            vec![
                release(
                    "A.Show.S01.2160p.REMUX",
                    &format!("{}/pack?passkey=private", fixture.server.uri()),
                    '1',
                ),
                release("A.Show.S01.2160p.WEB-DL", &magnet('2'), '2'),
                release("A.Show.S001EP01-EP03.1080p.WEB-DL", &magnet('3'), '3'),
            ],
            1,
        )
        .await;
    fixture.engine.run_subscriptions(true).await.unwrap();
    let acquisitions = fixture.acquisitions();
    assert_eq!(acquisitions.len(), 3);
    assert_eq!(
        acquisitions
            .iter()
            .filter(|record| record.state == AcquisitionState::Submitted)
            .count(),
        1
    );
    for code in [
        "subscription_pack_incomplete",
        "subscription_pack_unverified",
    ] {
        assert!(acquisitions
            .iter()
            .any(|record| record.error_code.as_deref() == Some(code)));
    }
    assert!(
        !serde_json::to_string(&fixture.engine.download_history().unwrap())
            .unwrap()
            .contains("passkey")
    );
    assert!(
        !serde_json::to_string(&fixture.engine.db.list::<Job>("jobs").unwrap())
            .unwrap()
            .contains("private")
    );
    let claimed: Vec<Value> = fixture.engine.db.list("download_tasks").unwrap();
    assert_eq!(
        claimed
            .iter()
            .filter(|task| task["state"] == "failed")
            .count(),
        2
    );
}

#[tokio::test]
async fn inspected_packs_keep_exact_non_contiguous_metadata_coverage_and_reuse_acquisitions_after_restart(
) {
    let fixture = Fixture::new().await;
    let mut sub = subscription();
    sub.episode_policy = EpisodePolicy::Metadata;
    sub.end_episode = None;
    fixture.engine.save_subscription(sub).unwrap();
    fixture.catalog(&[1, 3, 5], false).await;
    let bytes = torrent(&[
        ("A.Show.S01E01.mkv", 1),
        ("Episode 3.mkv", 1),
        ("05.mkv", 1),
        ("bonus interview.mkv", 1),
    ]);
    let listed: Vec<_> = moviepilot_core::torrent::files(&bytes)
        .unwrap()
        .into_iter()
        .enumerate()
        .map(|(index, file)| {
            json!({
                "index":index,"name":file.path,"size":file.length,"priority":u32::from(index != 3),"progress":0
            })
        })
        .collect();
    Mock::given(path("/api/v2/app/webapiVersion"))
        .respond_with(ResponseTemplate::new(200).set_body_string("2.8.3"))
        .mount(&fixture.server)
        .await;
    Mock::given(path("/api/v2/torrents/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(listed))
        .mount(&fixture.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/filePrio"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&fixture.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/start"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&fixture.server)
        .await;
    Mock::given(path("/pack"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
        .expect(1)
        .mount(&fixture.server)
        .await;
    fixture
        .search(
            vec![release(
                "A.Show.S01.2160p.WEB-DL",
                &format!("{}/pack", fixture.server.uri()),
                '1',
            )],
            1,
        )
        .await;
    fixture.engine.run_subscriptions(true).await.unwrap();
    let acquisitions = fixture.acquisitions();
    assert_eq!(acquisitions.len(), 1);
    assert_eq!(
        acquisitions[0].state,
        AcquisitionState::Submitted,
        "{acquisitions:?}"
    );
    assert_eq!(
        acquisitions[0].scope,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![1, 3, 5]
        }
    );
    let requests = fixture.server.received_requests().await.unwrap();
    let submitted = requests
        .iter()
        .find(|request| request.url.path() == "/api/v2/torrents/add")
        .unwrap();
    assert!(submitted
        .body
        .windows(bytes.len())
        .any(|window| window == bytes));
    assert!(String::from_utf8_lossy(&submitted.body).contains("filename="));
    assert!(String::from_utf8_lossy(&submitted.body).contains("name=\"paused\""));
    let disabled = requests
        .iter()
        .position(|request| {
            let body = String::from_utf8_lossy(&request.body);
            request.url.path() == "/api/v2/torrents/filePrio"
                && body.contains("id=3")
                && body.contains("priority=0")
        })
        .unwrap();
    let started = requests
        .iter()
        .position(|request| request.url.path() == "/api/v2/torrents/start")
        .unwrap();
    assert!(disabled < started);
    let restarted = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    restarted.run_subscriptions(true).await.unwrap();
    assert_eq!(restarted.acquisitions().unwrap().len(), 1);
}

#[tokio::test]
async fn future_episodes_and_partial_metadata_ranges_wait_without_fetching_torrents() {
    for future in [true, false] {
        let fixture = Fixture::new().await;
        let mut sub = subscription();
        sub.episode_policy = EpisodePolicy::Metadata;
        sub.end_episode = None;
        fixture.engine.save_subscription(sub).unwrap();
        fixture.catalog(&[1, 3, 5], future).await;
        fixture
            .search(
                vec![release(
                    if future {
                        "A.Show.S01E01E03E05.2160p.WEB-DL"
                    } else {
                        "A.Show.S01E01-E03.2160p.WEB-DL"
                    },
                    &magnet('1'),
                    '1',
                )],
                0,
            )
            .await;
        fixture.engine.run_subscriptions(true).await.unwrap();
        assert!(fixture.acquisitions().is_empty());
    }
}

#[tokio::test]
async fn pack_upgrades_preserve_better_episodes_cutoffs_and_uncertain_acquisitions() {
    let fixture = Fixture::new().await;
    fixture.put_acquisition(
        "A.Show.S01E01.2160p.REMUX",
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![1],
        },
        AcquisitionState::Submitted,
    );
    let sub = fixture.engine.subscriptions().unwrap().remove(0);
    let scope = AcquisitionScope::Episodes {
        season: 1,
        episodes: vec![1, 2, 3],
    };
    assert!(!automation::eligible(
        &sub,
        &recognize::recognize("A.Show.S01E01-E03.1080p.WEB-DL"),
        &scope,
        &fixture.acquisitions()
    ));
    assert!(automation::eligible(
        &sub,
        &recognize::recognize("A.Show.S01E01-E03.2160p.REMUX"),
        &scope,
        &fixture.acquisitions()
    ));
    fixture.put_acquisition(
        "A.Show.S01E03.720p.WEB-DL",
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![3],
        },
        AcquisitionState::Uncertain,
    );
    assert!(!automation::eligible(
        &sub,
        &recognize::recognize("A.Show.S01E01-E03.2160p.REMUX"),
        &scope,
        &fixture.acquisitions()
    ));
    fixture
        .search(
            vec![release("A.Show.S01E01-E03.1080p.WEB-DL", &magnet('1'), '1')],
            0,
        )
        .await;
    fixture.engine.run_subscriptions(true).await.unwrap();
    assert_eq!(fixture.acquisitions().len(), 2);
}

#[tokio::test]
async fn cancelled_pack_reads_leave_failed_intent_and_no_external_submission() {
    let fixture = Fixture::new().await;
    Mock::given(path("/pack"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(StdDuration::from_secs(3))
                .set_body_bytes(torrent(&[("A.Show.S01E01-E03.mkv", 3)])),
        )
        .mount(&fixture.server)
        .await;
    fixture
        .search(
            vec![release(
                "A.Show.S01.2160p.WEB-DL",
                &format!("{}/pack", fixture.server.uri()),
                '1',
            )],
            0,
        )
        .await;
    let engine = fixture.engine.clone();
    let run = tokio::spawn(async move { engine.run_subscriptions(true).await });
    fixture.wait_for_read().await;
    let job = fixture
        .engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .into_iter()
        .find(|job| job.kind == "subscription" && job.state == "running")
        .unwrap();
    fixture.engine.cancel_job(&job.id).unwrap();
    tokio::time::timeout(StdDuration::from_secs(1), run)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let acquisitions = fixture.acquisitions();
    assert_eq!(acquisitions.len(), 1);
    assert_eq!(acquisitions[0].state, AcquisitionState::Failed);
    assert_eq!(acquisitions[0].error_code.as_deref(), Some("cancelled"));
    assert_eq!(
        fixture.engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Failed
    );
    let restarted = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    assert_eq!(
        restarted.acquisitions().unwrap()[0].state,
        AcquisitionState::Failed
    );
}

#[tokio::test]
async fn edits_deletion_and_downloader_changes_during_inspection_are_rechecked_before_submission() {
    for change in ["pause", "recreate", "downloader"] {
        let fixture = Fixture::new().await;
        Mock::given(path("/pack"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(StdDuration::from_millis(200))
                    .set_body_bytes(torrent(&[("A.Show.S01E01-E03.mkv", 3)])),
            )
            .mount(&fixture.server)
            .await;
        fixture
            .search(
                vec![release(
                    "A.Show.S01.2160p.WEB-DL",
                    &format!("{}/pack", fixture.server.uri()),
                    '1',
                )],
                0,
            )
            .await;
        let engine = fixture.engine.clone();
        let run = tokio::spawn(async move { engine.run_subscriptions(true).await });
        fixture.wait_for_read().await;
        match change {
            "pause" => {
                let mut sub = subscription();
                sub.enabled = false;
                fixture.engine.save_subscription(sub).unwrap();
            }
            "recreate" => {
                fixture.engine.delete_subscription("tv:42:1").unwrap();
                fixture.engine.save_subscription(subscription()).unwrap();
            }
            _ => {
                let mut settings = fixture.engine.settings().unwrap();
                settings.qbittorrent_url = format!("{}/changed", fixture.server.uri());
                fixture.engine.save_settings(settings).unwrap();
            }
        }
        run.await.unwrap().unwrap();
        assert_eq!(fixture.acquisitions()[0].state, AcquisitionState::Failed);
        assert_eq!(
            fixture.acquisitions()[0].error_code.as_deref(),
            Some(if change == "downloader" {
                "download_connection_changed"
            } else {
                "subscription_changed"
            })
        );
    }
}

#[tokio::test]
async fn rss_uses_the_same_complete_range_policy_and_keeps_regular_episode_mode_available() {
    let fixture = Fixture::new().await;
    let mut sub = subscription();
    sub.source = SubscriptionSource::Rss;
    fixture.engine.save_subscription(sub).unwrap();
    fixture
        .engine
        .save_rss_feed(
            RssFeed {
                revision: String::new(),
                id: String::new(),
                name: "Fixture".into(),
                enabled: true,
                interval_minutes: 15,
                last_run: None,
                last_error: None,
                auth_saved: false,
            },
            Some(&format!("{}/rss", fixture.server.uri())),
        )
        .unwrap();
    let xml=format!("<rss version=\"2.0\"><channel><item><title>A.Show.S01E01.2160p.WEB-DL</title><enclosure url=\"{}\"/></item><item><title>A.Show.S01E01-E03.1080p.WEB-DL</title><enclosure url=\"{}\"/></item></channel></rss>",magnet('1').replace('&',"&amp;"),magnet('2').replace('&',"&amp;"));
    Mock::given(path("/rss"))
        .respond_with(ResponseTemplate::new(200).set_body_string(xml))
        .mount(&fixture.server)
        .await;
    fixture.search(vec![], 2).await;
    fixture.engine.run_rss(true).await.unwrap();
    assert_eq!(fixture.acquisitions().len(), 1);
    assert_eq!(fixture.acquisitions()[0].recognition.resolution, 1080);
    let mut sub = fixture.engine.subscriptions().unwrap().remove(0);
    sub.quality.full_season_upgrades = false;
    fixture.engine.save_subscription(sub).unwrap();
    fixture.engine.run_rss(true).await.unwrap();
    assert_eq!(fixture.acquisitions().len(), 2);
    assert!(fixture
        .acquisitions()
        .iter()
        .any(|record| record.recognition.resolution == 2160));
}

#[tokio::test]
async fn torrent_read_redirects_do_not_forward_provider_headers_and_retry_only_reads() {
    let fixture = Fixture::new().await;
    let target = MockServer::start().await;
    Mock::given(path("/pack"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", format!("{}/files", target.uri())),
        )
        .mount(&fixture.server)
        .await;
    Mock::given(path("/files"))
        .respond_with(
            ResponseTemplate::new(200).set_body_bytes(torrent(&[("A.Show.S01E01-E03.mkv", 3)])),
        )
        .expect(1)
        .mount(&target)
        .await;
    fixture
        .search(
            vec![release(
                "A.Show.S01.2160p.WEB-DL",
                &format!("{}/pack", fixture.server.uri()),
                '1',
            )],
            1,
        )
        .await;
    fixture.engine.run_subscriptions(true).await.unwrap();
    assert_eq!(
        fixture.acquisitions()[0].state,
        AcquisitionState::Submitted,
        "{:?}",
        fixture.acquisitions()
    );
    let requests = target.received_requests().await.unwrap();
    assert!(!requests[0].headers.contains_key("Authorization"));
    assert!(!requests[0].headers.contains_key("X-Api-Key"));
}

#[tokio::test]
async fn invalid_identity_and_oversized_torrents_cannot_reach_the_downloader() {
    for case in ["identity", "size", "retry"] {
        let fixture = Fixture::new().await;
        let response = match case {
            "size" => ResponseTemplate::new(200).set_body_bytes(vec![
                0;
                moviepilot_core::torrent::MAX_TORRENT_BYTES
                    + 1
            ]),
            "retry" => ResponseTemplate::new(503),
            _ => {
                ResponseTemplate::new(200).set_body_bytes(torrent(&[("A.Show.S01E01-E03.mkv", 3)]))
            }
        };
        Mock::given(path("/pack"))
            .respond_with(response)
            .expect(if case == "retry" { 3 } else { 1 })
            .mount(&fixture.server)
            .await;
        let mut resource = release(
            "A.Show.S01.2160p.WEB-DL",
            &format!("{}/pack?apikey=private", fixture.server.uri()),
            '1',
        );
        if case == "identity" {
            resource["infoHash"] = json!("1".repeat(40));
        }
        fixture.search(vec![resource], 0).await;
        fixture.engine.run_subscriptions(true).await.unwrap();
        let acquisition = fixture.acquisitions().remove(0);
        assert_eq!(acquisition.state, AcquisitionState::Failed);
        assert_eq!(
            acquisition.error_code.as_deref(),
            Some(match case {
                "identity" => "torrent_identity",
                "size" => "torrent_format",
                _ => "service_unavailable",
            })
        );
        assert!(
            !serde_json::to_string(&fixture.engine.db.list::<Job>("jobs").unwrap())
                .unwrap()
                .contains("private")
        );
    }
}

#[tokio::test]
async fn season_pack_after_episode_one_downloads_only_the_selected_files() {
    let fixture = Fixture::new().await;
    let mut sub = subscription();
    sub.quality.allow_upgrades = false;
    sub.quality.full_season_upgrades = false;
    sub.start_episode = 2;
    fixture.engine.save_subscription(sub).unwrap();
    let bytes = torrent(&[
        ("A.Show.S01E01.mkv", 1),
        ("A.Show.S01E02.mkv", 1),
        ("A.Show.S01E03.mkv", 1),
        ("A.Show.S01E02.srt", 1),
    ]);
    let files = moviepilot_core::torrent::files(&bytes).unwrap();
    let listed: Vec<_> = files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let first = file.path.ends_with("S01E01.mkv");
            let incomplete = file.path.ends_with("S01E03.mkv");
            json!({
                "index":index,"name":file.path,"size":file.length,
                "priority":u32::from(!first),"progress":if incomplete { 0.99 } else { 1.0 }
            })
        })
        .collect();
    Mock::given(path("/pack"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
        .expect(1)
        .mount(&fixture.server)
        .await;
    Mock::given(path("/api/v2/app/webapiVersion"))
        .respond_with(ResponseTemplate::new(200).set_body_string("2.8.3"))
        .mount(&fixture.server)
        .await;
    Mock::given(path("/api/v2/torrents/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!(listed)))
        .mount(&fixture.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/filePrio"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&fixture.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/start"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&fixture.server)
        .await;
    fixture
        .search(
            vec![release(
                "A.Show.S01.2160p.WEB-DL",
                &format!("{}/pack", fixture.server.uri()),
                '1',
            )],
            1,
        )
        .await;
    fixture.engine.run_subscriptions(true).await.unwrap();
    let acquisitions = fixture.acquisitions();
    assert_eq!(acquisitions.len(), 1, "{acquisitions:?}");
    assert_eq!(acquisitions[0].state, AcquisitionState::Submitted);
    assert_eq!(
        acquisitions[0].scope,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![2, 3]
        }
    );
    let requests = fixture.server.received_requests().await.unwrap();
    let hash = moviepilot_core::torrent::info_hash(&bytes).unwrap();
    let mut task = fixture.engine.download_history().unwrap().tasks.remove(0);
    task.torrent_hash = Some(hash.clone());
    fixture
        .engine
        .db
        .put("download_tasks", &task.id, &task)
        .unwrap();
    let path = fixture.root.path().join("A.Show.S01E02.mkv");
    std::fs::write(&path, b"video").unwrap();
    fixture
        .engine
        .db
        .put(
            "library",
            "episode-2",
            &LibraryItem {
                id: "episode-2".into(),
                media: subscription().media,
                path: path.to_string_lossy().into(),
                added_at: Utc::now().to_rfc3339(),
                classification: None,
                location: None,
                recognition: None,
                availability: LibraryAvailability::Present,
                checked_at: None,
            },
        )
        .unwrap();
    let result = fixture
        .engine
        .execute(
            moviepilot_core::commands::CommandRequest::SubscriptionFiles {
                id: subscription().id,
            },
        )
        .await
        .unwrap();
    let result: moviepilot_core::subscriptions::files::SubscriptionFiles =
        serde_json::from_value(result).unwrap();
    let episode = result
        .episodes
        .iter()
        .find(|group| group.episode == 2)
        .unwrap();
    assert_eq!(episode.season, Some(1));
    assert_eq!(episode.files.download.len(), 1);
    assert_eq!(
        episode.files.download[0].hash.as_deref(),
        Some(hash.as_str())
    );
    assert_eq!(
        episode.files.download[0].downloader.as_deref(),
        Some("Qbittorrent")
    );
    assert_eq!(episode.files.library.len(), 1);
    assert!(result
        .episodes
        .iter()
        .filter(|group| group.episode != 2)
        .all(|group| { group.files.download.is_empty() && group.files.library.is_empty() }));

    let engine = &fixture.engine;
    let accounts = moviepilot_core::accounts::Accounts::new(&engine.db);
    use moviepilot_core::accounts::Access;
    let password = uuid::Uuid::new_v4().simple().to_string();
    let owner = accounts.initialize("fixture-owner", &password).unwrap();
    let remote = accounts
        .issue_token(
            owner.id,
            Access::Rest {
                operations: ["compatibility_api".into(), "subscription_files".into()].into(),
            },
            chrono::TimeDelta::hours(1),
        )
        .unwrap();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let mut config = engine.mcp_state().unwrap().config;
    config.port = address.port();
    config.enabled = true;
    config.tools = vec!["mpc_subscription_files".into()];
    assert!(engine.save_mcp_config(config).await.unwrap().running);

    let client = reqwest::Client::new();
    let base = format!("http://{address}/api/v1");
    let id = subscription().id;
    let typed: Value = client
        .post(&base)
        .bearer_auth(&remote.token)
        .json(&json!({"type": "subscription_files", "args": {"id": id}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(typed["data"], serde_json::to_value(&result).unwrap());
    let compatible: Value = client
        .get(format!("{base}/subscribe/files/{id}"))
        .bearer_auth(&remote.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        compatible["episodes"]["2"],
        serde_json::to_value(&episode.files).unwrap()
    );

    assert!(requests.iter().any(|request| {
        request.url.path() == "/api/v2/torrents/files"
            && request.url.query().unwrap_or("").contains(&hash)
    }));
    let added = requests
        .iter()
        .find(|request| request.url.path() == "/api/v2/torrents/add")
        .unwrap();
    let body = String::from_utf8_lossy(&added.body);
    assert!(body.contains("name=\"paused\""));
    assert!(!body.contains("name=\"stopped\""));
    let priorities: Vec<_> = requests
        .iter()
        .filter(|request| request.url.path() == "/api/v2/torrents/filePrio")
        .map(|request| {
            String::from_utf8_lossy(&request.body)
                .replace("%7C", "|")
                .replace("%7c", "|")
        })
        .collect();
    assert!(priorities
        .iter()
        .any(|body| body.contains("priority=0") && body.contains("id=0")));
    assert!(priorities
        .iter()
        .any(|body| body.contains("priority=1") && body.contains("id=1|2|3")));
    assert!(!requests
        .iter()
        .any(|request| request.url.path() == "/api/v2/torrents/resume"));
}

#[tokio::test]
async fn open_ended_pack_after_episode_one_uses_the_torrent_episode_list() {
    let fixture = Fixture::new().await;
    let mut sub = subscription();
    sub.quality.allow_upgrades = false;
    sub.quality.full_season_upgrades = false;
    sub.start_episode = 2;
    sub.end_episode = None;
    fixture.engine.save_subscription(sub).unwrap();
    let saved = fixture.engine.subscriptions().unwrap();
    assert_eq!(saved[0].start_episode, 2, "{saved:?}");
    assert_eq!(saved[0].end_episode, None, "{saved:?}");
    let bytes = torrent(&[
        ("A.Show.S01E01.mkv", 1),
        ("A.Show.S01E02.mkv", 1),
        ("A.Show.S01E03.mkv", 1),
    ]);
    Mock::given(path("/pack"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes))
        .expect(2)
        .mount(&fixture.server)
        .await;
    Mock::given(path("/api/v2/app/webapiVersion"))
        .respond_with(ResponseTemplate::new(200).set_body_string("2.8.3"))
        .mount(&fixture.server)
        .await;
    Mock::given(path("/api/v2/torrents/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"index":0,"name":"A.Show.S01/A.Show.S01E01.mkv","size":1,"priority":0},
            {"index":1,"name":"A.Show.S01/A.Show.S01E02.mkv","size":1,"priority":1},
            {"index":2,"name":"A.Show.S01/A.Show.S01E03.mkv","size":1,"priority":1}
        ])))
        .mount(&fixture.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/filePrio"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&fixture.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/start"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&fixture.server)
        .await;
    fixture
        .search(
            vec![release(
                "A.Show.S01.2160p.WEB-DL",
                &format!("{}/pack", fixture.server.uri()),
                '1',
            )],
            1,
        )
        .await;
    fixture.engine.run_subscriptions(true).await.unwrap();
    let acquisitions = fixture.acquisitions();
    assert_eq!(acquisitions.len(), 1, "{acquisitions:?}");
    assert_eq!(acquisitions[0].state, AcquisitionState::Submitted);
    assert_eq!(
        acquisitions[0].scope,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![2, 3]
        }
    );
}

#[tokio::test]
async fn magnet_season_pack_selects_files_after_the_downloader_lists_them() {
    magnet_season_pack(true).await;
}

#[tokio::test]
async fn magnet_season_pack_stays_paused_if_the_downloader_ignores_selection() {
    magnet_season_pack(false).await;
}

async fn magnet_season_pack(selection_applied: bool) {
    let fixture = Fixture::new().await;
    let mut sub = subscription();
    sub.quality.allow_upgrades = false;
    sub.quality.full_season_upgrades = false;
    sub.start_episode = 2;
    fixture.engine.save_subscription(sub).unwrap();
    let hash = "2".repeat(40);
    Mock::given(path("/api/v2/app/webapiVersion"))
        .respond_with(ResponseTemplate::new(200).set_body_string("2.8.3"))
        .mount(&fixture.server)
        .await;
    Mock::given(path("/api/v2/torrents/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"index":0,"name":"A.Show.S01E01.mkv","size":1,"priority":u32::from(!selection_applied)},
            {"index":1,"name":"A.Show.S01E02.mkv","size":1,"priority":1},
            {"index":2,"name":"A.Show.S01E03.mkv","size":1,"priority":1}
        ])))
        .mount(&fixture.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/filePrio"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&fixture.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/start"))
        .respond_with(ResponseTemplate::new(200))
        .expect(u64::from(selection_applied))
        .mount(&fixture.server)
        .await;
    fixture
        .search(
            vec![release(
                "A.Show.S01.2160p.WEB-DL",
                &format!("magnet:?xt=urn:btih:{hash}"),
                '2',
            )],
            1,
        )
        .await;
    fixture.engine.run_subscriptions(true).await.unwrap();
    let acquisitions = fixture.acquisitions();
    assert_eq!(
        acquisitions[0].state,
        if selection_applied {
            AcquisitionState::Submitted
        } else {
            AcquisitionState::Uncertain
        },
        "{acquisitions:?}"
    );
    assert_eq!(
        acquisitions[0].scope,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![2, 3]
        }
    );
    let requests = fixture.server.received_requests().await.unwrap();
    assert!(requests.iter().all(|request| request.url.path() != "/pack"));
    let added = requests
        .iter()
        .find(|request| request.url.path() == "/api/v2/torrents/add")
        .unwrap();
    let body = String::from_utf8_lossy(&added.body);
    assert!(body.contains("paused=true"));
    assert!(body.contains(&hash));
    assert!(body.contains("urls="));
    let priorities: Vec<_> = requests
        .iter()
        .filter(|request| request.url.path() == "/api/v2/torrents/filePrio")
        .map(|request| {
            String::from_utf8_lossy(&request.body)
                .replace("%7C", "|")
                .replace("%7c", "|")
        })
        .collect();
    assert!(priorities
        .iter()
        .any(|body| body.contains("priority=0") && body.contains("id=0")));
    assert!(priorities
        .iter()
        .any(|body| body.contains("priority=1") && body.contains("id=1|2")));
}
