use moviepilot_core::{models::*, organize, vault::Vault, Engine, Result};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("isolated-test-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}
fn media(kind: &str) -> Media {
    serde_json::from_value(json!({"id":42,"kind":kind,"title":"A Film","original_title":"A Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":0})).unwrap()
}
fn write(root: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    path
}
fn subtitles(plan: &OrganizationPlan) -> Vec<&OrganizationEntry> {
    plan.entries
        .iter()
        .filter(|e| e.kind == OrganizationFileKind::Subtitle)
        .collect()
}
fn reason(plan: &OrganizationPlan, expected: &str) -> bool {
    plan.localized_warnings.iter().any(|warning| {
        let value = serde_json::to_value(warning).unwrap();
        value["kind"] == "subtitle_skipped" && value["reason"] == expected
    })
}
async fn setup(root: &Path, source: &Path, kind: &str) -> Arc<Engine> {
    setup_with_words(root, source, kind, &[]).await
}
async fn setup_with_words(root: &Path, source: &Path, kind: &str, words: &[&str]) -> Arc<Engine> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"hash":"1111111111111111111111111111111111111111","name":"Release","progress":1.0,"state":"uploading","content_path":source.to_string_lossy(),"category":"moviepilot"}]))).mount(&server).await;
    let engine = Engine::with_vault(&root.join("data"), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.qbittorrent_url = server.uri();
    settings.library_path = root.join("library").to_string_lossy().into();
    settings.recognition_words = words.iter().map(|word| word.to_string()).collect();
    engine.save_settings(settings).unwrap();
    // Save a real service preview while the downloader contract fixture is alive.
    engine
        .preview_organization("1111111111111111111111111111111111111111", media(kind))
        .await
        .unwrap();
    engine
}

#[tokio::test]
async fn custom_recognition_words_are_captured_for_subtitle_association_and_execution() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "Alias.S01E02.1080p.WEB-DL.mkv", b"video");
    write(root.path(), "Show.S01E02.zh-Hans.srt", b"subtitle");
    let engine = setup_with_words(root.path(), &source, "tv", &["Alias => Show"]).await;
    let plan = saved(&engine);
    assert_eq!(subtitles(&plan).len(), 1, "{plan:?}");
    let mut settings = engine.settings().unwrap();
    settings.recognition_words = vec!["Alias => Different".into()];
    engine.save_settings(settings).unwrap();
    engine.execute_organization(&plan.id).await.unwrap();
    let item = engine.db.list::<LibraryItem>("library").unwrap().remove(0);
    assert_eq!(item.recognition.unwrap().title, "Show");
    assert_eq!(
        fs::read(&subtitles(&plan)[0].destination).unwrap(),
        b"subtitle"
    );
}

#[tokio::test]
async fn legacy_video_entries_remain_readable_and_invalid_associations_are_rejected() {
    let legacy: OrganizationEntry = serde_json::from_value(
        json!({"source":"Release.mkv","destination":"movie.mkv","size":1,"collision":false}),
    )
    .unwrap();
    assert_eq!(legacy.kind, OrganizationFileKind::Video);
    assert!(legacy.video_source.is_none());
    let root = tempdir().unwrap();
    let source = write(root.path(), "Release.mkv", b"video");
    write(root.path(), "Release.en.srt", b"subtitle");
    let engine = setup(root.path(), &source, "movie").await;
    let mut value = engine
        .db
        .list::<serde_json::Value>("plans")
        .unwrap()
        .remove(0);
    value["plan"]["entries"][1]["video_source"] = json!("not-a-selected-video");
    let plan: OrganizationPlan = serde_json::from_value(value["plan"].clone()).unwrap();
    engine.db.put("plans", &plan.id, &value).unwrap();
    assert_eq!(
        engine
            .execute_organization(&plan.id)
            .await
            .unwrap_err()
            .code,
        "validation"
    );
    assert!(!Path::new(&plan.entries[0].destination).exists());
}
fn saved(engine: &Engine) -> OrganizationPlan {
    let value = engine
        .db
        .list::<serde_json::Value>("plans")
        .unwrap()
        .remove(0);
    serde_json::from_value(value["plan"].clone()).unwrap()
}

#[test]
fn same_stem_formats_languages_unicode_and_flags_inherit_video_destination() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "Release.mkv", b"video");
    for extension in [
        "srt", "ass", "ssa", "sup", "vtt", "sub", "idx", "smi", "sami", "ttml", "dfxp",
    ] {
        write(
            root.path(),
            &format!("Release.English.{extension}"),
            b"subtitle",
        );
    }
    for name in [
        "Release.简体.default.srt",
        "Release.zh_Hans.forced.ass",
        "Release.zh_CN.cc.srt",
        "Release.繁體中文.sdh.srt",
        "Release.en.commentary.srt",
    ] {
        write(root.path(), name, "字幕".as_bytes());
    }
    let library = root.path().join("library");
    let plan = organize::preview(&source, &library, &media("movie")).unwrap();
    assert_eq!(plan.entries.len(), 17);
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    for entry in subtitles(&plan) {
        assert_eq!(entry.video_source.as_deref(), source.to_str());
        assert!(!entry.collision, "{entry:?}");
        let name = Path::new(&entry.destination)
            .file_name()
            .unwrap()
            .to_str()
            .unwrap();
        assert!(name.starts_with("A Film (2026)."));
    }
    for ending in [
        "zh-Hans.default.srt",
        "zh-Hans.forced.ass",
        "zh-Hans.cc.srt",
        "zh-Hant.sdh.srt",
        "en.commentary.srt",
    ] {
        assert!(
            subtitles(&plan)
                .iter()
                .any(|e| e.destination.ends_with(ending)),
            "{ending}"
        );
    }
    assert!(!library.exists());
}

#[test]
fn single_video_uses_siblings_for_ownership_without_selecting_them() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "Release.mkv", b"one");
    let other = write(root.path(), "Release.Extended.mkv", b"two");
    write(root.path(), "Release.en.srt", b"one");
    write(root.path(), "Release.Extended.en.srt", b"two");
    write(root.path(), "ReleaseTwo.en.srt", b"unmatched");
    write(root.path(), "Subs/English.srt", b"ambiguous");
    let plan = organize::preview(&source, &root.path().join("library"), &media("movie")).unwrap();
    assert_eq!(plan.entries.len(), 2, "{plan:?}");
    assert_eq!(
        subtitles(&plan)[0].source,
        root.path().join("Release.en.srt").to_string_lossy()
    );
    assert!(reason(&plan, "ambiguous"));
    assert!(!plan
        .entries
        .iter()
        .any(|e| e.source == other.to_string_lossy()));
}

#[test]
fn subtitle_folders_keep_language_and_video_named_ownership() {
    for (relative, ending) in [
        ("Subs/English.srt", ".en.srt"),
        ("Subtitles/Release/English.forced.srt", ".en.forced.srt"),
        ("Subs/en/Release.srt", ".en.srt"),
        ("Subs/zh_Hans/Release.srt", ".zh-Hans.srt"),
        ("Subtitles/zh_TW/Release.srt", ".zh-Hant.srt"),
        ("Subtitles/简体/Release.default.srt", ".default.zh-Hans.srt"),
    ] {
        let root = tempdir().unwrap();
        let source = write(root.path(), "Release.mkv", b"one");
        write(root.path(), relative, b"sub");
        let plan =
            organize::preview(&source, &root.path().join("library"), &media("movie")).unwrap();
        assert_eq!(subtitles(&plan).len(), 1, "{relative}: {plan:?}");
        assert!(
            subtitles(&plan)[0].destination.ends_with(ending),
            "{plan:?}"
        );
    }
    let root = tempdir().unwrap();
    let source = write(root.path(), "One.mkv", b"one");
    write(root.path(), "Two.mkv", b"two");
    write(root.path(), "Subs/One/English.srt", b"one");
    write(root.path(), "Subs/Two/English.srt", b"two");
    let plan = organize::preview(&source, &root.path().join("library"), &media("movie")).unwrap();
    assert_eq!(subtitles(&plan).len(), 1);
    assert!(subtitles(&plan)[0].source.contains("One"));
}

#[test]
fn recognition_matches_exact_episode_sets_and_rejects_ambiguous_editions() {
    let root = tempdir().unwrap();
    write(root.path(), "Show.S01E02E04.1080p.WEB-DL.mkv", b"video");
    write(root.path(), "Show.S01E02E04.zh-Hans.srt", b"matched");
    write(root.path(), "Show.S01E02E03.en.srt", b"different");
    let source = root.path();
    let plan = organize::preview(source, &root.path().join("library"), &media("tv")).unwrap();
    assert_eq!(subtitles(&plan).len(), 1, "{plan:?}");
    assert!(subtitles(&plan)[0]
        .destination
        .ends_with("S01E02E04.zh-Hans.srt"));
    assert!(reason(&plan, "unmatched"));
    write(source, "Show.S01E02E04.2160p.WEB-DL.mkv", b"second edition");
    let plan = organize::preview(source, &root.path().join("library"), &media("tv")).unwrap();
    assert!(subtitles(&plan).is_empty());
    assert!(reason(&plan, "ambiguous"));
}

#[test]
fn longest_exact_stem_owns_its_companion() {
    let root = tempdir().unwrap();
    write(root.path(), "Release.mkv", b"one");
    let extended = write(root.path(), "Release.Extended.mkv", b"two");
    write(root.path(), "Release.Extended.en.srt", b"subtitle");
    let plan =
        organize::preview(root.path(), &root.path().join("library"), &media("movie")).unwrap();
    assert_eq!(subtitles(&plan).len(), 1);
    assert_eq!(
        subtitles(&plan)[0].video_source.as_deref(),
        extended.to_str()
    );
}

#[test]
fn vobsub_requires_complete_pair_while_text_sub_is_independent() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "Release.mkv", b"video");
    write(root.path(), "Release.en.idx", b"index");
    write(root.path(), "Release.fr.sub", &[0, 0, 1, 0xba, 2]);
    write(root.path(), "Release.de.sub", b"{1}{25}text");
    let plan = organize::preview(&source, &root.path().join("library"), &media("movie")).unwrap();
    assert_eq!(subtitles(&plan).len(), 1);
    assert!(subtitles(&plan)[0].source.ends_with(".de.sub"));
    assert_eq!(plan.localized_warnings.len(), 2);
    assert!(reason(&plan, "missing_pair"));
    write(root.path(), "Release.en.sub", &[0, 0, 1, 0xba, 2]);
    write(root.path(), "Release.fr.idx", b"index");
    let plan = organize::preview(&source, &root.path().join("library"), &media("movie")).unwrap();
    assert_eq!(subtitles(&plan).len(), 5);
    assert!(plan.warnings.is_empty());
}

#[test]
fn normalized_language_and_existing_destination_collisions_are_visible() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "Release.mkv", b"video");
    write(root.path(), "Release.en.srt", b"one");
    write(root.path(), "Release.English.srt", b"two");
    let library = root.path().join("library");
    let plan = organize::preview(&source, &library, &media("movie")).unwrap();
    assert_eq!(subtitles(&plan).len(), 2);
    assert_eq!(subtitles(&plan).iter().filter(|e| e.collision).count(), 1);
    let dest = Path::new(&subtitles(&plan)[0].destination);
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::write(dest, b"existing").unwrap();
    let plan = organize::preview(&source, &library, &media("movie")).unwrap();
    assert!(subtitles(&plan).iter().all(|e| e.collision));
    assert_eq!(fs::read(dest).unwrap(), b"existing");
}

#[test]
fn oversized_and_nonportable_companions_are_warned_and_left_at_source() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "Release.mkv", b"video");
    let huge = fs::File::create(root.path().join("Release.en.sup")).unwrap();
    huge.set_len(256 * 1024 * 1024 + 1).unwrap();
    write(
        root.path(),
        &format!("Release.{}.srt", "a".repeat(230)),
        b"long",
    );
    let plan = organize::preview(&source, &root.path().join("library"), &media("movie")).unwrap();
    assert!(subtitles(&plan).is_empty());
    assert!(reason(&plan, "too_large"));
    assert!(reason(&plan, "unsafe_name"));
}

#[test]
fn traversal_is_bounded_and_linked_subtitle_directories_are_excluded() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "input/Release.mkv", b"video");
    let outside = root.path().join("outside");
    write(&outside, "Release.en.srt", b"outside");
    let link = source.parent().unwrap().join("Subs");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        assert!(std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .creation_flags(0x08000000)
            .output()
            .unwrap()
            .status
            .success());
    }
    let plan = organize::preview(&source, &root.path().join("library"), &media("movie")).unwrap();
    assert_eq!(plan.entries.len(), 1);
    let deep = root.path().join("deep");
    write(&deep, &format!("{}Release.mkv", "a/".repeat(21)), b"video");
    assert_eq!(
        organize::preview(&deep, &root.path().join("library"), &media("movie"))
            .unwrap_err()
            .code,
        "organization_limit"
    );
}

#[tokio::test]
async fn service_execution_journals_companions_without_library_items_and_preserves_bytes() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "Release.mkv", b"video");
    let sub = write(root.path(), "Release.简体.forced.srt", "字幕\n".as_bytes());
    let engine = setup(root.path(), &source, "movie").await;
    let plan = saved(&engine);
    assert_eq!(plan.entries.len(), 2);
    drop(engine);
    let engine = Engine::with_vault(&root.path().join("data"), Arc::new(TestVault)).unwrap();
    assert_eq!(
        engine.execute_organization(&plan.id).await.unwrap().state,
        "completed"
    );
    assert_eq!(engine.db.list::<LibraryItem>("library").unwrap().len(), 1);
    for entry in &plan.entries {
        assert_eq!(
            fs::read(&entry.source).unwrap(),
            fs::read(&entry.destination).unwrap()
        );
        assert!(engine
            .db
            .get::<bool>(
                "organized_files",
                &format!("{}:{}", plan.id, entry.destination)
            )
            .unwrap()
            .unwrap());
    }
    assert_eq!(fs::read(sub).unwrap(), "字幕\n".as_bytes());
    assert_eq!(
        engine
            .execute_organization(&plan.id)
            .await
            .unwrap_err()
            .code,
        "not_found"
    );
}

#[tokio::test]
async fn subtitle_byte_changes_with_restored_metadata_block_before_video_publication() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "Release.mkv", b"video");
    let sub = write(root.path(), "Release.en.srt", b"first");
    let engine = setup(root.path(), &source, "movie").await;
    let plan = saved(&engine);
    let modified = fs::metadata(&sub).unwrap().modified().unwrap();
    fs::write(&sub, b"other").unwrap();
    fs::File::options()
        .write(true)
        .open(&sub)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(
        engine
            .execute_organization(&plan.id)
            .await
            .unwrap_err()
            .code,
        "source_changed"
    );
    assert!(plan
        .entries
        .iter()
        .all(|e| !Path::new(&e.destination).exists()));
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    assert_eq!(fs::read(source).unwrap(), b"video");
}

#[tokio::test]
async fn newly_existing_companion_blocks_the_entire_publication() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "Release.mkv", b"video");
    write(root.path(), "Release.en.srt", b"subtitle");
    let engine = setup(root.path(), &source, "movie").await;
    let plan = saved(&engine);
    let sub = subtitles(&plan)[0];
    let dest = Path::new(&sub.destination);
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::write(dest, b"existing").unwrap();
    assert_eq!(
        engine
            .execute_organization(&plan.id)
            .await
            .unwrap_err()
            .code,
        "collision"
    );
    assert!(!Path::new(&plan.entries[0].destination).exists());
    assert_eq!(fs::read(dest).unwrap(), b"existing");
}

#[tokio::test]
async fn restart_resumes_journaled_files_without_duplicate_library_records() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "Release.mkv", b"video");
    write(root.path(), "Release.en.srt", b"subtitle");
    let engine = setup(root.path(), &source, "movie").await;
    let plan = saved(&engine);
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_delete: Some(("plans".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        engine
            .execute_organization(&plan.id)
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(plan
        .entries
        .iter()
        .all(|e| Path::new(&e.destination).exists()));
    assert_eq!(engine.db.list::<LibraryItem>("library").unwrap().len(), 1);
    engine.db.inject_failure(None);
    drop(engine);
    let engine = Engine::with_vault(&root.path().join("data"), Arc::new(TestVault)).unwrap();
    engine.execute_organization(&plan.id).await.unwrap();
    assert_eq!(engine.db.list::<LibraryItem>("library").unwrap().len(), 1);
    assert!(engine
        .db
        .list::<serde_json::Value>("plans")
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn failed_subtitle_journal_never_adopts_an_unjournaled_destination() {
    let root = tempdir().unwrap();
    let source = write(root.path(), "Release.mkv", b"video");
    write(root.path(), "Release.en.srt", b"subtitle");
    let engine = setup(root.path(), &source, "movie").await;
    let plan = saved(&engine);
    let subtitle = subtitles(&plan)[0];
    let journal_key = format!("{}:{}", plan.id, subtitle.destination);
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("organized_files".into(), Some(journal_key))),
            ..Default::default()
        }));
    assert_eq!(
        engine
            .execute_organization(&plan.id)
            .await
            .unwrap_err()
            .code,
        "database"
    );
    engine.db.inject_failure(None);
    assert_eq!(
        engine
            .execute_organization(&plan.id)
            .await
            .unwrap_err()
            .code,
        "collision"
    );
    let sub = subtitles(&plan)[0];
    assert_eq!(fs::read(&sub.destination).unwrap(), b"subtitle");
    assert_eq!(fs::read(&sub.source).unwrap(), b"subtitle");
    fs::remove_file(&sub.destination).unwrap();
    engine.execute_organization(&plan.id).await.unwrap();
    assert_eq!(engine.db.list::<LibraryItem>("library").unwrap().len(), 1);
}
