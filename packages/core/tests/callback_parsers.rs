//! Pinned callback wire contracts and provider enrichment against loopback fixtures.
use moviepilot_core::{
    callbacks::{parse::parse, CallbackReceipt, CallbackReceiptState, CallbackServer},
    media_server::connections::MediaServerConfig,
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
};
use tempfile::tempdir;
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Fixture credential absent"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn source(kind: &str) -> CallbackServer {
    CallbackServer {
        id: "legacy".into(),
        name: "Living room".into(),
        kind: kind.into(),
        host: "http://127.0.0.1:9/".into(),
        revision: None,
        receipt_id: None,
    }
}
fn named(engine: &Engine, mock: &MockServer, kind: &str) -> CallbackServer {
    let saved = engine
        .save_media_server_connection(
            MediaServerConfig {
                id: String::new(),
                revision: String::new(),
                name: format!("Configured {kind} {}", mock.address()),
                kind: kind.into(),
                url: mock.uri(),
                enabled: true,
                sync_enabled: false,
                sync_interval_minutes: 30,
                sync_libraries: vec![],
                scan_paths: None,
            },
            Some("callback-private-provider-token".into()),
        )
        .unwrap();
    CallbackServer {
        id: saved.config.id,
        name: saved.config.name,
        kind: kind.into(),
        host: mock.uri(),
        revision: Some(saved.config.revision),
        receipt_id: None,
    }
}
fn jellyfin(event: &str) -> Value {
    json!({"NotificationType":event,"ItemId":"movie-copy","ItemType":"Movie","Name":"Arrival","Year":2016,"Provider_tmdb":"329865"})
}

fn nearly_full_event(event: &str) -> Value {
    json!({"NotificationType":event,"ItemId":"movie-copy","ItemType":"Movie","Name":"N".repeat(16000),"Overview":"O".repeat(7500)})
}

#[tokio::test]
async fn oversized_normalized_callbacks_do_not_replace_or_consume_previously_observed_paths() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    for event in ["ItemAdded", "ItemDeleted"] {
        let mut source = source("jellyfin");
        let mut observed = jellyfin("ItemAdded");
        observed["Path"] = json!("/media/original.mkv");
        engine
            .normalize_media_server_callback(&source, observed)
            .await
            .unwrap();
        let payload = json!({"NotificationType":event,"ItemId":"movie-copy","ItemType":"Movie","Name":"N".repeat(16000),"Path":"P".repeat(15000)});
        assert!(serde_json::to_vec(&payload).unwrap().len() < 32 * 1024);
        source.receipt_id = Some(format!("oversized-{event}"));
        assert_eq!(
            engine
                .normalize_media_server_callback(&source, payload)
                .await
                .unwrap_err()
                .code,
            "callback_payload"
        );
        source.receipt_id = Some(format!("valid-{event}"));
        let deleted = engine
            .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
            .await
            .unwrap();
        assert_eq!(deleted.item_path.as_deref(), Some("/media/original.mkv"));
    }
}

#[tokio::test]
async fn an_oversized_resolved_deletion_preserves_cache_and_does_not_commit_a_receipt_journal() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut source = source("jellyfin");
    let cached_path = format!("/media/{}.mkv", "P".repeat(8000));
    let mut observed = jellyfin("ItemAdded");
    observed["Path"] = json!(cached_path);
    engine
        .normalize_media_server_callback(&source, observed)
        .await
        .unwrap();
    let payload = nearly_full_event("ItemDeleted");
    assert!(
        serde_json::to_vec(&parse(&source, payload.clone()).unwrap())
            .unwrap()
            .len()
            < 48 * 1024
    );
    source.receipt_id = Some("oversized-after-resolution".into());
    assert_eq!(
        engine
            .normalize_media_server_callback(&source, payload)
            .await
            .unwrap_err()
            .code,
        "callback_payload"
    );
    assert!(engine
        .db
        .list::<Value>("callback_deleted_paths")
        .unwrap()
        .is_empty());
    let deleted = engine
        .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
        .await
        .unwrap();
    assert_eq!(deleted.item_path.as_deref(), Some(cached_path.as_str()));
    source.receipt_id = Some("different-receipt".into());
    assert!(engine
        .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
        .await
        .unwrap()
        .item_path
        .is_none());
}

#[tokio::test]
async fn oversized_enrichment_cannot_replace_a_previously_observed_path() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mock = MockServer::start().await;
    let source = named(&engine, &mock, "jellyfin");
    let mut observation_source = source.clone();
    observation_source.id = "unconfigured-observation".into();
    let mut observed = jellyfin("ItemAdded");
    observed["Path"] = json!("/media/original.mkv");
    engine
        .normalize_media_server_callback(&observation_source, observed)
        .await
        .unwrap();
    Mock::given(method("GET")).and(path("/Items")).and(query_param("Ids", "movie-copy"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":[{"Id":"movie-copy","Path":format!("/media/{}.mkv", "P".repeat(8000))}]}))).expect(1).mount(&mock).await;
    let payload = nearly_full_event("ItemAdded");
    assert!(
        serde_json::to_vec(&parse(&source, payload.clone()).unwrap())
            .unwrap()
            .len()
            < 48 * 1024
    );
    assert_eq!(
        engine
            .normalize_media_server_callback(&source, payload)
            .await
            .unwrap_err()
            .code,
        "callback_payload"
    );
    let deleted = engine
        .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
        .await
        .unwrap();
    assert_eq!(deleted.item_path.as_deref(), Some("/media/original.mkv"));
}

#[test]
fn emby_preserves_upstream_names_progress_context_and_provider_priority() {
    let payload = json!({
        "Event":"playback.stop","Item":{"Id":"movie-copy","Type":"Movie","Name":"Arrival","ProductionYear":2016,"Path":"/media/Arrival.mkv","ProviderIds":{"Douban":"213","Tmdb":"329865"},"Overview":"界".repeat(101),"RunTimeTicks":1000},
        "TranscodingInfo":{"CompletionPercentage":0},"PlaybackInfo":{"PositionTicks":250},
        "Session":{"RemoteEndPoint":"192.0.2.1","DeviceName":"TV","Client":"Player"},"User":{"Name":"Alice"}
    });
    let parsed = parse(&source("emby"), payload.clone()).unwrap();
    assert_eq!(parsed.event, "playback.stop");
    assert_eq!(parsed.channel, "emby");
    assert_eq!(parsed.server_name.as_deref(), Some("Living room"));
    assert_eq!(parsed.item_type.as_deref(), Some("MOV"));
    assert_eq!(parsed.item_name.as_deref(), Some("Arrival (2016)"));
    assert_eq!(parsed.media_source.as_deref(), Some("themoviedb"));
    assert_eq!(parsed.media_id.as_deref(), Some("329865"));
    assert_eq!(parsed.percentage, Some(25.0));
    assert_eq!(parsed.overview.unwrap(), format!("{}...", "界".repeat(100)));
    assert_eq!(parsed.ip.as_deref(), Some("192.0.2.1"));
    assert_eq!(parsed.device_name.as_deref(), Some("TV"));
    assert_eq!(parsed.client.as_deref(), Some("Player"));
    assert_eq!(parsed.user_name.as_deref(), Some("Alice"));
    assert_eq!(parsed.json_object, payload);
    let episode=parse(&source("emby"),json!({"Event":"library.new","Item":{"Type":"Episode","SeriesId":"show","SeriesName":"Example","Name":"Pilot","ParentIndexNumber":1,"IndexNumber":2,"ProviderIds":{"Tmdb":"999"}}})).unwrap();
    assert_eq!(episode.item_name.as_deref(), Some("Example S1E2 Pilot"));
    assert_eq!(episode.item_id.as_deref(), Some("show"));
    assert!(
        episode.media_source.is_none() && episode.media_id.is_none(),
        "An episode ID must never identify its show"
    );
}

#[test]
fn emby_virtual_query_events_and_jellyfin_favorites_audio_and_specials_keep_their_contracts() {
    let virtual_event=parse(&source("emby"),json!({"Event":"item.delete","item_isvirtual":"true","item_type":"TV","item_name":"Virtual item","item_path":"/virtual/file.mkv","tmdb_id":" 123 ","season_id":"0","episode_id":"1"})).unwrap();
    assert_eq!(virtual_event.item_isvirtual, Some(true));
    assert_eq!(virtual_event.media_source.as_deref(), Some("themoviedb"));
    assert_eq!(virtual_event.media_id.as_deref(), Some("123"));
    assert_eq!(virtual_event.season_id.as_deref(), Some("0"));
    let event=parse(&source("jellyfin"),json!({"NotificationType":"UserDataSaved","ItemId":"episode","ItemType":"Episode","SeriesName":"Example","Name":"Special","SeasonNumber":0,"EpisodeNumber":1,"Provider_Douban":"456","Favorite":false,"SaveReason":"TogglePlayed","DeviceName":"TV","NotificationUsername":"Bob","ClientName":"Jellyfin","PlaybackPositionTicks":0,"RunTimeTicks":500})).unwrap();
    assert_eq!(event.item_name.as_deref(), Some("Example S0E1 Special"));
    assert_eq!(event.item_favorite, Some(false));
    assert_eq!(event.save_reason.as_deref(), Some("TogglePlayed"));
    assert_eq!(event.media_source.as_deref(), Some("douban"));
    assert_eq!(event.percentage, Some(0.0));
    let audio=parse(&source("jellyfin"),json!({"NotificationType":"PlaybackStart","ItemType":"Audio","ItemId":"track","Album":"An album","Name":"A song"})).unwrap();
    assert_eq!(audio.item_type.as_deref(), Some("AUD"));
    assert_eq!(audio.item_name.as_deref(), Some("An album"));
    assert_eq!(audio.overview.as_deref(), Some("A song"));
}

#[test]
fn plex_preserves_episode_identity_client_and_original_json_without_inventing_provider_fields() {
    let payload = json!({"event":"media.play","Metadata":{"type":"episode","key":"/library/metadata/42","grandparentTitle":"Example","parentIndex":2,"index":3,"title":"Episode","summary":"Summary","Guid":[{"id":"tmdb://999"}]},"Player":{"publicAddress":"198.51.100.2","title":"Browser"},"Account":{"title":"Alice"}});
    let parsed = parse(&source("plex"), payload.clone()).unwrap();
    assert_eq!(parsed.item_name.as_deref(), Some("Example S2E3 Episode"));
    assert_eq!(parsed.item_type.as_deref(), Some("TV"));
    assert_eq!(parsed.item_id.as_deref(), Some("/library/metadata/42"));
    assert_eq!(parsed.ip.as_deref(), Some("198.51.100.2"));
    assert_eq!(parsed.device_name.as_deref(), Some(" "));
    assert!(
        parsed.media_source.is_none()
            && parsed.media_id.is_none()
            && parsed.media_type.is_none()
            && parsed.item_path.is_none()
    );
    assert_eq!(parsed.json_object, payload);
    assert!(!serde_json::to_value(parsed)
        .unwrap()
        .as_object()
        .unwrap()
        .contains_key("tmdb_id"));
}

#[test]
fn missing_events_wrong_provider_nested_shapes_and_zero_identities_are_rejected() {
    for payload in [
        Value::Null,
        json!([]),
        json!({}),
        json!({"NotificationType":""}),
        json!({"NotificationType":"ItemAdded","Favorite":{}}),
    ] {
        assert_eq!(
            parse(&source("jellyfin"), payload).unwrap_err().code,
            "callback_payload"
        );
    }
    assert!(parse(&source("plex"), jellyfin("ItemAdded")).is_err());
    assert!(parse(
        &source("emby"),
        json!({"Event":"library.new","Item":"not an object"})
    )
    .is_err());
    assert_eq!(
        parse(
            &source("jellyfin"),
            json!({"NotificationType":"ItemAdded","Provider_tmdb":"0"})
        )
        .unwrap_err()
        .code,
        "callback_identity"
    );
    let identity = parse(
        &source("jellyfin"),
        json!({"NotificationType":"ItemAdded","Provider_tvdb":123}),
    )
    .unwrap();
    assert_eq!(identity.media_source.as_deref(), Some("tvdb"));
    assert_eq!(identity.media_id.as_deref(), Some("123"));
}

#[tokio::test]
async fn emby_enriches_episode_from_the_selected_parent_and_keeps_credentials_out_of_events() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mock = MockServer::start().await;
    let source = named(&engine, &mock, "emby");
    Mock::given(method("GET")).and(path("/Items")).and(query_param("Ids","show-42")).and(header("X-Emby-Token","callback-private-provider-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":[{"Id":"show-42","ProviderIds":{"Douban":"223"},"Path":"/shows/parent","BackdropImageTags":["art"]}]}))).expect(1).mount(&mock).await;
    let event=engine.normalize_media_server_callback(&source,json!({"Event":"playback.start","Item":{"Type":"Episode","Id":"episode-9","SeriesId":"show-42","SeriesName":"Example","Name":"Pilot","Path":"/shows/episode.mkv","ProviderIds":{"Tmdb":"999"},"ParentIndexNumber":1,"IndexNumber":1}})).await.unwrap();
    assert_eq!(event.media_source.as_deref(), Some("douban"));
    assert_eq!(event.media_id.as_deref(), Some("223"));
    assert_eq!(event.item_path.as_deref(), Some("/shows/episode.mkv"));
    assert!(event
        .image_url
        .as_deref()
        .unwrap()
        .ends_with("/Items/show-42/Images/Backdrop"));
    assert!(!serde_json::to_string(&event)
        .unwrap()
        .contains("callback-private-provider-token"));
}

#[tokio::test]
async fn jellyfin_deletion_consumes_observed_paths_once_without_refetching_items_or_images() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mock = MockServer::start().await;
    let source = named(&engine, &mock, "jellyfin");
    Mock::given(method("GET")).and(path("/Items")).and(query_param("Ids","movie-copy"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":[{"Id":"movie-copy","Path":"/media/observed.mkv","BackdropImageTags":["art"]}]}))).expect(1).mount(&mock).await;
    let first = engine
        .normalize_media_server_callback(&source, jellyfin("PlaybackStart"))
        .await
        .unwrap();
    assert_eq!(first.item_path.as_deref(), Some("/media/observed.mkv"));
    let deleted = engine
        .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
        .await
        .unwrap();
    let duplicate = engine
        .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
        .await
        .unwrap();
    assert_eq!(deleted.item_path, first.item_path);
    assert!(deleted.image_url.is_none());
    assert!(duplicate.item_path.is_none());
    assert_eq!(mock.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn receipt_bound_deletion_path_replays_after_restart_but_other_receipts_and_hosts_do_not_reuse_it(
) {
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let mut source = source("jellyfin");
    let mut observed = jellyfin("ItemAdded");
    observed["Path"] = json!("/media/observed.mkv");
    engine
        .normalize_media_server_callback(&source, observed)
        .await
        .unwrap();
    let mut other = source.clone();
    other.host = "http://127.0.0.1:10/".into();
    assert!(engine
        .normalize_media_server_callback(&other, jellyfin("ItemDeleted"))
        .await
        .unwrap()
        .item_path
        .is_none());
    source.receipt_id = Some("accepted-receipt".into());
    let first = engine
        .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
        .await
        .unwrap();
    drop(engine);
    let restored = Engine::with_vault(root.path(), vault).unwrap();
    let replay = restored
        .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
        .await
        .unwrap();
    assert_eq!(first.item_path.as_deref(), Some("/media/observed.mkv"));
    assert_eq!(replay.item_path, first.item_path);
    source.receipt_id = Some("different-receipt".into());
    assert!(restored
        .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
        .await
        .unwrap()
        .item_path
        .is_none());
}

#[tokio::test]
async fn deleted_payload_path_overrides_and_invalidates_old_cache_and_unknown_receipts_stay_unknown(
) {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut source = source("jellyfin");
    let mut observed = jellyfin("ItemAdded");
    observed["Path"] = json!("/media/old.mkv");
    engine
        .normalize_media_server_callback(&source, observed)
        .await
        .unwrap();
    let mut deleted = jellyfin("ItemDeleted");
    deleted["Path"] = json!("/media/payload.mkv");
    assert_eq!(
        engine
            .normalize_media_server_callback(&source, deleted)
            .await
            .unwrap()
            .item_path
            .as_deref(),
        Some("/media/payload.mkv")
    );
    source.receipt_id = Some("unknown".into());
    assert!(engine
        .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
        .await
        .unwrap()
        .item_path
        .is_none());
    let mut later = jellyfin("ItemAdded");
    later["Path"] = json!("/media/later.mkv");
    engine
        .normalize_media_server_callback(&source, later)
        .await
        .unwrap();
    assert!(
        engine
            .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
            .await
            .unwrap()
            .item_path
            .is_none(),
        "Replay of an unknown receipt must not consume a newly observed path"
    );
    source.receipt_id = Some("new-delete".into());
    assert_eq!(
        engine
            .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
            .await
            .unwrap()
            .item_path
            .as_deref(),
        Some("/media/later.mkv")
    );
}

#[tokio::test]
async fn optional_enrichment_failure_and_changed_connections_preserve_self_contained_payloads_without_retry(
) {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mock = MockServer::start().await;
    let mut source = named(&engine, &mock, "emby");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&mock)
        .await;
    let payload = json!({"Event":"library.new","Item":{"Type":"Episode","SeriesId":"show","Name":"Episode","ProviderIds":{"Tmdb":"999"},"Path":"/media/episode.mkv"}});
    let first = engine
        .normalize_media_server_callback(&source, payload.clone())
        .await
        .unwrap();
    assert!(first.media_source.is_none() && first.media_id.is_none());
    assert_eq!(first.item_path.as_deref(), Some("/media/episode.mkv"));
    source.revision = Some("stale-revision".into());
    assert_eq!(
        engine
            .normalize_media_server_callback(&source, payload)
            .await
            .unwrap()
            .item_path,
        first.item_path
    );
    assert_eq!(mock.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn enrichment_timeout_is_bounded_and_plex_children_use_the_canonical_item_for_art() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mock = MockServer::start().await;
    let source = named(&engine, &mock, "plex");
    Mock::given(method("GET")).and(path("/library/metadata/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"MediaContainer":{"Metadata":[{"ratingKey":"42","art":"/library/metadata/42/art/123"}]}}))).expect(1).mount(&mock).await;
    let event=engine.normalize_media_server_callback(&source,json!({"event":"library.new","Metadata":{"type":"show","key":"/library/metadata/42/children","title":"Example","year":2026,"summary":"Summary"}})).await.unwrap();
    assert_eq!(event.item_type.as_deref(), Some("SHOW"));
    assert!(event
        .image_url
        .unwrap()
        .ends_with("/library/metadata/42/art/123"));
    assert_eq!(
        event.item_id.as_deref(),
        Some("/library/metadata/42/children")
    );
    let delayed = MockServer::start().await;
    let source = named(&engine, &delayed, "jellyfin");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(4)))
        .expect(1)
        .mount(&delayed)
        .await;
    let started = Instant::now();
    let event = engine
        .normalize_media_server_callback(&source, jellyfin("PlaybackStart"))
        .await
        .unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert!(event.item_path.is_none() && event.image_url.is_none());
}

#[tokio::test]
async fn consumed_path_journal_keeps_pending_receipts_while_pruning_old_terminal_or_orphan_entries()
{
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut source = source("jellyfin");
    source.receipt_id = Some("old-pending".into());
    engine
        .db
        .put(
            "callback_receipts",
            "old-pending",
            &CallbackReceipt {
                id: "old-pending".into(),
                received_at: "2026-10-29T00:00:00Z".into(),
                finished_at: None,
                source: Some(source.name.clone()),
                state: CallbackReceiptState::Pending,
                events: vec![],
                error_code: None,
            },
        )
        .unwrap();
    let mut observed = jellyfin("ItemAdded");
    observed["Path"] = json!("/media/pending.mkv");
    engine
        .normalize_media_server_callback(&source, observed)
        .await
        .unwrap();
    engine
        .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
        .await
        .unwrap();
    for index in 0..1002 {
        source.receipt_id = Some(format!("terminal-{index}"));
        engine
            .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
            .await
            .unwrap();
    }
    assert_eq!(
        engine
            .db
            .list::<Value>("callback_deleted_paths")
            .unwrap()
            .len(),
        1001
    );
    source.receipt_id = Some("old-pending".into());
    assert_eq!(
        engine
            .normalize_media_server_callback(&source, jellyfin("ItemDeleted"))
            .await
            .unwrap()
            .item_path
            .as_deref(),
        Some("/media/pending.mkv")
    );
}
