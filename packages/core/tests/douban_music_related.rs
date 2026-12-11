use moviepilot_core::{commands::CommandRequest, models::Settings, Engine};
use serde_json::{json, Value};
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const SUBJECT: &str = "1401853";
const ALBUM: &str = "48117b90-a16e-34ca-a514-19c702df1158";

struct Fixture {
    _root: tempfile::TempDir,
    engine: std::sync::Arc<Engine>,
}

async fn fixture(server: &MockServer) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::open(root.path()).unwrap();
    let mut settings = Settings::initial();
    settings.douban_url = server.uri();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();
    Fixture {
        _root: root,
        engine,
    }
}

fn recommendations() -> Value {
    let mut rows = vec![
        json!({"id": SUBJECT, "type": "music", "title": "Current", "artists": [{"name": "Self"}]}),
        json!({"id": "101", "type": "music", "title": "   "}),
        json!({"id": "", "type": "music", "title": "Missing Id"}),
        json!({"id": "102", "type": "movie", "title": "Not Music"}),
        json!({"target_type": "book", "subject": {"id": "106", "type": "music", "title": "Wrong Wrapper"}}),
        json!({
            "id": "107",
            "type": "music",
            "title": "Kept",
            "artists": [{"name": "Ada"}, {"name": "Bea"}],
            "cover_url": "https://img.example/kept.jpg",
            "pubdate": ["2001-09-14"]
        }),
        json!({"id": "107", "type": "music", "title": "Kept Again"}),
        json!({"subject": {"id": "108", "type": "music", "title": "Wrapped", "card_subtitle": "Cee / 1999"}}),
        json!({"target": {"id": 109, "type": "music", "title": "Targeted", "year": 2007, "card_subtitle": "2007"}}),
    ];
    for index in 0..30 {
        rows.push(json!({
            "id": format!("300{index}"),
            "type": "music",
            "title": format!("Extra {index}")
        }));
    }
    json!({
        "subject": {
            "id": SUBJECT,
            "type": "music",
            "title": "Source Album",
            "artists": [{"name": "Host"}]
        },
        "recommendations": rows
    })
}

#[tokio::test]
async fn douban_subject_album_fills_related_and_skips_current_empty_and_non_music() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/music/{SUBJECT}/recommendations")))
        .and(query_param("start", "0"))
        .and(query_param("count", "24"))
        .respond_with(ResponseTemplate::new(200).set_body_json(recommendations()))
        .expect(1)
        .mount(&server)
        .await;

    let fixture = fixture(&server).await;
    let details = fixture.engine.music_album(SUBJECT).await.unwrap();
    assert_eq!(details.album.id, SUBJECT);
    assert_eq!(details.album.title, "Source Album");
    assert_eq!(details.album.artist_name, "Host");
    assert!(details.tracks.is_empty());
    assert!(details.release_id.is_none());
    assert_eq!(details.related.len(), 24);
    assert_eq!(details.related[0].id, "107");
    assert_eq!(details.related[0].title, "Kept");
    assert_eq!(details.related[0].artist_name, "Ada / Bea");
    assert_eq!(
        details.related[0].cover.as_deref(),
        Some("https://img.example/kept.jpg")
    );
    assert_eq!(
        details.related[0].release_date.as_deref(),
        Some("2001-09-14")
    );
    assert_eq!(details.related[1].id, "108");
    assert_eq!(details.related[1].artist_name, "Cee");
    assert!(details.related[1].release_date.is_none());
    assert_eq!(details.related[2].id, "109");
    assert!(details.related[2].artist_name.is_empty());
    assert_eq!(details.related[2].release_date.as_deref(), Some("2007"));
    assert_eq!(details.related[23].id, "30020");
    let ids = details
        .related
        .iter()
        .map(|album| album.id.as_str())
        .collect::<Vec<_>>();
    assert!(!ids.contains(&SUBJECT));
    assert!(!ids.contains(&"101"));
    assert!(!ids.contains(&"102"));
    assert!(!ids.contains(&"106"));
    assert!(!ids.contains(&"30021"));
    assert_eq!(ids.iter().filter(|id| **id == "107").count(), 1);
}

#[tokio::test]
async fn douban_related_reads_later_lists_when_earlier_lists_are_empty() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/music/55/recommendations"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "recommendations": [],
            "subjects": [{"id": "77", "type": "music", "title": "From Subjects"}]
        })))
        .mount(&server)
        .await;

    let fixture = fixture(&server).await;
    let details = fixture.engine.music_album("55").await.unwrap();
    assert_eq!(details.album.id, "55");
    assert!(details.album.title.is_empty());
    assert_eq!(details.related.len(), 1);
    assert_eq!(details.related[0].title, "From Subjects");
}

#[tokio::test]
async fn douban_related_rejects_invalid_json() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/music/66/recommendations"))
        .respond_with(ResponseTemplate::new(200).set_body_string("not-json"))
        .mount(&server)
        .await;

    let fixture = fixture(&server).await;
    let error = fixture.engine.music_album("66").await.unwrap_err();
    assert_eq!(error.code, "service_response");
}

#[tokio::test]
async fn musicbrainz_album_does_not_request_douban_recommendations() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/music/{ALBUM}/recommendations")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "recommendations": [{"id": "1", "type": "music", "title": "Should Not Load"}]
        })))
        .expect(0)
        .mount(&server)
        .await;

    let fixture = fixture(&server).await;
    let error = fixture.engine.music_album(ALBUM).await.unwrap_err();
    assert_eq!(error.code, "service_response");
}
