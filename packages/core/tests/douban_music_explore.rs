use moviepilot_core::{
    models::Settings,
    music::{MusicExploreMode, MusicExploreRequest, DEFAULT_DOUBAN_MUSIC_URL},
    Engine,
};
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct Fixture {
    _root: tempfile::TempDir,
    engine: std::sync::Arc<Engine>,
}

async fn fixture(server: &MockServer) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::open(root.path()).unwrap();
    let mut settings = Settings::initial();
    settings.douban_music_url = server.uri();
    engine
        .execute(moviepilot_core::commands::CommandRequest::SaveSettings { settings })
        .await
        .unwrap();
    Fixture {
        _root: root,
        engine,
    }
}

fn tag_html(rows: &[(&str, &str, &str, &str, Option<&str>)]) -> String {
    let body = rows
        .iter()
        .map(|(id, title, artist, date, cover)| {
            let image = cover
                .map(|src| format!(r#"<a class="nbg"><img src="{src}"></a>"#))
                .unwrap_or_default();
            format!(
                r#"<tr class="item" id="{id}">
  <td>{image}</td>
  <td><div class="pl2"><a href="/subject/{id}/">{title}</a><p class="pl">{artist} / {date} / 专辑</p></div></td>
</tr>"#
            )
        })
        .collect::<String>();
    format!(r#"<!doctype html><html><body><table>{body}</table></body></html>"#)
}

fn chart_html(rows: &[(&str, &str, &str)]) -> String {
    let body = rows
        .iter()
        .map(|(id, title, artist)| {
            format!(
                r#"<li><p class="entry"><a href="/subject/{id}/">{title}</a> / {artist}</p></li>"#
            )
        })
        .collect::<String>();
    format!(
        r#"<!doctype html><html><body><div><h2>豆瓣新碟榜</h2><ul class="col3">{body}</ul></div></body></html>"#
    )
}

#[tokio::test]
async fn default_settings_point_at_public_douban_music() {
    assert_eq!(
        Settings::initial().douban_music_url,
        DEFAULT_DOUBAN_MUSIC_URL
    );
}

#[tokio::test]
async fn douban_tag_mode_parses_rows_pages_and_cover_filter() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tag/%E6%B5%81%E8%A1%8C"))
        .and(query_param("start", "0"))
        .and(query_param("type", "U"))
        .respond_with(ResponseTemplate::new(200).set_body_string(tag_html(&[
            (
                "1001",
                "Covered",
                "Artist A",
                "2024-01-01",
                Some("https://img.example/a.jpg"),
            ),
            ("1002", "Bare", "Artist B", "2023-02-02", None),
            (
                "1003",
                "Also Covered",
                "Artist C",
                "2022-03-03",
                Some("https://img.example/c.jpg"),
            ),
        ])))
        .mount(&server)
        .await;

    let fixture = fixture(&server).await;
    let page = fixture
        .engine
        .music_explore(MusicExploreRequest {
            mode: MusicExploreMode::Douban,
            tags: String::new(),
            with_cover: true,
            count: 30,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.albums.len(), 2);
    assert_eq!(page.items[0].title, "Covered");
    assert_eq!(page.items[0].artist_name, "Artist A");
    assert_eq!(page.items[0].release_date.as_deref(), Some("2024-01-01"));
    assert_eq!(page.items[1].id, "1003");
}

#[tokio::test]
async fn douban_multi_tag_intersects_within_scan_bound() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tag/pop"))
        .and(query_param("type", "S"))
        .respond_with(ResponseTemplate::new(200).set_body_string(tag_html(&[
            (
                "1",
                "Shared",
                "A",
                "2020-01-01",
                Some("https://img.example/1.jpg"),
            ),
            ("2", "Only Pop", "B", "2020-02-02", None),
        ])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tag/rock"))
        .and(query_param("type", "S"))
        .respond_with(ResponseTemplate::new(200).set_body_string(tag_html(&[
            (
                "1",
                "Shared",
                "A",
                "2020-01-01",
                Some("https://img.example/1.jpg"),
            ),
            ("3", "Only Rock", "C", "2020-03-03", None),
        ])))
        .mount(&server)
        .await;

    let fixture = fixture(&server).await;
    let page = fixture
        .engine
        .music_explore(MusicExploreRequest {
            mode: MusicExploreMode::Douban,
            tags: "pop,rock".into(),
            douban_sort: "S".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.albums.len(), 1);
    assert_eq!(page.items[0].id, "1");
    assert_eq!(page.items[0].title, "Shared");
}

#[tokio::test]
async fn douban_chart_mode_pages_new_release_rows() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/chart"))
        .respond_with(ResponseTemplate::new(200).set_body_string(chart_html(&[
            ("11", "First", "One"),
            ("22", "Second", "Two"),
            ("33", "Third", "Three"),
        ])))
        .mount(&server)
        .await;

    let fixture = fixture(&server).await;
    let page = fixture
        .engine
        .music_explore(MusicExploreRequest {
            mode: MusicExploreMode::DoubanChart,
            page: 2,
            count: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, Some(3));
    assert_eq!(page.pages, 2);
    assert_eq!(page.albums.len(), 1);
    assert_eq!(page.items[0].id, "33");
    assert_eq!(page.items[0].artist_name, "Three");
}
