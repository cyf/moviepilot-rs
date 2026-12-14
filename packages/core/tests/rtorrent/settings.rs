use super::*;
use moviepilot_core::downloads::settings::*;

const SPEED_METHODS: &[&str] = &[
    "d.throttle_name",
    "d.throttle_name.set",
    "throttle.down.max",
    "throttle.up.max",
    "throttle.global_down.max_rate",
    "throttle.global_up.max_rate",
    "throttle.down",
    "throttle.up",
];
struct Advanced {
    rows: Value,
    methods: Vec<String>,
    groups: HashMap<String, [i64; 2]>,
    names: HashMap<String, String>,
    global: [i64; 2],
    writes: Vec<(String, Vec<String>)>,
    fail: Option<String>,
    apply_failed: bool,
    delay: Option<String>,
    engine: Option<Weak<Engine>>,
    fail_checkpoint_after: Option<String>,
    directory: Option<(String, bool)>,
    update_content_path: bool,
}
impl Default for Advanced {
    fn default() -> Self {
        let mut row = torrent(HASH, 512, "moviepilot,moviepilot-task,original 中文");
        row[5] = json!(0);
        row[9] = json!(0);
        Self {
            rows: json!([row]),
            methods: METHODS
                .iter()
                .chain(SPEED_METHODS)
                .map(|v| (*v).into())
                .collect(),
            groups: HashMap::from([("shared".into(), [100 * 1024, 42 * 1024])]),
            names: HashMap::from([(HASH.into(), "shared".into())]),
            global: [1000 * 1024, 1000 * 1024],
            writes: vec![],
            fail: None,
            apply_failed: false,
            delay: None,
            engine: None,
            fail_checkpoint_after: None,
            directory: None,
            update_content_path: true,
        }
    }
}
fn parameters(request: &str) -> Vec<String> {
    request
        .split("<param>")
        .skip(1)
        .map(|part| {
            let part = part.split_once("<value>").unwrap().1;
            let content = part.split_once('>').unwrap().1.split_once('<').unwrap().0;
            quick_xml::escape::unescape(content).unwrap().into_owned()
        })
        .collect()
}
impl Advanced {
    fn reply(&mut self, name: &str, p: &[String]) -> ResponseTemplate {
        let value = match name {
            "system.client_version" => json!("0.9.8"),
            "system.listMethods" => json!(self.methods),
            "d.multicall2" => self.rows.clone(),
            "d.throttle_name" => json!(self.names.get(&p[0]).cloned().unwrap_or_default()),
            "d.directory" => json!(self.directory.as_ref().unwrap().0),
            "d.is_multi_file" => json!(i64::from(self.directory.as_ref().unwrap().1)),
            "throttle.global_down.max_rate" => {
                assert_eq!(p, [""]);
                json!(self.global[0])
            }
            "throttle.global_up.max_rate" => {
                assert_eq!(p, [""]);
                json!(self.global[1])
            }
            "throttle.down.max" | "throttle.up.max" => {
                assert_eq!(p.len(), 2);
                assert_eq!(p[0], "");
                let direction = usize::from(name == "throttle.up.max");
                let rate = self.groups.get(&p[1]).map(|v| v[direction]).unwrap_or(-1);
                json!(if rate >= 0 && self.global[direction] == 0 {
                    0
                } else {
                    rate
                })
            }
            _ => {
                assert!(
                    self.methods.iter().any(|method| method == name),
                    "unadvertised method: {name}"
                );
                self.writes.push((name.into(), p.to_vec()));
                if let Some(app) = self.engine.as_ref().and_then(Weak::upgrade) {
                    let record = app.torrent_settings_history(1).unwrap().items.remove(0);
                    let applying = record
                        .operations
                        .iter()
                        .find(|op| op.state == TorrentOperationState::Applying)
                        .unwrap();
                    assert_eq!(
                        applying.operation,
                        match name {
                            "throttle.down" | "throttle.down.max.set" =>
                                TorrentOperation::PrepareDownloadLimit,
                            "throttle.up" | "throttle.up.max.set" =>
                                TorrentOperation::PrepareUploadLimit,
                            "d.throttle_name.set" => TorrentOperation::ActivateLimits,
                            "d.custom1.set" => TorrentOperation::Tags,
                            "d.directory.set" => {
                                assert!(record.move_pending);
                                TorrentOperation::RebindDirectory
                            }
                            _ => panic!("unexpected write {name}"),
                        }
                    );
                    if self.fail_checkpoint_after.as_deref() == Some(name) {
                        app.db
                            .inject_failure(Some(moviepilot_core::db::WriteFailure {
                                reject_put: Some(("torrent_settings".into(), Some(record.id))),
                                ..Default::default()
                            }));
                    }
                }
                let failed = self.fail.as_deref() == Some(name);
                if !failed || self.apply_failed {
                    match name {
                        "throttle.down"
                        | "throttle.up"
                        | "throttle.down.max.set"
                        | "throttle.up.max.set" => {
                            let direction = usize::from(name.contains(".up"));
                            let (group, bytes) = if name.ends_with(".set") {
                                assert_eq!(p.len(), 2);
                                (&p[0], p[1].parse::<i64>().unwrap())
                            } else {
                                assert_eq!(p.len(), 3);
                                assert_eq!(p[0], "");
                                (&p[1], p[2].parse::<i64>().unwrap() * 1024)
                            };
                            let values = self.groups.entry(group.clone()).or_insert([-1, -1]);
                            values[direction] = if bytes == 0 && values[direction] == -1 {
                                -1
                            } else {
                                bytes
                            };
                        }
                        "d.throttle_name.set" => {
                            let row = self
                                .rows
                                .as_array()
                                .unwrap()
                                .iter()
                                .find(|row| row[0] == p[0])
                                .unwrap();
                            assert_eq!(row[5], 0);
                            assert_eq!(row[9], 0);
                            assert!(self.groups.contains_key(&p[1]));
                            self.names.insert(p[0].clone(), p[1].clone());
                        }
                        "d.custom1.set" => self.rows[0][8] = json!(p[1]),
                        "d.directory.set" => {
                            assert_eq!(p[0], HASH);
                            let (directory, multi) = self.directory.as_mut().unwrap();
                            *directory = if *multi {
                                format!(
                                    "{}/{}",
                                    p[1].trim_end_matches('/'),
                                    self.rows[0][1].as_str().unwrap()
                                )
                            } else {
                                p[1].clone()
                            };
                            if self.update_content_path {
                                self.rows[0][7] = if *multi {
                                    json!(directory)
                                } else {
                                    json!(format!(
                                        "{}/{}",
                                        directory.trim_end_matches('/'),
                                        self.rows[0][1].as_str().unwrap()
                                    ))
                                };
                            }
                        }
                        _ => panic!("unexpected write {name}"),
                    }
                }
                if failed {
                    return ResponseTemplate::new(500);
                }
                // Stock setters may return XML-RPC nil rather than integer zero.
                let response = ResponseTemplate::new(200).set_body_string("<methodResponse><params><param><value><nil/></value></param></params></methodResponse>");
                return if self.delay.as_deref() == Some(name) {
                    response.set_delay(Duration::from_secs(30))
                } else {
                    response
                };
            }
        };
        ResponseTemplate::new(200).set_body_string(response(&value))
    }
}

#[path = "settings/directory.rs"]
mod directory;
async fn advanced(server: &MockServer) -> Arc<Mutex<Advanced>> {
    let state = Arc::new(Mutex::new(Advanced::default()));
    let shared = state.clone();
    Mock::given(method("POST"))
        .and(path("/RPC2"))
        .respond_with(move |request: &wiremock::Request| {
            let request = std::str::from_utf8(&request.body).unwrap();
            shared
                .lock()
                .unwrap()
                .reply(method_name(request), &parameters(request))
        })
        .mount(server)
        .await;
    state
}
fn patch() -> TorrentSettingsPatch {
    TorrentSettingsPatch {
        download_limit: Some(500),
        ..Default::default()
    }
}
async fn review(app: &Engine, patch: TorrentSettingsPatch) -> TorrentSettingsReview {
    let current = app.torrent_settings(HASH, None).await.unwrap();
    app.preview_torrent_settings(HASH, None, &current.revision, patch)
        .await
        .unwrap()
}

#[tokio::test]
async fn isolated_group_preserves_other_direction_and_shared_torrents_with_durable_steps() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    {
        let mut s = state.lock().unwrap();
        s.rows
            .as_array_mut()
            .unwrap()
            .push(torrent(OTHER, 512, "another-app"));
        s.names.insert(OTHER.into(), "shared".into());
    }
    let root = tempdir().unwrap();
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    state.lock().unwrap().engine = Some(Arc::downgrade(&app));
    let plan = review(
        &app,
        TorrentSettingsPatch {
            tags: vec!["new 标签 & < >".into()],
            ..patch()
        },
    )
    .await;
    assert_eq!(
        plan.operations,
        [
            TorrentOperation::PrepareDownloadLimit,
            TorrentOperation::PrepareUploadLimit,
            TorrentOperation::ActivateLimits,
            TorrentOperation::Tags
        ]
    );
    assert!(state.lock().unwrap().writes.is_empty());
    let record = app.confirm_torrent_settings(&plan.id, false).await.unwrap();
    assert!(record
        .operations
        .iter()
        .all(|op| op.state == TorrentOperationState::Accepted));
    assert!(!record.move_pending);
    {
        let s = state.lock().unwrap();
        let group = &s.names[HASH];
        assert_ne!(group, "shared");
        assert!(group.starts_with("mp_"));
        assert_eq!(s.groups[group], [500 * 1024, 42 * 1024]);
        assert_eq!(s.groups["shared"], [100 * 1024, 42 * 1024]);
        assert_eq!(s.names[OTHER], "shared");
        assert_eq!(
            s.rows[0][8],
            "moviepilot,moviepilot-task,original 中文,new 标签 & < >"
        );
        assert_eq!(s.writes.len(), 4);
    }
    app.confirm_torrent_settings(&plan.id, false).await.unwrap();
    assert_eq!(state.lock().unwrap().writes.len(), 4);
    assert_eq!(
        app.torrent_settings(HASH, None)
            .await
            .unwrap()
            .download_limit,
        500
    );
}

#[tokio::test]
async fn prepared_values_and_original_state_are_rechecked_before_attachment() {
    for change in 0..4 {
        let server = MockServer::start().await;
        let state = advanced(&server).await;
        let provider = connect(&server).await;
        let current = provider.torrent_settings(HASH).await.unwrap();
        for op in [
            TorrentOperation::PrepareDownloadLimit,
            TorrentOperation::PrepareUploadLimit,
        ] {
            provider
                .update_torrent(&current, &patch(), op)
                .await
                .unwrap();
        }
        {
            let mut s = state.lock().unwrap();
            let group = s.writes[0].1[1].clone();
            match change {
                0 => s.groups.get_mut(&group).unwrap()[1] += 1,
                1 => {
                    s.names.insert(HASH.into(), "changed".into());
                }
                2 => {
                    s.rows[0][5] = json!(1);
                    s.rows[0][9] = json!(1);
                }
                _ => s.global[1] += 1,
            }
        }
        assert_eq!(
            provider
                .update_torrent(&current, &patch(), TorrentOperation::ActivateLimits)
                .await
                .unwrap_err()
                .code,
            "torrent_settings_changed"
        );
        assert_eq!(state.lock().unwrap().writes.len(), 2);
    }
}

#[tokio::test]
async fn an_unnamed_torrent_has_no_individual_global_limit_to_copy() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    state.lock().unwrap().names.clear();
    let root = tempdir().unwrap();
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    let current = app.torrent_settings(HASH, None).await.unwrap();
    assert_eq!(current.upload_limit, 0);
    let plan = review(&app, patch()).await;
    app.confirm_torrent_settings(&plan.id, false).await.unwrap();
    let s = state.lock().unwrap();
    assert_eq!(s.groups[&s.names[HASH]], [500 * 1024, -1]);
}

#[tokio::test]
async fn advertised_byte_aliases_preserve_exact_unedited_bytes() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    {
        let mut s = state.lock().unwrap();
        s.methods
            .retain(|v| !["throttle.down", "throttle.up"].contains(&v.as_str()));
        s.methods
            .extend(["throttle.down.max.set".into(), "throttle.up.max.set".into()]);
        s.groups.get_mut("shared").unwrap()[1] = 12345;
    }
    let root = tempdir().unwrap();
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    let plan = review(&app, patch()).await;
    assert!(plan.current.explicit_limits.is_empty());
    app.confirm_torrent_settings(&plan.id, false).await.unwrap();
    let s = state.lock().unwrap();
    assert_eq!(s.groups[&s.names[HASH]], [500 * 1024, 12345]);
    assert_eq!(s.writes[0].1.len(), 2);
}

#[tokio::test]
async fn masked_named_limits_require_explicit_values_without_changing_global_limits() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    state.lock().unwrap().global = [0, 0];
    let root = tempdir().unwrap();
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    let current = app.torrent_settings(HASH, None).await.unwrap();
    assert_eq!(
        current.explicit_limits,
        [
            TorrentOperation::DownloadLimit,
            TorrentOperation::UploadLimit
        ]
    );
    assert!(current
        .warnings
        .contains(&TorrentSettingsWarning::UploadLimitUnobserved));
    assert_eq!(
        app.preview_torrent_settings(HASH, None, &current.revision, patch())
            .await
            .unwrap_err()
            .code,
        "rtorrent_limit_confirmation"
    );
    let plan = review(
        &app,
        TorrentSettingsPatch {
            upload_limit: Some(0),
            ..patch()
        },
    )
    .await;
    let result = app.confirm_torrent_settings(&plan.id, false).await.unwrap();
    assert!(result
        .operations
        .iter()
        .all(|op| op.state == TorrentOperationState::Accepted));
    let s = state.lock().unwrap();
    assert_eq!(s.groups[&s.names[HASH]], [500 * 1024, -1]);
    assert_eq!(s.global, [0, 0]);
    assert_eq!(s.writes.len(), 3);
}

#[tokio::test]
async fn stock_kib_setters_require_explicit_choice_for_inexact_preserved_limits() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    state.lock().unwrap().groups.get_mut("shared").unwrap()[1] = 12345;
    let root = tempdir().unwrap();
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    let current = app.torrent_settings(HASH, None).await.unwrap();
    assert_eq!(current.upload_limit, 13);
    assert!(current
        .warnings
        .contains(&TorrentSettingsWarning::UploadLimitPrecision));
    assert_eq!(
        app.preview_torrent_settings(HASH, None, &current.revision, patch())
            .await
            .unwrap_err()
            .code,
        "rtorrent_limit_confirmation"
    );
    let plan = review(
        &app,
        TorrentSettingsPatch {
            upload_limit: Some(13),
            ..patch()
        },
    )
    .await;
    app.confirm_torrent_settings(&plan.id, false).await.unwrap();
    let s = state.lock().unwrap();
    assert_eq!(s.groups[&s.names[HASH]][1], 13 * 1024);
}

#[tokio::test]
async fn running_torrents_allow_tags_but_require_an_explicit_pause_before_limits() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    {
        let mut s = state.lock().unwrap();
        s.rows[0][5] = json!(1);
        s.rows[0][9] = json!(1);
    }
    let root = tempdir().unwrap();
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    let current = app.torrent_settings(HASH, None).await.unwrap();
    assert!(current
        .warnings
        .contains(&TorrentSettingsWarning::PauseForLimits));
    assert_eq!(
        app.preview_torrent_settings(HASH, None, &current.revision, patch())
            .await
            .unwrap_err()
            .code,
        "rtorrent_pause_required"
    );
    let plan = review(
        &app,
        TorrentSettingsPatch {
            tags: vec!["active".into()],
            ..Default::default()
        },
    )
    .await;
    app.confirm_torrent_settings(&plan.id, false).await.unwrap();
    assert_eq!(state.lock().unwrap().writes.len(), 1);
}

#[tokio::test]
async fn old_gateways_keep_additive_tags_and_do_not_advertise_speed_controls() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    state.lock().unwrap().methods = METHODS.iter().map(|v| (*v).into()).collect();
    let provider = connect(&server).await;
    let current = provider.torrent_settings(HASH).await.unwrap();
    assert_eq!(
        current.capabilities,
        [TorrentOperation::Tags, TorrentOperation::RemoveTags]
    );
    assert_eq!(
        provider
            .torrent_operations(&current, &patch())
            .unwrap_err()
            .code,
        "torrent_settings_unsupported"
    );
    state.lock().unwrap().rows[0][8] = json!("moviepilot,moviepilot-task,fresh external 标签");
    provider
        .update_torrent(
            &current,
            &TorrentSettingsPatch {
                tags: vec!["new".into()],
                ..Default::default()
            },
            TorrentOperation::Tags,
        )
        .await
        .unwrap();
    assert_eq!(
        state.lock().unwrap().rows[0][8],
        "moviepilot,moviepilot-task,fresh external 标签,new"
    );
    let removal = TorrentSettingsPatch {
        remove_tags: Some(vec!["new".into()]),
        ..Default::default()
    };
    provider
        .update_torrent(&current, &removal, TorrentOperation::RemoveTags)
        .await
        .unwrap();
    assert_eq!(
        state.lock().unwrap().rows[0][8],
        "moviepilot,moviepilot-task,fresh external 标签"
    );
    assert!(TorrentSettingsPatch {
        remove_tags: Some(vec!["MoviePilot-task".into()]),
        ..Default::default()
    }
    .validate()
    .is_err());
}

#[tokio::test]
async fn changed_group_global_limit_or_pause_state_rejects_review_before_writes() {
    for change in 0..4 {
        let server = MockServer::start().await;
        let state = advanced(&server).await;
        let root = tempdir().unwrap();
        let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
        let plan = review(&app, patch()).await;
        {
            let mut s = state.lock().unwrap();
            match change {
                0 => {
                    s.names.insert(HASH.into(), "another".into());
                }
                1 => s.global[0] += 1,
                2 => {
                    s.rows[0][5] = json!(1);
                    s.rows[0][9] = json!(1);
                }
                _ => s.groups.get_mut("shared").unwrap()[1] += 1,
            }
        }
        assert_eq!(
            app.confirm_torrent_settings(&plan.id, false)
                .await
                .unwrap_err()
                .code,
            "torrent_settings_changed"
        );
        assert!(state.lock().unwrap().writes.is_empty());
    }
}

#[tokio::test]
async fn failed_preparation_skips_activation_and_keeps_independent_tag_results() {
    for failure in ["throttle.down", "throttle.up"] {
        let server = MockServer::start().await;
        let state = advanced(&server).await;
        state.lock().unwrap().fail = Some(failure.into());
        let root = tempdir().unwrap();
        let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
        let plan = review(
            &app,
            TorrentSettingsPatch {
                tags: vec!["independent".into()],
                ..patch()
            },
        )
        .await;
        let result = app.confirm_torrent_settings(&plan.id, false).await.unwrap();
        assert_eq!(result.operations[2].state, TorrentOperationState::Skipped);
        assert_eq!(result.operations[3].state, TorrentOperationState::Accepted);
        let s = state.lock().unwrap();
        assert_eq!(s.names[HASH], "shared");
        assert_eq!(
            s.writes.iter().filter(|(name, _)| name == failure).count(),
            1
        );
        assert!(s
            .writes
            .iter()
            .all(|(name, _)| name != "d.throttle_name.set"));
    }
}

#[tokio::test]
async fn ambiguous_activation_is_not_rolled_back_or_replayed_after_restart() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    {
        let mut s = state.lock().unwrap();
        s.fail = Some("d.throttle_name.set".into());
        s.apply_failed = true;
    }
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let app = engine(root.path(), &server, vault.clone());
    let plan = review(&app, patch()).await;
    assert_eq!(
        app.confirm_torrent_settings(&plan.id, false)
            .await
            .unwrap()
            .operations[2]
            .state,
        TorrentOperationState::Review
    );
    drop(app);
    let app = Engine::with_vault(root.path(), vault).unwrap();
    let result = app.confirm_torrent_settings(&plan.id, false).await.unwrap();
    assert_eq!(result.operations[2].state, TorrentOperationState::Review);
    let s = state.lock().unwrap();
    assert_ne!(s.names[HASH], "shared");
    assert_eq!(s.writes.len(), 3);
}

#[tokio::test]
async fn cancelled_preparation_recovers_each_step_without_activating_or_replaying() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    state.lock().unwrap().delay = Some("throttle.up".into());
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let app = engine(root.path(), &server, vault.clone());
    let plan = review(&app, patch()).await;
    let worker = app.clone();
    let review_id = plan.id.clone();
    let handle =
        tokio::spawn(async move { worker.confirm_torrent_settings(&review_id, false).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while state.lock().unwrap().writes.len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    handle.abort();
    let _ = handle.await;
    let result = app.check_torrent_settings(&plan.id).await.unwrap();
    assert_eq!(result.operations[0].state, TorrentOperationState::Accepted);
    assert_eq!(result.operations[1].state, TorrentOperationState::Review);
    assert_eq!(result.operations[2].state, TorrentOperationState::Skipped);
    drop(app);
    let app = Engine::with_vault(root.path(), vault).unwrap();
    app.confirm_torrent_settings(&plan.id, false).await.unwrap();
    let s = state.lock().unwrap();
    assert_eq!(s.names[HASH], "shared");
    assert_eq!(s.writes.len(), 2);
}

#[tokio::test]
async fn a_failed_preparation_checkpoint_stops_before_activation_and_recovers_intents() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let app = engine(root.path(), &server, vault.clone());
    let plan = review(&app, patch()).await;
    {
        let mut fixture = state.lock().unwrap();
        fixture.engine = Some(Arc::downgrade(&app));
        fixture.fail_checkpoint_after = Some("throttle.up".into());
    }
    let error = app
        .confirm_torrent_settings(&plan.id, false)
        .await
        .unwrap_err();
    assert_eq!(error.code, "database");
    app.db.inject_failure(None);
    assert_eq!(state.lock().unwrap().writes.len(), 2);
    drop(app);
    let app = Engine::with_vault(root.path(), vault).unwrap();
    let result = app.check_torrent_settings(&plan.id).await.unwrap();
    assert_eq!(result.operations[0].state, TorrentOperationState::Accepted);
    assert_eq!(result.operations[1].state, TorrentOperationState::Review);
    assert_eq!(result.operations[2].state, TorrentOperationState::Skipped);
    let fixture = state.lock().unwrap();
    assert_eq!(fixture.writes.len(), 2);
    assert_eq!(fixture.names[HASH], "shared");
}
