use async_trait::async_trait;
use moviepilot_core::{
    models::*, naming, providers::ArtworkProvider, scrape::batch::ScrapeBatchRequest, vault::Vault,
    Engine, Result,
};
use serde_json::json;
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tempfile::tempdir;
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("group-test-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Tests must not write real credentials")
    }
}

fn setup(root: &Path, server: &MockServer) -> Arc<Engine> {
    let engine = Engine::with_vault(&root.join("data"), Arc::new(TestVault)).unwrap();
    let library = root.join("Media");
    fs::create_dir_all(&library).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.tmdb_url = server.uri();
    settings.language = "en".into();
    engine.save_settings(settings).unwrap();
    engine
}

fn item(engine: &Engine, id: &str, name: &str, group: Option<&str>) -> LibraryItem {
    let source = Path::new(&engine.settings().unwrap().library_path).join(name);
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, b"preserved original media").unwrap();
    let media: Media = serde_json::from_value(json!({
        "episode_group":group,"id":42,"kind":"tv","title":"Grouped Show",
        "original_title":"Original Show","year":"2026","overview":"",
        "poster":null,"backdrop":null,"rating":0
    }))
    .unwrap();
    let value = LibraryItem {
        id: id.into(),
        media,
        path: source.to_string_lossy().into_owned(),
        added_at: "2026-10-29T00:00:00Z".into(),
        recognition: Some(moviepilot_core::recognize::recognize(
            source.file_stem().unwrap().to_str().unwrap(),
        )),
        availability: LibraryAvailability::Present,
        checked_at: None,
        location: None,
        classification: None,
    };
    engine.db.put("library", &value.id, &value).unwrap();
    value
}

async fn mount_metadata(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/tv/42"))
        .and(header("authorization", "Bearer group-test-token"))
        .and(query_param("language", "en-US"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"name":"Grouped Show","original_name":"Original Show",
            "first_air_date":"2026-01-01","overview":"Series plot",
            "poster_path":"/show.jpg","backdrop_path":"/background.jpg",
            "number_of_episodes":99,"seasons":[]
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tv/42/episode_groups"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"results":[
                {"id":"collection","name":"Collection","description":"Alternate cut",
                 "type":3,"group_count":1,"episode_count":2},
                {"id":"other","name":"Other","description":"Another order",
                 "type":3,"group_count":1,"episode_count":2}
            ]
        })))
        .mount(server)
        .await;
    for group in ["collection", "other"] {
        Mock::given(method("GET"))
            .and(path(format!("/tv/episode_group/{group}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":group,"name":"Collection","description":"Alternate cut",
                "type":3,"group_count":1,"episode_count":2,"show_id":42,
                "groups":[{"id":"collection-season","name":"Collected stories","order":3,
                    "episodes":[
                        {"id":205,"season_number":2,"episode_number":5,"order":9,
                         "name":"Later aired episode first","overview":"Second season story",
                         "air_date":"2025-06-07","still_path":"/later.jpg","runtime":42},
                        {"id":103,"season_number":1,"episode_number":3,"order":0,
                         "name":"Earlier aired episode second","overview":"First season story",
                         "air_date":"2024-01-02","still_path":"/earlier.jpg","runtime":41}
                    ]}]
            })))
            .mount(server)
            .await;
    }
}

#[derive(Default)]
struct Images(Mutex<Vec<String>>);
#[async_trait]
impl ArtworkProvider for Images {
    async fn image(&self, url: &str) -> Result<Vec<u8>> {
        self.0.lock().unwrap().push(url.to_owned());
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 2, image::Rgb([30, 60, 90])))
            .write_to(&mut bytes, image::ImageFormat::Jpeg)
            .unwrap();
        Ok(bytes.into_inner())
    }
}

fn options(show: Option<&Path>, artwork: bool) -> ScrapeOptions {
    ScrapeOptions {
        nfo: true,
        artwork,
        series_root: show.map(|path| path.to_string_lossy().into_owned()),
        replace_existing: false,
        all_season_artwork: false,
    }
}

fn xml_values(xml: &str, tag: &str) -> Vec<String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut values = vec![];
    loop {
        match reader.read_event().unwrap() {
            quick_xml::events::Event::Start(e) if e.name().as_ref() == tag => {
                let text = reader.read_text(e.name()).unwrap();
                if !text.is_empty() {
                    values.push(quick_xml::escape::unescape(&text).unwrap().into_owned());
                }
            }
            quick_xml::events::Event::Eof => return values,
            _ => {}
        }
    }
}

fn nfo(plan: &ScrapePlan, kind: &str) -> String {
    plan.entries
        .iter()
        .find(|entry| entry.kind == kind)
        .unwrap()
        .nfo_text
        .clone()
        .unwrap()
}

#[tokio::test]
async fn grouped_scrape_freezes_cross_season_metadata_and_artwork_across_restart() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let item = item(
        &engine,
        "grouped",
        "Show/Season 03/Grouped.S03E01E02.mkv",
        Some("collection"),
    );
    mount_metadata(&server).await;
    let source = PathBuf::from(&item.path);
    let show = source.parent().unwrap().parent().unwrap();
    let plan = engine
        .preview_scrape(&item.id, options(Some(show), true))
        .await
        .unwrap();
    assert_eq!(plan.media.episode_group.as_deref(), Some("collection"));
    let episode_nfo = nfo(&plan, "episode_nfo");
    assert_eq!(xml_values(&episode_nfo, "season"), ["3", "3"]);
    assert_eq!(xml_values(&episode_nfo, "episode"), ["1", "2"]);
    assert_eq!(xml_values(&episode_nfo, "id"), ["205", "103"]);
    assert_eq!(
        xml_values(&episode_nfo, "title"),
        ["Later aired episode first", "Earlier aired episode second"]
    );
    assert_eq!(
        xml_values(&episode_nfo, "aired"),
        ["2025-06-07", "2024-01-02"]
    );
    assert_eq!(
        xml_values(&episode_nfo, "episodegroup"),
        ["collection", "collection"]
    );
    let season_nfo = nfo(&plan, "season_nfo");
    assert_eq!(xml_values(&season_nfo, "title"), ["Collected stories"]);
    assert!(xml_values(&season_nfo, "uniqueid").is_empty());
    assert_eq!(xml_values(&season_nfo, "episodegroup"), ["collection"]);
    assert_eq!(
        xml_values(&nfo(&plan, "show_nfo"), "episodegroup"),
        ["collection"]
    );
    let cached = engine
        .db
        .get::<MediaMetadata>("media_metadata", "tv:42:g:collection")
        .unwrap()
        .unwrap();
    assert_eq!(cached.media.episode_group.as_deref(), Some("collection"));
    assert_eq!(cached.episode_count, Some(2));
    assert!(engine
        .db
        .get::<MediaMetadata>("media_metadata", "tv:42")
        .unwrap()
        .is_none());
    assert!(plan
        .entries
        .iter()
        .all(|entry| !Path::new(&entry.path).exists()));
    let request_count = server.received_requests().await.unwrap().len();
    let data = engine.root.clone();
    drop(engine);
    let engine = Engine::with_vault(&data, Arc::new(TestVault)).unwrap();
    assert_eq!(engine.scrape_plans().unwrap()[0].id, plan.id);
    let images = Images::default();
    let result = engine
        .execute_scrape_using(&plan.id, &images)
        .await
        .unwrap();
    assert!(!result.created.is_empty());
    assert_eq!(fs::read(&source).unwrap(), b"preserved original media");
    assert_eq!(
        fs::read_to_string(source.with_extension("nfo")).unwrap(),
        episode_nfo
    );
    assert!(images
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|url| url.ends_with("/later.jpg")));
    assert!(!images
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|url| url.ends_with("/earlier.jpg")));
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), request_count);
    assert!(requests
        .iter()
        .all(|request| !request.url.path().contains("/season/")));
}

#[tokio::test]
async fn changing_only_the_selected_order_invalidates_an_existing_preview() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let mut item = item(&engine, "item", "Grouped.S03E01.mkv", Some("collection"));
    mount_metadata(&server).await;
    let plan = engine
        .preview_scrape(&item.id, options(None, false))
        .await
        .unwrap();
    item.media.episode_group = Some("other".into());
    engine.db.put("library", &item.id, &item).unwrap();
    assert_eq!(
        engine.execute_scrape(&plan.id).await.unwrap_err().code,
        "source_changed"
    );
    assert!(!Path::new(&item.path).with_extension("nfo").exists());
    assert_eq!(fs::read(&item.path).unwrap(), b"preserved original media");
}

#[tokio::test]
async fn mixed_episode_orders_cannot_share_show_sidecars_in_a_batch() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let first = item(
        &engine,
        "one",
        "Show/Season 03/One.S03E01.mkv",
        Some("collection"),
    );
    let second = item(
        &engine,
        "two",
        "Show/Season 03/Two.S03E02.mkv",
        Some("other"),
    );
    mount_metadata(&server).await;
    let show = Path::new(&first.path).parent().unwrap().parent().unwrap();
    let batch = engine
        .preview_scrape_batch(
            [&first, &second]
                .map(|item| ScrapeBatchRequest {
                    item_id: item.id.clone(),
                    series_root: Some(show.to_string_lossy().into_owned()),
                    replace_existing: false,
                    all_season_artwork: false,
                })
                .to_vec(),
            true,
            true,
        )
        .await
        .unwrap();
    assert!(batch.entries.iter().all(|entry| {
        entry.plan.is_none()
            && entry
                .error
                .as_ref()
                .is_some_and(|error| error.code == "scrape_layout")
    }));
    assert!(!show.join("tvshow.nfo").exists());
    assert_eq!(fs::read(&first.path).unwrap(), b"preserved original media");
    assert_eq!(fs::read(&second.path).unwrap(), b"preserved original media");
}

#[tokio::test]
async fn grouped_nfo_round_trips_without_parent_sidecars_and_preserves_numbering() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let item = item(&engine, "item", "Grouped.S03E01E02.mkv", Some("collection"));
    mount_metadata(&server).await;
    let plan = engine
        .preview_scrape(&item.id, options(None, false))
        .await
        .unwrap();
    engine.execute_scrape(&plan.id).await.unwrap();
    let library = engine.settings().unwrap().library_path;
    let importer =
        Engine::with_vault(&root.path().join("import-data"), Arc::new(TestVault)).unwrap();
    let mut settings = importer.settings().unwrap();
    settings.library_path = library;
    importer.save_settings(settings).unwrap();
    importer.scan_library().await.unwrap();
    let ids: Vec<_> = importer
        .library_inventory()
        .unwrap()
        .files
        .into_iter()
        .map(|file| file.id)
        .collect();
    let import = importer.preview_nfo_import(ids.clone()).await.unwrap();
    let entry = &import.entries[0];
    assert!(entry.error_code.is_none());
    assert_eq!(
        entry.media.as_ref().unwrap().episode_group.as_deref(),
        Some("collection")
    );
    assert_eq!(entry.season, Some(3));
    assert_eq!(entry.episodes, [1, 2]);
    let data = importer.root.clone();
    drop(importer);
    let importer = Engine::with_vault(&data, Arc::new(TestVault)).unwrap();
    let imported = importer.execute_nfo_import(import.id, ids).await.unwrap();
    assert_eq!(
        imported.items[0].media.episode_group.as_deref(),
        Some("collection")
    );
    assert_eq!(
        imported.items[0].recognition.as_ref().unwrap().season,
        Some(3)
    );
    assert_eq!(
        imported.items[0].recognition.as_ref().unwrap().episodes,
        [1, 2]
    );
    assert_eq!(fs::read(&item.path).unwrap(), b"preserved original media");
}

#[tokio::test]
async fn nfo_import_rejects_conflicting_orders_and_invalid_group_markers() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let item = item(
        &engine,
        "item",
        "Show/Grouped.S03E01.mkv",
        Some("collection"),
    );
    let source = Path::new(&item.path);
    let episode = |group: &str, number: u32| {
        format!(
        "<episodedetails><showtitle>Show</showtitle><season>3</season><episode>{number}</episode><showid type=\"tmdb\">42</showid><episodegroup>{group}</episodegroup></episodedetails>"
    )
    };
    fs::write(source.with_extension("nfo"), episode("collection", 1)).unwrap();
    fs::write(
        source.parent().unwrap().join("tvshow.nfo"),
        "<tvshow><title>Show</title><tmdbid>42</tmdbid><episodegroup>other</episodegroup></tvshow>",
    )
    .unwrap();
    engine.scan_library().await.unwrap();
    let ids: Vec<_> = engine
        .library_inventory()
        .unwrap()
        .files
        .into_iter()
        .map(|file| file.id)
        .collect();
    let preview = engine.preview_nfo_import(ids.clone()).await.unwrap();
    assert_eq!(
        preview.entries[0].error_code.as_deref(),
        Some("nfo_identity")
    );
    fs::remove_file(source.parent().unwrap().join("tvshow.nfo")).unwrap();
    for invalid in [
        format!("{}{}", episode("collection", 1), episode("other", 2)),
        episode("../collection", 1),
    ] {
        fs::write(source.with_extension("nfo"), invalid).unwrap();
        let preview = engine.preview_nfo_import(ids.clone()).await.unwrap();
        assert_eq!(
            preview.entries[0].error_code.as_deref(),
            Some("nfo_identity")
        );
    }
    // A reviewed parent can supply the order for legacy episode blocks without a marker.
    fs::write(
        source.with_extension("nfo"),
        "<episodedetails><season>3</season><episode>1</episode></episodedetails>",
    )
    .unwrap();
    fs::write(
        source.parent().unwrap().join("tvshow.nfo"),
        "<tvshow><title>Show</title><tmdbid>42</tmdbid><episodegroup>collection</episodegroup></tvshow>",
    )
    .unwrap();
    let preview = engine.preview_nfo_import(ids).await.unwrap();
    assert!(preview.entries[0].error_code.is_none());
    assert_eq!(
        preview.entries[0]
            .media
            .as_ref()
            .unwrap()
            .episode_group
            .as_deref(),
        Some("collection")
    );
}

#[test]
fn naming_can_separate_orders_without_remapping_numeric_episode_coordinates() {
    let mut media: Media = serde_json::from_value(json!({
        "episode_group":"collection","id":42,"kind":"tv","title":"Show",
        "original_title":"Show","year":"2026","overview":"","poster":null,"backdrop":null,"rating":0
    }))
    .unwrap();
    let rules = NamingRules {
        tv: "{{ title }}/{{ episode_group }}/Season {{ season }}/{{ season_episode }}{{ fileExt }}"
            .into(),
        ..Default::default()
    };
    let request = |media| NamingPreviewRequest {
        rules: rules.clone(),
        media,
        filename: "Show.S03E01E02.mkv".into(),
        multiple_files: false,
    };
    assert_eq!(
        naming::preview(&request(media.clone())).unwrap(),
        "Show/collection/Season 03/S03E01E02.mkv"
    );
    media.episode_group = None;
    assert_eq!(
        naming::preview(&request(media)).unwrap(),
        "Show/aired/Season 03/S03E01E02.mkv"
    );
}
