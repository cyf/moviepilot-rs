use super::*;

#[test]
fn untrusted_display_text_stays_plain_bounded_and_has_no_transport_secrets() {
    let value = format!("Film\u{202e}\n{} https://tracker.invalid/?passkey=secret magnet:?xt=secret token=private 21bbc84d-3387-4bfe-8321-f2e63ad321af", "😀".repeat(3000));
    let text = public_text(&value, MAX_TEXT);
    assert!(text.encode_utf16().count() <= MAX_TEXT);
    assert!(text.contains('😀'));
    assert!(!text.contains("tracker.invalid"));
    assert!(!text.contains("private"));
    assert!(!text.contains("21bbc84d"));
    assert!(!text.chars().any(char::is_control));
    assert!(!text.contains('\u{202e}'));
}

#[test]
fn callback_context_keeps_full_session_and_view_without_message_identity() {
    let mut session = Session {
        id: "21bbc84d-3387-4bfe-8321-f2e63ad321af".into(),
        view_id: "1234abcd".into(),
        receiver_revision: "receiver".into(),
        channel_revision: "channel".into(),
        chat_id: "-123".into(),
        user_id: "456".into(),
        language: "en".into(),
        created_at: String::new(),
        expires_at: String::new(),
        message_id: Some("9007199254740993".into()),
        view: View::Done {
            message: "Completed".into(),
        },
    };
    let (_, keyboard) = render(&session);
    for button in keyboard.iter().flatten() {
        assert!(button.data.len() <= 64);
        assert!(button
            .data
            .starts_with("mp:21bbc84d-3387-4bfe-8321-f2e63ad321af:1234abcd:"));
        assert!(!button.data.contains("9007199254740993"));
    }
    let cancel = keyboard.last().and_then(|row| row.first()).unwrap();
    assert_eq!(cancel.text, "Cancel");
    assert!(cancel.data.ends_with(":cancel:0"));
    assert!(
        button(&session, "Downloads", "downloads", 999)
            .unwrap()
            .data
            .len()
            <= 64
    );

    let media: Media = serde_json::from_value(serde_json::json!({
        "id": 42, "kind": "tv", "title": "Season fixture", "original_title": "Season fixture",
        "year": "2026", "overview": "", "poster": null, "backdrop": null, "rating": 8.0
    }))
    .unwrap();
    session.view = View::Seasons {
        intent: Intent::Search,
        media,
        seasons: (0..20).collect(),
        page: 1,
    };
    let (_, keyboard) = render(&session);
    assert_eq!(keyboard[0][0].text, "1. Season 8");
    assert!(keyboard[0][0].data.ends_with(":select:8"));
    assert_eq!(keyboard[7][0].text, "8. Season 15");
    assert!(keyboard[7][0].data.ends_with(":select:15"));
}
