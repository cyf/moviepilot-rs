use moviepilot_core::{models::*, subscriptions::share::*, vault::Vault, Engine, Result};
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::tempdir;

struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        panic!("Subscription transfer must not read credentials")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Subscription transfer must not write credentials")
    }
}

fn subscription(id: u32, season: Option<u32>) -> Subscription {
    serde_json::from_value(json!({
        "id":"", "revision":"source-revision", "media":{
            "id":id,"kind":"tv","title":"A Show 影视","original_title":"A Show", "year":"2026",
            "overview":"Watchlist 🎬", "poster":null, "backdrop":null, "rating":8.5
        }, "query":"A Show 2026", "min_seeders":1, "required":"1080p", "excluded":"CAM",
        "interval_minutes":65, "enabled":true, "last_run":"2026-01-01T00:00:00Z", "season":season,
        "start_episode":2, "end_episode":10, "download_directory":"C:/private/downloads",
        "source":"both", "source_policy":{"site_ids":["private-site"],"include_prowlarr":false,"allow_partial":false,"rss_feed_ids":["private-feed"]},
        "quality":{"min_resolution":1080,"allow_upgrades":true,"upgrade_until":2160}
    })).unwrap()
}

fn payload(subscriptions: Vec<Subscription>) -> String {
    serde_json::to_string(&SubscriptionShare {
        version: 1,
        subscriptions: subscriptions
            .into_iter()
            .map(SharedSubscription::from)
            .collect(),
    })
    .unwrap()
}

#[test]
fn portable_export_roundtrips_policies_without_profile_routing_or_state() {
    let source_dir = tempdir().unwrap();
    let destination_dir = tempdir().unwrap();
    let source = Engine::with_vault(source_dir.path(), Arc::new(NoVault)).unwrap();
    let destination = Engine::with_vault(destination_dir.path(), Arc::new(NoVault)).unwrap();
    let mut sub = subscription(42, Some(1));
    sub.quality.rule_groups = vec!["profile-rule".into()];
    sub.downloader_id = Some("profile-downloader".into());
    sub.category_id = Some("profile-category".into());
    sub.id = "old-id".into();
    source.db.put("subscriptions", &sub.id, &sub).unwrap();
    let exported = source.export_subscriptions().unwrap();
    for private in [
        "private-site",
        "private-feed",
        "profile-rule",
        "profile-downloader",
        "profile-category",
        "private/downloads",
        "source-revision",
        "old-id",
        "2026-01-01T00:00:00Z",
    ] {
        assert!(!exported.contains(private), "Export leaked {private}");
    }
    let preview = destination.preview_subscription_import(&exported).unwrap();
    assert_eq!((preview.new_count, preview.duplicate_count), (1, 0));
    assert!(destination.subscriptions().unwrap().is_empty());
    let result = destination.import_subscriptions(&exported).unwrap();
    assert_eq!((result.imported, result.skipped, result.total), (1, 0, 1));
    let imported = destination.subscriptions().unwrap().remove(0);
    assert_eq!(imported.id, "tv:42:1");
    assert!(!imported.revision.is_empty());
    assert_ne!(imported.revision, "source-revision");
    assert!(!imported.enabled);
    assert!(imported.last_run.is_none());
    assert_eq!(imported.media.title, "A Show 影视");
    assert_eq!(imported.interval_minutes, Some(65));
    assert_eq!(
        (imported.start_episode, imported.end_episode),
        (2, Some(10))
    );
    assert_eq!(imported.quality.min_resolution, 1080);
    assert!(imported.quality.allow_upgrades);
    assert!(imported.quality.rule_groups.is_empty());
    assert!(
        imported.downloader_id.is_none()
            && imported.category_id.is_none()
            && imported.download_directory.is_none()
    );
    assert_eq!(imported.source, SubscriptionSource::Search);
    assert_eq!(imported.source_policy, SubscriptionSourcePolicy::default());
    drop(destination);
    let reopened = Engine::with_vault(destination_dir.path(), Arc::new(NoVault)).unwrap();
    assert_eq!(
        reopened.subscriptions().unwrap()[0].revision,
        imported.revision
    );
}

#[test]
fn duplicate_titles_and_seasons_preserve_existing_records_even_after_preview() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let existing = subscription(42, Some(1));
    engine.save_subscription(existing.clone()).unwrap();
    let before = serde_json::to_value(engine.subscriptions().unwrap()).unwrap();
    let imported = payload(vec![
        existing.clone(),
        subscription(42, Some(2)),
        subscription(42, Some(2)),
    ]);
    let preview = engine.preview_subscription_import(&imported).unwrap();
    assert_eq!((preview.new_count, preview.duplicate_count), (1, 2));
    assert_eq!(
        preview
            .entries
            .iter()
            .map(|entry| entry.duplicate)
            .collect::<Vec<_>>(),
        vec![true, false, true]
    );
    engine.save_subscription(subscription(42, Some(2))).unwrap();
    let result = engine.import_subscriptions(&imported).unwrap();
    assert_eq!((result.imported, result.skipped), (0, 3));
    let current = engine.subscriptions().unwrap();
    assert_eq!(current.len(), 2);
    let first = current.iter().find(|sub| sub.season == Some(1)).unwrap();
    assert_eq!(serde_json::to_value(first).unwrap(), before[0]);
}

#[test]
fn validation_and_write_failures_publish_nothing() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut invalid = subscription(43, Some(1));
    invalid.start_episode = 0;
    assert!(engine
        .import_subscriptions(&payload(vec![subscription(42, Some(1)), invalid]))
        .is_err());
    assert!(engine.subscriptions().unwrap().is_empty());

    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("subscriptions".into(), Some("tv:43:1".into()))),
            ..Default::default()
        }));
    assert!(engine
        .import_subscriptions(&payload(vec![
            subscription(42, Some(1)),
            subscription(43, Some(1))
        ]))
        .is_err());
    assert!(engine.subscriptions().unwrap().is_empty());
}

#[test]
fn bad_versions_limits_invalid_rules_and_profile_fields_are_rejected() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let base: Value = serde_json::from_str(&payload(vec![subscription(42, Some(1))])).unwrap();
    let mut cases = vec!["not json".into(), "x".repeat(4 * 1024 * 1024 + 1)];
    let mut version = base.clone();
    version["version"] = json!(2);
    cases.push(version.to_string());
    let mut many = base.clone();
    many["subscriptions"] = json!(vec![base["subscriptions"][0].clone(); 501]);
    cases.push(many.to_string());
    let mut local = base.clone();
    local["subscriptions"][0]["downloader_id"] = json!("private-id");
    cases.push(local.to_string());
    let mut groups = base.clone();
    groups["subscriptions"][0]["quality"]["rule_groups"] = json!(["foreign-rule"]);
    cases.push(groups.to_string());
    let mut title = base.clone();
    title["subscriptions"][0]["media"]["title"] = json!("a".repeat(201));
    cases.push(title.to_string());
    let mut facts = base.clone();
    facts["subscriptions"][0]["media"]["facts"] = json!({"companies":vec!["studio"; 65]});
    cases.push(facts.to_string());
    let mut image = base.clone();
    image["subscriptions"][0]["media"]["poster"] = json!("file:///private/file");
    cases.push(image.to_string());
    let mut regex = base;
    regex["subscriptions"][0]["text_match_mode"] = json!("regex");
    regex["subscriptions"][0]["required"] = json!("[");
    cases.push(regex.to_string());
    for case in cases {
        assert!(engine.preview_subscription_import(&case).is_err());
        assert!(engine.import_subscriptions(&case).is_err());
    }
    assert!(engine.subscriptions().unwrap().is_empty());
}
