use super::*;
use std::io::Write;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

#[test]
fn subtitle_search_lists_distinct_files_within_each_result() {
    let body = serde_json::json!({"data": [
        {"attributes": {"language": "en", "download_count": 12, "files": [
            {"file_id": 0, "file_name": "invalid.srt"},
            {"file_id": 1, "file_name": " first.srt "},
            {"file_id": 2, "file_name": "second.srt"},
            {"file_id": 3, "file_name": " "}
        ]}},
        {"attributes": {"language": "zh-CN", "files": [
            {"file_id": 2, "file_name": "duplicate.srt"},
            {"file_id": 4, "file_name": "fourth.srt"}
        ]}}
    ]});
    let results = open_subtitle_results(&body).unwrap();
    assert_eq!(
        results
            .iter()
            .map(|result| result.file_id)
            .collect::<Vec<_>>(),
        [1, 2, 4]
    );
    assert_eq!(results[0].file_name, "first.srt");
    assert_eq!(results[1].language, "en");
    assert_eq!(results[1].downloads, 12);
    assert_eq!(results[2].language, "zh-CN");
}

#[test]
fn subtitle_search_uses_movie_or_parent_imdb_id() {
    let filters = |query| {
        subtitle_search_filters(query)
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(filters(" tt0049406 ")["imdb_id"], "49406");
    let episode = filters("tt0000042 S00E03");
    assert_eq!(episode["parent_imdb_id"], "42");
    assert_eq!(episode["type"], "episode");
    assert_eq!(episode["season_number"], "00");
    assert_eq!(episode["episode_number"], "03");
    assert!(!episode.contains_key("query"));
    let season = filters("tt0000042 S02");
    assert_eq!(season["season_number"], "02");
    assert!(!season.contains_key("episode_number"));
    assert_eq!(filters("A Show S02E01")["query"], "A Show");
    assert_eq!(filters("tt0000000")["query"], "tt0000000");
    assert_eq!(filters("tt0000042 S01E00")["query"], "tt0000042 S01E00");
}

fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(cursor);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, body) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(body).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn plain_and_gzip_subtitles_expand_to_supported_files() {
    let (name, body) = materialize_subtitle(
        b"1\n00:00:01,000 --> 00:00:02,000\nHi\n",
        "show.en.srt",
        "",
        None,
    )
    .unwrap();
    assert_eq!(name, "show.en.srt");
    assert!(body.starts_with(b"1\n"));

    let mut encoded = Vec::new();
    {
        use flate2::{write::GzEncoder, Compression};
        let mut encoder = GzEncoder::new(&mut encoded, Compression::fast());
        encoder.write_all(b"gzipped subtitle").unwrap();
        encoder.finish().unwrap();
    }
    let (name, body) = materialize_subtitle(&encoded, "movie.srt.gz", "", None).unwrap();
    assert_eq!(name, "movie.srt");
    assert_eq!(body, b"gzipped subtitle");
}

#[test]
fn zip_archives_extract_a_single_subtitle_and_reject_ambiguous_sets() {
    let single = zip_bytes(&[("nested/show.en.srt", b"english")]);
    let (name, body) = materialize_subtitle(&single, "bundle.zip", "en", None).unwrap();
    assert_eq!(
        (name.as_str(), body.as_slice()),
        ("show.en.srt", b"english".as_slice())
    );

    let many = zip_bytes(&[
        ("show.en.srt", b"english"),
        ("show.zh-Hans.srt", b"chinese"),
        ("readme.txt", b"ignore"),
    ]);
    let (name, body) = materialize_subtitle(&many, "bundle.zip", "zh-Hans", None).unwrap();
    assert_eq!(
        (name.as_str(), body.as_slice()),
        ("show.zh-Hans.srt", b"chinese".as_slice())
    );
    assert_eq!(
        materialize_subtitle(&many, "bundle.zip", "", None)
            .unwrap_err()
            .code,
        "subtitle_archive"
    );
    let unsafe_zip = zip_bytes(&[("../escape.srt", b"nope")]);
    assert_eq!(
        materialize_subtitle(&unsafe_zip, "bundle.zip", "", None)
            .unwrap_err()
            .code,
        "subtitle_archive"
    );
    let named_by_language = zip_bytes(&[
        ("English/Avengers.srt", b"english"),
        ("简体中文/Avengers.srt", b"chinese"),
    ]);
    let (name, body) = materialize_subtitle(&named_by_language, "bundle.zip", "en", None).unwrap();
    assert_eq!(name, "Avengers.srt");
    assert_eq!(body, b"english");
    let (_, body) = materialize_subtitle(&named_by_language, "bundle.zip", "zh-CN", None).unwrap();
    assert_eq!(body, b"chinese");
}

#[tokio::test]
async fn library_save_selects_the_episode_and_requested_language_from_a_zip() {
    use crate::models::{SiteConfig, SiteKind};
    use serde_json::json;
    use wiremock::{
        matchers::{method, path, query_param},
        Mock, MockServer, ResponseTemplate,
    };

    let root = tempfile::tempdir().unwrap();
    let library = root.path().join("library");
    std::fs::create_dir(&library).unwrap();
    let video = library.join("A Show - S02E02.mkv");
    std::fs::write(&video, b"video").unwrap();
    // Scans and organization store canonical paths; insert the item the same way.
    let video_path = std::fs::canonicalize(&video).unwrap();
    struct SubtitleVault;
    impl crate::vault::Vault for SubtitleVault {
        fn get(&self, _: &str) -> Result<String> {
            Ok("subtitle-key".into())
        }

        fn set(&self, _: &str, _: &str) -> Result<()> {
            Ok(())
        }
    }
    let engine = Engine::with_vault(&root.path().join("profile"), Arc::new(SubtitleVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.subtitle_default_language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    engine.db.put("library", "episode", &json!({
        "id":"episode", "path":video_path, "added_at":"",
        "media":{"id":42,"title":"A Show","original_title":"A Show","kind":"tv","year":"2026","overview":"","rating":0},
        "recognition":crate::recognize::recognize("A Show S02E02")
    })).unwrap();
    let server = MockServer::start().await;
    let site = engine
        .save_site(
            SiteConfig {
                name: "Subtitles".into(),
                url: server.uri(),
                kind: SiteKind::Mtorrent,
                ..Default::default()
            },
            Some("subtitle-key"),
        )
        .unwrap();
    Mock::given(method("POST"))
        .and(path("/api/subtitle/genlink"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":0,"data":"fixture"})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/subtitle/dlV2"))
        .and(query_param("credential", "fixture"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(zip_bytes(&[
            ("A.Show.S02E01.en.srt", b"episode one"),
            ("A.Show.S01E02.en.srt", b"season one"),
            ("A.Show.S02E02.zh-Hans.srt", b"episode two in Chinese"),
            ("Season 02/English/E02.srt", b"episode two in English"),
        ])))
        .expect(1)
        .mount(&server)
        .await;
    let saved = engine
        .save_library_subtitle(
            "episode".into(),
            LibrarySubtitleSource::Site {
                site_id: site.config.id,
                revision: site.revision,
                file_id: 42,
                file_name: "season.zip".into(),
            },
            Some("en".into()),
        )
        .await
        .unwrap();
    assert_eq!(std::fs::read(&saved).unwrap(), b"episode two in English");
    assert!(Path::new(&saved).ends_with("A Show - S02E02.en.srt"));
    assert_eq!(std::fs::read(video).unwrap(), b"video");
}
