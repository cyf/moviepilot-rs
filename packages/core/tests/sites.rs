use moviepilot_core::{
    models::*, providers::SiteProvider, sites::DirectSite, vault::Vault, AppError, Engine, Result,
};
use serde_json::json;
use std::{
    collections::HashMap,
    io::{Cursor, Write},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tempfile::tempdir;
use wiremock::{
    matchers::{body_bytes, body_partial_json, header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const TORRENT: &[u8] = b"d4:infod6:lengthi5e4:name15:A.Film.2026.mkv12:piece lengthi16e6:pieces20:12345678901234567890ee";
const HASH: &str = "016059aee685bdaf5c74839f81b7e91398ba55ac";
const COOKIE: &str = "uid=7; pass=PRIVATE_COOKIE";
#[derive(Default)]
struct MemoryVault {
    values: Mutex<HashMap<String, String>>,
    fail: AtomicBool,
}
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.values
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing secret"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        if self.fail.load(Ordering::Relaxed) {
            return Err(AppError::new("credential_store", "Vault unavailable"));
        }
        let mut values = self.values.lock().unwrap();
        if value.is_empty() {
            values.remove(key);
        } else {
            values.insert(key.into(), value.into());
        }
        Ok(())
    }
}
fn config(server: &MockServer, name: &str) -> SiteConfig {
    SiteConfig {
        name: name.into(),
        url: server.uri(),
        ..SiteConfig::default()
    }
}
fn html(id: u32) -> String {
    format!(
        r#"<!doctype html><table class="torrents"><tr><td class="colhead">名称</td><td class="colhead">大小</td><td class="colhead"><img alt="Seeders" src="seeders.gif"></td></tr><tr><td><table><tr><td><a href="details.php?id={id}" title="A Film 2026 1080p WEB-DL">A Film</a></td></tr></table><a href="download.php?id={id}&amp;passkey=PRIVATE_URL">Download</a></td><td>1.5 GiB</td><td>1,234</td></tr></table>"#
    )
}
async fn listing(server: &MockServer, id: u32) {
    Mock::given(method("GET"))
        .and(path("/torrents.php"))
        .respond_with(ResponseTemplate::new(200).set_body_string(html(id)))
        .mount(server)
        .await;
}

#[tokio::test]
async fn tv_season_search_filters_packs_and_episodes_before_returning_releases() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.prowlarr_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine.set_secret("prowlarr_key", "fixture").unwrap();
    engine
        .save_site(config(&server, "Nexus"), Some(COOKIE))
        .unwrap();

    let titles = [
        "A Show S00 1080p",
        "A Show S00E02 1080p",
        "A Show S02E01 1080p",
        "A Show E02 1080p",
        "A Show 2026 1080p",
    ];
    let releases = titles
        .iter()
        .enumerate()
        .map(|(index, title)| {
            let hash = format!("{:040x}", index + 1);
            json!({
                "guid": index.to_string(), "title": title, "indexer": "Fixture",
                "downloadUrl": format!("magnet:?xt=urn:btih:{hash}"),
                "protocol": "torrent", "size": 1024, "seeders": 10
            })
        })
        .collect::<Vec<_>>();
    Mock::given(path("/api/v1/search"))
        .and(query_param("query", "A Show"))
        .and(query_param("categories", "5000"))
        .respond_with(ResponseTemplate::new(200).set_body_json(releases))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/torrents.php"))
        .and(query_param("search", "A Show"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(html(7).replace("A Film 2026 1080p WEB-DL", "A Show S00E03 720p")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let result = engine
        .search_resources_with_query(&ResourceQuery::TvSeason {
            query: "A Show".into(),
            season: 0,
            media: None,
        })
        .await
        .unwrap();
    assert!(result.failures.is_empty(), "{:?}", result.failures);
    let mut titles = result
        .releases
        .iter()
        .map(|release| release.title.as_str())
        .collect::<Vec<_>>();
    titles.sort_unstable();
    assert_eq!(
        titles,
        [
            "A Show S00 1080p",
            "A Show S00E02 1080p",
            "A Show S00E03 720p"
        ]
    );
}

#[tokio::test]
async fn movie_title_search_keeps_aliases_and_excludes_other_editions_of_the_title() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.prowlarr_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine.set_secret("prowlarr_key", "fixture").unwrap();
    engine
        .save_site(config(&server, "Nexus"), Some(COOKIE))
        .unwrap();
    listing(&server, 7).await;

    let candidates = [
        ("Another Name 2025 1080p WEB-DL", None),
        ("A Film 1992 1080p WEB-DL", None),
        ("A Different Film 2026 1080p WEB-DL", None),
        ("A Film S02E01 1080p WEB-DL", Some(42)),
        ("A Film 2026 2160p WEB-DL", Some(43)),
        ("Unknown Release 1080p WEB-DL", Some(42)),
    ];
    let releases = candidates
        .iter()
        .enumerate()
        .map(|(index, (title, imdb))| {
            let hash = format!("{:040x}", index + 1);
            let imdb = match imdb {
                Some(43) => json!("0000043"),
                _ => json!(imdb),
            };
            json!({
                "guid": index.to_string(), "title": title, "indexer": "Fixture", "imdbId": imdb,
                "downloadUrl": format!("magnet:?xt=urn:btih:{hash}"),
                "protocol": "torrent", "size": 1024, "seeders": 10
            })
        })
        .collect::<Vec<_>>();
    Mock::given(path("/api/v1/search"))
        .and(query_param("query", "A Film"))
        .and(query_param("categories", "2000"))
        .respond_with(ResponseTemplate::new(200).set_body_json(releases))
        .expect(1)
        .mount(&server)
        .await;

    let media = serde_json::from_value(json!({
        "id": 42, "kind": "movie", "title": "A Film", "original_title": "Original",
        "aliases": ["Another Name"], "year": "2026", "imdb_id": "tt0000042",
        "overview": "", "poster": null, "backdrop": null, "rating": 8
    }))
    .unwrap();
    let result = engine
        .search_resources_with_query(&ResourceQuery::MovieTitle {
            query: "A Film".into(),
            media: Box::new(media),
        })
        .await
        .unwrap();
    assert!(result.failures.is_empty(), "{:?}", result.failures);
    let mut titles = result
        .releases
        .iter()
        .map(|release| release.title.as_str())
        .collect::<Vec<_>>();
    titles.sort_unstable();
    assert_eq!(
        titles,
        [
            "A Film 2026 1080p WEB-DL",
            "Another Name 2025 1080p WEB-DL",
            "Unknown Release 1080p WEB-DL"
        ]
    );
}

#[tokio::test]
async fn catalog_season_search_retries_the_original_title_and_keeps_the_requested_show() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.prowlarr_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine.set_secret("prowlarr_key", "fixture").unwrap();
    for (keyword, titles) in [
        ("本地剧名", &["Other Show S02E03 1080p"][..]),
        (
            "Original Show",
            &["Original Show S02E03 1080p", "Original Show S03E03 1080p"][..],
        ),
    ] {
        let releases = titles.iter().enumerate().map(|(index, title)| {
            let hash = format!("{:040x}", if keyword == "Original Show" { 2 + index } else { 1 });
            json!({"guid":hash,"title":title,"indexer":"Fixture", "protocol":"torrent", "size":1024,"seeders":10,
                "downloadUrl":format!("magnet:?xt=urn:btih:{hash}")})
        }).collect::<Vec<_>>();
        Mock::given(path("/api/v1/search"))
            .and(query_param("query", keyword))
            .and(query_param("categories", "5000"))
            .respond_with(ResponseTemplate::new(200).set_body_json(releases))
            .expect(1)
            .mount(&server)
            .await;
    }
    let media = serde_json::from_value(json!({
        "id":42,"kind":"tv","title":"本地剧名","original_title":"Original Show","year":"2026",
        "overview":"","rating":8
    }))
    .unwrap();
    let result = engine
        .search_resources_with_query(&ResourceQuery::TvSeason {
            query: "本地剧名".into(),
            season: 2,
            media: Some(Box::new(media)),
        })
        .await
        .unwrap();
    assert!(result.failures.is_empty(), "{:?}", result.failures);
    assert_eq!(result.releases.len(), 1);
    assert_eq!(result.releases[0].title, "Original Show S02E03 1080p");
    server.verify().await;
}

#[tokio::test]
async fn movie_search_finds_releases_listed_under_the_original_title() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.prowlarr_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine.set_secret("prowlarr_key", "fixture").unwrap();
    let mut site = config(&server, "IPTorrents");
    site.kind = SiteKind::Iptorrents;
    engine.save_site(site, Some(COOKIE)).unwrap();

    for (keyword, title, hash) in [
        ("电影", "电影 1990 1080p WEB-DL", HASH),
        (
            "Original Name",
            "Original Name 2026 1080p WEB-DL",
            "1111111111111111111111111111111111111111",
        ),
    ] {
        Mock::given(path("/api/v1/search"))
            .and(query_param("query", keyword))
            .and(query_param("categories", "2000"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                "guid": hash, "title": title, "indexer": "Fixture",
                "downloadUrl": format!("magnet:?xt=urn:btih:{hash}"),
                "protocol": "torrent", "size": 1024, "seeders": 10
            }])))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(path("/t"))
        .and(query_param("q", "Original Name"))
        .and(query_param("72", ""))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<table id="torrents"><tr><td><a href="/t/7">Original Name 2026 720p</a><a href="https://www.imdb.com/title/tt0000042/">IMDb</a><a href="/download.php/7">Download</a></td></tr></table>"#,
        ))
        .expect(1)
        .mount(&server)
        .await;

    let media = serde_json::from_value(json!({
        "id": 42, "kind": "movie", "title": "电影", "original_title": "Original Name",
        "year": "2026", "overview": "", "poster": null, "backdrop": null, "rating": 8
    }))
    .unwrap();
    let result = engine
        .search_resources_with_query(&ResourceQuery::MovieTitle {
            query: "电影".into(),
            media: Box::new(media),
        })
        .await
        .unwrap();
    assert!(result.failures.is_empty(), "{:?}", result.failures);
    assert!(result.releases.iter().any(|release| {
        release.title == "Original Name 2026 720p"
            && release.attributes.imdb_id.as_deref() == Some("tt0000042")
    }));
    let mut titles = result
        .releases
        .iter()
        .map(|release| release.title.as_str())
        .collect::<Vec<_>>();
    titles.sort_unstable();
    assert_eq!(
        titles,
        ["Original Name 2026 1080p WEB-DL", "Original Name 2026 720p"]
    );
}

#[tokio::test]
async fn mteam_search_advertises_subtitles_for_direct_releases_only() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.prowlarr_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine.set_secret("prowlarr_key", "prowlarr-key").unwrap();
    let mut site = config(&server, "M-Team");
    site.kind = SiteKind::Mtorrent;
    engine.save_site(site, Some("tracker-key")).unwrap();
    Mock::given(method("POST"))
        .and(path("/api/torrent/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 0, "data": {
                "data": [{"id":"42","name":"A Film 2026 1080p","size":"1024","status":{"seeders":"7"}}],
                "pageNumber": 1, "totalPages": 1
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "guid":"other", "title":"A Film 2026 720p", "indexer":"M-Team",
            "downloadUrl":"https://tracker.invalid/file", "protocol":"torrent", "size":1024,"seeders":10
        }])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/subtitle/list"))
        .and(header("x-api-key", "tracker-key"))
        .and(body_bytes("id=42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 0, "data": [{"id":21,"filename":"Film.en.srt","lang":"en"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let result = engine.search_resources("A Film").await.unwrap();
    assert!(result.failures.is_empty(), "{:?}", result.failures);
    let direct = result
        .releases
        .iter()
        .find(|release| release.title.contains("1080p"))
        .unwrap();
    let aggregated = result
        .releases
        .iter()
        .find(|release| release.title.contains("720p"))
        .unwrap();
    assert_eq!(direct.indexer, aggregated.indexer);
    assert_eq!(direct.attributes.tracker_subtitles, Some(true));
    assert_eq!(aggregated.attributes.tracker_subtitles, None);
    assert_eq!(
        engine.release_subtitles(&direct.guid).await.unwrap()[0].file_id,
        21
    );
    assert_eq!(
        engine
            .release_subtitles(&aggregated.guid)
            .await
            .unwrap_err()
            .code,
        "subtitle_provider"
    );
}

#[tokio::test]
async fn release_subtitle_zip_uses_the_saved_language_and_survives_restart_for_organization() {
    tracker_subtitle_after_restart(
        "movie",
        &[("A.Film.2026.mkv", "A.Film")],
        SubtitleFixture::Zip,
    )
    .await;
}

#[tokio::test]
async fn episode_subtitle_zip_selects_exact_aired_coordinates_after_restart() {
    tracker_subtitle_after_restart(
        "tv",
        &[("A.Show.S01E02.mkv", "A.Show.S01E02")],
        SubtitleFixture::Zip,
    )
    .await;
}

#[tokio::test]
async fn tracker_subtitle_matches_the_full_episode_set_of_a_combined_video() {
    tracker_subtitle_after_restart(
        "tv",
        &[("A.Show.S01E02E03.mkv", "A.Show.S01E02E03")],
        SubtitleFixture::Zip,
    )
    .await;
}

#[tokio::test]
async fn grouped_video_gets_aired_subtitles_after_restart() {
    tracker_subtitle_after_restart(
        "tv",
        &[("A.Show.S02E01E02.mkv", "A.Show.S01E02E03")],
        SubtitleFixture::Grouped,
    )
    .await;
}

#[tokio::test]
async fn episode_subtitle_rar_selects_exact_aired_coordinates_after_restart() {
    tracker_subtitle_after_restart(
        "tv",
        &[("A.Show.S01E02.mkv", "A.Show.S01E02")],
        SubtitleFixture::Rar,
    )
    .await;
}

#[tokio::test]
async fn tracker_archive_attaches_each_movie_cut_to_its_own_video() {
    tracker_subtitle_after_restart(
        "movie",
        &[
            ("A.Film.2026.Extended.mkv", "A.Film.2026.Extended"),
            ("A.Film.2026.Theatrical.mkv", "A.Film.2026.Theatrical"),
        ],
        SubtitleFixture::Zip,
    )
    .await;
}

#[tokio::test]
async fn tracker_checks_generically_named_archives_for_the_exact_episode() {
    tracker_subtitle_after_restart(
        "tv",
        &[("A.Show.S01E02.mkv", "A.Show.S01E02")],
        SubtitleFixture::Multiple,
    )
    .await;
}

#[tokio::test]
async fn tracker_skips_equally_eligible_subtitles_across_archives() {
    tracker_subtitle_after_restart(
        "tv",
        &[("A.Show.S01E02.mkv", "A.Show.S01E02")],
        SubtitleFixture::Ambiguous,
    )
    .await;
}

enum SubtitleFixture {
    Zip,
    Rar,
    Grouped,
    Multiple,
    Ambiguous,
}

async fn tracker_subtitle_after_restart(
    kind: &str,
    files: &[(&str, &str)],
    fixture: SubtitleFixture,
) {
    let grouped = matches!(fixture, SubtitleFixture::Grouped);
    let alternate_member = match fixture {
        SubtitleFixture::Multiple => Some("A.Show.S02E02.zh_CN.srt"),
        SubtitleFixture::Ambiguous => Some("A.Show.S01E02.AnotherCut.zh_CN.srt"),
        _ => None,
    };
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    engine
        .save_site(config(&server, "Nexus"), Some(COOKIE))
        .unwrap();
    let title = if grouped { "A Show" } else { "A Film" };
    if grouped {
        Mock::given(method("GET"))
            .and(path("/torrents.php"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string(html(7).replace("A Film 2026", "A Show S02E01E02")),
            )
            .mount(&server)
            .await;
    } else {
        listing(&server, 7).await;
    }
    let archive_path = if matches!(fixture, SubtitleFixture::Rar) {
        "/subtitles.rar"
    } else {
        "/subtitles.zip"
    };
    let alternate_link = if alternate_member.is_some() {
        r#"<a href="/additional.zip">More subtitles</a>"#
    } else {
        ""
    };
    Mock::given(path("/details.php"))
        .and(query_param("id", "7"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!(
            r#"<table><tr><td class="rowhead">字幕</td><td><a href="{archive_path}">Subtitles</a>{alternate_link}</td></tr></table>"#,
        )))
        .mount(&server)
        .await;
    let mut members = files
        .iter()
        .flat_map(|(_, stem)| [format!("{stem}.en.srt"), format!("{stem}.zh_CN.srt")])
        .collect::<Vec<_>>();
    if kind == "tv" {
        members.push("A.Show.S01E03.en.srt".into());
        members.push("A.Show.S02E02.en.srt".into());
    }
    if grouped {
        members.push("A.Show.S02E01E02.zh_CN.srt".into());
        members.push("A.Show.S01E03.zh_CN.srt".into());
    }
    let single = files.len() == 1;
    let payload = if matches!(fixture, SubtitleFixture::Rar) {
        include_bytes!("fixtures/episode-subtitles.rar").to_vec()
    } else {
        subtitle_zip(members.iter().map(String::as_str))
    };
    Mock::given(path(archive_path))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(payload))
        .expect(if single && !grouped { 3 } else { 2 })
        .mount(&server)
        .await;
    if let Some(name) = alternate_member {
        Mock::given(path("/additional.zip"))
            .and(header("cookie", COOKIE))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(subtitle_zip([name])))
            .expect(1)
            .mount(&server)
            .await;
    }
    let release = engine
        .search_resources(title)
        .await
        .unwrap()
        .releases
        .remove(0);
    assert_eq!(release.attributes.tracker_subtitles, Some(true));
    let selected = engine
        .release_subtitles(&release.guid)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        engine
            .download_release_subtitle(&release.guid, selected.file_id)
            .await
            .unwrap_err()
            .code,
        "subtitle_archive"
    );
    let mut settings = engine.settings().unwrap();
    settings.subtitle_default_language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    if single && !grouped {
        let file = engine
            .download_release_subtitle(&release.guid, selected.file_id)
            .await
            .unwrap();
        assert_eq!(file.file_name, format!("{}.zh_CN.srt", files[0].1));
    }

    let name = if single { files[0].0 } else { "A.Film.2026" };
    let video = root.path().join(name);
    let contents = if single {
        "6:lengthi5e".into()
    } else {
        std::fs::create_dir(&video).unwrap();
        let entries = files
            .iter()
            .map(|(file, _)| {
                std::fs::write(video.join(file), b"movie").unwrap();
                format!("d6:lengthi5e4:pathl{}:{file}ee", file.len())
            })
            .collect::<String>();
        format!("5:filesl{entries}e")
    };
    let torrent = format!(
        "d4:infod{contents}4:name{}:{name}12:piece lengthi16e6:pieces20:12345678901234567890ee",
        name.len()
    )
    .into_bytes();
    let torrent_hash = moviepilot_core::torrent::info_hash(&torrent).unwrap();
    if single {
        std::fs::write(&video, b"movie").unwrap();
    }
    let mut settings = engine.settings().unwrap();
    settings.qbittorrent_url = server.uri();
    if grouped {
        settings.tmdb_url = server.uri();
        engine.set_secret("tmdb_token", "fixture").unwrap();
        Mock::given(path("/tv/42/episode_groups"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":42,"results":[{"id":"grouped","name":"Grouped","type":3,
                    "group_count":1,"episode_count":2}]
            })))
            .mount(&server)
            .await;
        Mock::given(path("/tv/episode_group/grouped"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":"grouped","name":"Grouped","type":3,"group_count":1,"episode_count":2,
                "show_id":42,"groups":[{"id":"season-2","name":"Season","order":2,"episodes":[
                    {"id":103,"season_number":1,"episode_number":3,"order":0,"name":"Third"},
                    {"id":102,"season_number":1,"episode_number":2,"order":1,"name":"Second"}
                ]}]
            })))
            .expect(1)
            .mount(&server)
            .await;
    }
    settings.library_path = root.path().join("library").to_string_lossy().into_owned();
    settings.postprocessing.enabled = true;
    settings.postprocessing.site_subtitles = (kind == "movie").then_some(true);
    settings.postprocessing.site_tv_subtitles = (kind == "tv").then_some(true);
    engine.save_settings(settings).unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .set_secret("qbittorrent_password", &password)
        .unwrap();
    Mock::given(path("/download.php"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(torrent))
        .mount(&server)
        .await;
    for endpoint in ["/api/v2/auth/login", "/api/v2/torrents/add"] {
        Mock::given(path(endpoint))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&server)
            .await;
    }
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    let media = serde_json::from_value(json!({
        "id":42,"kind":kind,"title":title,"original_title":title,
        "year":"2026","overview":"","poster":null,"backdrop":null,"rating":8,
        "episode_group": grouped.then_some("grouped")
    }))
    .unwrap();
    engine.submit(&release.guid, Some(media)).await.unwrap();
    drop(engine);
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "hash":torrent_hash,"name":"A Film","progress":1.0,"state":"uploading",
            "content_path":video.to_string_lossy(),"category":"moviepilot"
        }])))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            files.iter().enumerate().map(|(index, (file, _))| {
                json!({"index":index,"name":file,"size":5,"progress":1.0,"priority":1})
            }).collect::<Vec<_>>()
        ))
        .mount(&server)
        .await;
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    engine.reconcile_downloads().await.unwrap();
    engine.schedule_postprocessing().unwrap();
    let record = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(record) = engine
                .postprocess_tasks()
                .unwrap()
                .into_iter()
                .find(|record| {
                    matches!(
                        record.state,
                        PostprocessState::Completed | PostprocessState::Review
                    )
                })
            {
                break record;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
    let items = engine.db.list::<LibraryItem>("library").unwrap();
    assert_eq!(items.len(), files.len());
    for (file, stem) in files {
        let item = items
            .iter()
            .find(|item| single || item.path.contains(stem))
            .unwrap();
        let sidecar = std::path::Path::new(&item.path).with_extension("default.zh-Hans.srt");
        if matches!(fixture, SubtitleFixture::Ambiguous) {
            assert!(!sidecar.exists());
        } else {
            assert_eq!(
                std::fs::read(sidecar).unwrap(),
                format!("{stem}.zh_CN.srt").as_bytes()
            );
        }
        let source = if single {
            video.clone()
        } else {
            video.join(file)
        };
        assert_eq!(std::fs::read(source).unwrap(), b"movie");
    }
}

fn subtitle_zip<'a>(members: impl IntoIterator<Item = &'a str>) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for name in members {
        archive
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(name.as_bytes()).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

fn leech_config(server: &MockServer) -> SiteConfig {
    SiteConfig {
        kind: SiteKind::TorrentLeech,
        ..config(server, "TorrentLeech")
    }
}
fn leech_row(id: u32) -> serde_json::Value {
    json!({"fid":id,"filename":"A.Film.2026.torrent","name":"A Film 2026 1080p WEB-DL","size":"5","seeders":12,"leechers":2,"numCompleted":20,"addedTimestamp":1767225600})
}

fn db_tree_contains(root: &std::path::Path, needle: &str) -> bool {
    let mut stack = vec![root.join("moviepilot.db")];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                for entry in entries.flatten() {
                    stack.push(entry.path());
                }
            }
        } else if let Ok(bytes) = std::fs::read(&path) {
            if String::from_utf8_lossy(&bytes).contains(needle) {
                return true;
            }
        }
    }
    false
}

#[tokio::test]
async fn torrentleech_cookie_json_query_paths_and_selected_metainfo_are_native() {
    let server = MockServer::start().await;
    let mut settings = leech_config(&server);
    settings.id = uuid::Uuid::new_v4().to_string();
    settings.url = format!("{}/tracker/", server.uri());
    settings.user_agent = "Leech Fixture".into();
    let mut row = leech_row(7);
    row["filename"] = json!("A Film ?#.torrent");
    Mock::given(method("GET"))
        .and(path(
            "/tracker/torrents/browse/list/query/A%20Film%2F..%2F%3Fx=1%23frag%20&%20S01E02",
        ))
        .and(header("cookie", COOKIE))
        .and(header("user-agent", "Leech Fixture"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"torrentList":[row],"numFound":"1"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let provider = DirectSite::new(settings.clone(), Some(COOKIE.into())).unwrap();
    let result = provider
        .search_page("A Film/../?x=1#frag & S01E02", 0)
        .await
        .unwrap();
    assert!(!result.has_more);
    assert!(!result.truncated);
    let release = &result.releases[0];
    assert_eq!(release.guid, format!("site:{}:7", settings.id));
    assert_eq!(release.title, "A Film 2026 1080p WEB-DL");
    assert_eq!(release.size, 5.);
    assert_eq!(release.seeders, 12);
    let url = url::Url::parse(&release.download_url).unwrap();
    assert_eq!(url.path(), "/tracker/download/7/A%20Film%20%3F%23.torrent");
    assert!(url.query().is_none());
    assert!(url.fragment().is_none());
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        1,
        "listing must not download torrent files"
    );
    let mirror = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(|request: &wiremock::Request| {
            assert!(!request.headers.contains_key("cookie"));
            assert!(!request.headers.contains_key("referer"));
            assert!(!request.headers.contains_key("x-api-key"));
            ResponseTemplate::new(200).set_body_bytes(TORRENT)
        })
        .expect(1)
        .mount(&mirror)
        .await;
    Mock::given(method("GET"))
        .and(path(url.path()))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(302).insert_header("location", mirror.uri()))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(provider.torrent(release).await.unwrap(), TORRENT);
}

#[tokio::test]
async fn torrentleech_browse_pages_and_keyword_caps_are_distinct() {
    let server = MockServer::start().await;
    let provider = DirectSite::new(leech_config(&server), Some(COOKIE.into())).unwrap();
    Mock::given(method("GET"))
        .and(path("/torrents/browse/list/page/2"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"torrentList":[leech_row(101)],"numFound":101})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let page = provider.search_page("", 1).await.unwrap();
    assert_eq!(page.releases.len(), 1);
    assert!(!page.has_more);
    assert!(!page.truncated);
    server.reset().await;
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let mut settings = leech_config(&server);
    settings.max_pages = 5;
    let site = engine.save_site(settings, Some(COOKIE)).unwrap();
    Mock::given(method("GET"))
        .and(path("/torrents/browse/list/query/Film"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"torrentList":(1..=100).map(leech_row).collect::<Vec<_>>(),"numFound":150}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let report = engine.search_resources("Film").await.unwrap();
    assert_eq!(report.releases.len(), 100);
    assert!(report.failures.is_empty());
    assert_eq!(report.truncated, vec!["TorrentLeech"]);
    assert_eq!(engine.sites().unwrap()[0].last_results, Some(100));
    assert!(engine.sites().unwrap()[0].truncated);
    assert!(!serde_json::to_string(&report)
        .unwrap()
        .contains("download/"));
    drop(engine);
    let restored = Engine::with_vault(root.path(), vault).unwrap();
    assert_eq!(
        restored.sites().unwrap()[0].config.kind,
        SiteKind::TorrentLeech
    );
    assert_eq!(restored.sites().unwrap()[0].config.id, site.config.id);
    assert!(!serde_json::to_string(&restored.sites().unwrap())
        .unwrap()
        .contains("PRIVATE_COOKIE"));
}

#[tokio::test]
async fn torrentleech_authentication_challenges_and_query_preflight_are_actionable() {
    let server = MockServer::start().await;
    assert_eq!(
        DirectSite::new(leech_config(&server), None)
            .err()
            .unwrap()
            .code,
        "credentials"
    );
    let provider = DirectSite::new(leech_config(&server), Some(COOKIE.into())).unwrap();
    for (query, page) in [("中文", 0), ("Film", 1)] {
        assert_eq!(
            provider.search_page(query, page).await.unwrap_err().code,
            "site_query"
        );
    }
    assert!(server.received_requests().await.unwrap().is_empty());
    for (response, code) in [
        (
            ResponseTemplate::new(302).insert_header("Location", "/user/account/login"),
            "authentication",
        ),
        (
            ResponseTemplate::new(302).insert_header("Location", "https://other.invalid/new"),
            "site_redirect",
        ),
        (
            ResponseTemplate::new(200).set_body_string("<form><input type='password'></form>"),
            "authentication",
        ),
        (
            ResponseTemplate::new(200).set_body_string("<div id='cf-challenge-running'></div>"),
            "site_challenge",
        ),
        (ResponseTemplate::new(403), "authentication"),
        (
            ResponseTemplate::new(200).set_body_json(json!({"error":"PRIVATE_SERVER_ERROR"})),
            "site_api",
        ),
    ] {
        server.reset().await;
        Mock::given(method("GET"))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        let error = provider.search_page("Film", 0).await.unwrap_err();
        assert_eq!(error.code, code);
        assert!(!error.retryable);
        assert!(!error.message.contains("PRIVATE"));
    }
}

#[tokio::test]
async fn torrentleech_invalid_rows_totals_and_response_limits_never_become_empty_successes() {
    let server = MockServer::start().await;
    let provider = DirectSite::new(leech_config(&server), Some(COOKIE.into())).unwrap();
    let mut invalid_rows = vec![];
    for (field, value) in [
        ("fid", json!(0)),
        ("fid", json!("../1")),
        ("name", json!("")),
        ("seeders", json!(-1)),
        ("seeders", json!(u64::MAX)),
        ("size", json!(1.5)),
        ("filename", json!("../out.torrent")),
        ("filename", json!("bad\\file")),
        ("filename", json!("..")),
    ] {
        let mut row = leech_row(1);
        row[field] = value;
        invalid_rows.push(json!({"torrentList":[row]}));
    }
    invalid_rows.extend([
        json!({}),
        json!({"torrentList":null}),
        json!({"torrentList":[leech_row(1),leech_row(1)]}),
        json!({"torrentList":[leech_row(1)],"numFound":0}),
    ]);
    for body in invalid_rows {
        server.reset().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
        assert_eq!(
            provider.search_page("Film", 0).await.unwrap_err().code,
            "site_response"
        );
    }
    for (response, code) in [
        (
            ResponseTemplate::new(200)
                .set_body_json(json!({"torrentList":(1..=101).map(leech_row).collect::<Vec<_>>()})),
            "site_limit",
        ),
        (
            ResponseTemplate::new(200).set_body_string(" ".repeat(4 * 1024 * 1024 + 1)),
            "site_limit",
        ),
        (
            ResponseTemplate::new(200).set_body_string("{broken"),
            "site_response",
        ),
    ] {
        server.reset().await;
        Mock::given(method("GET"))
            .respond_with(response)
            .mount(&server)
            .await;
        assert_eq!(
            provider.search_page("Film", 0).await.unwrap_err().code,
            code
        );
    }
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"torrentList":[]})))
        .mount(&server)
        .await;
    assert!(provider
        .search_page("Film", 0)
        .await
        .unwrap()
        .releases
        .is_empty());
}

#[tokio::test]
async fn nexus_html_cookie_user_agent_pagination_and_legacy_encoding_are_native() {
    let server = MockServer::start().await;
    let mut settings = config(&server, "Nexus");
    settings.id = uuid::Uuid::new_v4().to_string();
    settings.user_agent = "Desktop Fixture".into();
    let page = html(7) + r#"<a href="?page=1">下一页</a>"#;
    Mock::given(method("GET"))
        .and(path("/torrents.php"))
        .and(header("cookie", COOKIE))
        .and(header("user-agent", "Desktop Fixture"))
        .and(query_param("search", "A Film & 中文"))
        .and(query_param("page", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_string(page))
        .expect(1)
        .mount(&server)
        .await;
    let provider = DirectSite::new(settings.clone(), Some(COOKIE.into())).unwrap();
    let page = provider.search_page("A Film & 中文", 0).await.unwrap();
    assert!(page.has_more);
    assert_eq!(page.releases.len(), 1);
    let release = &page.releases[0];
    assert_eq!(release.title, "A Film 2026 1080p WEB-DL");
    assert_eq!(release.seeders, 1234);
    assert_eq!(release.size, 1.5 * 1024f64.powi(3));
    assert_eq!(release.guid, format!("site:{}:7", settings.id));
    server.reset().await;
    let chinese = html(8).replace("A Film 2026 1080p WEB-DL", "中文电影 2026 1080p");
    let (encoded, _, _) = encoding_rs::GBK.encode(&chinese);
    Mock::given(method("GET"))
        .and(path("/torrents.php"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/html; charset=gbk")
                .set_body_bytes(encoded.into_owned()),
        )
        .mount(&server)
        .await;
    assert_eq!(
        provider.search_page("中文电影", 0).await.unwrap().releases[0].title,
        "中文电影 2026 1080p"
    );
}

#[tokio::test]
async fn login_challenges_malformed_rows_and_size_limits_are_actionable() {
    let server = MockServer::start().await;
    let provider = DirectSite::new(config(&server, "Nexus"), Some(COOKIE.into())).unwrap();
    for (body, code) in [
        (
            "<form action='takelogin.php'><input type='password'></form>".into(),
            "authentication",
        ),
        (
            "<div id='cf-challenge-running'></div>".into(),
            "site_challenge",
        ),
        ("<html>Welcome</html>".into(), "site_response"),
        (html(1).replace("1.5 GiB", "unknown"), "site_response"),
        (
            html(1).replace("download.php?id=1", "download.php?id=2"),
            "site_response",
        ),
        (
            html(1).replace("details.php?id=1", "https://other.invalid/details.php?id=1"),
            "site_response",
        ),
        ("<i>".repeat(200001), "site_limit"),
    ] {
        server.reset().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .expect(1)
            .mount(&server)
            .await;
        let error = provider.search_page("A Film", 0).await.unwrap_err();
        assert_eq!(error.code, code);
        assert!(!error.message.contains("PRIVATE"));
    }
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        provider.search_page("A Film", 0).await.unwrap_err().code,
        "authentication"
    );
}

#[tokio::test]
async fn categorized_keyword_search_uses_torrentleech_and_mteam_category_filters() {
    let server = MockServer::start().await;
    let mut movie = leech_row(42);
    movie["categoryID"] = json!(8);
    let mut show = leech_row(43);
    show["categoryID"] = json!(32);
    Mock::given(path(
        "/torrents/browse/list/categories/8,9,11,12,13,14,15,29,36,37,43,47/exact/1/query/Film",
    ))
    .respond_with(ResponseTemplate::new(200).set_body_json(json!({"torrentList":[movie,show]})))
    .expect(1)
    .mount(&server)
    .await;
    Mock::given(path("/api/torrent/search"))
        .and(body_partial_json(
            json!({"keyword":"Film","categories":["401","419","420","421","439","405","404"]}),
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"code":"0","data":{"data":[],"pageNumber":1,"totalPages":1}}),
            ),
        )
        .expect(1)
        .mount(&server)
        .await;
    let query = ResourceQuery::Categorized {
        query: "Film".into(),
        kind: ResourceMediaKind::Movie,
    };
    let leech = DirectSite::new(leech_config(&server), Some(COOKIE.into())).unwrap();
    let response = leech.search_query_page(&query, 0).await.unwrap();
    assert_eq!(response.releases.len(), 1);
    assert!(response.releases[0].guid.ends_with(":42"));
    let mut mteam = config(&server, "M-Team");
    mteam.kind = SiteKind::Mtorrent;
    let mteam = DirectSite::new(mteam, Some("fixture-key".into())).unwrap();
    assert!(mteam
        .search_query_page(&query, 0)
        .await
        .unwrap()
        .releases
        .is_empty());
}

#[tokio::test]
async fn torrentleech_typed_search_filters_movie_and_tv_categories() {
    let server = MockServer::start().await;
    let site = DirectSite::new(leech_config(&server), Some(COOKIE.into())).unwrap();
    let mut movie = leech_row(42);
    movie["categoryID"] = json!(8);
    let mut show = leech_row(43);
    show["categoryID"] = json!(32);
    for (query, path_suffix, expected_id) in [
        (
            ResourceQuery::Imdb {
                id: "tt0000042".into(),
                kind: ResourceMediaKind::Movie,
            },
            "8,9,11,12,13,14,15,29,36,37,43,47/exact/1/query/tt0000042",
            ":42",
        ),
        (
            ResourceQuery::TvSeason {
                query: "A Show".into(),
                season: 2,
                media: None,
            },
            "26,27,32,34,35,44/exact/1/query/A%20Show",
            ":43",
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(format!(
                "/torrents/browse/list/categories/{path_suffix}"
            )))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"torrentList": [movie, show]})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let result = site.search_query_page(&query, 0).await.unwrap();
        assert_eq!(result.releases.len(), 1);
        assert!(result.releases[0].guid.ends_with(expected_id));
    }
}

#[tokio::test]
async fn mteam_search_uses_media_categories_for_typed_queries() {
    let server = MockServer::start().await;
    let mut settings = config(&server, "M-Team");
    settings.kind = SiteKind::Mtorrent;
    let site = DirectSite::new(settings, Some("fixture-key".into())).unwrap();
    let movie_categories = &["401", "419", "420", "421", "439", "405", "404"];
    let tv_categories = &["403", "402", "435", "438", "404", "405"];
    let movie = serde_json::from_value(json!({
        "id": 42, "kind": "movie", "title": "A Film", "original_title": "A Film",
        "year": "2026", "overview": "", "poster": null, "backdrop": null, "rating": 8
    }))
    .unwrap();
    let cases: [(ResourceQuery, &str, &[&str]); 5] = [
        (
            ResourceQuery::Imdb {
                id: "tt0000042".into(),
                kind: ResourceMediaKind::Movie,
            },
            "https://www.imdb.com/title/tt0000042",
            movie_categories,
        ),
        (
            ResourceQuery::Imdb {
                id: "tt0000043".into(),
                kind: ResourceMediaKind::Tv,
            },
            "https://www.imdb.com/title/tt0000043",
            tv_categories,
        ),
        (
            ResourceQuery::TvSeason {
                query: "A Show".into(),
                season: 2,
                media: None,
            },
            "A Show",
            tv_categories,
        ),
        (
            ResourceQuery::MovieTitle {
                query: "A Film".into(),
                media: Box::new(movie),
            },
            "A Film",
            movie_categories,
        ),
        (
            ResourceQuery::Text {
                query: "A Film".into(),
            },
            "A Film",
            &[],
        ),
    ];
    for (query, keyword, categories) in cases {
        Mock::given(method("POST"))
            .and(path("/api/torrent/search"))
            .and(body_partial_json(json!({
                "keyword": keyword, "categories": categories, "pageNumber": 2
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "code": "0", "data": {"data": [], "pageNumber": 2, "totalPages": 2}
            })))
            .expect(1)
            .mount(&server)
            .await;
        site.search_query_page(&query, 1).await.unwrap();
    }
    let error = site
        .search_query_page(
            &ResourceQuery::Imdb {
                id: "tt0000042".into(),
                kind: ResourceMediaKind::Movie,
            },
            5,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "validation");
}

#[tokio::test]
async fn mtorrent_search_defers_download_tokens_and_cross_origin_downloads_drop_secrets() {
    let server = MockServer::start().await;
    let files = MockServer::start().await;
    let mut settings = config(&server, "M-Team");
    settings.kind = SiteKind::Mtorrent;
    settings.id = uuid::Uuid::new_v4().to_string();
    Mock::given(method("POST")).and(path("/api/torrent/search")).and(header("x-api-key","PRIVATE_API_KEY")).and(body_partial_json(json!({"keyword":"https://www.imdb.com/title/tt1234567","pageNumber":1,"pageSize":100,"visible":1,"categories":[]}))).respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":"0","data":{"data":[{"id":"42","name":"A Film 2026 1080p WEB-DL","size":"1024","status":{"seeders":"7"}}],"pageNumber":"1","totalPages":"2"}}))).expect(1).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/api/torrent/genDlToken"))
        .and(header("x-api-key", "PRIVATE_API_KEY"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"code":0,"data":format!("{}/file?token=PRIVATE_TOKEN",files.uri())}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/file"))
        .respond_with(|req: &wiremock::Request| {
            assert!(req.headers.get("cookie").is_none());
            assert!(req.headers.get("x-api-key").is_none());
            assert!(req.headers.get("referer").is_none());
            ResponseTemplate::new(200).set_body_bytes(TORRENT)
        })
        .expect(1)
        .mount(&files)
        .await;
    let provider = DirectSite::new(settings, Some("PRIVATE_API_KEY".into())).unwrap();
    let page = provider.search_page("tt1234567", 0).await.unwrap();
    assert!(page.has_more);
    assert_eq!(page.releases[0].seeders, 7);
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        1,
        "search must not generate tokens"
    );
    assert_eq!(provider.torrent(&page.releases[0]).await.unwrap(), TORRENT);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests[1].body, b"id=42");
}

#[tokio::test]
async fn token_writes_are_single_attempts_and_site_reads_have_bounded_retries() {
    let server = MockServer::start().await;
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    Mock::given(method("GET"))
        .and(path("/torrents.php"))
        .respond_with(move |_: &wiremock::Request| {
            if count.fetch_add(1, Ordering::Relaxed) < 2 {
                ResponseTemplate::new(503)
            } else {
                ResponseTemplate::new(200).set_body_string(html(1))
            }
        })
        .expect(3)
        .mount(&server)
        .await;
    let provider = DirectSite::new(config(&server, "Nexus"), None).unwrap();
    assert_eq!(
        provider
            .search_page("Film", 0)
            .await
            .unwrap()
            .releases
            .len(),
        1
    );
    let mut settings = config(&server, "M-Team");
    settings.kind = SiteKind::Mtorrent;
    settings.id = uuid::Uuid::new_v4().to_string();
    let provider = DirectSite::new(settings.clone(), Some("PRIVATE_API_KEY".into())).unwrap();
    Mock::given(method("POST"))
        .and(path("/api/torrent/genDlToken"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;
    let release = Release {
        attributes: Default::default(),
        guid: format!("site:{}:1", settings.id),
        title: "Film".into(),
        indexer: "Site".into(),
        description: String::new(),
        labels: vec![],
        download_url: format!("{}/api/torrent/genDlToken?id=1", server.uri()),
        size: 5.,
        seeders: 1,
        protocol: "torrent".into(),
        info_hash: None,
    };
    assert_eq!(
        provider.torrent(&release).await.unwrap_err().code,
        "service_unavailable"
    );
}

#[tokio::test]
async fn site_revisions_keep_credentials_atomic_private_and_restart_safe() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let original = engine
        .save_site(config(&server, "Nexus"), Some(COOKIE))
        .unwrap();
    assert!(original.credential_saved);
    assert_eq!(vault.values.lock().unwrap().len(), 1);
    let mut changed = original.config.clone();
    changed.name = "Renamed".into();
    let renamed = engine.save_site(changed, None).unwrap();
    assert_ne!(original.revision, renamed.revision);
    assert_eq!(vault.values.lock().unwrap().len(), 1);
    let mut changed = renamed.config.clone();
    changed.url = "https://other.invalid".into();
    assert_eq!(
        engine.save_site(changed.clone(), None).unwrap_err().code,
        "site_credentials"
    );
    vault.fail.store(true, Ordering::Relaxed);
    assert_eq!(
        engine
            .save_site(changed.clone(), Some("new-cookie"))
            .unwrap_err()
            .code,
        "credential_store"
    );
    assert_eq!(engine.sites().unwrap()[0].revision, renamed.revision);
    vault.fail.store(false, Ordering::Relaxed);
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("sites".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        engine
            .save_site(renamed.config.clone(), Some("REPLACEMENT"))
            .unwrap_err()
            .code,
        "database"
    );
    assert_eq!(engine.sites().unwrap()[0].revision, renamed.revision);
    assert_eq!(
        vault
            .values
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect::<Vec<_>>(),
        vec![COOKIE.to_owned()]
    );
    engine.db.inject_failure(None);
    let latest = engine.save_site(changed, Some("")).unwrap();
    assert!(!latest.credential_saved);
    assert!(vault.values.lock().unwrap().is_empty());
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    assert_eq!(engine.sites().unwrap()[0].revision, latest.revision);
    engine.delete_site(&latest.config.id).unwrap();
    assert!(engine.sites().unwrap().is_empty());
    assert!(!db_tree_contains(root.path(), "PRIVATE_COOKIE"));
}

#[tokio::test]
async fn global_search_concurrency_is_bounded_across_sites() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let a = active.clone();
    let p = peak.clone();
    Mock::given(method("GET"))
        .respond_with(move |_: &wiremock::Request| {
            let current = a.fetch_add(1, Ordering::SeqCst) + 1;
            p.fetch_max(current, Ordering::SeqCst);
            let count = a.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                count.fetch_sub(1, Ordering::SeqCst);
            });
            ResponseTemplate::new(200)
                .set_body_string(html(1))
                .set_delay(Duration::from_millis(120))
        })
        .expect(7)
        .mount(&server)
        .await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    for i in 0..7 {
        engine
            .save_site(config(&server, &format!("Site {i}")), None)
            .unwrap();
    }
    let result = engine.search_resources("Film").await.unwrap();
    assert_eq!(result.searched, 7);
    assert_eq!(peak.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn site_search_budget_allows_one_request_per_site_and_reports_deferrals() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/torrents.php"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(html(1))
                .set_delay(Duration::from_millis(300)),
        )
        .expect(2)
        .mount(&server)
        .await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    engine
        .save_site(config(&server, "Busy"), Some(COOKIE))
        .unwrap();
    let first = engine.clone();
    let running = tokio::spawn(async move { first.search_resources("A Film").await });
    tokio::time::timeout(Duration::from_secs(3), async {
        while server.received_requests().await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let deferred = engine.search_resources("A Film").await.unwrap();
    assert_eq!(deferred.searched, 0);
    assert!(deferred.releases.is_empty());
    assert!(deferred.failures.is_empty());
    assert_eq!(deferred.deferred.len(), 1);
    assert_eq!(deferred.deferred[0].reason, SiteSearchDeferralReason::Busy);
    assert!(!deferred.deferred[0].retry_at.is_empty());
    let budgets = engine
        .execute(moviepilot_core::commands::CommandRequest::SiteSearchBudgets)
        .await
        .unwrap();
    assert_eq!(budgets[0]["busy"], true);

    let first = running.await.unwrap().unwrap();
    assert_eq!(first.searched, 1);
    assert!(first.deferred.is_empty());
    let next = engine.search_resources("A Film").await.unwrap();
    assert_eq!(next.searched, 1);
    assert!(next.deferred.is_empty());
}

#[tokio::test]
async fn failed_site_search_applies_persistent_cooldown_before_another_request() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/torrents.php"))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    engine
        .save_site(config(&server, "Cooling"), Some(COOKIE))
        .unwrap();
    let failed = engine.search_resources("A Film").await.unwrap();
    assert_eq!(failed.searched, 0);
    assert_eq!(failed.failures[0].code, "authentication");
    let deferred = engine.search_resources("A Film").await.unwrap();
    assert_eq!(deferred.searched, 0);
    assert!(deferred.failures.is_empty());
    assert_eq!(
        deferred.deferred[0].reason,
        SiteSearchDeferralReason::Cooldown
    );
    let budgets = engine.site_search_budgets().unwrap();
    assert_eq!(budgets[0].consecutive_failures, 1);
    assert_eq!(budgets[0].last_outcome.as_deref(), Some("authentication"));
}

#[tokio::test]
async fn pagination_reports_limits_and_transient_failures_preserve_retry_semantics() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("page", "0"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(html(1) + "<a href='?page=1'>Next</a>"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_string(html(2)))
        .mount(&server)
        .await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut site = engine.save_site(config(&server, "Nexus"), None).unwrap();
    let first = engine.search_resources("Film").await.unwrap();
    assert_eq!(first.truncated, vec!["Nexus"]);
    assert_eq!(first.releases.len(), 1);
    site.config.max_pages = 2;
    engine.save_site(site.config, None).unwrap();
    let all = engine.search_resources("Film").await.unwrap();
    assert!(all.truncated.is_empty());
    assert_eq!(all.releases.len(), 2);
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .expect(3)
        .mount(&server)
        .await;
    let failed = engine.search_resources("Film").await.unwrap();
    assert_eq!(failed.searched, 0);
    assert!(failed.failures[0].retryable);
    let deferred = engine.search("Film").await.unwrap_err();
    assert_eq!(deferred.code, "site_search_deferred");
    assert!(deferred.retryable);
}

#[tokio::test]
async fn missing_saved_credentials_never_downgrade_to_public_requests() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    engine
        .save_site(config(&server, "Private"), Some(COOKIE))
        .unwrap();
    vault.values.lock().unwrap().clear();
    let result = engine.search_resources("Film").await.unwrap();
    assert_eq!(result.searched, 0);
    assert_eq!(result.failures[0].code, "credentials");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn duplicate_metainfo_across_distinct_sites_is_rejected_before_a_second_downloader_write() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    engine.save_site(config(&server, "First"), None).unwrap();
    let mut next = config(&server, "Second");
    next.priority = 2;
    engine.save_site(next, None).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.qbittorrent_url = server.uri();
    engine.save_settings(settings).unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .set_secret("qbittorrent_password", &password)
        .unwrap();
    listing(&server, 1).await;
    Mock::given(method("GET"))
        .and(path("/download.php"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(TORRENT))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    let releases = engine.search("Film").await.unwrap();
    assert_eq!(releases.len(), 2);
    engine.submit(&releases[0].guid, None).await.unwrap();
    assert_eq!(
        engine
            .submit(&releases[1].guid, None)
            .await
            .unwrap_err()
            .code,
        "duplicate"
    );
    let tasks = engine.download_history().unwrap().tasks;
    assert_eq!(
        tasks
            .iter()
            .filter(|t| t.state == DownloadTaskState::Awaiting)
            .count(),
        1
    );
    assert_eq!(
        tasks
            .iter()
            .filter(|t| t.state == DownloadTaskState::Failed)
            .count(),
        1
    );
}

#[tokio::test]
async fn direct_sources_and_prowlarr_share_redaction_hash_dedup_and_partial_failure_reports() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    engine.save_site(config(&server, "Direct"), None).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.prowlarr_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine.set_secret("prowlarr_key", "PRIVATE_KEY").unwrap();
    listing(&server, 1).await;
    Mock::given(method("GET")).and(path("/api/v1/search")).and(header("x-api-key","PRIVATE_KEY")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        {"guid":"https://indexer.invalid/PRIVATE_GUID","title":"Film","indexer":"Index 1","downloadUrl":"https://indexer.invalid/file?key=PRIVATE_URL","protocol":"torrent","seeders":1,"size":5,"infoHash":HASH},
        {"guid":"another-guid","title":"Film","indexer":"Index 2","downloadUrl":"https://indexer.invalid/file2","protocol":"torrent","seeders":1,"size":5,"infoHash":HASH}
    ]))).mount(&server).await;
    let categorized = engine
        .search_resources_with_query(&ResourceQuery::Categorized {
            query: "Film".into(),
            kind: ResourceMediaKind::Movie,
        })
        .await
        .unwrap();
    assert_eq!(categorized.searched, 1);
    assert_eq!(categorized.failures.len(), 1);
    assert_eq!(categorized.failures[0].name, "Direct");
    assert_eq!(categorized.failures[0].code, "site_search_category");
    assert!(!categorized.failures[0].retryable);
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| request.url.path() == "/api/v1/search"));
    let result = engine.search_resources("Film").await.unwrap();
    assert_eq!(result.searched, 2);
    assert_eq!(result.releases.len(), 2);
    assert_eq!(result.releases[0].indexer, "Direct");
    assert!(!serde_json::to_string(&result).unwrap().contains("PRIVATE"));
    server.reset().await;
    listing(&server, 1).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'x'; 8 * 1024 * 1024 + 1]))
        .expect(1)
        .mount(&server)
        .await;
    let result = engine.search_resources("Film").await.unwrap();
    assert_eq!(result.searched, 1);
    assert_eq!(result.failures[0].name, "Prowlarr");
    assert_eq!(result.failures[0].code, "metadata_limit");
    assert_eq!(result.releases.len(), 1);
}

#[tokio::test]
async fn aggregate_result_limits_preserve_the_highest_priority_sources() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    Mock::given(method("GET")).and(path("/torrents.php")).respond_with(|request:&wiremock::Request|{
        let page=request.url.query_pairs().find(|(k,_)|k=="page").unwrap().1.parse::<u32>().unwrap();
        let rows=(0..500).map(|i|format!("<tr><td><a href='details.php?id={}'>Film {i}</a></td><td>5 B</td><td>1</td></tr>",page*500+i+1)).collect::<String>();
        ResponseTemplate::new(200).set_body_string(format!("<table class='torrents'><tr><th>Name</th><th>Size</th><th>Seeders</th></tr>{rows}</table>{}",if page==0{"<a href='?page=1'>Next</a>"}else{""}))
    }).expect(14).mount(&server).await;
    for priority in 0..7 {
        let mut site = config(&server, &format!("Site {priority}"));
        site.priority = priority;
        site.max_pages = 2;
        engine.save_site(site, None).unwrap();
    }
    let result = engine.search_resources("Film").await.unwrap();
    assert_eq!(result.searched, 7);
    assert_eq!(result.releases.len(), 5000);
    assert_eq!(result.releases[0].indexer, "Site 0");
    assert_eq!(result.releases[4999].indexer, "Site 4");
    assert_eq!(result.truncated, vec!["Site 5", "Site 6"]);
}

#[tokio::test]
async fn aggregation_keeps_partial_results_priority_and_disabled_site_isolation() {
    let root = tempdir().unwrap();
    let first = MockServer::start().await;
    let second = MockServer::start().await;
    let failed = MockServer::start().await;
    listing(&first, 1).await;
    listing(&second, 2).await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&failed)
        .await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut low = config(&first, "Low");
    low.priority = 10;
    engine.save_site(low, None).unwrap();
    engine.save_site(config(&second, "High"), None).unwrap();
    engine.save_site(config(&failed, "Failed"), None).unwrap();
    let mut disabled = config(&failed, "Disabled");
    disabled.enabled = false;
    engine.save_site(disabled, None).unwrap();
    let result = engine.search_resources("A Film").await.unwrap();
    assert_eq!(result.searched, 2);
    assert_eq!(result.releases.len(), 2);
    assert_eq!(result.releases[0].indexer, "High");
    assert_eq!(result.failures.len(), 1);
    assert_eq!(result.failures[0].code, "authentication");
    assert!(result
        .releases
        .iter()
        .all(|r| r.download_url.is_empty() && r.guid.len() == 64));
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("PRIVATE_URL"));
    assert_eq!(failed.received_requests().await.unwrap().len(), 1);
    assert_eq!(
        engine
            .sites()
            .unwrap()
            .iter()
            .find(|s| s.config.name == "Failed")
            .unwrap()
            .last_error
            .as_deref(),
        Some("authentication")
    );
}

#[tokio::test]
async fn typed_search_limits_requests_to_explicit_sources() {
    let root = tempdir().unwrap();
    let selected = MockServer::start().await;
    let excluded = MockServer::start().await;
    listing(&selected, 1).await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let site = engine
        .save_site(config(&selected, "Selected"), None)
        .unwrap();
    engine
        .save_site(config(&excluded, "Excluded"), None)
        .unwrap();
    let query = ResourceQuery::Text {
        query: "Film".into(),
    };
    let result = engine
        .execute(
            moviepilot_core::commands::CommandRequest::SearchResourcesWithQuery {
                query: query.clone(),
                site_ids: Some(vec![site.config.id]),
                include_prowlarr: Some(false),
                page: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(result["searched"], 1);
    assert_eq!(result["releases"][0]["indexer"], "Selected");
    let stale = engine
        .execute(
            moviepilot_core::commands::CommandRequest::SearchResourcesWithQuery {
                query,
                site_ids: Some(vec!["unavailable".into()]),
                include_prowlarr: Some(false),
                page: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(stale.code, "site_changed");
    assert_eq!(selected.received_requests().await.unwrap().len(), 1);
    assert!(excluded.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn typed_search_fetches_one_page_and_reports_sources_with_more() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    for page in [0, 1] {
        Mock::given(path("/torrents.php"))
            .and(query_param("page", page.to_string()))
            .respond_with(ResponseTemplate::new(200).set_body_string(format!(
                "{}<a href='?page={}'>Next</a>",
                html(page + 1),
                page + 1
            )))
            .expect(1)
            .mount(&server)
            .await;
    }
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = config(&server, "Paged site");
    settings.max_pages = 2;
    let site = engine.save_site(settings, None).unwrap();
    for page in [0, 1, 2] {
        let result = engine
            .execute(
                moviepilot_core::commands::CommandRequest::SearchResourcesWithQuery {
                    query: ResourceQuery::Text {
                        query: "Film".into(),
                    },
                    site_ids: Some(vec![site.config.id.clone()]),
                    include_prowlarr: Some(false),
                    page: Some(page),
                },
            )
            .await
            .unwrap();
        match page {
            0 => assert_eq!(result["next_site_ids"], json!([site.config.id])),
            1 => {
                assert_eq!(result["next_site_ids"], json!([]));
                assert_eq!(result["truncated"], json!(["Paged site"]));
            }
            _ => assert_eq!(result["failures"][0]["code"], "site_limit"),
        }
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn paged_season_search_keeps_the_original_title_across_pages() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = config(&server, "Paged site");
    settings.max_pages = 2;
    let site = engine.save_site(settings, None).unwrap();
    for page in [0, 1] {
        Mock::given(path("/torrents.php"))
            .and(query_param("page", page.to_string()))
            .and(query_param("search", "本地剧名"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                html(20 + page).replace("A Film 2026 1080p WEB-DL", "Other Show S02E03 1080p"),
            ))
            .expect(1)
            .mount(&server)
            .await;
        let title = format!("Original Show S02E0{} 1080p", page + 1);
        let mut listing = html(30 + page).replace("A Film 2026 1080p WEB-DL", &title);
        if page == 0 {
            listing.push_str("<a href='?page=1'>Next</a>");
        }
        Mock::given(path("/torrents.php"))
            .and(query_param("page", page.to_string()))
            .and(query_param("search", "Original Show"))
            .respond_with(ResponseTemplate::new(200).set_body_string(listing))
            .expect(1)
            .mount(&server)
            .await;
    }
    let media = serde_json::from_value(json!({
        "id":42,"kind":"tv","title":"本地剧名","original_title":"Original Show","year":"2026",
        "overview":"","rating":8
    }))
    .unwrap();
    let query = ResourceQuery::TvSeason {
        query: "本地剧名".into(),
        season: 2,
        media: Some(Box::new(media)),
    };
    for page in [0, 1] {
        let result = engine
            .execute(
                moviepilot_core::commands::CommandRequest::SearchResourcesWithQuery {
                    query: query.clone(),
                    site_ids: Some(vec![site.config.id.clone()]),
                    include_prowlarr: Some(false),
                    page: Some(page),
                },
            )
            .await
            .unwrap();
        assert_eq!(result["failures"], json!([]));
        assert_eq!(result["releases"].as_array().unwrap().len(), 1);
        assert_eq!(
            result["releases"][0]["title"],
            format!("Original Show S02E0{} 1080p", page + 1)
        );
        assert_eq!(
            result["next_site_ids"],
            if page == 0 {
                json!([site.config.id])
            } else {
                json!([])
            }
        );
    }
    server.verify().await;
}

#[tokio::test]
async fn paged_season_search_preserves_results_when_one_title_query_fails() {
    for failed_title in ["本地剧名", "Original Show"] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
        let mut config = config(&server, "Paged site");
        config.max_pages = 2;
        let site = engine.save_site(config, None).unwrap();
        for title in ["本地剧名", "Original Show"] {
            let response = if title == failed_title {
                ResponseTemplate::new(422)
            } else {
                let listing =
                    html(7).replace("A Film 2026 1080p WEB-DL", "Original Show S02E01 1080p");
                ResponseTemplate::new(200)
                    .set_body_string(format!("{listing}<a href='?page=1'>Next</a>"))
            };
            Mock::given(path("/torrents.php"))
                .and(query_param("search", title))
                .and(query_param("page", "0"))
                .respond_with(response)
                .expect(1)
                .mount(&server)
                .await;
        }
        let media = serde_json::from_value(json!({
            "id":42,"kind":"tv","title":"本地剧名","original_title":"Original Show","year":"2026",
            "overview":"","rating":8
        }))
        .unwrap();
        let result = engine
            .execute(
                moviepilot_core::commands::CommandRequest::SearchResourcesWithQuery {
                    query: ResourceQuery::TvSeason {
                        query: "本地剧名".into(),
                        season: 2,
                        media: Some(Box::new(media)),
                    },
                    site_ids: Some(vec![site.config.id.clone()]),
                    include_prowlarr: Some(false),
                    page: Some(0),
                },
            )
            .await
            .unwrap();
        assert_eq!(result["searched"], 1);
        assert_eq!(result["releases"][0]["title"], "Original Show S02E01 1080p");
        assert_eq!(result["failures"].as_array().unwrap().len(), 1);
        assert_eq!(result["failures"][0]["code"], "service_response");
        assert_eq!(result["next_site_ids"], json!([site.config.id]));
        assert!(engine.site_search_budgets().unwrap()[0].retry_at.is_none());
        server.verify().await;
    }
}

#[tokio::test]
async fn search_configuration_changes_invalidate_cached_and_inflight_results() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    listing(&server, 1).await;
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let original = engine.save_site(config(&server, "Nexus"), None).unwrap();
    let release = engine.search("A Film").await.unwrap().remove(0);
    let mut changed = original.config.clone();
    changed.name = "Renamed".into();
    engine.save_site(changed, None).unwrap();
    let fresh = engine.search("A Film").await.unwrap().remove(0);
    assert_ne!(
        fresh.guid, release.guid,
        "a fresh search must not overwrite a stale configuration handle"
    );
    assert_eq!(
        engine.submit(&release.guid, None).await.unwrap_err().code,
        "site_changed"
    );
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/torrents.php"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(html(2))
                .set_delay(Duration::from_millis(120)),
        )
        .mount(&server)
        .await;
    let search_engine = engine.clone();
    let search =
        tokio::spawn(async move { search_engine.search_resources("A Film").await.unwrap() });
    while server.received_requests().await.unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    engine.delete_site(&original.config.id).unwrap();
    let result = search.await.unwrap();
    assert!(result.releases.is_empty());
    assert_eq!(result.failures[0].code, "site_changed");
    assert!(engine.sites().unwrap().is_empty());
}

#[tokio::test]
async fn nexus_subscription_journals_before_fetch_uploads_bytes_and_reconciles_across_restart() {
    subscription_site_pipeline(SiteKind::NexusPhp).await;
}
#[tokio::test]
async fn torrentleech_subscription_download_restart_and_organization_preserve_sources_and_secrets()
{
    subscription_site_pipeline(SiteKind::TorrentLeech).await;
}
async fn subscription_site_pipeline(kind: SiteKind) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let site = engine
        .save_site(
            SiteConfig {
                kind,
                ..config(&server, "Tracker")
            },
            Some(COOKIE),
        )
        .unwrap();
    let source = root.path().join("Downloads");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("A.Film.2026.mkv"), b"hello").unwrap();
    let mut settings = engine.settings().unwrap();
    settings.qbittorrent_url = server.uri();
    settings.library_path = root.path().join("Library").to_string_lossy().into();
    if kind == SiteKind::TorrentLeech {
        settings.prowlarr_url = server.uri();
        engine
            .set_secret("prowlarr_key", "fixture-indexer")
            .unwrap();
        Mock::given(method("GET"))
            .and(path("/api/v1/search"))
            .and(query_param("query", "电影译名 2026"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .expect(1)
            .mount(&server)
            .await;
    }
    settings.path_mappings = vec![PathMapping {
        remote: "/remote".into(),
        local: source.to_string_lossy().into(),
    }];
    engine.save_settings(settings).unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .set_secret("qbittorrent_password", &password)
        .unwrap();
    let download_path = if kind == SiteKind::TorrentLeech {
        let mut release = leech_row(1);
        release["categoryID"] = json!(8);
        release["imdbID"] = json!(42);
        release["name"] = json!("Alternate Name 2026 1080p WEB-DL");
        let mut wrong_title = leech_row(2);
        wrong_title["categoryID"] = json!(8);
        wrong_title["imdbID"] = json!(43);
        wrong_title["name"] = json!("A Film 2026 2160p WEB-DL");
        Mock::given(method("GET"))
            .and(path("/torrents/browse/list/categories/8,9,11,12,13,14,15,29,36,37,43,47/exact/1/query/A%20Film%202026"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"torrentList":[release, wrong_title]})),
            )
            .expect(1)
            .mount(&server)
            .await;
        "/download/1/A.Film.2026.torrent"
    } else {
        for (keyword, listing) in [
            (
                "电影译名 2026",
                html(2).replace("A Film 2026", "A Film 1990"),
            ),
            ("A Film", html(1)),
        ] {
            Mock::given(method("GET"))
                .and(path("/torrents.php"))
                .and(query_param("search", keyword))
                .and(header("cookie", COOKIE))
                .respond_with(ResponseTemplate::new(200).set_body_string(listing))
                .expect(1)
                .mount(&server)
                .await;
        }
        "/download.php"
    };
    let weak = Arc::downgrade(&engine);
    Mock::given(method("GET"))
        .and(path(download_path))
        .and(header("cookie", COOKIE))
        .respond_with(move |_: &wiremock::Request| {
            let task = weak
                .upgrade()
                .unwrap()
                .download_history()
                .unwrap()
                .tasks
                .remove(0);
            assert_eq!(task.state, DownloadTaskState::Submitting);
            assert!(task.info_hash.is_none());
            ResponseTemplate::new(200).set_body_bytes(TORRENT)
        })
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .insert_header("set-cookie", "SID=DOWNLOADER; Path=/"),
        )
        .mount(&server)
        .await;
    let observed = Arc::new(AtomicBool::new(false));
    let snapshot = observed.clone();
    Mock::given(method("GET")).and(path("/api/v2/torrents/info")).respond_with(move |_:&wiremock::Request| ResponseTemplate::new(200).set_body_json(if snapshot.load(Ordering::Relaxed) {json!([{"hash":HASH,"name":"A.Film.2026.mkv","progress":1,"state":"uploading","size":5,"category":"moviepilot","tags":"","content_path":"/remote/A.Film.2026.mkv"}])}else{json!([])})).mount(&server).await;
    let weak = Arc::downgrade(&engine);
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(move |req: &wiremock::Request| {
            let task = weak
                .upgrade()
                .unwrap()
                .download_history()
                .unwrap()
                .tasks
                .remove(0);
            assert_eq!(task.info_hash.as_deref(), Some(HASH));
            let body = String::from_utf8_lossy(&req.body);
            assert!(body.contains("filename=\"moviepilot.torrent\""));
            assert!(body.contains("name=\"torrents\""));
            assert!(body.contains(std::str::from_utf8(TORRENT).unwrap()));
            assert!(body.contains(task.reference.as_deref().unwrap()));
            assert!(!body.contains("PRIVATE"));
            assert!(!body.contains("name=\"urls\""));
            assert_eq!(req.headers.get("cookie").unwrap(), "SID=DOWNLOADER");
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .expect(1)
        .mount(&server)
        .await;
    let mut media:Media=serde_json::from_value(json!({"id":42,"kind":"movie","title":"A Film","original_title":"A Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8})).unwrap();
    media.title = "电影译名".into();
    if kind == SiteKind::TorrentLeech {
        media.original_title = "电影原名".into();
        media.aliases = vec!["A Film".into()];
        media.imdb_id = Some("tt0000042".into());
    }
    let sub:Subscription=serde_json::from_value(json!({"id":"","media":media,"query":format!("{} 2026", media.title),"min_seeders":1,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null})).unwrap();
    engine.save_subscription(sub).unwrap();
    engine.clone().run_subscriptions(true).await.unwrap();
    assert_eq!(
        engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Awaiting
    );
    assert_eq!(
        engine.acquisitions().unwrap()[0].state,
        AcquisitionState::Submitted
    );
    drop(engine);
    observed.store(true, Ordering::Relaxed);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    engine.reconcile_downloads().await.unwrap();
    assert_eq!(
        engine.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Completed
    );
    let plan = engine.preview_organization(HASH, media).await.unwrap();
    let destination = plan.entries[0].destination.clone();
    engine.execute_organization(&plan.id).await.unwrap();
    assert_eq!(std::fs::read(destination).unwrap(), b"hello");
    assert_eq!(
        std::fs::read(source.join("A.Film.2026.mkv")).unwrap(),
        b"hello"
    );
    assert!(engine.download_history().unwrap().tasks[0]
        .organized_at
        .is_some());
    assert_eq!(engine.sites().unwrap()[0].revision, site.revision);
}
