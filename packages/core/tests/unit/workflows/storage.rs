use super::*;
use crate::storage_browser::StorageConnectionConfig;
use std::io::Cursor;
use wiremock::{
    matchers::{body_bytes, header, method, path},
    Mock, MockServer, ResponseTemplate,
};

#[test]
fn shared_sidecars_require_a_matching_season_and_series_parent() {
    for folder in ["Show/Season 01", "Show/S01", "Show/第一季"] {
        assert_eq!(series_sidecar_directory(folder, 1), Some("Show"));
        let path = Path::new(folder).join("E02.mkv");
        let words = crate::recognize::words::Words::new(&[]).unwrap();
        let recognized = hints::infer(Path::new(""), &path, &words)
            .unwrap()
            .recognition;
        assert_eq!(recognized.season, Some(1));
        assert_eq!(recognized.episodes, vec![2]);
        assert_eq!(recognized.title, "Show");
    }
    for folder in [
        "Season 01",
        "Show/S02",
        "Show/Season 1 extras",
        "Show/S01E01",
    ] {
        assert_eq!(series_sidecar_directory(folder, 1), None);
    }
}

#[tokio::test]
async fn storage_workflow_scrapes_the_organized_copy_and_preserves_existing_sidecars() {
    struct MetadataVault;
    impl crate::vault::Vault for MetadataVault {
        fn get(&self, key: &str) -> Result<String> {
            assert_eq!(key, "tmdb_token");
            Ok("fixture".into())
        }
        fn set(&self, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
    }
    let server = MockServer::start().await;
    let movie = json!({"id":42,"title":"Example Film","release_date":"2022-01-01"});
    Mock::given(path("/search/movie"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page":1,"total_pages":1,"total_results":1,"results":[movie.clone()]
        })))
        .mount(&server)
        .await;
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(movie))
        .mount(&server)
        .await;
    let fixture = tempfile::tempdir().unwrap();
    let library = fixture.path().join("library");
    std::fs::create_dir(&library).unwrap();
    let video = library.join("Example.Film.2022.mkv");
    let destination = library.join("Movies/Retitled.mkv");
    let nfo = destination.with_extension("nfo");
    std::fs::write(&video, b"video").unwrap();
    let engine =
        Engine::with_vault(&fixture.path().join("profile"), Arc::new(MetadataVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    settings.tmdb_url = server.uri();
    settings.naming.movie = "Movies/Retitled{{ fileExt }}".into();
    engine.save_settings(settings).unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let target = StorageListRequest {
        root_id: "library".into(),
        path: String::new(),
        show_hidden: false,
    };
    let scan = engine.scan_workflow_storage(&target, &flag).await.unwrap();
    let files: Vec<StorageFileDownloadRequest> =
        serde_json::from_value(scan["files"].clone()).unwrap();
    let organized = engine
        .organize_workflow_storage("run-one", "organize", &files, &target, &flag)
        .await
        .unwrap();
    assert_eq!(organized["all_completed"], true);
    assert_eq!(organized["files"], scan["files"]);
    assert_eq!(organized["destinations"][0]["path"], "Movies/Retitled.mkv");
    let repeated = engine
        .organize_workflow_storage("run-two", "organize", &files, &target, &flag)
        .await
        .unwrap();
    assert_eq!(repeated["transfers"], json!([]));
    assert_eq!(repeated["destinations"], organized["destinations"]);
    let files: Vec<StorageFileDownloadRequest> =
        serde_json::from_value(organized["destinations"].clone()).unwrap();
    let first = engine
        .scrape_workflow_storage("local-first", &files, false, &flag)
        .await
        .unwrap();
    assert_eq!(first["created"], 1, "{first}");
    assert!(std::fs::read_to_string(&nfo)
        .unwrap()
        .contains("<title>Example Film</title>"));
    assert!(!video.with_extension("nfo").exists());
    std::fs::write(&nfo, b"existing").unwrap();
    let second = engine
        .scrape_workflow_storage("local-second", &files, false, &flag)
        .await
        .unwrap();
    assert_eq!(second["preserved"], 1);
    assert_eq!(std::fs::read(&nfo).unwrap(), b"existing");
    std::fs::write(&destination, b"changed video").unwrap();
    let stale = engine
        .scrape_workflow_storage("local-stale", &files, false, &flag)
        .await
        .unwrap_err();
    assert_eq!(stale.code, "storage_changed");
    assert_eq!(std::fs::read(&nfo).unwrap(), b"existing");
}

#[tokio::test]
async fn artwork_is_validated_before_conditional_webdav_write() {
    let server = MockServer::start().await;
    let listing = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
      <d:response><d:href>/dav/movie.mkv</d:href><d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength><d:getetag>&quot;video&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .respond_with(ResponseTemplate::new(207).set_body_string(listing))
        .mount(&server)
        .await;
    let mut image = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2)
        .write_to(&mut image, image::ImageFormat::Png)
        .unwrap();
    let image = image.into_inner();
    Mock::given(method("GET"))
        .and(path("/image.png"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(image.clone()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/invalid.png"))
        .respond_with(ResponseTemplate::new(200).set_body_string("invalid"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/dav/movie-thumb.png"))
        .and(header("if-none-match", "*"))
        .and(body_bytes(image))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;
    let profile = tempfile::tempdir().unwrap();
    crate::vault::ProfileVault::new(profile.path())
        .initialize()
        .unwrap();
    let engine = Engine::open(profile.path()).unwrap();
    let connection = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "DAV".into(),
                kind: "webdav".into(),
                url: format!("{}/dav", server.uri()),
                base_path: String::new(),
                enabled: true,
            },
            None,
        )
        .unwrap();
    let page = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: connection.config.id,
            path: String::new(),
        })
        .await
        .unwrap();
    let file = StorageFileDownloadRequest {
        root_id: page.root.id,
        root_revision: page.root.revision,
        path: page.entries[0].path.clone(),
        revision: page.entries[0].revision.clone(),
    };
    let target = StorageTransferTarget {
        root_id: file.root_id.clone(),
        root_revision: file.root_revision.clone(),
        directory: String::new(),
        name: "movie-thumb.png".into(),
    };
    let provider = HttpArtwork {
        client: engine.http.clone(),
        origins: vec![server.uri()],
    };
    let flag = Arc::new(AtomicBool::new(false));
    let invalid = engine
        .publish_sidecar(
            &file,
            &target,
            SidecarPayload::Artwork(format!("{}/invalid.png", server.uri())),
            &provider,
            false,
            &flag,
        )
        .await
        .unwrap_err();
    assert_eq!(invalid.code, "artwork_invalid");
    let valid = engine
        .publish_sidecar(
            &file,
            &target,
            SidecarPayload::Artwork(format!("{}/image.png", server.uri())),
            &provider,
            false,
            &flag,
        )
        .await
        .unwrap();
    assert!(valid);
    server.verify().await;
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.method.as_str() == "PUT")
            .count(),
        1
    );
}
