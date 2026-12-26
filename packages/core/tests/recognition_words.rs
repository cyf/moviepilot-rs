use moviepilot_core::{models::*, recognize::words::Words, vault::Vault, AppError, Engine, Result};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::tempdir;
use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

fn words(lines: &[&str]) -> Words {
    Words::new(&lines.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap()
}
#[test]
fn ordered_masking_replacements_captures_and_comments_preserve_raw_input() {
    let original = "[Noise]Alias.S01E02.1080p.WEB-DL";
    let parser = words(&[
        "# ignored",
        r"\[Noise\]",
        r"Alias => Original",
        r"Original => A Film",
        r"S(?P<season>\d+)E(\d+) => S\g<season>E\2",
    ]);
    let result = parser.preview(original, "Subtitle").unwrap();
    assert_eq!(result.title, "A Film.S01E02.1080p.WEB-DL");
    assert_eq!(result.applied_lines, [2, 3, 4, 5]);
    assert_eq!(result.recognition.title, "A Film");
    assert_eq!(result.recognition.episodes, [2]);
    assert_eq!(result.description, "Subtitle");
    assert_eq!(original, "[Noise]Alias.S01E02.1080p.WEB-DL");
    assert_eq!(
        words(&["(?<=Alias)\\. => "])
            .preview(original, "")
            .unwrap()
            .title,
        "[Noise]AliasS01E02.1080p.WEB-DL"
    );
    assert_eq!(
        words(&["X =>   Word  "]).preview("X", "").unwrap().title,
        "  Word  "
    );
    assert_eq!(
        words(&[r"(?i)alias => $1\g<0>"])
            .preview("ALIAS", "")
            .unwrap()
            .title,
        "$1ALIAS"
    );
}
#[test]
fn offsets_use_arithmetic_precedence_padding_chinese_and_original_spans() {
    for (expression, expected) in [
        ("EP-1", "011"),
        ("(EP+2)*2//3", "009"),
        ("EP/5", "002"),
        ("EP%5+1", "003"),
        ("-(-EP)+1", "013"),
    ] {
        let parser = words(&[&format!(r"S01E <> \.1080p >> {expression}")]);
        let result = parser.preview("Show.S01E012.1080p", "").unwrap();
        assert_eq!(result.title, format!("Show.S01E{expected}.1080p"));
    }
    let result = words(&[r"S01E <> \.1080p >> EP+1"])
        .preview("Show.S01E01E02.1080p", "")
        .unwrap();
    assert_eq!(result.recognition.episodes, [2, 3]);
    let result = words(&["季第 <> 集 >> EP+1"])
        .preview("剧集.第一季第九十九集.1080p", "")
        .unwrap();
    assert!(result.title.contains("第一季第一百集"));
    assert_eq!(result.recognition.season, Some(1));
    assert_eq!(result.recognition.episodes, [100]);
}
#[test]
fn combined_rules_shift_only_after_replacement_and_support_subtitle_episodes() {
    let parser = words(&[r"Alias => Show && S01E <> \.1080p >> EP-1"]);
    assert_eq!(
        parser
            .preview("Alias.S01E12.1080p", "")
            .unwrap()
            .recognition
            .episodes,
        [11]
    );
    assert_eq!(
        parser
            .preview("Other.S01E12.1080p", "")
            .unwrap()
            .recognition
            .episodes,
        [12]
    );
    let parser = words(&["Link Click => 时光代理人 && 时光代理人 <> 第 >> EP+1"]);
    let result = parser
        .preview("Link Click.S03.2021.2160p", "第三季 | 第06集")
        .unwrap();
    assert_eq!(result.description, "第三季 | 第07集");
    assert_eq!(result.recognition.season, Some(3));
    assert_eq!(result.recognition.episodes, [7]);
    assert_eq!(result.applied_lines, [1]);
}

#[test]
fn subtitle_offsets_preserve_ranges_and_do_not_shift_episode_count_summaries() {
    let parser = words(&["Alias => Show && Show <> marker >> EP+1"]);
    for (subtitle, expected, episodes) in [
        ("第九十九話 marker", "第一百話 marker", vec![100]),
        ("Episode 003 marker", "Episode 004 marker", vec![4]),
        ("EP003 marker", "EP004 marker", vec![4]),
        ("[01-03Fin] marker", "[02-04Fin] marker", vec![2, 3, 4]),
        (
            "第 01 集 - 第 03 集 marker",
            "第 02 集 - 第 04 集 marker",
            vec![2, 3, 4],
        ),
        (
            "第 一 至 三 話 marker",
            "第 二 至 四 話 marker",
            vec![2, 3, 4],
        ),
        ("全12集 marker", "全12集 marker", vec![]),
        ("全 12 集 marker", "全 12 集 marker", vec![]),
        ("12集全 marker", "12集全 marker", vec![]),
    ] {
        let result = parser.preview("Alias.S01.1080p", subtitle).unwrap();
        assert_eq!(result.description, expected);
        assert_eq!(result.recognition.episodes, episodes);
    }
}
#[test]
fn explicit_subtitle_episode_prefixes_work_without_a_season() {
    let parser = words(&[]);
    let preview = parser
        .preview("Show 1080p", " 第 03 集 - 第 05 集")
        .unwrap();
    assert_eq!(preview.recognition.title, "Show");
    assert_eq!(preview.recognition.season, None);
    assert_eq!(preview.recognition.episodes, [3, 4, 5]);
    for description in [
        "全 12 集",
        "第 01 集全",
        "第 05 集 - 第 03 集",
        "第 03 集 / 第 05 集",
    ] {
        assert!(parser
            .preview("Show 1080p", description)
            .unwrap()
            .recognition
            .episodes
            .is_empty());
    }
}

#[test]
fn subtitle_episode_fallback_preserves_season_conflicts() {
    let parser = words(&[]);
    for (title, subtitle) in [
        ("Show S01 S02 1080p", "第 1 集"),
        ("Show S01 1080p", "第 二 季 第 1 集"),
    ] {
        let recognition = parser.preview(title, subtitle).unwrap().recognition;
        assert_eq!(recognition.season_conflict, Some(true));
        assert!(recognition.episodes.is_empty());
        assert_eq!(recognition.season, None);
    }
}

#[test]
fn subtitle_exclusions_do_not_supply_seasons_or_episodes() {
    let parser = words(&[]);
    for description in [
        "转载 不包含 第二季",
        "某剧 不含第2季",
        "某剧 不包括 第二季第3集",
    ] {
        let preview = parser.preview("Show 1080p", description).unwrap();
        assert_eq!(preview.description, description);
        assert_eq!(preview.recognition.season, None);
        assert!(preview.recognition.episodes.is_empty());
    }
    let recognition = parser
        .preview("Show S01 1080p", "某剧 不含第13集")
        .unwrap()
        .recognition;
    assert!(recognition.episodes.is_empty());
    let recognition = parser
        .preview(
            "Show S01 1080p",
            "第一季 第1至3集 不包含第二季 不含第4集至第7集",
        )
        .unwrap()
        .recognition;
    assert_eq!(recognition.season, Some(1));
    assert_eq!(recognition.episodes, [1, 2, 3]);
}

#[test]
fn invalid_rules_and_offsets_fail_with_bounded_structured_errors() {
    for line in [
        "[ => X",
        r"(A) => \2",
        r"A => \g<unknown>",
        "E <> end >> EP**2",
        "E <> end >> __import__('os')",
        "E <> end >> 2EP",
        "E <> end >> EP(2)",
    ] {
        assert!(Words::new(&[line.into()]).is_err(), "{line}");
    }
    for expression in ["EP-20", "EP/0", "EP+999", "999999999*999999999"] {
        assert_eq!(
            words(&[&format!("E <> end >> {expression}")])
                .preview("E12end", "")
                .unwrap_err()
                .code,
            "recognition_offset"
        );
    }
    assert!(Words::new(&vec!["# comment".into(); 129]).is_err());
    assert!(Words::new(&["X".repeat(4001)]).is_err());
    assert_eq!(
        words(&[]).preview(&"A".repeat(32769), "").unwrap_err().code,
        "recognition_limit"
    );
    assert_eq!(
        words(&["A => AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"])
            .preview(&"A".repeat(1024), "")
            .unwrap_err()
            .code,
        "recognition_limit"
    );
    let mut snapshot = words(&["Alias => Film"]).snapshot();
    snapshot.version += 1;
    assert_eq!(
        Words::from_snapshot(&snapshot).err().unwrap().code,
        "recognition_changed"
    );
    assert_eq!(
        words(&[r"^(a|aa)+\1$"])
            .preview(&format!("{}!", "a".repeat(64)), "")
            .unwrap_err()
            .code,
        "recognition_limit"
    );
}

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing isolated secret"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn media() -> Media {
    serde_json::from_value(json!({"id":42,"kind":"tv","title":"Show","original_title":"Show","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8})).unwrap()
}
fn sub(custom: &[&str]) -> Subscription {
    serde_json::from_value(json!({"id":"","media":media(),"query":"Show","min_seeders":0,"required":"Alias","excluded":"","enabled":true,"last_run":null,"season":1,"end_episode":3,"custom_words":custom})).unwrap()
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
    settings.recognition_words = vec!["Alias => Show".into()];
    engine.save_settings(settings).unwrap();
    engine.set_secret("prowlarr_key", "isolated-key").unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .set_secret("qbittorrent_password", &password)
        .unwrap();
    Mock::given(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"guid":"one","title":"Alias.2026.S01E01.1080p.WEB-DL","indexer":"Fixture","downloadUrl":"magnet:?xt=urn:btih:1111111111111111111111111111111111111111","protocol":"torrent","size":100,"seeders":10}]))).mount(server).await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(server)
        .await;
    engine
}
#[tokio::test]
async fn global_and_subscription_words_persist_and_validate_before_replacing_saved_state() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(root.path(), &server, vault.clone()).await;
    engine
        .save_subscription(sub(&["Alias => Different Show"]))
        .unwrap();
    let saved = engine.subscriptions().unwrap().remove(0);
    let mut invalid = saved.clone();
    invalid.custom_words = vec!["[".into()];
    assert_eq!(
        engine.save_subscription(invalid).unwrap_err().code,
        "recognition_words"
    );
    let mut settings = engine.settings().unwrap();
    settings.recognition_words = vec!["[".into()];
    assert!(engine.save_settings(settings).is_err());
    let reopened = Engine::with_vault(root.path(), vault).unwrap();
    assert_eq!(
        reopened.subscriptions().unwrap()[0].custom_words,
        saved.custom_words
    );
    assert_eq!(
        reopened.settings().unwrap().recognition_words,
        ["Alias => Show"]
    );
    let preview = reopened
        .preview_recognition(&RecognitionPreviewRequest {
            title: "Alias.S01E01".into(),
            inherit: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(preview.recognition.title, "Show");
    let preview = reopened
        .preview_recognition(&RecognitionPreviewRequest {
            title: "Alias.S01E01".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(preview.recognition.title, "Alias");
}
#[tokio::test]
async fn subscriptions_apply_aliases_without_rewriting_text_filters_and_retain_task_snapshots() {
    for override_words in [false, true] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let vault = Arc::new(MemoryVault::default());
        let engine = setup(root.path(), &server, vault.clone()).await;
        if override_words {
            let mut settings = engine.settings().unwrap();
            settings.recognition_words = vec!["Alias => Wrong Show".into()];
            engine.save_settings(settings).unwrap();
        }
        Mock::given(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .expect(1)
            .mount(&server)
            .await;
        engine
            .save_subscription(sub(if override_words {
                &["Alias => Show"]
            } else {
                &[]
            }))
            .unwrap();
        engine.run_subscriptions(true).await.unwrap();
        let acquisition = engine.acquisitions().unwrap().remove(0);
        assert_eq!(acquisition.recognition.title, "Show");
        assert!(acquisition.release_title.starts_with("Alias."));
        assert_eq!(
            acquisition.scope,
            AcquisitionScope::Episodes {
                season: 1,
                episodes: vec![1]
            }
        );
        let task = engine.download_history().unwrap().tasks.remove(0);
        assert_eq!(
            task.recognition_rules.as_ref().unwrap().words,
            ["Alias => Show"]
        );
        let mut settings = engine.settings().unwrap();
        settings.recognition_words = vec!["Alias => Other".into()];
        engine.save_settings(settings).unwrap();
        let reopened = Engine::with_vault(root.path(), vault).unwrap();
        reopened.run_subscriptions(true).await.unwrap();
        assert_eq!(reopened.download_history().unwrap().tasks.len(), 1);
        assert_eq!(
            reopened.download_history().unwrap().tasks[0].recognition_rules,
            task.recognition_rules
        );
    }
}
#[tokio::test]
async fn edits_during_authentication_block_inherited_rules_but_not_explicit_overrides() {
    for explicit in [false, true] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = setup(root.path(), &server, Arc::new(MemoryVault::default())).await;
        Mock::given(path("/api/v2/auth/login"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string("Ok.")
                    .set_delay(Duration::from_millis(300)),
            )
            .with_priority(1)
            .mount(&server)
            .await;
        Mock::given(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .expect(u64::from(explicit))
            .mount(&server)
            .await;
        engine
            .save_subscription(sub(if explicit { &["Alias => Show"] } else { &[] }))
            .unwrap();
        let running = engine.clone();
        let work = tokio::spawn(async move { running.run_subscriptions(true).await });
        for _ in 0..100 {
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
        assert!(server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .any(|r| r.url.path() == "/api/v2/auth/login"));
        let mut settings = engine.settings().unwrap();
        settings.recognition_words = vec!["Alias => Other".into()];
        engine.save_settings(settings).unwrap();
        let result = work.await.unwrap();
        result.unwrap();
        if !explicit {
            assert!(engine.dashboard().unwrap().recent_jobs.iter().any(|job| {
                job.subscription_search.as_ref().is_some_and(|search| {
                    search.error_code.as_deref() == Some("recognition_changed")
                })
            }));
            assert_eq!(
                engine.download_history().unwrap().tasks[0].state,
                DownloadTaskState::Failed
            );
        }
    }
}

#[tokio::test]
async fn rss_uses_subscription_words_and_deduplicates_after_restart() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(root.path(), &server, vault.clone()).await;
    let mut settings = engine.settings().unwrap();
    settings.recognition_words = vec!["Alias => Wrong Show".into()];
    engine.save_settings(settings).unwrap();
    let mut subscription = sub(&["Alias => Show", r"S01E <> \.1080p >> EP+1"]);
    subscription.source = SubscriptionSource::Rss;
    engine.save_subscription(subscription).unwrap();
    Mock::given(path("/rss")).respond_with(ResponseTemplate::new(200).set_body_string("<rss><channel><item><title>Alias.2026.S01E01.1080p.WEB-DL</title><enclosure url=\"magnet:?xt=urn:btih:1111111111111111111111111111111111111111\"/></item></channel></rss>")).mount(&server).await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    let feed = serde_json::from_value(json!({"id":"","name":"Fixture","enabled":true,"interval_minutes":15,"last_run":null,"last_error":null})).unwrap();
    engine
        .save_rss_feed(feed, Some(&format!("{}/rss", server.uri())))
        .unwrap();
    engine.run_rss(true).await.unwrap();
    let acquisition = engine.acquisitions().unwrap().remove(0);
    assert_eq!(acquisition.recognition.episodes, [2]);
    assert!(acquisition.release_title.starts_with("Alias."));
    drop(engine);
    let reopened = Engine::with_vault(root.path(), vault).unwrap();
    reopened.run_rss(true).await.unwrap();
    assert_eq!(reopened.download_history().unwrap().tasks.len(), 1);
    assert_eq!(
        reopened.download_history().unwrap().tasks[0]
            .recognition_rules
            .as_ref()
            .unwrap()
            .words
            .len(),
        2
    );
}

#[tokio::test]
async fn a_late_offset_error_rejects_the_entire_candidate_batch_before_any_submission() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::new(MemoryVault::default())).await;
    Mock::given(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        {"guid":"first","title":"Alias.2026.S01E03.1080p.WEB-DL","downloadUrl":"magnet:?xt=urn:btih:1111111111111111111111111111111111111111","protocol":"torrent","size":100,"seeders":10},
        {"guid":"second","title":"Alias.2026.S01E01.1080p.WEB-DL","downloadUrl":"magnet:?xt=urn:btih:2222222222222222222222222222222222222222","protocol":"torrent","size":100,"seeders":10}
    ]))).with_priority(1).mount(&server).await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    engine
        .save_subscription(sub(&["Alias => Show", r"S01E <> \.1080p >> EP-2"]))
        .unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert!(engine.download_history().unwrap().tasks.is_empty());
    assert!(engine.acquisitions().unwrap().is_empty());
    assert!(engine.dashboard().unwrap().recent_jobs.iter().any(|j| j
        .subscription_search
        .as_ref()
        .is_some_and(|s| s.error_code.as_deref() == Some("recognition_offset"))));
}

#[tokio::test]
async fn completed_downloads_and_saved_previews_keep_accepted_episode_rules_across_edits_and_restart(
) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(root.path(), &server, vault.clone()).await;
    let completed = root.path().join("Completed");
    std::fs::create_dir(&completed).unwrap();
    let filename = "Alias.2026.S01E01.1080p.mkv";
    let source = completed.join(filename);
    std::fs::write(&source, b"preserved episode contents").unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = root.path().join("Library").to_string_lossy().into_owned();
    settings.path_mappings = vec![PathMapping {
        remote: "/remote".into(),
        local: completed.to_string_lossy().into_owned(),
    }];
    engine.save_settings(settings).unwrap();
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    engine
        .save_subscription(sub(&["Alias => Show", r"S01E <> \.1080p >> EP+1"]))
        .unwrap();
    engine.run_subscriptions(true).await.unwrap();
    let task = engine.download_history().unwrap().tasks.remove(0);
    let mut subscription = engine.subscriptions().unwrap().remove(0);
    subscription.custom_words = vec![r"S01E <> \.1080p >> EP+10".into()];
    engine.save_subscription(subscription).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.recognition_words = vec![r"S01E <> \.1080p >> EP+20".into()];
    engine.save_settings(settings).unwrap();
    drop(engine);
    let reopened = Engine::with_vault(root.path(), vault).unwrap();
    Mock::given(path("/api/v2/torrents/info")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"hash":"1111111111111111111111111111111111111111","name":filename,"state":"uploading","progress":1,"category":"moviepilot","tags":task.reference,"content_path":format!("/remote/{filename}")}]))).mount(&server).await;
    reopened.reconcile_downloads().await.unwrap();
    assert_eq!(
        reopened.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Completed
    );
    let plan = reopened
        .preview_organization("1111111111111111111111111111111111111111", media())
        .await
        .unwrap();
    assert!(plan.entries[0].destination.contains("S01E02"), "{plan:?}");
    let mut settings = reopened.settings().unwrap();
    settings.recognition_words.clear();
    reopened.save_settings(settings).unwrap();
    reopened.execute_organization(&plan.id).await.unwrap();
    let items = reopened.db.list::<LibraryItem>("library").unwrap();
    assert_eq!(items[0].recognition.as_ref().unwrap().episodes, [2]);
    assert_eq!(
        std::fs::read(&source).unwrap(),
        b"preserved episode contents"
    );
    assert_eq!(
        std::fs::read(&plan.entries[0].destination).unwrap(),
        b"preserved episode contents"
    );
    // Two tracked identities for the same torrent may not silently pick different
    // rules, including an older task that was accepted before snapshots existed.
    let mut legacy = reopened.download_history().unwrap().tasks.remove(0);
    legacy.id = "legacy-same-torrent".into();
    legacy.recognition_rules = None;
    reopened
        .db
        .put("download_tasks", &legacy.id, &legacy)
        .unwrap();
    assert_eq!(
        reopened
            .preview_organization("1111111111111111111111111111111111111111", media())
            .await
            .unwrap_err()
            .code,
        "recognition_changed"
    );
}

#[tokio::test]
async fn library_scans_apply_global_rules_without_renaming_source_files() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let library = root.path().join("Library");
    std::fs::create_dir(&library).unwrap();
    let source = library.join("Alias.S01E01.1080p.mkv");
    std::fs::write(&source, b"source").unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.recognition_words = vec!["Alias => Show".into(), r"S01E <> \.1080p >> EP+10".into()];
    engine.save_settings(settings).unwrap();
    engine.scan_library().await.unwrap();
    let files = engine.library_inventory().unwrap().files;
    assert_eq!(files[0].recognition.title, "Show");
    assert_eq!(files[0].recognition.episodes, [11]);
    assert_eq!(std::fs::read(source).unwrap(), b"source");
}
