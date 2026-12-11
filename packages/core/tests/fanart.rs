//! Fanart.tv fill-missing contracts for scrape artwork.
use moviepilot_core::{
    metadata::HttpArtwork,
    models::*,
    providers::{client, ArtworkProvider, Fanart},
    vault::Vault,
    Engine, Result,
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

#[derive(Default)]
struct MemoryVault(Mutex<BTreeMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| moviepilot_core::AppError::new("credentials", format!("missing {key}")))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        if value.is_empty() {
            self.0.lock().unwrap().remove(key);
        } else {
            self.0.lock().unwrap().insert(key.into(), value.into());
        }
        Ok(())
    }
}

fn media(kind: &str, id: u32) -> Media {
    Media {
        episode_group: None,
        episode_order_revision: None,
        provider: MetadataProviderKind::Tmdb,
        imdb_id: None,
        facts: Default::default(),
        original_language: None,
        id,
        kind: kind.into(),
        title: "Title".into(),
        original_title: "Title".into(),
        aliases: Vec::new(),
        year: "2024".into(),
        overview: String::new(),
        poster: None,
        backdrop: None,
        rating: 0.0,
    }
}

fn metadata(kind: &str, id: u32, tvdb: Option<u32>) -> MediaMetadata {
    MediaMetadata {
        english_title: None,
        media: media(kind, id),
        collection: None,
        release_date: String::new(),
        tagline: String::new(),
        runtime_minutes: None,
        genres: vec![],
        studios: vec![],
        countries: vec![],
        imdb_id: None,
        tvdb_id: tvdb,
        douban_id: None,
        bangumi_id: None,
        anilist_id: None,
        directors: vec![],
        writers: vec![],
        cast: vec![],
        status: ProductionState::Unknown,
        seasons: vec![],
        episode_count: None,
        next_episode: None,
    }
}

#[tokio::test]
async fn fills_missing_movie_artwork_and_preserves_existing() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/movies/42"))
        .and(query_param("api_key", "fanart-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "movieposter": [
                {"url":"https://assets.fanart.tv/poster-zh.jpg","lang":"zh","likes":"1"},
                {"url":"https://assets.fanart.tv/poster-en.jpg","lang":"en","likes":"9"}
            ],
            "moviebackground": [
                {"url":"https://assets.fanart.tv/fanart.jpg","lang":"en","likes":"3"}
            ]
        })))
        .mount(&server)
        .await;

    let fanart = Fanart {
        client: client().unwrap(),
        base: server.uri(),
        api_key: "fanart-secret".into(),
        languages: vec!["zh".into(), "en".into()],
    };
    let mut empty = metadata("movie", 42, None);
    let extras = fanart.enrich(&mut empty, None).await.unwrap();
    assert_eq!(
        empty.media.poster.as_deref(),
        Some("https://assets.fanart.tv/poster-zh.jpg")
    );
    assert_eq!(
        empty.media.backdrop.as_deref(),
        Some("https://assets.fanart.tv/fanart.jpg")
    );
    assert!(extras.banner.is_none());

    let mut kept = metadata("movie", 42, None);
    kept.media.poster = Some("https://image.tmdb.org/t/p/w500/keep.jpg".into());
    fanart.fill_missing(&mut kept).await.unwrap();
    assert_eq!(
        kept.media.poster.as_deref(),
        Some("https://image.tmdb.org/t/p/w500/keep.jpg")
    );
    assert_eq!(
        kept.media.backdrop.as_deref(),
        Some("https://assets.fanart.tv/fanart.jpg")
    );
}

#[tokio::test]
async fn returns_media_level_banner_clearart_and_thumb_aliases() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/movies/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "movieposter": [{"url":"https://assets.fanart.tv/poster.jpg","lang":"en","likes":"1"}],
            "moviebanner": [{"url":"https://assets.fanart.tv/banner.jpg","lang":"en","likes":"1"}],
            "hdmovieclearart": [{"url":"https://assets.fanart.tv/clear.jpg","lang":"zh","likes":"2"}],
            "moviethumb": [{"url":"https://assets.fanart.tv/thumb.jpg","lang":"en","likes":"1"}],
            "hdmovielogo": [{"url":"https://assets.fanart.tv/logo.png","lang":"en","likes":"9"}],
            "moviedisc": [{"url":"https://assets.fanart.tv/disc.png","lang":"en","likes":"2"}],
            "seasonposter": [{"url":"https://assets.fanart.tv/season.jpg","lang":"en","likes":"9","season":"1"}]
        })))
        .mount(&server)
        .await;

    let fanart = Fanart {
        client: client().unwrap(),
        base: server.uri(),
        api_key: "k".into(),
        languages: vec!["zh".into(), "en".into()],
    };
    let mut meta = metadata("movie", 42, None);
    meta.media.poster = Some("https://image.tmdb.org/t/p/w500/keep.jpg".into());
    let extras = fanart.enrich(&mut meta, None).await.unwrap();
    assert_eq!(
        meta.media.poster.as_deref(),
        Some("https://image.tmdb.org/t/p/w500/keep.jpg")
    );
    assert_eq!(
        extras.banner.as_deref(),
        Some("https://assets.fanart.tv/banner.jpg")
    );
    assert_eq!(
        extras.clearart.as_deref(),
        Some("https://assets.fanart.tv/clear.jpg")
    );
    assert_eq!(
        extras.thumb.as_deref(),
        Some("https://assets.fanart.tv/thumb.jpg")
    );
    assert_eq!(
        extras.logo.as_deref(),
        Some("https://assets.fanart.tv/logo.png")
    );
    assert_eq!(
        extras.disc.as_deref(),
        Some("https://assets.fanart.tv/disc.png")
    );
    assert_eq!(
        extras.landscape.as_deref(),
        Some("https://assets.fanart.tv/thumb.jpg")
    );
    assert!(extras.season_poster.is_none());
    assert!(extras.season_banner.is_none());
    assert!(extras.season_thumb.is_none());
}

#[tokio::test]
async fn tv_season_art_is_filtered_and_optional() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tv/99"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tvposter": [{"url":"https://assets.fanart.tv/tv.jpg","lang":"en","likes":"1"}],
            "seasonposter": [
                {"url":"https://assets.fanart.tv/s1.jpg","lang":"zh","likes":"1","season":"1"},
                {"url":"https://assets.fanart.tv/s2.jpg","lang":"en","likes":"9","season":"2"}
            ],
            "seasonbanner": [
                {"url":"https://assets.fanart.tv/b1.jpg","lang":"en","likes":"2","season":"1"},
                {"url":"https://assets.fanart.tv/b2.jpg","lang":"zh","likes":"1","season":"2"}
            ],
            "seasonthumb": [
                {"url":"https://assets.fanart.tv/t1.jpg","lang":"zh","likes":"1","season":"1"}
            ]
        })))
        .mount(&server)
        .await;

    let fanart = Fanart {
        client: client().unwrap(),
        base: server.uri(),
        api_key: "k".into(),
        languages: vec!["zh".into(), "en".into()],
    };
    let mut meta = metadata("tv", 7, Some(99));
    let extras = fanart.enrich(&mut meta, Some(1)).await.unwrap();
    assert_eq!(
        extras.season_poster.as_deref(),
        Some("https://assets.fanart.tv/s1.jpg")
    );
    assert_eq!(
        extras.season_banner.as_deref(),
        Some("https://assets.fanart.tv/b1.jpg")
    );
    assert_eq!(
        extras.season_thumb.as_deref(),
        Some("https://assets.fanart.tv/t1.jpg")
    );
    let extras = fanart.enrich(&mut meta, Some(2)).await.unwrap();
    assert_eq!(
        extras.season_poster.as_deref(),
        Some("https://assets.fanart.tv/s2.jpg")
    );
    assert_eq!(
        extras.season_banner.as_deref(),
        Some("https://assets.fanart.tv/b2.jpg")
    );
    assert!(extras.season_thumb.is_none());
}

#[tokio::test]
async fn tv_requires_tvdb_and_engine_skips_without_key() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tv/99"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tvposter": [{"url":"https://assets.fanart.tv/tv.jpg","lang":"en","likes":"1"}],
            "showbackground": [{"url":"https://assets.fanart.tv/bg.jpg","lang":"en","likes":"1"}]
        })))
        .mount(&server)
        .await;

    let fanart = Fanart {
        client: client().unwrap(),
        base: server.uri(),
        api_key: "k".into(),
        languages: vec!["en".into()],
    };
    let mut without_tvdb = metadata("tv", 7, None);
    fanart.fill_missing(&mut without_tvdb).await.unwrap();
    assert!(without_tvdb.media.poster.is_none());

    let mut with_tvdb = metadata("tv", 7, Some(99));
    fanart.fill_missing(&mut with_tvdb).await.unwrap();
    assert_eq!(
        with_tvdb.media.poster.as_deref(),
        Some("https://assets.fanart.tv/tv.jpg")
    );

    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.fanart_enable = true;
    settings.fanart_url = server.uri();
    engine.save_settings(settings).unwrap();
    let mut skipped = metadata("movie", 42, None);
    engine
        .enrich_artwork_from_fanart(&mut skipped, None)
        .await
        .unwrap();
    assert!(skipped.media.poster.is_none());
}

#[tokio::test]
async fn http_artwork_allows_fanart_cdn_and_rejects_foreign_hosts() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/ok.jpg"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\xff\xd8\xff\xd9"))
        .mount(&server)
        .await;
    let artwork = HttpArtwork {
        client: client().unwrap(),
        origins: HttpArtwork::default_origins()
            .into_iter()
            .chain([server.uri()])
            .collect(),
    };
    assert!(artwork
        .image(&format!("{}/ok.jpg", server.uri()))
        .await
        .is_ok());
    assert_eq!(
        artwork
            .image("https://evil.example/steal.jpg")
            .await
            .unwrap_err()
            .code,
        "artwork_invalid"
    );
}
