use moviepilot_core::{downloads::settings::*, models::*, vault::Vault, AppError, Engine, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};
#[path = "torrent_settings/source.rs"]
mod source;

const HASH: &str = "abcdefabcdefabcdefabcdefabcdefabcdefabcd";
const PRIVATE: &str = "https://tracker.example/SECRET-PASSKEY/announce";
#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
struct State {
    torrent: Value,
    trackers: Value,
    files: Value,
    apply_location: bool,
    writes: Vec<(String, Value)>,
    fail: String,
    failure_status: u16,
    delay: Duration,
    engine: Weak<Engine>,
}
struct Fixture {
    root: TempDir,
    server: MockServer,
    vault: Arc<MemoryVault>,
    engine: Arc<Engine>,
    state: Arc<Mutex<State>>,
}
impl Fixture {
    async fn qb() -> Self {
        let f = Self::base(false).await;
        Mock::given(method("POST"))
            .and(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&f.server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&f.server)
            .await;
        Mock::given(method("GET")).and(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"guid":"fixture", "title":"Film 2026 1080p", "indexer":"Fixture", "downloadUrl":format!("magnet:?xt=urn:btih:{HASH}"), "protocol":"torrent", "seeders":5, "size":4}]))).mount(&f.server).await;
        let state = f.state.clone();
        Mock::given(method("GET"))
            .and(path("/api/v2/torrents/info"))
            .respond_with(move |_: &wiremock::Request| {
                ResponseTemplate::new(200).set_body_json(json!([state
                    .lock()
                    .unwrap()
                    .torrent
                    .clone()]))
            })
            .mount(&f.server)
            .await;
        let state = f.state.clone();
        Mock::given(method("GET"))
            .and(path("/api/v2/torrents/trackers"))
            .respond_with(move |_: &wiremock::Request| {
                ResponseTemplate::new(200).set_body_json(state.lock().unwrap().trackers.clone())
            })
            .mount(&f.server)
            .await;
        let state = f.state.clone();
        Mock::given(method("GET"))
            .and(path("/api/v2/torrents/files"))
            .respond_with(move |_: &wiremock::Request| {
                ResponseTemplate::new(200).set_body_json(state.lock().unwrap().files.clone())
            })
            .mount(&f.server)
            .await;
        for route in [
            "renameFolder",
            "addTags",
            "removeTags",
            "addTrackers",
            "setDownloadLimit",
            "setUploadLimit",
            "setCategory",
            "setShareLimits",
            "setLocation",
        ] {
            let state = f.state.clone();
            Mock::given(method("POST"))
                .and(path(format!("/api/v2/torrents/{route}")))
                .respond_with(move |request: &wiremock::Request| {
                    let fields: HashMap<String, String> =
                        url::form_urlencoded::parse(&request.body)
                            .into_owned()
                            .collect();
                    let mut state = state.lock().unwrap();
                    let engine = state.engine.upgrade().unwrap();
                    let history = engine.torrent_settings_history(1).unwrap();
                    assert!(history.items[0]
                        .operations
                        .iter()
                        .any(|op| op.state == TorrentOperationState::Applying));
                    if route == "setLocation" {
                        assert!(history.items[0].move_pending);
                    }
                    state.writes.push((route.into(), json!(fields)));
                    if state.fail != route {
                        let fields = &state.writes.last().unwrap().1;
                        if route == "renameFolder" {
                            assert!(history.items[0].move_pending);
                            assert_eq!(fields["hash"], HASH);
                            let old = fields["oldPath"].as_str().unwrap().to_owned();
                            let new = fields["newPath"].as_str().unwrap().to_owned();
                            for file in state.files.as_array_mut().unwrap() {
                                let name = file["name"].as_str().unwrap();
                                file["name"] =
                                    json!(format!("{new}{}", name.strip_prefix(&old).unwrap()));
                            }
                            state.torrent["content_path"] = json!(format!(
                                "{}/{new}",
                                state.torrent["save_path"].as_str().unwrap()
                            ));
                        } else if route == "setLocation" && state.apply_location {
                            let location = fields["location"].as_str().unwrap().to_owned();
                            let content = state.torrent["content_path"]
                                .as_str()
                                .unwrap()
                                .strip_prefix(state.torrent["save_path"].as_str().unwrap())
                                .unwrap()
                                .to_owned();
                            state.torrent["save_path"] = json!(location);
                            state.torrent["content_path"] = json!(format!("{location}{content}"));
                        }
                    }
                    ResponseTemplate::new(if state.fail == route {
                        state.failure_status
                    } else {
                        200
                    })
                    .set_delay(state.delay)
                })
                .mount(&f.server)
                .await;
        }
        f
    }
    async fn tr() -> Self {
        let f = Self::base(true).await;
        let state = f.state.clone();
        Mock::given(method("POST"))
            .and(path("/transmission/rpc"))
            .respond_with(move |request: &wiremock::Request| {
                if !request.headers.contains_key("x-transmission-session-id") {
                    return ResponseTemplate::new(409)
                        .insert_header("X-Transmission-Session-Id", "fixture-session");
                }
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                let mut state = state.lock().unwrap();
                let method = body["method"].as_str().unwrap();
                let args = match method {
                    "session-get" => json!({"rpc-version":17,"units":{"speed-bytes":1000}}),
                    "torrent-get" => json!({"torrents":[state.torrent.clone()]}),
                    "torrent-set" | "torrent-set-location" => {
                        state
                            .writes
                            .push((method.into(), body["arguments"].clone()));
                        json!({})
                    }
                    _ => panic!("Unexpected RPC method {method}"),
                };
                ResponseTemplate::new(200)
                    .set_body_json(json!({"tag":1,"result":"success","arguments":args}))
            })
            .mount(&f.server)
            .await;
        f
    }
    async fn base(transmission: bool) -> Self {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        let mut settings = engine.settings().unwrap();
        if transmission {
            settings.downloader_kind = DownloaderKind::Transmission;
            settings.transmission_url = server.uri();
        } else {
            settings.qbittorrent_url = server.uri();
            settings.prowlarr_url = server.uri();
        }
        engine.save_settings(settings).unwrap();
        let password = uuid::Uuid::new_v4().simple().to_string();
        engine
            .set_secret("qbittorrent_password", &password)
            .unwrap();
        engine
            .set_secret("prowlarr_key", "isolated-fixture-only")
            .unwrap();
        let torrent = if transmission {
            json!({"hashString":HASH,"name":"Film.mkv","status":6,"percentDone":1,"totalSize":4,"rateDownload":0,"downloadDir":"/downloads","labels":["moviepilot","moviepilot-task","original"],"error":0,"leftUntilDone":0,"metadataPercentComplete":1,"downloadLimit":100,"downloadLimited":false,"uploadLimit":200,"uploadLimited":true,"seedRatioMode":1,"seedRatioLimit":2.5,"seedIdleMode":0,"seedIdleLimit":30,"trackers":[{"announce":PRIVATE}]})
        } else {
            json!({"hash":HASH,"name":"Film.mkv","progress":1,"state":"uploading","size":4,"dlspeed":0,"content_path":"/downloads/Film.mkv","save_path":"/downloads","category":"moviepilot","tags":"moviepilot-task,original","dl_limit":102400,"up_limit":0,"ratio_limit":2.5,"seeding_time_limit":60,"inactive_seeding_time_limit":30,"auto_tmm":false})
        };
        let state = Arc::new(Mutex::new(State {
            torrent,
            trackers: json!([{"url":PRIVATE}]),
            files: json!([{"name":"Film.mkv", "size":4}]),
            apply_location: false,
            writes: vec![],
            fail: String::new(),
            failure_status: 500,
            delay: Duration::ZERO,
            engine: Arc::downgrade(&engine),
        }));
        Self {
            root,
            server,
            vault,
            engine,
            state,
        }
    }
    async fn review(&self, patch: TorrentSettingsPatch) -> TorrentSettingsReview {
        let current = self
            .engine
            .torrent_settings(HASH, Some("legacy"))
            .await
            .unwrap();
        self.engine
            .preview_torrent_settings(HASH, Some("legacy"), &current.revision, patch)
            .await
            .unwrap()
    }
    fn writes(&self) -> Vec<(String, Value)> {
        self.state.lock().unwrap().writes.clone()
    }
    async fn confirm(&self, patch: TorrentSettingsPatch) -> TorrentSettingsResult {
        let review = self.review(patch).await;
        self.engine
            .confirm_torrent_settings(&review.id, true)
            .await
            .unwrap()
    }
    fn put_task(&self, task: &DownloadTask) {
        self.engine
            .db
            .put("download_tasks", &task.id, task)
            .unwrap();
    }
    async fn tracked(&self) -> DownloadTask {
        let release = self.engine.search("Film").await.unwrap().remove(0);
        self.engine.submit(&release.guid, None).await.unwrap();
        self.engine.reconcile_downloads().await.unwrap();
        self.engine.download_history().unwrap().tasks.remove(0)
    }
}
fn speed_patch() -> TorrentSettingsPatch {
    TorrentSettingsPatch {
        download_limit: Some(500),
        ..Default::default()
    }
}

#[tokio::test]
async fn qb_read_is_typed_private_and_ignores_transfer_progress_in_revision() {
    let f = Fixture::qb().await;
    let initial = f.engine.torrent_settings(HASH, None).await.unwrap();
    assert_eq!(initial.download_limit, 100);
    assert_eq!(initial.seeding_time_kind, "total");
    let text = serde_json::to_string(&initial).unwrap();
    assert!(!text.contains("SECRET-PASSKEY"));
    {
        let mut state = f.state.lock().unwrap();
        state.torrent["progress"] = json!(0.8);
        state.torrent["dlspeed"] = json!(1000);
    }
    assert_eq!(
        initial.revision,
        f.engine
            .torrent_settings(HASH, None)
            .await
            .unwrap()
            .revision
    );
    f.state.lock().unwrap().torrent["dl_limit"] = json!(1025);
    assert_eq!(
        f.engine
            .torrent_settings(HASH, None)
            .await
            .unwrap()
            .download_limit,
        2
    );
    let before = f.engine.torrent_settings(HASH, None).await.unwrap();
    f.state.lock().unwrap().torrent["dl_limit"] = json!(1026);
    assert_ne!(
        before.revision,
        f.engine
            .torrent_settings(HASH, None)
            .await
            .unwrap()
            .revision
    );
}
#[tokio::test]
async fn qb_applies_each_operation_once_preserves_unedited_share_limits_and_redacts_history() {
    let f = Fixture::qb().await;
    let review = f
        .review(TorrentSettingsPatch {
            tags: vec!["new 中文".into()],
            trackers: vec![PRIVATE.into()],
            download_limit: Some(500),
            upload_limit: Some(0),
            category: Some("films".into()),
            ratio_limit: Some(3.0),
            save_path: Some("/new 中文".into()),
            ..Default::default()
        })
        .await;
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&review.id, false)
            .await
            .unwrap_err()
            .code,
        "torrent_move_confirmation"
    );
    assert!(f.writes().is_empty());
    let result = f
        .engine
        .confirm_torrent_settings(&review.id, true)
        .await
        .unwrap();
    assert_eq!(result.operations.len(), 7);
    assert!(result
        .operations
        .iter()
        .all(|v| v.state == TorrentOperationState::Accepted));
    let writes = f.writes();
    assert_eq!(writes.len(), 7);
    assert_eq!(writes[0].1["tags"], "new 中文");
    assert_eq!(writes[2].1["limit"], "512000");
    assert_eq!(writes[5].1["seedingTimeLimit"], "60");
    assert_eq!(writes[5].1["inactiveSeedingTimeLimit"], "30");
    assert_eq!(writes[6].1["location"], "/new 中文");
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&review.id, true)
            .await
            .unwrap()
            .id,
        result.id
    );
    assert_eq!(f.writes().len(), 7);
    let journal = serde_json::to_string(
        &f.engine
            .db
            .list::<serde_json::Value>("torrent_settings")
            .unwrap(),
    )
    .unwrap();
    assert!(!journal.contains("SECRET-PASSKEY"));
    assert!(!format!(
        "{:?}",
        TorrentSettingsPatch {
            trackers: vec![PRIVATE.into()],
            ..Default::default()
        }
    )
    .contains("SECRET-PASSKEY"));
}
#[tokio::test]
async fn qb_removes_only_the_reviewed_tags() {
    let fixture = Fixture::qb().await;
    fixture
        .confirm(TorrentSettingsPatch {
            remove_tags: Some(vec!["original".into()]),
            ..Default::default()
        })
        .await;
    assert_eq!(
        fixture.writes(),
        vec![(
            "removeTags".into(),
            json!({"hashes": HASH, "tags": "original"})
        )]
    );
}
#[tokio::test]
async fn qb_time_only_preserves_ratio_and_inactive_limit() {
    let f = Fixture::qb().await;
    f.confirm(TorrentSettingsPatch {
        seeding_time_limit: Some(-1),
        ..Default::default()
    })
    .await;
    assert_eq!(f.writes()[0].1["ratioLimit"], "2.5");
    assert_eq!(f.writes()[0].1["inactiveSeedingTimeLimit"], "30");
}
#[tokio::test]
async fn transmission_merges_identity_labels_uses_tracker_add_and_native_limit_and_move_contracts()
{
    let f = Fixture::tr().await;
    let current = f.engine.torrent_settings(HASH, None).await.unwrap();
    assert_eq!(current.speed_unit, "kB/s");
    assert_eq!(current.download_limit, 0);
    assert_eq!(current.upload_limit, 200);
    assert_eq!(current.seeding_time_kind, "idle");
    assert_eq!(current.seeding_time_limit, -2);
    f.confirm(TorrentSettingsPatch {
        tags: vec!["new 中文".into()],
        trackers: vec![PRIVATE.into()],
        download_limit: Some(500),
        upload_limit: Some(0),
        ratio_limit: Some(-2.0),
        seeding_time_limit: Some(-1),
        save_path: Some("/moved".into()),
        ..Default::default()
    })
    .await;
    let writes = f.writes();
    assert_eq!(writes.len(), 6);
    assert_eq!(
        writes[0].1["labels"],
        json!(["moviepilot", "moviepilot-task", "original", "new 中文"])
    );
    assert_eq!(writes[1].1["trackerAdd"], json!([PRIVATE]));
    assert_eq!(writes[2].1["downloadLimited"], true);
    assert_eq!(writes[2].1["downloadLimit"], 500);
    assert_eq!(writes[3].1["uploadLimited"], false);
    assert_eq!(writes[4].1["seedRatioMode"], 0);
    assert_eq!(writes[4].1["seedIdleMode"], 2);
    assert!(writes[4].1.get("seedRatioLimit").is_none());
    assert_eq!(writes[5].0, "torrent-set-location");
    assert_eq!(writes[5].1["move"], true);
}
#[tokio::test]
async fn transmission_removes_selected_tags_and_keeps_other_labels() {
    let fixture = Fixture::tr().await;
    fixture.state.lock().unwrap().torrent["labels"] =
        json!(["moviepilot", "moviepilot-task", "original", "unrelated"]);
    fixture
        .confirm(TorrentSettingsPatch {
            remove_tags: Some(vec!["original".into()]),
            ..Default::default()
        })
        .await;
    let writes = fixture.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, "torrent-set");
    assert_eq!(
        writes[0].1["labels"],
        json!(["moviepilot", "moviepilot-task", "unrelated"])
    );
}
#[tokio::test]
async fn transmission_ratio_only_does_not_reset_idle_time() {
    let f = Fixture::tr().await;
    f.confirm(TorrentSettingsPatch {
        ratio_limit: Some(0.0),
        ..Default::default()
    })
    .await;
    assert_eq!(f.writes()[0].1["seedRatioMode"], 1);
    assert_eq!(f.writes()[0].1["seedRatioLimit"], 0.0);
    assert!(f.writes()[0].1.get("seedIdleMode").is_none());
}
#[tokio::test]
async fn unsupported_fields_and_automatic_management_fail_before_any_write() {
    let f = Fixture::qb().await;
    f.state.lock().unwrap().torrent["auto_tmm"] = json!(true);
    let current = f.engine.torrent_settings(HASH, None).await.unwrap();
    for patch in [
        TorrentSettingsPatch {
            save_path: Some("/moved".into()),
            ..Default::default()
        },
        TorrentSettingsPatch {
            category: Some("films".into()),
            ..speed_patch()
        },
    ] {
        assert_eq!(
            f.engine
                .preview_torrent_settings(HASH, None, &current.revision, patch)
                .await
                .unwrap_err()
                .code,
            "torrent_settings_unsupported"
        );
    }
    let f = Fixture::tr().await;
    let current = f.engine.torrent_settings(HASH, None).await.unwrap();
    assert_eq!(
        f.engine
            .preview_torrent_settings(
                HASH,
                None,
                &current.revision,
                TorrentSettingsPatch {
                    category: Some("films".into()),
                    ..speed_patch()
                }
            )
            .await
            .unwrap_err()
            .code,
        "torrent_settings_unsupported"
    );
    assert!(f.writes().is_empty());
}
#[tokio::test]
async fn validation_precedes_network_and_secret_access() {
    let f = Fixture::base(false).await;
    for patch in [
        TorrentSettingsPatch::default(),
        TorrentSettingsPatch {
            download_limit: Some(u32::MAX),
            ..Default::default()
        },
        TorrentSettingsPatch {
            ratio_limit: Some(-1.5),
            ..Default::default()
        },
        TorrentSettingsPatch {
            seeding_time_limit: Some(0),
            ..Default::default()
        },
        TorrentSettingsPatch {
            tags: vec!["bad,tag".into()],
            ..Default::default()
        },
        TorrentSettingsPatch {
            trackers: vec!["file:///secret".into()],
            ..Default::default()
        },
        TorrentSettingsPatch {
            trackers: vec!["https://user:secret@tracker.example/announce".into()],
            ..Default::default()
        },
        TorrentSettingsPatch {
            save_path: Some("relative/../bad".into()),
            ..Default::default()
        },
    ] {
        let error = f
            .engine
            .preview_torrent_settings(HASH, None, "", patch)
            .await
            .unwrap_err();
        assert!(
            ["torrent_settings_validation", "download_directory"].contains(&error.code.as_str())
        );
    }
    assert!(f.server.received_requests().await.unwrap().is_empty());
}
#[tokio::test]
async fn changed_settings_are_rejected_between_load_preview_and_confirmation() {
    let f = Fixture::qb().await;
    let current = f.engine.torrent_settings(HASH, None).await.unwrap();
    f.state.lock().unwrap().torrent["ratio_limit"] = json!(4.0);
    assert_eq!(
        f.engine
            .preview_torrent_settings(HASH, None, &current.revision, speed_patch())
            .await
            .unwrap_err()
            .code,
        "torrent_settings_changed"
    );
    let review = f.review(speed_patch()).await;
    f.state.lock().unwrap().trackers = json!([{"url":"https://different.example/announce"}]);
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&review.id, false)
            .await
            .unwrap_err()
            .code,
        "torrent_settings_changed"
    );
    assert!(f.writes().is_empty());
}
#[tokio::test]
async fn changed_account_does_not_contact_replacement_and_discard_prevents_writes() {
    let f = Fixture::qb().await;
    let review = f.review(speed_patch()).await;
    let before = f.server.received_requests().await.unwrap().len();
    let mut settings = f.engine.settings().unwrap();
    settings.qbittorrent_username = "replacement".into();
    f.engine.save_settings(settings).unwrap();
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&review.id, false)
            .await
            .unwrap_err()
            .code,
        "torrent_settings_changed"
    );
    assert_eq!(f.server.received_requests().await.unwrap().len(), before);
    f.engine.discard_torrent_settings(&review.id).unwrap();
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&review.id, false)
            .await
            .unwrap_err()
            .code,
        "torrent_settings_expired"
    );
}
#[tokio::test]
async fn partial_failure_keeps_other_results_and_never_retries_ambiguous_writes() {
    let f = Fixture::qb().await;
    f.state.lock().unwrap().fail = "setDownloadLimit".into();
    let result = f
        .confirm(TorrentSettingsPatch {
            tags: vec!["new".into()],
            download_limit: Some(500),
            upload_limit: Some(600),
            ..Default::default()
        })
        .await;
    assert_eq!(result.operations[0].state, TorrentOperationState::Accepted);
    assert_eq!(result.operations[1].state, TorrentOperationState::Review);
    assert_eq!(result.operations[2].state, TorrentOperationState::Accepted);
    assert_eq!(f.writes().len(), 3);
    f.engine
        .confirm_torrent_settings(&result.id, false)
        .await
        .unwrap();
    assert_eq!(f.writes().len(), 3);
}
#[tokio::test]
async fn intent_commit_failure_prevents_all_external_writes() {
    let f = Fixture::qb().await;
    let review = f.review(speed_patch()).await;
    f.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("torrent_settings".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&review.id, false)
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(f.writes().is_empty());
}
#[tokio::test]
async fn interrupted_attempt_recovers_without_replay_or_private_tracker_storage() {
    let f = Fixture::qb().await;
    let review = f
        .review(TorrentSettingsPatch {
            trackers: vec![PRIVATE.into()],
            upload_limit: Some(500),
            ..Default::default()
        })
        .await;
    f.state.lock().unwrap().delay = Duration::from_secs(2);
    let engine = f.engine.clone();
    let id = review.id.clone();
    let handle = tokio::spawn(async move { engine.confirm_torrent_settings(&id, false).await });
    for _ in 0..100 {
        if !f.writes().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(f.writes().len(), 1);
    handle.abort();
    let _ = handle.await;
    let engine = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    let result = engine
        .confirm_torrent_settings(&review.id, false)
        .await
        .unwrap();
    assert_eq!(result.operations[0].state, TorrentOperationState::Review);
    assert_eq!(result.operations[1].state, TorrentOperationState::Skipped);
    assert_eq!(f.writes().len(), 1);
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("SECRET-PASSKEY"));
}
#[tokio::test]
async fn moves_block_tracked_automation_and_old_previews_until_observed_without_replay() {
    let f = Fixture::qb().await;
    let task = f.tracked().await;
    assert_eq!(task.state, DownloadTaskState::Completed);
    let result = f
        .confirm(TorrentSettingsPatch {
            save_path: Some("/moved".into()),
            ..Default::default()
        })
        .await;
    assert!(result.move_pending);
    f.engine.reconcile_downloads().await.unwrap();
    assert_eq!(
        f.engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Uncertain
    );
    assert_eq!(f.engine.preview_organization(HASH,serde_json::from_value(json!({"id":1,"kind":"movie","title":"Film","original_title":"Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":0})).unwrap()).await.unwrap_err().code,"torrent_move_pending");
    assert!(
        f.engine
            .check_torrent_settings(&result.id)
            .await
            .unwrap()
            .move_pending
    );
    let review = f.engine.torrent_settings(HASH, None).await.unwrap();
    assert_eq!(
        f.engine
            .preview_torrent_settings(
                HASH,
                None,
                &review.revision,
                TorrentSettingsPatch {
                    save_path: Some("/elsewhere".into()),
                    ..Default::default()
                }
            )
            .await
            .unwrap_err()
            .code,
        "torrent_move_pending"
    );
    {
        let mut s = f.state.lock().unwrap();
        s.torrent["save_path"] = json!("/moved/");
        s.torrent["content_path"] = json!("/moved/Film.mkv");
        s.torrent["state"] = json!("moving");
    }
    assert!(
        f.engine
            .check_torrent_settings(&result.id)
            .await
            .unwrap()
            .move_pending
    );
    f.state.lock().unwrap().torrent["state"] = json!("uploading");
    assert!(
        !f.engine
            .check_torrent_settings(&result.id)
            .await
            .unwrap()
            .move_pending
    );
    f.engine.reconcile_downloads().await.unwrap();
    assert_eq!(
        f.engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Completed
    );
    assert_eq!(f.writes().len(), 1);
}
#[tokio::test]
async fn move_atomically_invalidates_existing_organization_previews_and_preserves_sources() {
    let f = Fixture::qb().await;
    let source = f.root.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("Film.mkv"), b"film").unwrap();
    let library = f.root.path().join("library");
    std::fs::create_dir(&library).unwrap();
    let mut settings = f.engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.path_mappings = vec![PathMapping {
        remote: "/downloads".into(),
        local: source.to_string_lossy().into_owned(),
    }];
    f.engine.save_settings(settings).unwrap();
    let media=serde_json::from_value(json!({"id":1,"kind":"movie","title":"Film","original_title":"Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":0})).unwrap();
    let plan = f.engine.preview_organization(HASH, media).await.unwrap();
    f.confirm(TorrentSettingsPatch {
        save_path: Some("/moved".into()),
        ..Default::default()
    })
    .await;
    assert_eq!(
        f.engine
            .execute_organization(&plan.id)
            .await
            .unwrap_err()
            .code,
        "torrent_settings_changed"
    );
    assert_eq!(std::fs::read(source.join("Film.mkv")).unwrap(), b"film");
    assert!(std::fs::read_dir(library).unwrap().next().is_none());
}
#[tokio::test]
async fn review_quota_paging_and_restart_expiration_are_bounded() {
    let f = Fixture::qb().await;
    let mut reviews = Vec::new();
    for _ in 0..8 {
        reviews.push(f.review(speed_patch()).await);
    }
    let current = f.engine.torrent_settings(HASH, None).await.unwrap();
    assert_eq!(
        f.engine
            .preview_torrent_settings(HASH, None, &current.revision, speed_patch())
            .await
            .unwrap_err()
            .code,
        "torrent_settings_limit"
    );
    f.engine.discard_torrent_settings(&reviews[0].id).unwrap();
    let review = f.review(speed_patch()).await;
    let engine = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert_eq!(
        engine
            .confirm_torrent_settings(&review.id, false)
            .await
            .unwrap_err()
            .code,
        "torrent_settings_expired"
    );
    assert_eq!(
        engine.torrent_settings_history(0).unwrap_err().code,
        "validation"
    );
    assert!(f.writes().is_empty());
}

#[tokio::test]
async fn changing_the_default_does_not_retarget_a_reviewed_named_downloader() {
    use moviepilot_core::downloads::connections::DownloaderConfig;
    let f = Fixture::qb().await;
    let password = uuid::Uuid::new_v4().simple().to_string();
    let config = f
        .engine
        .save_downloader_connection(
            DownloaderConfig {
                id: String::new(),
                revision: String::new(),
                name: "Original".into(),
                kind: DownloaderKind::Qbittorrent,
                url: f.server.uri(),
                username: "original".into(),
                enabled: true,
                download_directory: None,
                path_mappings: vec![],
            },
            Some(password),
        )
        .unwrap()
        .config;
    f.engine.set_default_downloader(Some(&config.id)).unwrap();
    let current = f.engine.torrent_settings(HASH, None).await.unwrap();
    let review = f
        .engine
        .preview_torrent_settings(HASH, None, &current.revision, speed_patch())
        .await
        .unwrap();
    assert_eq!(review.downloader_id.as_deref(), Some(config.id.as_str()));
    f.engine.set_default_downloader(None).unwrap();
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&review.id, false)
            .await
            .unwrap()
            .downloader_id,
        Some(config.id)
    );
    assert_eq!(f.writes().len(), 1);
}

#[tokio::test]
async fn failed_result_checkpoint_recovers_uncertain_without_replaying_the_request() {
    let f = Fixture::qb().await;
    let review = f
        .review(TorrentSettingsPatch {
            download_limit: Some(500),
            upload_limit: Some(600),
            ..Default::default()
        })
        .await;
    f.state.lock().unwrap().delay = Duration::from_secs(2);
    let engine = f.engine.clone();
    let review_id = review.id.clone();
    let handle =
        tokio::spawn(async move { engine.confirm_torrent_settings(&review_id, false).await });
    for _ in 0..200 {
        if f.writes().len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    f.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("torrent_settings".into(), None)),
            ..Default::default()
        }));
    assert_eq!(handle.await.unwrap().unwrap_err().code, "database");
    assert_eq!(f.writes().len(), 1);
    f.engine.db.inject_failure(None);
    let engine = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    let result = engine
        .confirm_torrent_settings(&review.id, false)
        .await
        .unwrap();
    assert_eq!(result.operations[0].state, TorrentOperationState::Review);
    assert_eq!(result.operations[1].state, TorrentOperationState::Skipped);
    assert_eq!(f.writes().len(), 1);
}

#[tokio::test]
async fn move_intent_and_task_hold_roll_back_together_before_external_write() {
    let f = Fixture::qb().await;
    f.tracked().await;
    let review = f
        .review(TorrentSettingsPatch {
            save_path: Some("/moved".into()),
            ..Default::default()
        })
        .await;
    f.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("organization_epoch".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&review.id, true)
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(f.writes().is_empty());
    assert_eq!(
        f.engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Completed
    );
    assert!(!f.engine.torrent_settings_history(1).unwrap().items[0].move_pending);
}

#[tokio::test]
async fn explicitly_rejected_move_restores_task_eligibility() {
    let f = Fixture::qb().await;
    f.tracked().await;
    {
        let mut state = f.state.lock().unwrap();
        state.fail = "setLocation".into();
        state.failure_status = 401;
    }
    let result = f
        .confirm(TorrentSettingsPatch {
            save_path: Some("/moved".into()),
            ..Default::default()
        })
        .await;
    assert_eq!(
        result.operations[0].error_code.as_deref(),
        Some("authentication")
    );
    assert!(!result.move_pending);
    assert_eq!(
        f.engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Completed
    );
    assert_eq!(f.writes().len(), 1);
}

#[tokio::test]
async fn torrent_file_selection_requires_confirmation_and_skips_an_unchanged_list() {
    let f = Fixture::qb().await;
    f.state.lock().unwrap().files = json!([
        {"index":0,"name":"Keep.mkv","size":3,"priority":6,"progress":0.5},
        {"index":1,"name":"Skip.mkv","size":5,"priority":0}
    ]);
    let listed = f.engine.torrent_content(HASH, None).await.unwrap();
    assert_eq!(listed.files[1].name, "Skip.mkv");
    assert_eq!(listed.files[1].priority, 0);
    assert_eq!(listed.files[0].progress_percent, Some(50));
    assert_eq!(listed.files[1].progress_percent, None);
    assert_eq!(
        f.engine
            .set_torrent_content(&"b".repeat(40), &listed.revision, &[0, 1], true, None)
            .await
            .unwrap_err()
            .code,
        "torrent_files_changed"
    );
    let original = f.engine.settings().unwrap();
    let mut other_account = original.clone();
    other_account.qbittorrent_username = "other-account".into();
    f.engine.save_settings(other_account).unwrap();
    assert_eq!(
        f.engine
            .set_torrent_content(HASH, &listed.revision, &[0, 1], true, None)
            .await
            .unwrap_err()
            .code,
        "torrent_files_changed"
    );
    f.engine.save_settings(original).unwrap();
    assert_eq!(
        f.engine
            .set_torrent_content(HASH, &listed.revision, &[0], false, None)
            .await
            .unwrap_err()
            .code,
        "torrent_files_confirmation"
    );
    assert_eq!(
        f.engine
            .set_torrent_content(HASH, &"ab".repeat(32), &[0], true, None)
            .await
            .unwrap_err()
            .code,
        "torrent_files_changed"
    );
    let same = f
        .engine
        .set_torrent_content(HASH, &listed.revision, &[0], true, None)
        .await
        .unwrap();
    assert_eq!(same.revision, listed.revision);
    let state = f.state.clone();
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/filePrio"))
        .respond_with(move |request: &wiremock::Request| {
            let fields: HashMap<String, String> = url::form_urlencoded::parse(&request.body)
                .into_owned()
                .collect();
            let priority = fields["priority"].parse::<u64>().unwrap();
            let ids = fields["id"]
                .split('|')
                .map(|id| id.parse::<u64>().unwrap())
                .collect::<Vec<_>>();
            let mut state = state.lock().unwrap();
            for file in state.files.as_array_mut().unwrap() {
                if ids.contains(&file["index"].as_u64().unwrap()) {
                    file["priority"] = json!(priority);
                }
            }
            ResponseTemplate::new(200)
        })
        .expect(1)
        .mount(&f.server)
        .await;
    let updated = f
        .engine
        .set_torrent_content(HASH, &listed.revision, &[0, 1], true, None)
        .await
        .unwrap();
    assert!(updated.files.iter().all(|file| file.priority > 0));
    assert_eq!(updated.files[0].priority, 6);
    assert_ne!(updated.revision, listed.revision);
}
