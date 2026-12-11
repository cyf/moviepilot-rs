use moviepilot_core::messaging::telegram::{
    TelegramButton, TelegramChatKind, TelegramEvent, TelegramTransport,
};
use serde_json::{json, Value};
use std::time::Duration;
use wiremock::{
    matchers::{body_json, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const TOKEN: &str = "123:fixture_secret";
const BIG_ACTOR: i64 = 9_007_199_254_740_993;
const BIG_CHAT: i64 = -1_009_007_199_254_740_993;

fn transport(server: &MockServer) -> TelegramTransport {
    TelegramTransport::new(&format!("{}/proxy", server.uri()), TOKEN, 1).unwrap()
}

fn route(name: &str) -> String {
    format!("/proxy/bot{TOKEN}/{name}")
}

fn text_update(update_id: i64) -> Value {
    json!({"update_id":update_id,"message":{
        "message_id":i64::MAX - 1,"date":1_700_000_000,
        "chat":{"id":BIG_CHAT,"type":"supergroup"},
        "from":{"id":BIG_ACTOR,"is_bot":false},"text":"/search 三体 🌏"
    }})
}

fn callback_update(update_id: i64) -> Value {
    json!({"update_id":update_id,"callback_query":{
        "id":"callback-id","from":{"id":BIG_ACTOR,"is_bot":false},
        "data":"mpc:v1:nonce:2","message":{
            "message_id":17,"date":1_700_000_000,
            "chat":{"id":BIG_CHAT,"type":"supergroup"}
        }
    }})
}

#[tokio::test]
async fn read_only_bot_check_and_bounded_poll_preserve_exact_ids_and_callback_context() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(route("getMe")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok":true,"result":{"id":BIG_ACTOR,"is_bot":true,"username":"moviepilot_fixture_bot"}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(route("getUpdates")))
        .and(query_param("offset", "12"))
        .and(query_param("timeout", "1"))
        .and(query_param("limit", "100"))
        .and(query_param(
            "allowed_updates",
            r#"["message","callback_query"]"#,
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok":true,"result":[text_update(12),callback_update(13),
                {"update_id":14,"edited_message":{"text":"ignored edit"}}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let client = transport(&server);
    let bot = client.get_me().await.unwrap();
    assert_eq!(bot.id, BIG_ACTOR.to_string());
    assert_eq!(bot.username, "moviepilot_fixture_bot");
    let batch = client.get_updates(Some(12), 1).await.unwrap();
    assert_eq!(batch.next_offset, Some(15));
    match batch.updates[0].event.as_ref().unwrap() {
        TelegramEvent::Text {
            chat,
            actor_id,
            message_id,
            text,
        } => {
            assert_eq!(chat.id, BIG_CHAT.to_string());
            assert_eq!(chat.kind, TelegramChatKind::Supergroup);
            assert_eq!(actor_id, &BIG_ACTOR.to_string());
            assert_eq!(message_id, &(i64::MAX - 1).to_string());
            assert_eq!(text, "/search 三体 🌏");
        }
        other => panic!("Unexpected event: {other:?}"),
    }
    match batch.updates[1].event.as_ref().unwrap() {
        TelegramEvent::Callback {
            chat,
            actor_id,
            message_id,
            callback_id,
            data,
        } => {
            assert_eq!(chat.id, BIG_CHAT.to_string());
            assert_eq!(actor_id, &BIG_ACTOR.to_string());
            assert_eq!(message_id, "17");
            assert_eq!(callback_id, "callback-id");
            assert_eq!(data, "mpc:v1:nonce:2");
        }
        other => panic!("Unexpected event: {other:?}"),
    }
    assert!(batch.updates[2].event.is_none());
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| request.method == "GET" && request.body.is_empty()));
}

#[tokio::test]
async fn malformed_bot_anonymous_inaccessible_and_unsupported_events_are_muted_with_cursors() {
    let server = MockServer::start().await;
    let mut events = vec![text_update(1); 12];
    for (index, event) in events.iter_mut().enumerate() {
        event["update_id"] = json!(index + 1);
    }
    events[0]["message"]["from"] = Value::Null;
    events[1]["message"]["from"]["is_bot"] = json!(true);
    events[2]["message"]["from"]["id"] = json!("9223372036854775808");
    events[3]["message"]["sender_chat"] = json!({"id":-100});
    events[4]["message"]["via_bot"] = json!({"id":12});
    events[5]["message"]["text"] = Value::Null;
    events[6] = callback_update(7);
    events[6]["callback_query"]["message"]["date"] = json!(0);
    events[7] = callback_update(8);
    events[7]["callback_query"]["message"] = Value::Null;
    events[7]["callback_query"]["inline_message_id"] = json!("unbound-inline-message");
    events[8] = callback_update(9);
    events[8]["callback_query"]["data"] = json!("x".repeat(65));
    events[9]["message"]["chat"]["type"] = json!("channel");
    events[10]["callback_query"] = callback_update(11)["callback_query"].clone();
    events[11]["message"]["message_id"] = json!(-1);
    Mock::given(path(route("getUpdates")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok":true,"result":events})))
        .expect(1)
        .mount(&server)
        .await;
    let batch = transport(&server).get_updates(None, 0).await.unwrap();
    assert_eq!(batch.updates.len(), 12);
    assert_eq!(batch.next_offset, Some(13));
    assert!(batch.updates.iter().all(|update| update.event.is_none()));
}

#[tokio::test]
async fn send_edit_and_callback_acknowledgment_use_single_plain_text_writes() {
    let server = MockServer::start().await;
    let keyboard = vec![vec![TelegramButton {
        text: "选择 Select".into(),
        data: "mpc:session:2".into(),
    }]];
    let message = json!({"chat_id":BIG_CHAT.to_string(),"text":"<literal> & text",
        "reply_markup":{"inline_keyboard":[[{"text":"选择 Select","callback_data":"mpc:session:2"}]]},
        "link_preview_options":{"is_disabled":true}
    });
    Mock::given(method("POST"))
        .and(path(route("sendMessage")))
        .and(body_json(message))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok":true,"result":{"message_id":17,"chat":{"id":BIG_CHAT,"type":"supergroup"}}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(route("editMessageText")))
        .and(body_json(
            json!({"chat_id":BIG_CHAT.to_string(),"message_id":17,"text":"Updated",
                "reply_markup":{"inline_keyboard":[]},"link_preview_options":{"is_disabled":true}
            }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok":true,"result":{"message_id":17,"chat":{"id":BIG_CHAT,"type":"supergroup"}}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(route("answerCallbackQuery")))
        .and(body_json(
            json!({"callback_query_id":"callback-id","text":"Received","show_alert":false}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok":true,"result":true})))
        .expect(1)
        .mount(&server)
        .await;
    let client = transport(&server);
    let sent = client
        .send_message(&BIG_CHAT.to_string(), "<literal> & text", &keyboard)
        .await
        .unwrap();
    assert_eq!(sent.message_id, "17");
    assert_eq!(sent.chat_id, BIG_CHAT.to_string());
    let edited = client
        .edit_message(&sent.chat_id, &sent.message_id, "Updated", &[])
        .await
        .unwrap();
    assert_eq!(edited, sent);
    client
        .answer_callback("callback-id", Some("Received"))
        .await
        .unwrap();
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| !String::from_utf8_lossy(&request.body).contains(TOKEN)));
}

#[tokio::test]
async fn authentication_conflict_rate_limits_and_api_failures_are_actionable_and_sanitized() {
    let server = MockServer::start().await;
    let client = transport(&server);
    for (http_status, api_code, code, retryable) in [
        (401, 401, "authentication", false),
        (403, 403, "authentication", false),
        (409, 409, "telegram_conflict", false),
        (429, 429, "telegram_rate_limit", true),
        (503, 503, "telegram_unavailable", true),
        (200, 401, "authentication", false),
        (200, 409, "telegram_conflict", false),
        (200, 429, "telegram_rate_limit", true),
        (200, 400, "telegram_api", false),
    ] {
        server.reset().await;
        Mock::given(path(route("getUpdates")))
            .respond_with(ResponseTemplate::new(http_status).set_body_json(json!({
                "ok":false,"error_code":api_code,"description":format!("private error {TOKEN} {}",server.uri())
            })))
            .expect(1)
            .mount(&server)
            .await;
        let error = client.get_updates(None, 0).await.unwrap_err();
        assert_eq!(error.code, code);
        assert_eq!(error.retryable, retryable);
        let serialized = serde_json::to_string(&error).unwrap();
        assert!(!serialized.contains(TOKEN));
        assert!(!serialized.contains(&server.uri()));
        if code == "telegram_conflict" {
            assert!(error.message.contains("webhook"));
        }
        server.verify().await;
    }
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| !request.url.path().ends_with("deleteWebhook")));
}

#[tokio::test]
async fn invalid_oversized_deep_and_overflowing_batches_fail_without_advancing() {
    let server = MockServer::start().await;
    let client = transport(&server);
    let mut deep = json!(null);
    for _ in 0..34 {
        deep = json!({"nested":deep});
    }
    let fixtures = vec![
        json!({"ok":true,"result":[{"update_id":i64::MAX}]}),
        json!({"ok":true,"result":[{"update_id":-1}]}),
        json!({"ok":true,"result":[{"update_id":2},{"update_id":2}]}),
        json!({"ok":true,"result":[{"update_id":2},{"update_id":1}]}),
        json!({"ok":true,"result":[{"update_id":"not-numeric"}]}),
        json!({"ok":true,"result":{}}),
        json!({"ok":true}),
        json!({"ok":true,"result":[],"extra":deep}),
        json!({"ok":true,"result":vec![json!({"update_id":0});101]}),
        json!({"ok":true,"result":[],"extra":"x".repeat(1024 * 1024)}),
    ];
    for fixture in fixtures {
        server.reset().await;
        Mock::given(path(route("getUpdates")))
            .respond_with(ResponseTemplate::new(200).set_body_json(fixture))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(
            client.get_updates(None, 0).await.unwrap_err().code,
            "telegram_response"
        );
        server.verify().await;
    }
}

#[tokio::test]
async fn timeouts_are_safe_to_repeat_for_reads_and_uncertain_for_single_writes() {
    let server = MockServer::start().await;
    let client = transport(&server);
    Mock::given(path(route("getUpdates")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"ok":true,"result":[]}))
                .set_delay(Duration::from_secs(2)),
        )
        .expect(1)
        .mount(&server)
        .await;
    let error = client.get_updates(None, 0).await.unwrap_err();
    assert_eq!(error.code, "telegram_timeout");
    assert!(error.retryable);
    Mock::given(path(route("sendMessage")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"ok":true,"result":{"message_id":17,"chat":{"id":7}}}))
                .set_delay(Duration::from_secs(2)),
        )
        .expect(1)
        .mount(&server)
        .await;
    let error = client
        .send_message("7", "One message", &[])
        .await
        .unwrap_err();
    assert_eq!(error.code, "telegram_uncertain");
    assert!(!error.retryable);
    assert!(!serde_json::to_string(&error).unwrap().contains(TOKEN));
}

#[tokio::test]
async fn rejected_edits_do_not_send_fallbacks_and_ambiguous_results_never_retry() {
    let server = MockServer::start().await;
    let client = transport(&server);
    Mock::given(path(route("editMessageText")))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "ok":false,"error_code":400,"description":"message cannot be edited"
        })))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        client
            .edit_message("7", "17", "Edit", &[])
            .await
            .unwrap_err()
            .code,
        "telegram_api"
    );
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].url.path().ends_with("editMessageText"));
    server.verify().await;
    for response in [
        ResponseTemplate::new(503),
        ResponseTemplate::new(302).insert_header("location", "https://example.invalid"),
        ResponseTemplate::new(200).set_body_string("not json"),
        ResponseTemplate::new(200)
            .set_body_json(json!({"ok":true,"result":{"message_id":17,"chat":{"id":8}}})),
    ] {
        server.reset().await;
        Mock::given(path(route("sendMessage")))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        let error = client.send_message("7", "Once", &[]).await.unwrap_err();
        assert_eq!(error.code, "telegram_uncertain");
        assert!(!error.retryable);
        server.verify().await;
    }
}

#[tokio::test]
async fn invalid_tokens_targets_buttons_and_poll_inputs_fail_before_network_access() {
    let server = MockServer::start().await;
    for token in ["", "a/b", "a?b", "a#b", "a%b", "a b", "a\nb"] {
        assert!(TelegramTransport::new(&server.uri(), token, 1).is_err());
    }
    let client = transport(&server);
    assert_eq!(
        client.get_updates(Some(-1), 0).await.unwrap_err().code,
        "telegram_request"
    );
    assert_eq!(
        client.get_updates(None, 26).await.unwrap_err().code,
        "telegram_request"
    );
    for chat in ["0", "@named_chat", "9223372036854775808", "7/../8", "01"] {
        assert_eq!(
            client
                .send_message(chat, "Text", &[])
                .await
                .unwrap_err()
                .code,
            "telegram_request"
        );
    }
    for text in [String::new(), "x".repeat(4097), "🌏".repeat(2049)] {
        assert_eq!(
            client.send_message("7", &text, &[]).await.unwrap_err().code,
            "telegram_request"
        );
    }
    let keyboard = vec![vec![TelegramButton {
        text: "Pick".into(),
        data: "x".repeat(65),
    }]];
    assert_eq!(
        client
            .send_message("7", "Text", &keyboard)
            .await
            .unwrap_err()
            .code,
        "telegram_request"
    );
    assert_eq!(
        client.answer_callback("", None).await.unwrap_err().code,
        "telegram_request"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}
