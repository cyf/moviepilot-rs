//! Real messaging service tests against loopback Bot API, metadata, indexer and
//! downloader contracts. No operating-system vault or live bot is accessed.
use moviepilot_core::{
    downloads::source::SourceDirectory,
    messaging::{
        TelegramActionState, TelegramAllowedPair, TelegramHistoryEntry, TelegramReplyState,
    },
    models::*,
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, Request, ResponseTemplate,
};

const TOKEN: &str = "123:PRIVATE_CONVERSATION_BOT";
const CHAT: i64 = 9_007_199_254_740_993;
const USER: i64 = 9_007_199_254_740_995;
const OTHER_USER: i64 = 9_007_199_254_740_997;
const OTHER_CHAT: i64 = -1_009_007_199_254_740_993;
const PRIVATE_URL: &str = "https://tracker.invalid/download?passkey=PRIVATE_TRACKER_KEY";

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);

impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing isolated fixture credential"))
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        let mut values = self.0.lock().unwrap();
        if value.is_empty() {
            values.remove(key);
        } else {
            values.insert(key.into(), value.into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct Reply {
    chat_id: i64,
    message_id: i64,
    body: Value,
}

impl Reply {
    fn button(&self, verb: &str, label: Option<&str>) -> String {
        self.body["reply_markup"]["inline_keyboard"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|row| row.as_array().unwrap())
            .find(|button| {
                button["callback_data"]
                    .as_str()
                    .is_some_and(|data| data.split(':').nth(3) == Some(verb))
                    && label.is_none_or(|label| button["text"].as_str().unwrap().contains(label))
            })
            .unwrap_or_else(|| panic!("No {verb:?}/{label:?} button in {:?}", self.body))
            ["callback_data"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn labels(&self) -> Vec<String> {
        self.body["reply_markup"]["inline_keyboard"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|row| row.as_array().unwrap())
            .map(|button| button["text"].as_str().unwrap().to_owned())
            .collect()
    }

    fn button_at(&self, verb: &str, index: usize) -> String {
        let index = index.to_string();
        self.body["reply_markup"]["inline_keyboard"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|row| row.as_array().unwrap())
            .filter_map(|button| button["callback_data"].as_str())
            .find(|data| {
                data.split(':').nth(3) == Some(verb)
                    && data.rsplit(':').next() == Some(index.as_str())
            })
            .unwrap_or_else(|| {
                panic!(
                    "No {verb:?} button at absolute index {index}: {:?}",
                    self.body
                )
            })
            .to_owned()
    }
}

#[derive(Default)]
struct BotState {
    updates: Vec<Value>,
    reply_delay: Option<Duration>,
    replies: Vec<Reply>,
    offsets: Vec<Option<i64>>,
    next_update: i64,
    next_message: i64,
    uncertain_next: bool,
}

struct Fixture {
    root: TempDir,
    server: MockServer,
    engine: Arc<Engine>,
    vault: Arc<MemoryVault>,
    bot: Arc<Mutex<BotState>>,
}

impl Fixture {
    async fn new() -> Self {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.language = "en".into();
        settings.tmdb_url = server.uri();
        settings.prowlarr_url = server.uri();
        settings.qbittorrent_url = server.uri();
        settings.download_directory = Some("/downloads/Fixture".into());
        settings.library_path = root.path().join("Library").to_string_lossy().into_owned();
        engine.save_settings(settings).unwrap();
        let password = uuid::Uuid::new_v4().simple().to_string();
        for (key, value) in [
            ("tmdb_token", "PRIVATE_METADATA_TOKEN"),
            ("prowlarr_key", "PRIVATE_INDEXER_KEY"),
            ("qbittorrent_password", password.as_str()),
        ] {
            engine.set_secret(key, value).unwrap();
        }
        let channel = engine
            .save_notification_channel(
                NotificationChannelConfig {
                    id: String::new(),
                    name: "Conversation bot fixture".into(),
                    kind: NotificationChannelKind::Telegram,
                    endpoint: server.uri(),
                    target: CHAT.to_string(),
                    enabled: true,
                    levels: vec!["info".into()],
                    timeout_seconds: 3,
                    feishu_recipient_type: FeishuRecipientType::ChatId,
                },
                Some(NotificationCredential {
                    token: TOKEN.into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        let mut config = engine.telegram_status().unwrap().config;
        config.enabled = true;
        config.channel_id = Some(channel.config.id);
        config.allowed_pairs = [(CHAT, USER), (CHAT, OTHER_USER), (OTHER_CHAT, USER)]
            .into_iter()
            .map(|(chat_id, user_id)| TelegramAllowedPair {
                chat_id: chat_id.to_string(),
                user_id: user_id.to_string(),
            })
            .collect();
        engine.save_telegram_config(config).unwrap();
        let bot = Arc::new(Mutex::new(BotState {
            next_update: 9_007_199_254_741_000,
            next_message: 1000,
            ..Default::default()
        }));
        Self::bot_api(&server, bot.clone()).await;
        Self::providers(&server).await;
        Self {
            root,
            server,
            engine,
            vault,
            bot,
        }
    }

    async fn bot_api(server: &MockServer, state: Arc<Mutex<BotState>>) {
        Mock::given(method("GET"))
            .and(path(format!("/bot{TOKEN}/getMe")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ok":true,"result":{"id":42,"is_bot":true,"username":"fixture_bot"}
            })))
            .mount(server)
            .await;
        let polling = state.clone();
        Mock::given(method("GET"))
            .and(path(format!("/bot{TOKEN}/getUpdates")))
            .respond_with(move |request: &Request| {
                let offset = request
                    .url
                    .query_pairs()
                    .find(|(key, _)| key == "offset")
                    .map(|(_, value)| value.parse::<i64>().unwrap());
                assert!(request
                    .url
                    .query_pairs()
                    .any(|(key, value)| key == "timeout" && value == "0"));
                let mut state = polling.lock().unwrap();
                state.offsets.push(offset);
                // Retain all updates, as Telegram does until the cursor is
                // acknowledged. Failed admission therefore delivers the same
                // update again, rather than relying on an injected service API.
                let updates: Vec<_> = state
                    .updates
                    .iter()
                    .filter(|update| {
                        offset.is_none_or(|offset| update["update_id"].as_i64().unwrap() >= offset)
                    })
                    .take(100)
                    .cloned()
                    .collect();
                ResponseTemplate::new(200).set_body_json(json!({"ok":true,"result":updates}))
            })
            .mount(server)
            .await;
        for action in ["sendMessage", "editMessageText"] {
            let writing = state.clone();
            Mock::given(method("POST"))
                .and(path(format!("/bot{TOKEN}/{action}")))
                .respond_with(move |request: &Request| {
                    let body: Value = serde_json::from_slice(&request.body).unwrap();
                    assert!(body.get("parse_mode").is_none());
                    assert_eq!(body["link_preview_options"]["is_disabled"], true);
                    let mut state = writing.lock().unwrap();
                    let delay = state.reply_delay.take();
                    let chat_id = body["chat_id"].as_str().unwrap().parse::<i64>().unwrap();
                    let message_id = body["message_id"].as_i64().unwrap_or_else(|| {
                        state.next_message += 1;
                        state.next_message
                    });
                    state.replies.push(Reply {
                        chat_id,
                        message_id,
                        body,
                    });
                    if std::mem::take(&mut state.uncertain_next) {
                        // The server may have accepted this write, but its
                        // response cannot establish a confirmed message ID.
                        return ResponseTemplate::new(200)
                            .set_body_json(json!({"ok":true,"result":{}}));
                    }
                    let mut response = ResponseTemplate::new(200).set_body_json(json!({
                        "ok":true,"result":{"message_id":message_id,"chat":{"id":chat_id}}
                    }));
                    if let Some(delay) = delay {
                        response = response.set_delay(delay);
                    }
                    response
                })
                .mount(server)
                .await;
        }
        Mock::given(method("POST"))
            .and(path(format!("/bot{TOKEN}/answerCallbackQuery")))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"ok":true,"result":true})),
            )
            .mount(server)
            .await;
    }

    async fn providers(server: &MockServer) {
        for (kind, row) in [
            (
                "movie",
                json!({"id":42,"title":"Fixture Movie","original_title":"Fixture Movie","release_date":"2026-01-01","overview":"Loopback movie","vote_average":8}),
            ),
            (
                "tv",
                json!({"id":84,"name":"Fixture Show","original_name":"Fixture Show","first_air_date":"2026-01-01","overview":"Loopback show","vote_average":8}),
            ),
        ] {
            Mock::given(method("GET"))
                .and(path(format!("/search/{kind}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "page":1,"total_pages":1,"total_results":1,"results":[row.clone()]
                })))
                .mount(server)
                .await;
            let mut details = row;
            details["seasons"] = json!([
                {"id":8401,"name":"Season 1","season_number":1,"episode_count":2},
                {"id":8402,"name":"Season 2","season_number":2,"episode_count":2}
            ]);
            Mock::given(method("GET"))
                .and(path(format!("/{kind}/{}", details["id"].as_u64().unwrap())))
                .respond_with(ResponseTemplate::new(200).set_body_json(details))
                .mount(server)
                .await;
        }
        Mock::given(method("GET"))
            .and(path("/tv/84/season/2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":8402,"name":"Season 2","season_number":2,"episodes":[
                    {"id":840201,"season_number":2,"episode_number":1,"name":"First","air_date":"2026-01-01"},
                    {"id":840202,"season_number":2,"episode_number":2,"name":"Second","air_date":"2026-01-02"}
                ]
            })))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/search"))
            .respond_with(|request: &Request| {
                let show = request.url.query_pairs().any(|(key, value)| {
                    key == "query" && value.to_ascii_lowercase().contains("show")
                });
                let title = if show {
                    "Fixture.Show.2026.S02E01.1080p.WEB-DL"
                } else {
                    "Fixture.Movie.2026.1080p.WEB-DL"
                };
                ResponseTemplate::new(200).set_body_json(json!([{
                    "guid":"PRIVATE_ORIGINAL_GUID","title":title,"indexer":"Loopback indexer",
                    "downloadUrl":PRIVATE_URL,"protocol":"torrent","seeders":10,"size":1048576
                }]))
            })
            .mount(server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/torrents/info"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(server)
            .await;
    }

    fn text(&self, chat_id: i64, user_id: i64, text: &str) -> String {
        let mut state = self.bot.lock().unwrap();
        state.next_update += 1;
        let update_id = state.next_update;
        state.updates.push(json!({"update_id":update_id,"message":{
            "message_id":update_id,"date":1700000000,"text":text,
            "chat":{"id":chat_id,"type":if chat_id < 0 {"supergroup"} else {"private"}},
            "from":{"id":user_id,"is_bot":false}
        }}));
        update_id.to_string()
    }

    fn callback(&self, reply: &Reply, user_id: i64, data: &str) -> String {
        let mut state = self.bot.lock().unwrap();
        state.next_update += 1;
        let update_id = state.next_update;
        state.updates.push(json!({"update_id":update_id,"callback_query":{
            "id":format!("callback-{update_id}"),"data":data,
            "from":{"id":user_id,"is_bot":false},"message":{
                "message_id":reply.message_id,"date":1700000000,
                "chat":{"id":reply.chat_id,"type":if reply.chat_id < 0 {"supergroup"} else {"private"}}
            }
        }}));
        update_id.to_string()
    }

    async fn cycle(&self) {
        self.engine.process_telegram_commands().await.unwrap();
    }

    fn reply(&self) -> Reply {
        self.bot.lock().unwrap().replies.last().cloned().unwrap()
    }

    async fn choose(&self, verb: &str, label: Option<&str>) -> String {
        let reply = self.reply();
        let data = reply.button(verb, label);
        let id = self.callback(&reply, USER, &data);
        self.cycle().await;
        id
    }

    async fn choose_at(&self, verb: &str, index: usize) -> String {
        let reply = self.reply();
        let data = reply.button_at(verb, index);
        let id = self.callback(&reply, USER, &data);
        self.cycle().await;
        id
    }

    fn history(&self) -> Vec<TelegramHistoryEntry> {
        self.engine.telegram_history(0).unwrap().items
    }

    fn restart(self) -> Self {
        let Self {
            root,
            server,
            engine,
            vault,
            bot,
        } = self;
        drop(engine);
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        Self {
            root,
            server,
            engine,
            vault,
            bot,
        }
    }

    async fn writes(&self, endpoint: &str) -> Vec<Request> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|request| request.url.path() == endpoint)
            .collect()
    }

    fn assert_private_inputs_are_not_persisted(&self) {
        for collection in [
            "telegram_actions",
            "telegram_sessions",
            "telegram_replies",
            "telegram_cursors",
            "telegram_runtime",
        ] {
            let documents: Vec<Value> = self.engine.db.list(collection).unwrap();
            let text = serde_json::to_string(&documents).unwrap();
            assert!(
                !text.contains("PRIVATE_"),
                "Private provider data persisted in {collection}"
            );
            assert!(
                !text.contains("tracker.invalid"),
                "Tracker URL persisted in {collection}"
            );
        }
        assert!(!serde_json::to_string(&self.history())
            .unwrap()
            .contains("PRIVATE_"));
    }
}

#[tokio::test]
async fn media_resources_and_destinations_page_by_eight_and_select_absolute_choices() {
    let fixture = Fixture::new().await;
    let movies: Vec<_> = (0..10)
        .map(|index| {
            json!({
                "id":42+index,"title":"Fixture Movie","original_title":"Fixture Movie",
                "release_date":"2026-01-01","vote_average":8
            })
        })
        .collect();
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page":1,"total_pages":1,"total_results":10,"results":movies
        })))
        .with_priority(1)
        .mount(&fixture.server)
        .await;
    let resources: Vec<_> = (0..10)
        .map(|index| {
            json!({
                "guid":format!("PRIVATE_GUID_{index}"),
                "title":format!("Fixture.Movie.2026.1080p.WEB-DL-GROUP{index:02}"),
                "indexer":"Loopback indexer","downloadUrl":format!("{PRIVATE_URL}&release={index}"),
                "protocol":"torrent","seeders":100-index,"size":1048576
            })
        })
        .collect();
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(resources))
        .with_priority(1)
        .mount(&fixture.server)
        .await;
    let mut policy = fixture.engine.source_directories(None).unwrap();
    policy.directories = (0..10)
        .map(|index| SourceDirectory {
            id: String::new(),
            name: format!("Choice {index:02}"),
            path: format!("/downloads/Choice-{index:02}"),
            enabled: true,
            priority: 100 - index,
            media_kind: Some("movie".into()),
            category_id: None,
            type_folder: false,
            category_folder: false,
        })
        .collect();
    fixture
        .engine
        .save_source_directories(None, policy)
        .unwrap();
    fixture.text(CHAT, USER, "Fixture Movie");
    fixture.cycle().await;
    let first = fixture.reply();
    assert_eq!(
        first
            .labels()
            .iter()
            .filter(|label| label.contains("Fixture Movie"))
            .count(),
        8
    );
    fixture.choose("next", Some("Next")).await;
    let second = fixture.reply();
    assert!(second.labels().iter().any(|label| label == "Previous"));
    assert_eq!(
        second
            .labels()
            .iter()
            .filter(|label| label.contains("Fixture Movie"))
            .count(),
        2
    );
    fixture.choose_at("select", 8).await;
    assert_eq!(
        fixture
            .reply()
            .labels()
            .iter()
            .filter(|label| label.contains("1080p"))
            .count(),
        8
    );
    fixture.choose("next", Some("Next")).await;
    assert_eq!(
        fixture
            .reply()
            .labels()
            .iter()
            .filter(|label| label.contains("1080p"))
            .count(),
        2
    );
    fixture.choose_at("select", 8).await;
    let first = fixture.reply();
    assert_eq!(
        first.body["reply_markup"]["inline_keyboard"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|row| row.as_array().unwrap())
            .filter(
                |button| button["callback_data"].as_str().unwrap().split(':').nth(3)
                    == Some("select")
            )
            .count(),
        8
    );
    fixture.choose("next", Some("Next")).await;
    assert!(fixture
        .reply()
        .labels()
        .iter()
        .any(|label| label.contains("Choice 07")));
    fixture.choose_at("select", 8).await;
    let confirmation = fixture.reply();
    assert!(confirmation
        .labels()
        .iter()
        .any(|label| label == "Confirm download"));
    assert!(confirmation.body["text"]
        .as_str()
        .unwrap()
        .contains("Choice 07"));
    assert!(confirmation.body["text"]
        .as_str()
        .unwrap()
        .contains("/downloads/Choice-07"));
    assert!(fixture.writes("/api/v2/torrents/add").await.is_empty());
    assert_eq!(fixture.writes("/search/movie").await.len(), 1);
    assert_eq!(fixture.writes("/search/tv").await.len(), 1);
    assert_eq!(fixture.writes("/api/v1/search").await.len(), 1);
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn television_subscription_and_upgrade_require_a_season_and_explicit_confirmation() {
    for (command, upgrade) in [
        ("/subscribe Fixture Show", false),
        ("/upgrade Fixture Show", true),
        ("洗版 Fixture Show", true),
    ] {
        let fixture = Fixture::new().await;
        fixture.text(CHAT, USER, command);
        fixture.cycle().await;
        fixture.choose("select", Some("Fixture Show")).await;
        assert!(fixture
            .reply()
            .labels()
            .iter()
            .any(|label| label.contains("Season 1")));
        assert!(fixture
            .reply()
            .labels()
            .iter()
            .any(|label| label.contains("Season 2")));
        assert!(fixture.engine.subscriptions().unwrap().is_empty());
        fixture.choose("select", Some("Season 2")).await;
        assert!(fixture
            .reply()
            .labels()
            .iter()
            .any(|label| label == "Confirm subscription"));
        assert!(fixture.engine.subscriptions().unwrap().is_empty());
        fixture
            .choose("confirm", Some("Confirm subscription"))
            .await;
        let subscription = fixture.engine.subscriptions().unwrap().remove(0);
        assert_eq!(subscription.media.kind, "tv");
        assert_eq!(subscription.media.id, 84);
        assert_eq!(subscription.season, Some(2));
        assert_eq!(subscription.episode_policy, EpisodePolicy::Metadata);
        assert_eq!(subscription.quality.allow_upgrades, upgrade);
        assert!(fixture.writes("/api/v2/torrents/add").await.is_empty());
        fixture.assert_private_inputs_are_not_persisted();
    }
}

#[tokio::test]
async fn second_page_numeric_one_selects_the_ninth_media_with_absolute_callback_indices() {
    let fixture = Fixture::new().await;
    let movies: Vec<_> = (0..10)
        .map(|index| {
            json!({
                "id":42+index,"title":format!("Fixture Movie {:02}",index+1),
                "original_title":format!("Fixture Movie {:02}",index+1),
                "release_date":"2026-01-01","vote_average":8
            })
        })
        .collect();
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page":1,"total_pages":1,"total_results":10,"results":movies
        })))
        .with_priority(1)
        .mount(&fixture.server)
        .await;
    fixture.text(CHAT, USER, "/subscribe Fixture Movie");
    fixture.cycle().await;
    fixture.choose("next", Some("Next")).await;
    let second = fixture.reply();
    assert!(second
        .labels()
        .iter()
        .any(|label| label.starts_with("1. Fixture Movie 09")));
    assert!(second.button_at("select", 8).ends_with(":select:8"));

    let selection = fixture.text(CHAT, USER, "1");
    fixture.cycle().await;
    let confirmation = fixture.reply();
    assert!(confirmation.body["text"]
        .as_str()
        .unwrap()
        .contains("Fixture Movie 09"));
    assert!(confirmation
        .labels()
        .iter()
        .any(|label| label == "Confirm subscription"));
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    let action = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == selection)
        .unwrap();
    assert_eq!(action.state, TelegramActionState::Completed);
    let session: Value = fixture
        .engine
        .db
        .get("telegram_sessions", action.session_id.as_deref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(session["view"]["subscription"]["media"]["id"], 50);

    fixture
        .choose("confirm", Some("Confirm subscription"))
        .await;
    let subscriptions = fixture.engine.subscriptions().unwrap();
    assert_eq!(subscriptions.len(), 1);
    assert_eq!(subscriptions[0].media.id, 50);
    assert_eq!(subscriptions[0].media.title, "Fixture Movie 09");
    assert!(fixture.writes("/api/v2/torrents/add").await.is_empty());
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn movie_selection_requires_destination_and_explicit_confirmation_before_one_shared_download()
{
    let fixture = Fixture::new().await;
    fixture.text(CHAT, USER, "Fixture Movie");
    fixture.cycle().await;
    let media = fixture.reply();
    assert!(media
        .labels()
        .iter()
        .any(|label| label.contains("Fixture Movie")));
    assert!(media
        .labels()
        .iter()
        .any(|label| label.contains("Fixture Show")));
    fixture.choose("select", Some("Fixture Movie")).await;
    assert!(fixture
        .reply()
        .labels()
        .iter()
        .any(|label| label.contains("1080p")));
    fixture.choose("select", Some("1080p")).await;
    assert!(!fixture.reply().labels().is_empty());
    assert!(fixture.writes("/api/v2/torrents/add").await.is_empty());
    fixture.choose("select", None).await;
    assert!(fixture
        .reply()
        .labels()
        .iter()
        .any(|label| label == "Confirm download"));
    assert!(fixture.writes("/api/v2/torrents/add").await.is_empty());
    assert!(fixture.engine.download_history().unwrap().tasks.is_empty());
    let confirmation = fixture.reply();
    let confirm = confirmation.button("confirm", Some("Confirm download"));
    let action_id = fixture.callback(&confirmation, USER, &confirm);
    fixture.cycle().await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if fixture.writes("/api/v2/torrents/add").await.len() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let task = fixture.engine.download_history().unwrap().tasks.remove(0);
    assert_eq!(task.media.as_ref().unwrap().id, 42);
    assert_eq!(
        task.requested_directory.as_deref(),
        Some("/downloads/Fixture")
    );
    let entry = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == action_id)
        .unwrap();
    assert_eq!(entry.state, TelegramActionState::Completed);
    assert!(entry.job_id.is_some());
    let fields: HashMap<String, String> =
        url::form_urlencoded::parse(&fixture.writes("/api/v2/torrents/add").await[0].body)
            .into_owned()
            .collect();
    assert_eq!(fields.get("urls").map(String::as_str), Some(PRIVATE_URL));
    assert_eq!(
        fields.get("savepath").map(String::as_str),
        Some("/downloads/Fixture")
    );
    fixture.callback(&confirmation, USER, &confirm);
    fixture.cycle().await;
    assert_eq!(fixture.writes("/api/v2/torrents/add").await.len(), 1);
    assert_eq!(fixture.engine.download_history().unwrap().tasks.len(), 1);
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn uncertain_downloader_submission_consumes_confirmation_and_cannot_submit_again() {
    let fixture = Fixture::new().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(500).set_body_string("PRIVATE_AMBIGUOUS_SERVER_ERROR"))
        .with_priority(1)
        .mount(&fixture.server)
        .await;
    fixture.text(CHAT, USER, "Fixture Movie");
    fixture.cycle().await;
    fixture.choose("select", Some("Fixture Movie")).await;
    fixture.choose("select", Some("1080p")).await;
    fixture.choose("select", None).await;
    let confirmation = fixture.reply();
    let confirm = confirmation.button("confirm", Some("Confirm download"));
    assert!(fixture.writes("/api/v2/torrents/add").await.is_empty());
    let id = fixture.callback(&confirmation, USER, &confirm);
    fixture.cycle().await;
    assert_eq!(fixture.writes("/api/v2/torrents/add").await.len(), 1);
    let task = fixture.engine.download_history().unwrap().tasks.remove(0);
    assert_eq!(task.state, DownloadTaskState::Uncertain);
    let reviewed = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == id)
        .unwrap();
    assert_eq!(reviewed.state, TelegramActionState::Review);
    assert!(reviewed.error_code.is_some());
    let fixture = fixture.restart();
    fixture.cycle().await;
    assert_eq!(fixture.writes("/api/v2/torrents/add").await.len(), 1);
    let retry = fixture.callback(&confirmation, USER, &confirm);
    fixture.cycle().await;
    let rejected = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == retry)
        .unwrap();
    assert_eq!(rejected.state, TelegramActionState::Rejected);
    assert_eq!(fixture.writes("/api/v2/torrents/add").await.len(), 1);
    assert_eq!(fixture.engine.download_history().unwrap().tasks.len(), 1);
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn subscription_confirmation_deduplicates_and_management_is_available_without_downloads() {
    let fixture = Fixture::new().await;
    for command in ["/subscribe Fixture Movie", "订阅 Fixture Movie"] {
        fixture.text(CHAT, USER, command);
        fixture.cycle().await;
        fixture.choose("select", Some("Fixture Movie")).await;
        assert!(fixture.engine.subscriptions().unwrap().is_empty() || command.starts_with("订阅"));
        assert!(fixture
            .reply()
            .labels()
            .iter()
            .any(|label| label == "Confirm subscription"));
        fixture
            .choose("confirm", Some("Confirm subscription"))
            .await;
        assert_eq!(fixture.engine.subscriptions().unwrap().len(), 1);
    }
    let subscription = fixture.engine.subscriptions().unwrap().remove(0);
    assert_eq!(subscription.media.id, 42);
    assert!(subscription.enabled);
    assert!(fixture.writes("/api/v2/torrents/add").await.is_empty());
    fixture.text(CHAT, USER, "/subscribes");
    fixture.cycle().await;
    fixture.choose("select", Some("Fixture Movie")).await;
    let labels = fixture.reply().labels();
    assert!(labels.iter().any(|label| label == "Search now"));
    assert!(labels.iter().any(|label| label == "Delete subscription"));
    fixture.choose("delete", Some("Delete subscription")).await;
    assert_eq!(fixture.engine.subscriptions().unwrap().len(), 1);
    fixture.choose("confirm", Some("Confirm deletion")).await;
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn deletion_confirmation_cannot_remove_a_subscription_edited_after_review() {
    let fixture = Fixture::new().await;
    fixture.text(CHAT, USER, "/subscribe Fixture Movie");
    fixture.cycle().await;
    fixture.choose("select", Some("Fixture Movie")).await;
    fixture
        .choose("confirm", Some("Confirm subscription"))
        .await;
    fixture.text(CHAT, USER, "/subscribes");
    fixture.cycle().await;
    fixture.choose("select", Some("Fixture Movie")).await;
    fixture.choose("delete", Some("Delete subscription")).await;
    let confirmation = fixture.reply();
    let confirm = confirmation.button("confirm", Some("Confirm deletion"));

    let mut edited = fixture.engine.subscriptions().unwrap().remove(0);
    let reviewed_revision = edited.revision.clone();
    edited.min_seeders = 7;
    edited.quality.allow_upgrades = true;
    fixture.engine.save_subscription(edited).unwrap();
    let saved = fixture.engine.subscriptions().unwrap().remove(0);
    assert_ne!(saved.revision, reviewed_revision);

    let id = fixture.callback(&confirmation, USER, &confirm);
    fixture.cycle().await;
    let entry = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == id)
        .unwrap();
    assert_eq!(entry.state, TelegramActionState::Failed);
    assert_eq!(entry.error_code.as_deref(), Some("subscription_changed"));
    assert_eq!(entry.subscription_id.as_deref(), Some(saved.id.as_str()));
    let remaining = fixture.engine.subscriptions().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, saved.id);
    assert_eq!(remaining[0].revision, saved.revision);
    assert_eq!(remaining[0].min_seeders, 7);
    assert!(remaining[0].quality.allow_upgrades);

    let replay = fixture.callback(&confirmation, USER, &confirm);
    fixture.cycle().await;
    assert_eq!(
        fixture
            .history()
            .into_iter()
            .find(|entry| entry.update_id == replay)
            .unwrap()
            .state,
        TelegramActionState::Rejected
    );
    assert_eq!(fixture.engine.subscriptions().unwrap().len(), 1);
    assert!(fixture.writes("/api/v2/torrents/add").await.is_empty());
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn edited_directory_policy_rejects_the_reviewed_download_before_submission() {
    let fixture = Fixture::new().await;
    let mut policy = fixture.engine.source_directories(None).unwrap();
    policy.directories.push(SourceDirectory {
        id: String::new(),
        name: "Selected directory".into(),
        path: "/downloads/Selected".into(),
        enabled: true,
        priority: 10,
        media_kind: Some("movie".into()),
        category_id: None,
        type_folder: false,
        category_folder: false,
    });
    let mut policy = fixture
        .engine
        .save_source_directories(None, policy)
        .unwrap();
    fixture.text(CHAT, USER, "Fixture Movie");
    fixture.cycle().await;
    fixture.choose("select", Some("Fixture Movie")).await;
    fixture.choose("select", Some("1080p")).await;
    fixture.choose("select", Some("Selected directory")).await;
    let confirmation = fixture.reply();
    assert!(confirmation.body["text"]
        .as_str()
        .unwrap()
        .contains("/downloads/Selected"));
    let confirm = confirmation.button("confirm", Some("Confirm download"));

    policy.directories[0].path = "/downloads/Replacement".into();
    fixture
        .engine
        .save_source_directories(None, policy)
        .unwrap();
    let id = fixture.callback(&confirmation, USER, &confirm);
    fixture.cycle().await;
    let entry = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == id)
        .unwrap();
    assert_eq!(entry.state, TelegramActionState::Failed);
    assert_eq!(
        entry.error_code.as_deref(),
        Some("telegram_selection_changed")
    );
    assert!(fixture.engine.download_history().unwrap().tasks.is_empty());
    assert!(fixture.writes("/api/v2/auth/login").await.is_empty());
    assert!(fixture.writes("/api/v2/torrents/add").await.is_empty());
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn changed_downloader_account_rejects_the_reviewed_download_before_submission() {
    let fixture = Fixture::new().await;
    fixture.text(CHAT, USER, "Fixture Movie");
    fixture.cycle().await;
    fixture.choose("select", Some("Fixture Movie")).await;
    fixture.choose("select", Some("1080p")).await;
    fixture.choose("select", None).await;
    let confirmation = fixture.reply();
    let confirm = confirmation.button("confirm", Some("Confirm download"));

    let mut settings = fixture.engine.settings().unwrap();
    settings.qbittorrent_username = "replacement-account".into();
    fixture.engine.save_settings(settings).unwrap();
    let id = fixture.callback(&confirmation, USER, &confirm);
    fixture.cycle().await;
    let entry = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == id)
        .unwrap();
    assert_eq!(entry.state, TelegramActionState::Failed);
    assert_eq!(
        entry.error_code.as_deref(),
        Some("telegram_selection_changed")
    );
    assert!(fixture.engine.download_history().unwrap().tasks.is_empty());
    assert!(fixture.writes("/api/v2/auth/login").await.is_empty());
    assert!(fixture.writes("/api/v2/torrents/add").await.is_empty());
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn captured_callbacks_are_bound_to_the_original_user_chat_message_and_current_view() {
    let fixture = Fixture::new().await;
    fixture.text(CHAT, USER, "Fixture Movie");
    fixture.cycle().await;
    let original = fixture.reply();
    let select = original.button("select", Some("Fixture Movie"));
    let wrong_user = fixture.callback(&original, OTHER_USER, &select);
    let mut elsewhere = original.clone();
    elsewhere.chat_id = OTHER_CHAT;
    let wrong_chat = fixture.callback(&elsewhere, USER, &select);
    let mut wrong_message = original.clone();
    wrong_message.message_id += 100;
    let wrong_message = fixture.callback(&wrong_message, USER, &select);
    fixture.cycle().await;
    for id in [wrong_user, wrong_chat, wrong_message] {
        let entry = fixture
            .history()
            .into_iter()
            .find(|entry| entry.update_id == id)
            .unwrap();
        assert_eq!(entry.state, TelegramActionState::Rejected);
    }
    assert!(fixture.writes("/api/v1/search").await.is_empty());
    fixture.callback(&original, USER, &select);
    fixture.cycle().await;
    assert_eq!(fixture.writes("/api/v1/search").await.len(), 1);
    let stale = fixture.callback(&original, USER, &select);
    fixture.cycle().await;
    let entry = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == stale)
        .unwrap();
    assert_eq!(entry.state, TelegramActionState::Rejected);
    assert_eq!(fixture.writes("/api/v1/search").await.len(), 1);
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    assert!(fixture.engine.download_history().unwrap().tasks.is_empty());
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn group_commands_require_the_saved_bot_mention_and_cancel_revokes_old_buttons() {
    let fixture = Fixture::new().await;
    for command in [
        "Fixture Movie",
        "/subscribe Fixture Movie",
        "/help@another_bot",
    ] {
        fixture.text(OTHER_CHAT, USER, command);
    }
    fixture.cycle().await;
    assert!(fixture.writes("/search/movie").await.is_empty());
    assert!(fixture.writes("/search/tv").await.is_empty());
    assert!(fixture.bot.lock().unwrap().replies.is_empty());
    fixture.text(OTHER_CHAT, USER, "/search@fixture_bot Fixture Movie");
    fixture.cycle().await;
    let original = fixture.reply();
    assert_eq!(original.chat_id, OTHER_CHAT);
    let select = original.button("select", Some("Fixture Movie"));
    fixture.text(OTHER_CHAT, USER, "/cancel@fixture_bot");
    fixture.cycle().await;
    let stale = fixture.callback(&original, USER, &select);
    fixture.cycle().await;
    let entry = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == stale)
        .unwrap();
    assert_eq!(entry.state, TelegramActionState::Rejected);
    assert!(fixture.writes("/api/v1/search").await.is_empty());
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn update_admission_commits_cursor_and_history_together_and_repeated_polls_do_not_replay() {
    let fixture = Fixture::new().await;
    fixture
        .engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("telegram_actions".into(), None)),
            ..Default::default()
        }));
    let id = fixture.text(CHAT, USER, "/help");
    assert!(fixture.engine.process_telegram_commands().await.is_err());
    assert!(fixture.history().is_empty());
    assert!(fixture.bot.lock().unwrap().replies.is_empty());
    fixture.engine.db.inject_failure(None);
    fixture.cycle().await;
    let history = fixture.history();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].update_id, id);
    assert_eq!(history[0].state, TelegramActionState::Completed);
    assert_eq!(fixture.bot.lock().unwrap().replies.len(), 1);
    fixture.cycle().await;
    assert_eq!(fixture.history().len(), 1);
    assert_eq!(fixture.bot.lock().unwrap().replies.len(), 1);
    let offsets = fixture.bot.lock().unwrap().offsets.clone();
    assert_eq!(
        offsets[0], offsets[1],
        "Failed admission must not acknowledge the update"
    );
    assert_eq!(offsets[2], Some(id.parse::<i64>().unwrap() + 1));
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn revoking_receiver_during_readonly_metadata_search_prevents_session_publication() {
    let fixture = Fixture::new().await;
    let weak = Arc::downgrade(&fixture.engine);
    let changed = Arc::new(AtomicBool::new(false));
    let marker = changed.clone();
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .respond_with(move |_: &Request| {
            if !marker.swap(true, Ordering::SeqCst) {
                let engine = weak.upgrade().unwrap();
                let mut config = engine.telegram_status().unwrap().config;
                config.enabled = false;
                engine.save_telegram_config(config).unwrap();
            }
            ResponseTemplate::new(200).set_body_json(
                json!({"page":1,"total_pages":1,"total_results":1,"results":[{
                    "id":42,"title":"Fixture Movie","release_date":"2026-01-01"
                }]}),
            )
        })
        .with_priority(1)
        .mount(&fixture.server)
        .await;
    let id = fixture.text(CHAT, USER, "Fixture Movie");
    if let Err(error) = fixture.engine.process_telegram_commands().await {
        assert!(
            matches!(
                error.code.as_str(),
                "telegram_changed" | "telegram_disabled"
            ),
            "{error:?}"
        );
    }
    assert!(changed.load(Ordering::SeqCst));
    let entry = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == id)
        .unwrap();
    assert_ne!(entry.state, TelegramActionState::Completed);
    assert!(entry.error_code.is_some());
    assert!(fixture.bot.lock().unwrap().replies.is_empty());
    assert!(fixture
        .engine
        .db
        .list::<Value>("telegram_sessions")
        .unwrap()
        .is_empty());
    assert!(fixture.engine.download_history().unwrap().tasks.is_empty());
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn an_uncertain_message_write_is_journaled_and_never_automatically_replayed() {
    let fixture = Fixture::new().await;
    fixture.bot.lock().unwrap().uncertain_next = true;
    let id = fixture.text(CHAT, USER, "/help");
    fixture.cycle().await;
    let entry = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == id)
        .unwrap();
    assert_eq!(entry.state, TelegramActionState::Completed);
    assert_eq!(entry.reply_state, Some(TelegramReplyState::Uncertain));
    assert!(entry.reply_error_code.is_some());
    assert_eq!(fixture.bot.lock().unwrap().replies.len(), 1);
    fixture.cycle().await;
    fixture.cycle().await;
    assert_eq!(fixture.bot.lock().unwrap().replies.len(), 1);
    assert_eq!(fixture.history().len(), 1);
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn pending_admitted_actions_resume_after_restart_without_advancing_or_replaying_the_update() {
    let fixture = Fixture::new().await;
    fixture.bot.lock().unwrap().reply_delay = Some(Duration::from_secs(2));
    fixture
        .engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("telegram_replies".into(), None)),
            ..Default::default()
        }));
    let id = fixture.text(CHAT, USER, "/help");
    let engine = fixture.engine.clone();
    let handle = tokio::spawn(async move { engine.process_telegram_commands().await });
    for _ in 0..200 {
        if fixture.history().len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(handle.await.unwrap().is_err());
    let pending = fixture.history();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].state, TelegramActionState::Running);
    assert!(fixture.bot.lock().unwrap().replies.is_empty());
    let key = pending[0].id.clone();
    let mut envelope: Value = fixture
        .engine
        .db
        .get("telegram_actions", &key)
        .unwrap()
        .unwrap();
    envelope["history"]["state"] = json!("pending");
    envelope["history"]["finished_at"] = Value::Null;
    envelope["history"]["reply_state"] = Value::Null;
    envelope["history"]["reply_error_code"] = Value::Null;
    fixture
        .engine
        .db
        .put("telegram_actions", &key, &envelope)
        .unwrap();
    fixture.engine.db.inject_failure(None);
    let fixture = fixture.restart();
    fixture.cycle().await;
    let history = fixture.history();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].update_id, id);
    assert_eq!(history[0].state, TelegramActionState::Completed);
    assert_eq!(fixture.bot.lock().unwrap().replies.len(), 1);
    fixture.cycle().await;
    assert_eq!(fixture.history().len(), 1);
    assert_eq!(fixture.bot.lock().unwrap().replies.len(), 1);
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn interrupted_actions_and_sends_require_review_after_restart_and_old_session_buttons_expire()
{
    let fixture = Fixture::new().await;
    let id = fixture.text(CHAT, USER, "Fixture Movie");
    fixture.cycle().await;
    let old_reply = fixture.reply();
    let select = old_reply.button("select", Some("Fixture Movie"));
    let entry = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == id)
        .unwrap();
    let mut envelope: Value = fixture
        .engine
        .db
        .get("telegram_actions", &entry.id)
        .unwrap()
        .unwrap();
    envelope["history"]["state"] = json!("running");
    envelope["history"]["finished_at"] = Value::Null;
    fixture
        .engine
        .db
        .put("telegram_actions", &entry.id, &envelope)
        .unwrap();
    let mut reply = fixture
        .engine
        .db
        .list::<Value>("telegram_replies")
        .unwrap()
        .remove(0);
    reply["state"] = json!("sending");
    let reply_id = reply["id"].as_str().unwrap();
    fixture
        .engine
        .db
        .put("telegram_replies", reply_id, &reply)
        .unwrap();
    let fixture = fixture.restart();
    let reviewed = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == id)
        .unwrap();
    assert_eq!(reviewed.state, TelegramActionState::Review);
    assert_eq!(reviewed.reply_state, Some(TelegramReplyState::Uncertain));
    fixture.cycle().await;
    assert_eq!(fixture.bot.lock().unwrap().replies.len(), 1);
    let stale = fixture.callback(&old_reply, USER, &select);
    fixture.cycle().await;
    let rejected = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == stale)
        .unwrap();
    assert_eq!(rejected.state, TelegramActionState::Rejected);
    assert!(fixture.writes("/api/v1/search").await.is_empty());
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn auto_select_zero_downloads_best_resource_and_subscribes_for_missing_coverage() {
    let fixture = Fixture::new().await;
    fixture.text(CHAT, USER, "Fixture Show S02");
    fixture.cycle().await;
    fixture.choose("select", Some("Fixture Show")).await;
    let resources = fixture.reply();
    assert!(resources
        .labels()
        .iter()
        .any(|label| label.contains("Auto-select")));
    assert!(resources
        .labels()
        .iter()
        .any(|label| label.contains("S02E01")));
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    fixture.text(CHAT, USER, "0");
    fixture.cycle().await;
    assert!(fixture.reply().body["text"]
        .as_str()
        .unwrap()
        .contains("Automatic selection"));
    fixture.choose("select", None).await;
    assert!(fixture
        .reply()
        .labels()
        .iter()
        .any(|label| label == "Confirm automatic download"));
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    assert!(fixture.writes("/api/v2/torrents/add").await.is_empty());
    let confirmation = fixture.reply();
    let confirm = confirmation.button("confirm", Some("Confirm automatic download"));
    let action_id = fixture.callback(&confirmation, USER, &confirm);
    fixture.cycle().await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if fixture.writes("/api/v2/torrents/add").await.len() == 1
                && !fixture.engine.subscriptions().unwrap().is_empty()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let task = fixture.engine.download_history().unwrap().tasks.remove(0);
    assert_eq!(task.media.as_ref().unwrap().id, 84);
    assert_eq!(task.media.as_ref().unwrap().kind, "tv");
    let subscription = fixture.engine.subscriptions().unwrap().remove(0);
    assert_eq!(subscription.media.id, 84);
    assert_eq!(subscription.media.kind, "tv");
    assert_eq!(subscription.season, Some(2));
    assert_eq!(subscription.episode_policy, EpisodePolicy::Metadata);
    assert!(!subscription.quality.allow_upgrades);
    let entry = fixture
        .history()
        .into_iter()
        .find(|entry| entry.update_id == action_id)
        .unwrap();
    assert_eq!(entry.state, TelegramActionState::Completed);
    assert!(entry.job_id.is_some());
    assert_eq!(
        entry.subscription_id.as_deref(),
        Some(subscription.id.as_str())
    );
    assert!(fixture.reply().body["text"]
        .as_str()
        .unwrap()
        .contains("Remaining coverage was saved as a subscription"));
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn auto_select_zero_for_a_covered_movie_does_not_create_a_subscription() {
    let fixture = Fixture::new().await;
    fixture.text(CHAT, USER, "Fixture Movie");
    fixture.cycle().await;
    fixture.choose("select", Some("Fixture Movie")).await;
    fixture.choose("auto", Some("Auto-select")).await;
    fixture.choose("select", None).await;
    assert!(fixture
        .reply()
        .labels()
        .iter()
        .any(|label| label == "Confirm automatic download"));
    fixture
        .choose("confirm", Some("Confirm automatic download"))
        .await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if fixture.writes("/api/v2/torrents/add").await.len() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(fixture.engine.download_history().unwrap().tasks.len(), 1);
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    assert!(fixture.reply().body["text"]
        .as_str()
        .unwrap()
        .contains("Download submitted"));
    assert!(!fixture.reply().body["text"]
        .as_str()
        .unwrap()
        .contains("subscription"));
    fixture.assert_private_inputs_are_not_persisted();
}

#[tokio::test]
async fn manual_resource_selection_does_not_create_a_fallback_subscription() {
    let fixture = Fixture::new().await;
    fixture.text(CHAT, USER, "Fixture Show S02");
    fixture.cycle().await;
    fixture.choose("select", Some("Fixture Show")).await;
    fixture.choose("select", Some("S02E01")).await;
    fixture.choose("select", None).await;
    assert!(fixture
        .reply()
        .labels()
        .iter()
        .any(|label| label == "Confirm download"));
    assert!(!fixture
        .reply()
        .labels()
        .iter()
        .any(|label| label.contains("automatic")));
    fixture.choose("confirm", Some("Confirm download")).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if fixture.writes("/api/v2/torrents/add").await.len() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(fixture.engine.download_history().unwrap().tasks.len(), 1);
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    fixture.assert_private_inputs_are_not_persisted();
}
