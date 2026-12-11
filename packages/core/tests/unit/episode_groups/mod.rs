use crate::{models::*, vault::Vault, Engine, Result};
use serde_json::{json, Value};
use std::{path::Path, sync::Arc};
use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("fixture-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("no credential writes")
    }
}

fn engine(root: &Path, server: &MockServer) -> Arc<Engine> {
    let engine = Engine::with_vault(root, Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.language = "en".into();
    engine.save_settings(settings).unwrap();
    engine
}

fn media() -> Media {
    serde_json::from_value(json!({"id":42,"kind":"tv","title":"Show","original_title":"Show",
        "year":"2026","overview":"","poster":null,"backdrop":null,"rating":0,"episode_group":"story"})).unwrap()
}

async fn catalog(server: &MockServer, episode_id: u32) {
    Mock::given(path("/tv/42/episode_groups"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":42,"results":[{
            "id":"story","name":"Story","description":"","type":5,"group_count":1,"episode_count":1
        }]}))).mount(server).await;
    Mock::given(path("/tv/episode_group/story"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":"story","name":"Story",
            "description":"Group plot","type":5,"group_count":1,"episode_count":1,
            "groups":[{"id":"opaque-season","name":"Chapter","order":0,"episodes":[{
                "id":episode_id,"season_number":3,"episode_number":9,"name":format!("Episode {episode_id}"),"air_date":"2026-01-02"
            }]}]}))).mount(server).await;
}

#[tokio::test]
async fn accepted_order_survives_restart_and_remote_edits() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    catalog(&server, 309).await;
    let first = engine(root.path(), &server);
    let pinned = first.pin_episode_order(&media()).await.unwrap();
    assert_eq!(pinned.episode_order_revision.as_ref().unwrap().len(), 64);
    let again = first.pin_episode_order(&pinned).await.unwrap();
    assert_eq!(again.episode_order_revision, pinned.episode_order_revision);
    drop(first);
    server.reset().await;
    catalog(&server, 310).await;
    let reopened = engine(root.path(), &server);
    let old = reopened
        .ordered_season(&pinned, 0, "zh-Hans")
        .await
        .unwrap();
    let live = reopened.ordered_season(&media(), 0, "en").await.unwrap();
    assert_eq!(old.episodes[0].id, 309);
    assert_eq!((old.episodes[0].season, old.episodes[0].episode), (0, 1));
    assert_eq!(old.metadata_id, None);
    assert_eq!(old.title, "Chapter");
    assert_eq!(live.episodes[0].id, 310);
    assert_eq!(
        reopened
            .ordered_season(&pinned, 1, "en")
            .await
            .err()
            .unwrap()
            .code,
        "episode_group_scope"
    );
}

#[tokio::test]
async fn missing_tampered_and_foreign_snapshots_fail_without_reinterpreting_numbers() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    catalog(&server, 309).await;
    let engine = engine(root.path(), &server);
    let pinned = engine.pin_episode_order(&media()).await.unwrap();
    let revision = pinned.episode_order_revision.as_ref().unwrap();
    let mut missing = pinned.clone();
    missing.episode_order_revision = Some("0".repeat(64));
    assert_eq!(
        engine
            .ordered_season(&missing, 0, "en")
            .await
            .err()
            .unwrap()
            .code,
        "episode_group_unavailable"
    );
    let mut foreign = pinned.clone();
    foreign.id = 43;
    assert_eq!(
        engine
            .ordered_season(&foreign, 0, "en")
            .await
            .err()
            .unwrap()
            .code,
        "episode_group_changed"
    );
    let mut snapshot: Value = engine.db.get("episode_orders", revision).unwrap().unwrap();
    snapshot["details"]["seasons"][0]["episodes"][0]["episode"]["id"] = json!(999);
    engine
        .db
        .put("episode_orders", revision, &snapshot)
        .unwrap();
    assert_eq!(
        engine.pin_episode_order(&pinned).await.err().unwrap().code,
        "episode_group_changed"
    );
}

#[tokio::test]
async fn aired_season_keeps_provider_identity_and_group_commands_reject_other_providers() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    Mock::given(path("/tv/42/season/1"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id":77,"season_number":1,
            "name":"Aired season","overview":"Plot","air_date":"2026-01-01","episodes":[]})),
        )
        .mount(&server)
        .await;
    let engine = engine(root.path(), &server);
    let mut aired = media();
    aired.episode_group = None;
    assert!(engine
        .pin_episode_order(&aired)
        .await
        .unwrap()
        .episode_order_revision
        .is_none());
    assert_eq!(
        engine
            .ordered_season(&aired, 1, "en")
            .await
            .unwrap()
            .metadata_id,
        Some(77)
    );
    assert_eq!(
        engine
            .media_episode_groups(42, Some(MetadataProviderKind::Tvdb))
            .await
            .err()
            .unwrap()
            .code,
        "episode_group_provider"
    );
    aired.episode_order_revision = Some("a".repeat(64));
    assert_eq!(
        aired.require_tmdb().unwrap_err().code,
        "episode_group_validation"
    );
    let mut movie = media();
    movie.kind = "movie".into();
    assert_eq!(
        movie.require_tmdb().unwrap_err().code,
        "episode_group_validation"
    );
}
