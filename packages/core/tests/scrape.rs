use async_trait::async_trait;
use moviepilot_core::{
    metadata::HttpArtwork,
    models::*,
    providers::{ArtworkProvider, MetadataProvider, Tmdb},
    vault::Vault,
    Engine, Result,
};
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tempfile::tempdir;
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("private-test-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}
struct LocalArtwork {
    base: String,
}
#[async_trait]
impl ArtworkProvider for LocalArtwork {
    async fn image(&self, url: &str) -> Result<Vec<u8>> {
        let url = url::Url::parse(url).unwrap();
        HttpArtwork {
            client: moviepilot_core::providers::client()?,
            origins: vec![self.base.clone()],
        }
        .image(&format!("{}{}", self.base, url.path()))
        .await
    }
}
fn jpeg() -> Vec<u8> {
    let image = image::RgbImage::from_pixel(2, 2, image::Rgb([20, 100, 40]));
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image)
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .unwrap();
    out.into_inner()
}
fn metadata(kind: &str) -> serde_json::Value {
    serde_json::json!({"id":42,"title":"测试 <电影> & Friends","name":"测试 <剧集> & Friends","original_title":"A Film","original_name":"A Show","overview":"Plot & <not-a-tag>\u{1} text","release_date":"2026-01-02","first_air_date":"2026-02-01","runtime":123,"tagline":"A & B","poster_path":"/poster.jpg","backdrop_path":"/backdrop.jpg","vote_average":8.4,"genres":[{"name":"Drama"}],"production_companies":[{"name":"A & B Studio"}],"production_countries":[{"name":"China"}],"external_ids":{"imdb_id":"tt0000123","tvdb_id":1234},"credits":{"crew":[{"name":"Director One","job":"Director"},{"name":"Writer One","job":"Screenplay"}],"cast":[{"name":"Actor <One>","character":"A & B","order":0,"profile_path":"/actor.jpg"}]},"media_type":kind})
}
fn season() -> serde_json::Value {
    serde_json::json!({"id":101,"season_number":1,"name":"Season One","overview":"Season plot","air_date":"2026-02-01","poster_path":"/season.jpg","episodes":(1..=4).map(|ep|serde_json::json!({"id":200+ep,"season_number":1,"episode_number":ep,"name":format!("Episode {ep}"),"overview":format!("Plot {ep}"),"air_date":"2026-02-02","runtime":45,"vote_average":9,"still_path":format!("/episode{ep}.jpg"),"crew":[{"job":"Director","name":"Episode Director"}],"guest_stars":[]})).collect::<Vec<_>>()})
}
fn setup(root: &Path, server: &MockServer, tv: bool) -> (Arc<Engine>, LibraryItem) {
    let engine = Engine::with_vault(&root.join("data"), Arc::new(TestVault)).unwrap();
    let library = root.join("Media");
    fs::create_dir_all(&library).unwrap();
    let folder = if tv {
        library
            .join("TV")
            .join("A Show [tmdb-42]")
            .join("Season 01")
    } else {
        library.join("Movies")
    };
    fs::create_dir_all(&folder).unwrap();
    let filename = if tv {
        "A.Show.S01E02E04.1080p.mkv"
    } else {
        "A.Film.2026.1080p.mkv"
    };
    let source = folder.join(filename);
    fs::write(&source, b"original media file").unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.tmdb_url = server.uri();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    let item = LibraryItem {
        location: None,
        classification: None,
        id: "item".into(),
        media: Media {
            episode_group: None,
            episode_order_revision: None,
            provider: Default::default(),
            imdb_id: None,
            facts: Default::default(),
            original_language: None,
            id: 42,
            kind: if tv { "tv" } else { "movie" }.into(),
            title: if tv { "A Show" } else { "A Film" }.into(),
            original_title: "Original".into(),
            aliases: Vec::new(),
            year: "2026".into(),
            overview: "".into(),
            poster: None,
            backdrop: None,
            rating: 0.,
        },
        path: source.to_string_lossy().into_owned(),
        added_at: "2026-10-21T00:00:00Z".into(),
        recognition: Some(moviepilot_core::recognize::recognize(
            filename.trim_end_matches(".mkv"),
        )),
        availability: LibraryAvailability::Present,
        checked_at: None,
    };
    engine.db.put("library", &item.id, &item).unwrap();
    (engine, item)
}
async fn mount_metadata(server: &MockServer, tv: bool) {
    Mock::given(method("GET"))
        .and(path(if tv { "/tv/42" } else { "/movie/42" }))
        .and(header("Authorization", "Bearer private-test-token"))
        .and(query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(metadata(if tv {
            "tv"
        } else {
            "movie"
        })))
        .mount(server)
        .await;
    if tv {
        Mock::given(path("/tv/42/season/1"))
            .and(query_param("language", "zh-CN"))
            .respond_with(ResponseTemplate::new(200).set_body_json(season()))
            .mount(server)
            .await;
    }
}
async fn mount_artwork(server: &MockServer) {
    Mock::given(method("GET"))
        .and(wiremock::matchers::path_regex("^/t/p/"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(jpeg())
                .insert_header("content-type", "image/jpeg"),
        )
        .mount(server)
        .await;
}
fn options(nfo: bool, artwork: bool) -> ScrapeOptions {
    ScrapeOptions {
        nfo,
        artwork,
        series_root: None,
        replace_existing: false,
        all_season_artwork: false,
    }
}
fn xml_values(xml: &str, tag: &str) -> Vec<String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut found = Vec::new();
    loop {
        match reader.read_event().unwrap() {
            quick_xml::events::Event::Start(e) if e.name().as_ref() == tag => {
                let text = reader.read_text(e.name()).unwrap();
                if !text.is_empty() {
                    found.push(quick_xml::escape::unescape(&text).unwrap().into_owned());
                }
            }
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }
    found
}

#[tokio::test]
async fn imdb_only_shows_resolve_to_tmdb_and_scrape_exact_episodes() {
    scrape_show_by_external_id(MetadataProviderKind::Imdb).await;
}

#[tokio::test]
async fn tvdb_only_shows_resolve_to_tmdb_and_scrape_exact_episodes() {
    scrape_show_by_external_id(MetadataProviderKind::Tvdb).await;
}

async fn scrape_show_by_external_id(provider: MetadataProviderKind) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, mut item) = setup(root.path(), &server, true);
    let (key, numeric_id, external_id) = match provider {
        MetadataProviderKind::Imdb => ("imdb_id", 123, "tt0000123"),
        MetadataProviderKind::Tvdb => ("tvdb_id", 1234, "1234"),
        _ => panic!("Unsupported fixture provider"),
    };
    item.media.provider = provider;
    item.media.id = numeric_id;
    if provider == MetadataProviderKind::Imdb {
        item.media.imdb_id = Some(external_id.into());
    }
    engine.db.put("library", &item.id, &item).unwrap();
    Mock::given(path(format!("/find/{external_id}")))
        .and(query_param("external_source", key))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "movie_results": [metadata("movie")],
            "tv_results": [metadata("tv")]
        })))
        .expect(1)
        .mount(&server)
        .await;
    mount_metadata(&server, true).await;
    let source = Path::new(&item.path);
    let show_root = source.parent().unwrap().parent().unwrap();
    let plan = engine
        .preview_scrape(
            &item.id,
            ScrapeOptions {
                series_root: Some(show_root.to_string_lossy().into_owned()),
                ..options(true, false)
            },
        )
        .await
        .unwrap();
    assert_eq!(plan.media.id, 42);
    assert_eq!(plan.media.kind, "tv");
    assert_eq!(plan.media.provider, MetadataProviderKind::Tmdb);
    let result = engine
        .execute_scrape_using(&plan.id, &LocalArtwork { base: server.uri() })
        .await
        .unwrap();
    assert_eq!(result.created.len(), 3);
    let episodes = fs::read_to_string(source.with_extension("nfo")).unwrap();
    assert_eq!(xml_values(&episodes, "episode"), ["2", "4"]);
    assert_eq!(xml_values(&episodes, "showid"), ["42", "42"]);
    let stored = engine
        .db
        .get::<LibraryItem>("library", &item.id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.media.provider, provider);
    assert_eq!(stored.media.id, numeric_id);
    assert_eq!(stored.media.imdb_id.as_deref(), Some("tt0000123"));
}

#[tokio::test]
async fn original_language_artwork_is_opt_in_and_preserves_localized_metadata() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, false);
    let mut detail = metadata("movie");
    detail["original_language"] = "ja".into();
    Mock::given(path("/movie/42"))
        .and(query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(detail))
        .mount(&server)
        .await;
    Mock::given(path("/movie/42"))
        .and(query_param("language", "ja"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 42, "title": "Original title", "poster_path": "/original.jpg"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let default_plan = engine
        .preview_scrape(&item.id, options(true, true))
        .await
        .unwrap();
    assert!(default_plan
        .media
        .poster
        .as_deref()
        .unwrap()
        .ends_with("/poster.jpg"));
    let mut settings = engine.settings().unwrap();
    settings.tmdb_original_artwork = true;
    engine.save_settings(settings).unwrap();
    let original_plan = engine
        .preview_scrape(&item.id, options(true, true))
        .await
        .unwrap();
    assert!(original_plan
        .media
        .poster
        .as_deref()
        .unwrap()
        .ends_with("/original.jpg"));
    assert_eq!(original_plan.media.backdrop, default_plan.media.backdrop);
    assert_eq!(original_plan.media.title, default_plan.media.title);
    assert_eq!(original_plan.language, "zh-Hans");
}

#[tokio::test]
async fn missing_movie_artwork_uses_ranked_tmdb_images() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, false);
    let mut detail = metadata("movie");
    detail["poster_path"] = serde_json::Value::Null;
    detail["original_language"] = "ja".into();
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(detail))
        .mount(&server)
        .await;
    Mock::given(path("/movie/42/images"))
        .and(query_param("include_image_language", "zh,en,null,ja"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 42,
            "posters": [
                { "file_path": "/bad/path.jpg", "vote_average": 10, "vote_count": 100 },
                { "file_path": "/many-votes.jpg", "vote_average": 7, "vote_count": 900 },
                { "file_path": "/fewer-votes.jpg", "vote_average": 8, "vote_count": 2 },
                { "file_path": "/selected.jpg", "vote_average": 8, "vote_count": 4 }
            ],
            "backdrops": [{ "file_path": "/other-backdrop.jpg", "vote_average": 10 }]
        })))
        .expect(1)
        .mount(&server)
        .await;
    mount_artwork(&server).await;

    let plan = engine
        .preview_scrape(&item.id, options(true, true))
        .await
        .unwrap();
    assert_eq!(
        plan.media.poster.as_deref(),
        Some("https://image.tmdb.org/t/p/w500/selected.jpg")
    );
    assert_eq!(
        plan.media.backdrop.as_deref(),
        Some("https://image.tmdb.org/t/p/w1280/backdrop.jpg")
    );
    let result = engine
        .execute_scrape_using(&plan.id, &LocalArtwork { base: server.uri() })
        .await
        .unwrap();
    assert_eq!(result.created.len(), 3);
    assert_eq!(fs::read(&item.path).unwrap(), b"original media file");
}

#[tokio::test]
async fn imdb_only_movies_resolve_to_one_tmdb_title_before_scraping() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, mut item) = setup(root.path(), &server, false);
    let mut settings = engine.settings().unwrap();
    settings.memory_cache = false;
    engine.save_settings(settings).unwrap();
    let imdb = "tt0000123";
    item.media.provider = MetadataProviderKind::Imdb;
    item.media.id = 123;
    item.media.imdb_id = Some(imdb.into());
    engine.db.put("library", &item.id, &item).unwrap();

    let ambiguous = Mock::given(path(format!("/find/{imdb}")))
        .and(query_param("external_source", "imdb_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "movie_results": [metadata("movie"), { "id": 43, "title": "Another film" }]
        })))
        .mount_as_scoped(&server)
        .await;
    assert_eq!(
        engine
            .preview_scrape(&item.id, options(true, true))
            .await
            .unwrap_err()
            .code,
        "metadata_identity"
    );
    assert!(engine.scrape_plans().unwrap().is_empty());
    drop(ambiguous);

    Mock::given(path(format!("/find/{imdb}")))
        .and(query_param("external_source", "imdb_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "movie_results": [metadata("movie")]
        })))
        .mount(&server)
        .await;
    mount_metadata(&server, false).await;
    mount_artwork(&server).await;
    let plan = engine
        .preview_scrape(&item.id, options(true, true))
        .await
        .unwrap();
    assert_eq!(plan.media.id, 42);
    assert_eq!(plan.media.provider, MetadataProviderKind::Tmdb);
    assert_eq!(plan.entries.len(), 3);

    let result = engine
        .execute_scrape_using(&plan.id, &LocalArtwork { base: server.uri() })
        .await
        .unwrap();
    assert_eq!(result.created.len(), 3);
    let nfo = fs::read_to_string(Path::new(&item.path).with_extension("nfo")).unwrap();
    assert_eq!(xml_values(&nfo, "tmdbid"), ["42"]);
    assert_eq!(xml_values(&nfo, "imdbid"), [imdb]);
    assert_eq!(fs::read(&item.path).unwrap(), b"original media file");
    let stored = engine
        .db
        .get::<LibraryItem>("library", &item.id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.media.provider, MetadataProviderKind::Imdb);
    assert_eq!(stored.media.id, item.media.id);
}

#[tokio::test]
async fn movie_preview_and_confirmed_nfo_artwork_preserve_media_and_refresh_server() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, false);
    let mut movie = metadata("movie");
    movie["belongs_to_collection"] = serde_json::json!({
        "id": 99,
        "name": "A & B Collection",
        "overview": "Films <one> and <two>."
    });
    Mock::given(method("GET"))
        .and(path("/movie/42"))
        .and(header("Authorization", "Bearer private-test-token"))
        .and(query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(movie))
        .expect(1)
        .mount(&server)
        .await;
    mount_artwork(&server).await;
    let mut settings = engine.settings().unwrap();
    settings.media_server_url = server.uri();
    engine.save_settings(settings).unwrap();
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let plan = engine
        .preview_scrape(&item.id, options(true, true))
        .await
        .unwrap();
    assert_eq!(plan.entries.len(), 3);
    assert_eq!(plan.language, "zh-Hans");
    for entry in &plan.entries {
        assert!(!Path::new(&entry.path).exists());
    }
    let xml = plan
        .entries
        .iter()
        .find_map(|entry| entry.nfo_text.as_ref())
        .unwrap();
    assert_eq!(xml_values(xml, "title"), vec!["测试 <电影> & Friends"]);
    assert_eq!(xml_values(xml, "genre"), vec!["Drama"]);
    assert_eq!(xml_values(xml, "studio"), vec!["A & B Studio"]);
    assert_eq!(xml_values(xml, "runtime"), vec!["123"]);
    assert!(xml.contains("<set>\n    <name>A &amp; B Collection</name>"));
    assert_eq!(xml_values(xml, "overview"), vec!["Films <one> and <two>."]);
    assert!(xml.contains("Actor &lt;One&gt;"));
    assert!(!xml.contains('\u{1}'));
    let result = engine
        .execute_scrape_using(&plan.id, &LocalArtwork { base: server.uri() })
        .await
        .unwrap();
    assert_eq!(result.created.len(), 3);
    assert!(result.preserved.is_empty());
    let poster = Path::new(&item.path).with_file_name("A.Film.2026.1080p-poster.jpg");
    assert_eq!(fs::read(poster).unwrap(), jpeg());
    assert_eq!(fs::read(&item.path).unwrap(), b"original media file");
    assert_eq!(
        fs::read_to_string(Path::new(&item.path).with_extension("nfo")).unwrap(),
        *xml
    );
    assert!(engine.scrape_plans().unwrap().is_empty());
    assert_eq!(
        engine
            .db
            .list::<ScrapeResult>("scrape_history")
            .unwrap()
            .len(),
        1
    );
    let requests = server.received_requests().await.unwrap();
    assert!(requests
        .iter()
        .filter(|r| r.url.path().starts_with("/t/p/"))
        .all(|r| !r.headers.contains_key("authorization")));
}

#[tokio::test]
async fn tv_scraping_writes_exact_episode_ids_and_optional_show_season_metadata() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, true);
    mount_metadata(&server, true).await;
    mount_artwork(&server).await;
    let source = Path::new(&item.path);
    let season_root = source.parent().unwrap();
    let show_root = season_root.parent().unwrap();
    let plan = engine
        .preview_scrape(
            &item.id,
            ScrapeOptions {
                series_root: Some(show_root.to_string_lossy().into_owned()),
                ..options(true, true)
            },
        )
        .await
        .unwrap();
    assert_eq!(plan.entries.len(), 7);
    let episode_xml = plan
        .entries
        .iter()
        .find(|e| e.kind == "episode_nfo")
        .unwrap()
        .nfo_text
        .as_ref()
        .unwrap();
    assert_eq!(xml_values(episode_xml, "episode"), vec!["2", "4"]);
    assert_eq!(xml_values(episode_xml, "id"), vec!["202", "204"]);
    assert_eq!(xml_values(episode_xml, "showid"), vec!["42", "42"]);
    assert!(!episode_xml.contains("1234"));
    let result = engine
        .execute_scrape_using(&plan.id, &LocalArtwork { base: server.uri() })
        .await
        .unwrap();
    assert_eq!(result.created.len(), 7);
    assert!(show_root.join("tvshow.nfo").is_file());
    assert!(season_root.join("season.nfo").is_file());
    assert!(show_root.join("poster.jpg").is_file());
    assert!(season_root.join("poster.jpg").is_file());
    assert_eq!(
        xml_values(
            &fs::read_to_string(season_root.join("season.nfo")).unwrap(),
            "seasonnumber"
        ),
        vec!["1"]
    );
    assert_eq!(fs::read(source).unwrap(), b"original media file");
}

#[tokio::test]
async fn existing_sidecars_are_preserved_and_later_collisions_never_overwrite() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, false);
    mount_metadata(&server, false).await;
    mount_artwork(&server).await;
    let nfo = Path::new(&item.path).with_extension("nfo");
    fs::write(&nfo, b"user-authored NFO").unwrap();
    let plan = engine
        .preview_scrape(&item.id, options(true, true))
        .await
        .unwrap();
    assert_eq!(plan.entries[0].disposition, SidecarDisposition::Preserve);
    let result = engine
        .execute_scrape_using(&plan.id, &LocalArtwork { base: server.uri() })
        .await
        .unwrap();
    assert_eq!((result.created.len(), result.preserved.len()), (2, 1));
    assert_eq!(fs::read(&nfo).unwrap(), b"user-authored NFO");
    fs::remove_file(&nfo).unwrap();
    let next = engine
        .preview_scrape(&item.id, options(true, false))
        .await
        .unwrap();
    fs::write(&nfo, b"new user NFO").unwrap();
    assert_eq!(
        engine.execute_scrape(&next.id).await.unwrap_err().code,
        "collision"
    );
    assert_eq!(fs::read(&nfo).unwrap(), b"new user NFO");
}

#[tokio::test]
async fn opt_in_replace_backs_up_existing_sidecars_before_rewrite() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, false);
    mount_metadata(&server, false).await;
    let nfo = Path::new(&item.path).with_extension("nfo");
    fs::write(&nfo, b"user-authored NFO").unwrap();
    let mut opts = options(true, false);
    opts.replace_existing = true;
    let plan = engine.preview_scrape(&item.id, opts).await.unwrap();
    let entry = plan
        .entries
        .iter()
        .find(|entry| entry.kind == "movie_nfo")
        .unwrap();
    assert_eq!(entry.disposition, SidecarDisposition::Replace);
    let backup = Path::new(entry.backup_path.as_ref().unwrap());
    assert!(!backup.exists());
    let result = engine.execute_scrape(&plan.id).await.unwrap();
    assert_eq!(result.replaced.len(), 1);
    assert_eq!(
        Path::new(&result.replaced[0]).canonicalize().unwrap(),
        nfo.canonicalize().unwrap()
    );
    assert_eq!(fs::read(backup).unwrap(), b"user-authored NFO");
    assert_ne!(fs::read(&nfo).unwrap(), b"user-authored NFO");
    assert!(fs::read_to_string(&nfo).unwrap().contains("<movie>"));
}

#[tokio::test]
async fn invalid_or_failed_artwork_downloads_leave_all_destinations_untouched() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, false);
    mount_metadata(&server, false).await;
    Mock::given(wiremock::matchers::path_regex("^/t/p/"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>not an image</html>"))
        .mount(&server)
        .await;
    let plan = engine
        .preview_scrape(&item.id, options(true, true))
        .await
        .unwrap();
    let artwork = LocalArtwork { base: server.uri() };
    assert_eq!(
        engine
            .execute_scrape_using(&plan.id, &artwork)
            .await
            .unwrap_err()
            .code,
        "artwork_invalid"
    );
    for entry in &plan.entries {
        assert!(!Path::new(&entry.path).exists());
    }
    server.reset().await;
    Mock::given(wiremock::matchers::path_regex("^/t/p/"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let error = engine
        .execute_scrape_using(&plan.id, &artwork)
        .await
        .unwrap_err();
    assert_eq!(error.code, "authentication");
    assert!(!error.message.contains("private-test-token"));
    assert_eq!(engine.scrape_plans().unwrap().len(), 1);
    assert_eq!(fs::read(&item.path).unwrap(), b"original media file");
}

struct CollisionArtwork {
    path: PathBuf,
}
struct ChangingSourceArtwork {
    source: PathBuf,
}
#[async_trait]
impl ArtworkProvider for ChangingSourceArtwork {
    async fn image(&self, _: &str) -> Result<Vec<u8>> {
        fs::write(
            &self.source,
            b"source replaced by another process while artwork was transferring",
        )?;
        Ok(jpeg())
    }
}

#[tokio::test]
async fn changing_a_source_during_artwork_transfer_prevents_all_sidecar_writes() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, false);
    mount_metadata(&server, false).await;
    let plan = engine
        .preview_scrape(&item.id, options(true, true))
        .await
        .unwrap();
    let error = engine
        .execute_scrape_using(
            &plan.id,
            &ChangingSourceArtwork {
                source: PathBuf::from(&item.path),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "source_changed");
    for entry in plan.entries {
        assert!(!Path::new(&entry.path).exists());
    }
    assert_eq!(
        fs::read(&item.path).unwrap(),
        b"source replaced by another process while artwork was transferring"
    );
}

#[tokio::test]
async fn replacing_a_media_directory_with_a_link_cannot_write_sidecars_outside_the_library() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, false);
    mount_metadata(&server, false).await;
    let plan = engine
        .preview_scrape(&item.id, options(true, false))
        .await
        .unwrap();
    let directory = Path::new(&item.path).parent().unwrap();
    let outside = root.path().join("outside");
    fs::rename(directory, &outside).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(directory)
        .arg(&outside)
        .output()
        .unwrap()
        .status
        .success());
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, directory).unwrap();
    assert_eq!(
        engine.execute_scrape(&plan.id).await.unwrap_err().code,
        "unsafe_path"
    );
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    #[cfg(windows)]
    fs::remove_dir(directory).unwrap();
    #[cfg(unix)]
    fs::remove_file(directory).unwrap();
}
#[async_trait]
impl ArtworkProvider for CollisionArtwork {
    async fn image(&self, _: &str) -> Result<Vec<u8>> {
        fs::write(&self.path, b"collision inserted during download")?;
        Ok(jpeg())
    }
}

#[tokio::test]
async fn partial_writes_resume_after_restart_using_hashes_and_reject_external_edits() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, false);
    mount_metadata(&server, false).await;
    mount_artwork(&server).await;
    let plan = engine
        .preview_scrape(&item.id, options(true, true))
        .await
        .unwrap();
    let collision = PathBuf::from(&plan.entries[1].path);
    assert_eq!(
        engine
            .execute_scrape_using(
                &plan.id,
                &CollisionArtwork {
                    path: collision.clone()
                }
            )
            .await
            .unwrap_err()
            .code,
        "collision"
    );
    let nfo = PathBuf::from(&plan.entries[0].path);
    let original = fs::read(&nfo).unwrap();
    assert_eq!(
        fs::read(&collision).unwrap(),
        b"collision inserted during download"
    );
    assert_eq!(
        engine.scrape_plans().unwrap()[0].entries[0].disposition,
        SidecarDisposition::Written
    );
    // Simulate a crash after publishing a sidecar but before its journal completion commits.
    let key = format!("{}:{}", plan.id, plan.entries[0].id);
    let mut journal: serde_json::Value = engine.db.get("scrape_artifacts", &key).unwrap().unwrap();
    journal["complete"] = false.into();
    engine.db.put("scrape_artifacts", &key, &journal).unwrap();
    let data = engine.root.clone();
    drop(engine);
    let engine = Engine::with_vault(&data, Arc::new(TestVault)).unwrap();
    fs::remove_file(&collision).unwrap();
    fs::write(&nfo, b"external edit after partial write").unwrap();
    assert_eq!(
        engine
            .execute_scrape_using(&plan.id, &LocalArtwork { base: server.uri() })
            .await
            .unwrap_err()
            .code,
        "destination_changed"
    );
    assert_eq!(
        fs::read(&nfo).unwrap(),
        b"external edit after partial write"
    );
    fs::write(&nfo, &original).unwrap();
    let result = engine
        .execute_scrape_using(&plan.id, &LocalArtwork { base: server.uri() })
        .await
        .unwrap();
    assert_eq!(result.created.len(), 3);
    assert_eq!(fs::read(nfo).unwrap(), original);
    assert!(engine.scrape_plans().unwrap().is_empty());
}

#[tokio::test]
async fn changed_media_identity_and_unsafe_shared_scopes_require_new_previews() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, true);
    mount_metadata(&server, true).await;
    let plan = engine
        .preview_scrape(&item.id, options(true, false))
        .await
        .unwrap();
    engine
        .db
        .update::<LibraryItem>("library", &item.id, |item| {
            item.recognition.as_mut().unwrap().episodes = vec![3]
        })
        .unwrap();
    assert_eq!(
        engine.execute_scrape(&plan.id).await.unwrap_err().code,
        "source_changed"
    );
    assert!(!Path::new(&plan.entries[0].path).exists());
    engine.db.put("library", &item.id, &item).unwrap();
    fs::write(&item.path, b"changed source media").unwrap();
    assert_eq!(
        engine.execute_scrape(&plan.id).await.unwrap_err().code,
        "source_changed"
    );
    let library = engine.settings().unwrap().library_path;
    assert_eq!(
        engine
            .preview_scrape(
                &item.id,
                ScrapeOptions {
                    series_root: Some(library),
                    ..options(true, false)
                }
            )
            .await
            .unwrap_err()
            .code,
        "scrape_layout"
    );
    let show = Path::new(&item.path).parent().unwrap().parent().unwrap();
    let mut other = item.clone();
    other.id = "other".into();
    other.media.id = 99;
    other.path = show.join("other.mkv").to_string_lossy().into_owned();
    engine.db.put("library", &other.id, &other).unwrap();
    assert_eq!(
        engine
            .preview_scrape(
                &item.id,
                ScrapeOptions {
                    series_root: Some(show.to_string_lossy().into_owned()),
                    ..options(true, false)
                }
            )
            .await
            .unwrap_err()
            .code,
        "scrape_layout"
    );
}

#[tokio::test]
async fn missing_or_duplicate_episode_metadata_cannot_generate_incorrect_sidecars() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, true);
    let mut settings = engine.settings().unwrap();
    settings.memory_cache = false;
    engine.save_settings(settings).unwrap();
    Mock::given(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(metadata("tv")))
        .mount(&server)
        .await;
    let mut missing = season();
    missing["episodes"]
        .as_array_mut()
        .unwrap()
        .retain(|ep| ep["episode_number"] != 4);
    let season_mock = Mock::given(path("/tv/42/season/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(missing))
        .mount_as_scoped(&server)
        .await;
    assert_eq!(
        engine
            .preview_scrape(&item.id, options(true, false))
            .await
            .unwrap_err()
            .code,
        "scrape_episode_missing"
    );
    drop(season_mock);
    server.reset().await;
    Mock::given(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(metadata("tv")))
        .mount(&server)
        .await;
    let mut duplicate = season();
    let episode = duplicate["episodes"][0].clone();
    duplicate["episodes"].as_array_mut().unwrap().push(episode);
    Mock::given(path("/tv/42/season/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(duplicate))
        .mount(&server)
        .await;
    assert_eq!(
        engine
            .preview_scrape(&item.id, options(true, false))
            .await
            .unwrap_err()
            .code,
        "invalid_data"
    );
    assert!(engine.scrape_plans().unwrap().is_empty());
    assert!(!Path::new(&item.path).with_extension("nfo").exists());
}

#[tokio::test]
async fn metadata_preview_can_be_cancelled_while_waiting_for_the_provider() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, false);
    Mock::given(path("/movie/42"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(metadata("movie"))
                .set_delay(Duration::from_secs(20)),
        )
        .mount(&server)
        .await;
    let worker = engine.clone();
    let task =
        tokio::spawn(async move { worker.preview_scrape(&item.id, options(true, false)).await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while server.received_requests().await.unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let job = engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .into_iter()
        .find(|j| j.kind == "scrape_preview" && j.state == "running")
        .unwrap();
    engine.cancel_job(&job.id).unwrap();
    let error = tokio::time::timeout(Duration::from_secs(1), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(error.code, "cancelled");
    assert!(engine.scrape_plans().unwrap().is_empty());
    assert_eq!(
        engine
            .db
            .get::<Job>("jobs", &job.id)
            .unwrap()
            .unwrap()
            .state,
        "cancelled"
    );
}

#[tokio::test]
async fn artwork_transfer_can_be_cancelled_before_any_sidecar_is_published() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let (engine, item) = setup(root.path(), &server, false);
    mount_metadata(&server, false).await;
    Mock::given(wiremock::matchers::path_regex("^/t/p/"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(jpeg())
                .set_delay(Duration::from_secs(20)),
        )
        .mount(&server)
        .await;
    let plan = engine
        .preview_scrape(&item.id, options(true, true))
        .await
        .unwrap();
    let worker = engine.clone();
    let plan_id = plan.id.clone();
    let base = server.uri();
    let task = tokio::spawn(async move {
        worker
            .execute_scrape_using(&plan_id, &LocalArtwork { base })
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while !server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .any(|r| r.url.path().starts_with("/t/p/"))
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let job = engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .into_iter()
        .find(|j| j.kind == "scrape" && j.state == "running")
        .unwrap();
    engine.cancel_job(&job.id).unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .code,
        "cancelled"
    );
    for entry in plan.entries {
        assert!(!Path::new(&entry.path).exists());
    }
    assert_eq!(engine.scrape_plans().unwrap().len(), 1);
}

#[tokio::test]
async fn metadata_and_artwork_contracts_validate_sizes_origins_and_image_paths() {
    let server = MockServer::start().await;
    Mock::given(path("/movie/42")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"id":42,"title":"Test","poster_path":"/../../private.jpg","backdrop_path":"//untrusted.example/art.jpg"}))).mount(&server).await;
    let provider = Tmdb {
        client: moviepilot_core::providers::client().unwrap(),
        base: server.uri(),
        token: "secret".into(),
    };
    let metadata = provider.rich_details(42, "movie", "en").await.unwrap();
    assert!(metadata.media.poster.is_none());
    assert!(metadata.media.backdrop.is_none());
    let artwork = HttpArtwork {
        client: moviepilot_core::providers::client().unwrap(),
        origins: vec![server.uri()],
    };
    assert_eq!(
        artwork
            .image("https://untrusted.example/image.jpg")
            .await
            .unwrap_err()
            .code,
        "artwork_invalid"
    );
    Mock::given(path("/large.jpg"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0; 16 * 1024 * 1024 + 1]))
        .mount(&server)
        .await;
    assert_eq!(
        artwork
            .image(&format!("{}/large.jpg", server.uri()))
            .await
            .unwrap_err()
            .code,
        "metadata_limit"
    );
}
