use moviepilot_core::{
    commands::CommandRequest,
    models::{Job, Settings},
    music::{MusicLyricsPolicy, MusicLyricsQuery, MusicLyricsScrapeRequest, DEFAULT_LRCLIB_URL},
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::json;
use std::{fs, sync::Arc, time::Duration};
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct NoVault;

impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        Err(AppError::new("credentials", "unused"))
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}

fn tagged_audio(comments: &[&str]) -> Vec<u8> {
    let original = include_bytes!("fixtures/audio/flac-16-44100.flac");
    let mut offset = 4;
    loop {
        let length = u32::from_be_bytes([
            0,
            original[offset + 1],
            original[offset + 2],
            original[offset + 3],
        ]) as usize;
        let end = offset + 4 + length;
        if original[offset] & 0x7f == 4 {
            let vendor = b"MoviePilot lyrics batch test";
            let mut body = (vendor.len() as u32).to_le_bytes().to_vec();
            body.extend_from_slice(vendor);
            body.extend_from_slice(&(comments.len() as u32).to_le_bytes());
            for comment in comments {
                body.extend_from_slice(&(comment.len() as u32).to_le_bytes());
                body.extend_from_slice(comment.as_bytes());
            }
            let mut file = original[..offset + 1].to_vec();
            file.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
            file.extend(body);
            file.extend_from_slice(&original[end..]);
            return file;
        }
        assert_eq!(original[offset] & 0x80, 0);
        offset = end;
    }
}

async fn scan(
    engine: &Arc<Engine>,
    root: &std::path::Path,
) -> Vec<moviepilot_core::music::library::MusicLibraryFile> {
    let job = engine
        .scan_music_library(root.to_str().unwrap())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let job: Job = engine.db.get("jobs", &job.id).unwrap().unwrap();
            if job.state != "running" {
                assert_eq!(job.state, "completed", "{}", job.detail);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let mut files = engine.music_library(1).unwrap().files;
    files.sort_by(|left, right| left.path.cmp(&right.path));
    files
}

#[tokio::test]
async fn scrape_writes_lrc_sidecar_and_upgrades_plain_txt() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/get"))
        .and(query_param("track_name", "Song"))
        .and(query_param("artist_name", "Artist"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 7,
            "plainLyrics": "plain",
            "syncedLyrics": "[00:01.00]synced"
        })))
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    std::fs::create_dir_all(&library).unwrap();
    let library = std::fs::canonicalize(&library).unwrap();
    let audio = library.join("track.flac");
    std::fs::write(&audio, b"audio").unwrap();
    let txt = library.join("track.txt");
    std::fs::write(&txt, "old plain\n").unwrap();

    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = Settings::initial();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.lrclib_url = server.uri();
    settings.amll_url = String::new();
    settings.theaudiodb_url = String::new();
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();

    let value = engine
        .execute(CommandRequest::ScrapeMusicLyrics {
            request: MusicLyricsScrapeRequest {
                audio_path: audio.to_string_lossy().into_owned(),
                query: MusicLyricsQuery {
                    title: "Song".into(),
                    artist: "Artist".into(),
                    album: String::new(),
                    duration_seconds: None,
                    isrc: String::new(),
                    version: String::new(),
                },
                policy: MusicLyricsPolicy::Upgrade,
            },
        })
        .await
        .unwrap();
    assert_eq!(value["status"], "upgraded");
    assert_eq!(value["lyrics"]["provider"], "lrclib");
    let lrc = library.join("track.lrc");
    assert!(lrc.is_file());
    assert_eq!(
        std::fs::read_to_string(&lrc).unwrap().trim_end(),
        "[00:01.00]synced"
    );
    assert!(!txt.exists(), "lower-quality txt sidecar should be removed");
    let _ = DEFAULT_LRCLIB_URL;
}

#[tokio::test]
async fn scrape_saves_lyricsfile_and_refreshes_player_lrc() {
    let server = MockServer::start().await;
    let ttml = r#"<tt xmlns="http://www.w3.org/ns/ttml" xml:lang="zh"><body><div><p begin="1" end="2">你好世界</p></div></body></tt>"#;
    Mock::given(method("GET"))
        .and(path("/v1/lyrics/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "data": { "items": [{
                "id": 3,
                "musicNames": ["Song"],
                "artistNames": ["Artist"],
                "albumNames": [],
                "format": "ttml",
                "lyrics": ttml
            }] }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/lyrics/get"))
        .and(query_param("id", "3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "data": {
                "id": 3,
                "musicNames": ["Song"],
                "artistNames": ["Artist"],
                "format": "ttml",
                "lyrics": ttml
            }
        })))
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    std::fs::create_dir_all(&library).unwrap();
    let library = std::fs::canonicalize(&library).unwrap();
    let audio = library.join("track.flac");
    std::fs::write(&audio, b"audio").unwrap();
    let lrc = library.join("track.lrc");
    std::fs::write(&lrc, "[00:01.00]old\n").unwrap();

    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = Settings::initial();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.lrclib_url = String::new();
    settings.amll_url = server.uri();
    settings.theaudiodb_url = String::new();
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();

    let value = engine
        .execute(CommandRequest::ScrapeMusicLyrics {
            request: MusicLyricsScrapeRequest {
                audio_path: audio.to_string_lossy().into_owned(),
                query: MusicLyricsQuery {
                    title: "Song".into(),
                    artist: "Artist".into(),
                    album: String::new(),
                    duration_seconds: None,
                    isrc: String::new(),
                    version: String::new(),
                },
                policy: MusicLyricsPolicy::Upgrade,
            },
        })
        .await
        .unwrap();
    assert_eq!(value["status"], "upgraded");
    let yaml = library.join("track.lyricsfile.yaml");
    assert!(yaml.is_file());
    assert_eq!(value["path"], lrc.to_string_lossy().as_ref());
    let updated = std::fs::read_to_string(&lrc).unwrap();
    assert!(updated.contains("你好世界"));
    assert!(!updated.contains("old"));
    assert!(std::fs::read_to_string(&yaml)
        .unwrap()
        .contains("text: \"你好世界\""));
}

#[tokio::test]
async fn missing_only_keeps_existing_sidecar_without_network_write() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/get"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    std::fs::create_dir_all(&library).unwrap();
    let library = std::fs::canonicalize(&library).unwrap();
    let audio = library.join("track.mp3");
    std::fs::write(&audio, b"audio").unwrap();
    let existing = library.join("track.lrc");
    std::fs::write(&existing, "[00:01.00]keep\n").unwrap();

    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = Settings::initial();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.lrclib_url = server.uri();
    settings.amll_url = String::new();
    settings.theaudiodb_url = String::new();
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();

    let value = engine
        .execute(CommandRequest::ScrapeMusicLyrics {
            request: MusicLyricsScrapeRequest {
                audio_path: audio.to_string_lossy().into_owned(),
                query: MusicLyricsQuery {
                    title: "Song".into(),
                    artist: "Artist".into(),
                    album: String::new(),
                    duration_seconds: None,
                    isrc: String::new(),
                    version: String::new(),
                },
                policy: MusicLyricsPolicy::MissingOnly,
            },
        })
        .await
        .unwrap();
    assert_eq!(value["status"], "existing");
    assert_eq!(
        std::fs::read_to_string(&existing).unwrap().trim_end(),
        "[00:01.00]keep"
    );
}

#[tokio::test]
async fn batch_rejects_empty_oversized_and_duplicate_selections() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    for (file_ids, message) in [
        (
            vec![],
            "Select between 1 and 50 distinct inventoried audio files.",
        ),
        (
            vec!["same".to_owned(), "same".to_owned()],
            "Select between 1 and 50 distinct inventoried audio files.",
        ),
        (
            (0..51).map(|index| format!("file-{index}")).collect(),
            "Select between 1 and 50 distinct inventoried audio files.",
        ),
    ] {
        let error = engine
            .execute(CommandRequest::ScrapeMusicLibraryLyricsBatch {
                file_ids,
                policy: MusicLyricsPolicy::Upgrade,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, "music_lyrics_batch");
        assert_eq!(error.message, message);
    }
}

#[tokio::test]
async fn batch_uses_inventory_queries_and_isolates_per_file_failures() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/get"))
        .and(query_param("track_name", "Batch Song"))
        .and(query_param("artist_name", "Batch Artist"))
        .and(query_param("album_name", "Batch Album"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 88,
            "plainLyrics": "line",
            "syncedLyrics": "[00:01.00]line"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    fs::create_dir_all(&library).unwrap();
    let library = fs::canonicalize(&library).unwrap();
    fs::write(
        library.join("01 tagged.flac"),
        tagged_audio(&[
            "TITLE=Batch Song",
            "ARTIST=Batch Artist",
            "ALBUM=Batch Album",
        ]),
    )
    .unwrap();
    fs::write(
        library.join("02 untagged.flac"),
        tagged_audio(&["COMMENT=No trusted query fields"]),
    )
    .unwrap();

    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = Settings::initial();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.lrclib_url = server.uri();
    settings.amll_url = String::new();
    settings.theaudiodb_url = String::new();
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();

    let files = scan(&engine, &library).await;
    assert_eq!(files.len(), 2);
    let tagged = files
        .iter()
        .find(|file| file.path.ends_with("01 tagged.flac"))
        .unwrap();
    let untagged = files
        .iter()
        .find(|file| file.path.ends_with("02 untagged.flac"))
        .unwrap();
    let started = std::time::Instant::now();
    let value = engine
        .execute(CommandRequest::ScrapeMusicLibraryLyricsBatch {
            file_ids: vec![
                tagged.id.clone(),
                untagged.id.clone(),
                "unknown-file".into(),
            ],
            policy: MusicLyricsPolicy::Upgrade,
        })
        .await
        .unwrap();
    assert!(started.elapsed() >= Duration::from_millis(250));
    assert_eq!(value["saved"], 1);
    assert_eq!(value["failed"], 2);
    let items = value["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["file_id"], tagged.id);
    assert_eq!(items[0]["status"], "saved");
    assert_eq!(items[1]["file_id"], untagged.id);
    assert_eq!(items[1]["status"], "missing_query");
    assert_eq!(items[2]["status"], "unavailable");
    assert!(library.join("01 tagged.lrc").is_file());
}

#[tokio::test]
async fn batch_does_not_write_audio_outside_authorized_roots() {
    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    fs::create_dir_all(&library).unwrap();
    let library = fs::canonicalize(&library).unwrap();
    fs::write(
        library.join("track.flac"),
        tagged_audio(&["TITLE=Outside", "ARTIST=Artist"]),
    )
    .unwrap();
    let outside = root.path().join("outside.flac");
    fs::write(&outside, tagged_audio(&["TITLE=Outside", "ARTIST=Artist"])).unwrap();

    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = Settings::initial();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.lrclib_url = String::new();
    settings.amll_url = String::new();
    settings.theaudiodb_url = String::new();
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();
    let mut files = scan(&engine, &library).await;
    let mut file = files.pop().unwrap();
    file.path = outside.to_string_lossy().into_owned();
    engine
        .db
        .put("music_library_files", &file.id, &file)
        .unwrap();

    let result = engine
        .execute(CommandRequest::ScrapeMusicLibraryLyricsBatch {
            file_ids: vec![file.id],
            policy: MusicLyricsPolicy::Upgrade,
        })
        .await
        .unwrap();
    assert_eq!(result["failed"], 1);
    assert_eq!(result["items"][0]["status"], "failed");
    assert_eq!(result["items"][0]["error_code"], "unsafe_path");
    assert!(!root.path().join("outside.lrc").exists());
}
