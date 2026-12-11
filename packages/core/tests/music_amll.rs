use moviepilot_core::{
    commands::CommandRequest,
    models::Settings,
    music::{MusicLyricsQuery, DEFAULT_AMLL_URL},
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::json;
use std::sync::Arc;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct NoVault;

impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        Err(AppError::new("credentials", "AMLL needs no credentials."))
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}

const TTML: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml" xml:lang="zh">
<body><div><p begin="1" end="2"><span begin="1" end="1.5">你好</span><span begin="1.5" end="2">世界</span></p></div></body>
</tt>"#;

fn song(id: u64) -> serde_json::Value {
    json!({
        "id": id,
        "filename": format!("fixture-{id}.ttml"),
        "musicNames": ["测试歌曲"],
        "artistNames": ["测试歌手"],
        "albumNames": ["测试专辑"],
        "isrcs": [],
        "format": "ttml",
        "lyrics": TTML,
    })
}

#[tokio::test]
async fn amll_search_fetches_detail_and_converts_ttml_to_synced_lrc() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/lyrics/search"))
        .and(query_param("musicName", "测试歌曲"))
        .and(query_param("artistName", "测试歌手"))
        .and(query_param("albumName", "测试专辑"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "data": { "items": [song(1)] }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/lyrics/get"))
        .and(query_param("id", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "data": song(1)
        })))
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = Settings::initial();
    settings.amll_url = server.uri();
    settings.lrclib_url = String::new();
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();

    let value = engine
        .execute(CommandRequest::LookupMusicLyrics {
            query: MusicLyricsQuery {
                title: "测试歌曲".into(),
                artist: "测试歌手".into(),
                album: "测试专辑".into(),
                duration_seconds: None,
                isrc: String::new(),
                version: String::new(),
            },
        })
        .await
        .unwrap();
    assert_eq!(value["lyrics"]["provider"], "amll");
    assert_eq!(value["lyrics"]["provider_id"], "1");
    assert_eq!(value["lyrics"]["match_score"], 95);
    assert_eq!(value["lyrics"]["plain_lyrics"], "你好世界");
    assert_eq!(value["lyrics"]["synced_lyrics"], "[00:01.00]你好世界");
    let lyricsfile = value["lyrics"]["lyricsfile"].as_str().unwrap();
    assert!(lyricsfile.contains("version: \"1.0\""));
    assert!(lyricsfile.contains("start_ms: 1000"));
    assert!(lyricsfile.contains("text: \"你好世界\""));
}

#[tokio::test]
async fn amll_rejects_fuzzy_title_without_downloading_detail() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/lyrics/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "data": { "items": [{
                "id": 1,
                "musicNames": ["测试歌曲 (Live)"],
                "artistNames": ["测试歌手"],
                "albumNames": ["测试专辑"],
                "format": "ttml"
            }] }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/lyrics/get"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = Settings::initial();
    settings.amll_url = server.uri();
    settings.lrclib_url = String::new();
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();

    let value = engine
        .execute(CommandRequest::LookupMusicLyrics {
            query: MusicLyricsQuery {
                title: "测试歌曲".into(),
                artist: "测试歌手".into(),
                album: "测试专辑".into(),
                duration_seconds: None,
                isrc: String::new(),
                version: String::new(),
            },
        })
        .await
        .unwrap();
    assert!(value["lyrics"].is_null());
}

#[tokio::test]
async fn default_amll_origin_is_public_service() {
    assert_eq!(Settings::initial().amll_url, DEFAULT_AMLL_URL);
}
