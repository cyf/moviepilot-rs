use super::*;
use serde_json::json;

#[test]
fn null_and_valid_override_results_are_accepted() {
    assert!(parse_override(Value::Null).unwrap().is_none());
    let event = parse_override(json!({
        "event": "playback.stop",
        "channel": "custom",
        "server_name": "Plugin",
        "item_type": "MOV",
        "item_name": "Arrival (2016)",
        "item_id": "42",
        "item_path": null,
        "season_id": null,
        "episode_id": null,
        "media_source": "themoviedb",
        "media_id": "329865",
        "overview": null,
        "percentage": null,
        "ip": null,
        "device_name": null,
        "client": null,
        "user_name": null,
        "image_url": null,
        "item_favorite": null,
        "save_reason": null,
        "item_isvirtual": null,
        "media_type": "Movie",
        "json_object": {"Event":"playback.stop"}
    }))
    .unwrap()
    .unwrap();
    assert_eq!(event.channel, "custom");
    assert_eq!(event.media_id.as_deref(), Some("329865"));
}

#[test]
fn incomplete_identity_and_non_objects_are_rejected() {
    assert_eq!(
        parse_override(json!("nope")).unwrap_err().code,
        "callback_payload"
    );
    assert_eq!(
        parse_override(json!({
            "event": "playback.stop",
            "channel": "custom",
            "json_object": {},
            "media_source": "themoviedb"
        }))
        .unwrap_err()
        .code,
        "callback_identity"
    );
}
