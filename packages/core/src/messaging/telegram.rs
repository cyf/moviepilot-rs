//! Bounded Telegram Bot API transport. Authorization and durable sessions belong
//! to the messaging service; this module never retries a message write.
use crate::{metadata::bounded_bytes, providers::endpoint, AppError, Result};
use reqwest::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

const MAX_RESPONSE: usize = 1024 * 1024;
const MAX_POLL_SECONDS: u32 = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelegramChatKind {
    Private,
    Group,
    Supergroup,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramChat {
    pub id: String,
    pub kind: TelegramChatKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TelegramEvent {
    Text {
        chat: TelegramChat,
        actor_id: String,
        message_id: String,
        text: String,
    },
    Callback {
        chat: TelegramChat,
        actor_id: String,
        message_id: String,
        callback_id: String,
        data: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramUpdate {
    pub update_id: i64,
    /// Unsupported or malformed events still retain a valid update cursor so
    /// they cannot stall polling forever.
    pub event: Option<TelegramEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramBatch {
    pub updates: Vec<TelegramUpdate>,
    pub next_offset: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramButton {
    pub text: String,
    #[serde(rename = "callback_data")]
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramMessage {
    pub chat_id: String,
    pub message_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramBot {
    pub id: String,
    pub username: String,
}

// Do not derive Debug: the method prefix contains a credential in its URL path.
pub struct TelegramTransport {
    client: Client,
    prefix: String,
    timeout_seconds: u32,
}

fn invalid() -> AppError {
    AppError::retryable(
        "telegram_response",
        "Telegram returned an invalid or oversized response. Check the bot connection.",
    )
}

fn uncertain() -> AppError {
    AppError::new(
        "telegram_uncertain",
        "The Telegram response was lost or invalid. Check the chat before sending again.",
    )
}

fn invalid_response(write: bool) -> AppError {
    if write {
        uncertain()
    } else {
        invalid()
    }
}

fn input_error() -> AppError {
    AppError::new(
        "telegram_request",
        "Check Telegram identifiers, message length and inline buttons before sending.",
    )
}

fn text_valid(value: &str, limit: usize, allow_empty: bool) -> bool {
    (allow_empty || !value.is_empty())
        && !value.contains('\0')
        && value.encode_utf16().count() <= limit
}

fn numeric_id(value: &str, positive: bool) -> Option<String> {
    let number = value.parse::<i64>().ok()?;
    (number != 0 && (!positive || number > 0) && number.to_string() == value)
        .then(|| number.to_string())
}

fn id(value: &Value, positive: bool) -> Option<String> {
    if let Some(number) = value.as_i64() {
        (number != 0 && (!positive || number > 0)).then(|| number.to_string())
    } else {
        numeric_id(value.as_str()?, positive)
    }
}

fn bounded_opaque(value: &Value, limit: usize) -> Option<String> {
    let value = value.as_str()?;
    (!value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn shallow(value: &Value, depth: usize) -> bool {
    depth <= 32
        && match value {
            Value::Array(values) => values.iter().all(|value| shallow(value, depth + 1)),
            Value::Object(values) => values.values().all(|value| shallow(value, depth + 1)),
            _ => true,
        }
}

fn chat(value: &Value) -> Option<TelegramChat> {
    Some(TelegramChat {
        id: id(&value["id"], false)?,
        kind: match value["type"].as_str()? {
            "private" => TelegramChatKind::Private,
            "group" => TelegramChatKind::Group,
            "supergroup" => TelegramChatKind::Supergroup,
            _ => return None,
        },
    })
}

fn actor(value: &Value) -> Option<String> {
    (!value["is_bot"].as_bool()?)
        .then(|| id(&value["id"], true))
        .flatten()
}

fn event(value: &Value) -> Option<TelegramEvent> {
    if value.get("message").is_some() && value.get("callback_query").is_some() {
        return None;
    }
    if let Some(message) = value.get("message") {
        // A sender_chat message is anonymous or sent on behalf of another chat;
        // its visible `from` must not become a human authorization identity.
        if message.get("sender_chat").is_some() || message.get("via_bot").is_some() {
            return None;
        }
        let text = message["text"].as_str()?;
        if !text_valid(text, 4096, false) {
            return None;
        }
        Some(TelegramEvent::Text {
            chat: chat(&message["chat"])?,
            actor_id: actor(&message["from"])?,
            message_id: id(&message["message_id"], true)?,
            text: text.to_owned(),
        })
    } else if let Some(callback) = value.get("callback_query") {
        let message = &callback["message"];
        // Inaccessible messages (date 0) and inline-only callbacks lack a
        // trustworthy editable message context and cannot address a session.
        if message["date"].as_i64().is_none_or(|date| date <= 0) {
            return None;
        }
        Some(TelegramEvent::Callback {
            chat: chat(&message["chat"])?,
            actor_id: actor(&callback["from"])?,
            message_id: id(&message["message_id"], true)?,
            callback_id: bounded_opaque(&callback["id"], 128)?,
            data: bounded_opaque(&callback["data"], 64)?,
        })
    } else {
        None
    }
}

pub(super) fn parse_update(value: &Value) -> Result<TelegramUpdate> {
    let update_id = value["update_id"]
        .as_i64()
        .filter(|id| *id >= 0 && *id < i64::MAX)
        .ok_or_else(input_error)?;
    Ok(TelegramUpdate {
        update_id,
        event: event(value),
    })
}

impl TelegramTransport {
    pub(super) async fn webhook_enabled(&self) -> Result<bool> {
        let result = self
            .request(
                self.client.get(format!("{}getWebhookInfo", self.prefix)),
                false,
            )
            .await?;
        result["url"]
            .as_str()
            .map(|url| !url.is_empty())
            .ok_or_else(invalid)
    }

    pub fn new(base: &str, token: &str, timeout_seconds: u32) -> Result<Self> {
        if token.is_empty()
            || token.len() > 256
            || !token
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_:-".contains(&byte))
        {
            return Err(AppError::new(
                "telegram_credentials",
                "Configure a valid Telegram bot token in the credential store.",
            ));
        }
        if !(1..=60).contains(&timeout_seconds) {
            return Err(input_error());
        }
        let prefix = endpoint(base, &format!("bot{token}/"))?;
        let client = Client::builder()
            .timeout(Duration::from_secs(timeout_seconds.into()))
            .connect_timeout(Duration::from_secs(3))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("MoviePilot-Desktop/0.1")
            .build()
            .map_err(|_| {
                AppError::new("connection", "Cannot initialize the Telegram connection.")
            })?;
        Ok(Self {
            client,
            prefix,
            timeout_seconds,
        })
    }

    async fn request(&self, request: RequestBuilder, write: bool) -> Result<Value> {
        let response = request.send().await.map_err(|error| {
            if error.is_connect() {
                AppError::retryable("connection", "Cannot connect to Telegram.")
            } else if write {
                AppError::new(
                    "telegram_uncertain",
                    "The Telegram response was lost or timed out. Check the chat before sending again.",
                )
            } else {
                AppError::retryable("telegram_timeout", "Telegram polling timed out. Try again.")
            }
        })?;
        let status = response.status();
        let status_error = |code: u64| {
            match code {
            401 | 403 => AppError::new(
                "authentication",
                "Telegram rejected the bot token or chat permissions. Check the channel configuration.",
            ),
            409 => AppError::new(
                "telegram_conflict",
                "Another poller or a webhook is using this bot. Stop the other consumer or explicitly remove its webhook before enabling polling.",
            ),
            429 => AppError::retryable(
                "telegram_rate_limit",
                "Telegram rate limited the request. Wait before trying again.",
            ),
            _ if write && (code >= 500 || (300..400).contains(&code)) => AppError::new(
                "telegram_uncertain",
                "Telegram failed or redirected the request. Check the chat before sending again.",
            ),
            _ if code >= 500 => AppError::retryable(
                "telegram_unavailable",
                "Telegram is unavailable. Try polling again later.",
            ),
            _ => AppError::new(
                "telegram_api",
                "Telegram rejected the request. Check the chat and bot permissions.",
            ),
        }
        };
        if !status.is_success() {
            return Err(status_error(status.as_u16().into()));
        }
        let bytes = bounded_bytes(response, MAX_RESPONSE)
            .await
            .map_err(|_| invalid_response(write))?;
        let body: Value = serde_json::from_slice(&bytes).map_err(|_| invalid_response(write))?;
        if !shallow(&body, 0) {
            return Err(invalid_response(write));
        }
        match body["ok"].as_bool() {
            Some(true) => body
                .get("result")
                .cloned()
                .ok_or_else(|| invalid_response(write)),
            Some(false) => Err(status_error(body["error_code"].as_u64().unwrap_or(400))),
            None => Err(invalid_response(write)),
        }
    }

    /// Read-only credential check; no test message is sent to a chat.
    pub async fn get_me(&self) -> Result<TelegramBot> {
        let body = self
            .request(self.client.get(format!("{}getMe", self.prefix)), false)
            .await?;
        let username = body["username"]
            .as_str()
            .filter(|username| {
                !username.is_empty()
                    && username.len() <= 64
                    && username
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            })
            .ok_or_else(invalid)?;
        if body["is_bot"] != true {
            return Err(invalid());
        }
        Ok(TelegramBot {
            id: id(&body["id"], true).ok_or_else(invalid)?,
            username: username.to_owned(),
        })
    }

    /// The caller persists the returned cursor only after handling each update.
    /// Ignored events retain their ID, so unsupported payloads can be muted.
    pub async fn get_updates(
        &self,
        offset: Option<i64>,
        wait_seconds: u32,
    ) -> Result<TelegramBatch> {
        if offset.is_some_and(|offset| offset < 0) || wait_seconds > MAX_POLL_SECONDS {
            return Err(input_error());
        }
        let mut request = self
            .client
            .get(format!("{}getUpdates", self.prefix))
            .query(&[
                ("timeout", wait_seconds.to_string()),
                ("limit", "100".into()),
                ("allowed_updates", r#"["message","callback_query"]"#.into()),
            ])
            .timeout(Duration::from_secs(
                u64::from(wait_seconds) + u64::from(self.timeout_seconds),
            ));
        if let Some(offset) = offset {
            request = request.query(&[("offset", offset)]);
        }
        let body = self.request(request, false).await?;
        let rows = body
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(invalid)?;
        let mut updates = Vec::with_capacity(rows.len());
        let mut next_offset = offset;
        for row in rows {
            let update = parse_update(row).map_err(|_| invalid())?;
            let update_id = update.update_id;
            if next_offset.is_some_and(|next| update_id < next) {
                return Err(invalid());
            }
            next_offset = Some(update_id + 1);
            updates.push(update);
        }
        Ok(TelegramBatch {
            updates,
            next_offset,
        })
    }

    fn message_body(chat_id: &str, text: &str, keyboard: &[Vec<TelegramButton>]) -> Result<Value> {
        if numeric_id(chat_id, false).is_none()
            || !text_valid(text, 4096, false)
            || keyboard.len() > 16
            || keyboard.iter().map(Vec::len).sum::<usize>() > 64
            || keyboard.iter().any(|row| {
                row.is_empty()
                    || row.len() > 8
                    || row.iter().any(|button| {
                        !text_valid(&button.text, 128, false)
                            || button.data.is_empty()
                            || button.data.len() > 64
                            || button.data.chars().any(char::is_control)
                    })
            })
        {
            return Err(input_error());
        }
        Ok(json!({
            "chat_id":chat_id,"text":text,
            "reply_markup":{"inline_keyboard":keyboard},
            "link_preview_options":{"is_disabled":true}
        }))
    }

    fn message_result(body: &Value, expected_chat: &str) -> Result<TelegramMessage> {
        let message = TelegramMessage {
            chat_id: id(&body["chat"]["id"], false).ok_or_else(uncertain)?,
            message_id: id(&body["message_id"], true).ok_or_else(uncertain)?,
        };
        if message.chat_id != expected_chat {
            return Err(uncertain());
        }
        Ok(message)
    }

    pub async fn send_message(
        &self,
        chat_id: &str,
        text: &str,
        keyboard: &[Vec<TelegramButton>],
    ) -> Result<TelegramMessage> {
        let body = Self::message_body(chat_id, text, keyboard)?;
        let response = self
            .request(
                self.client
                    .post(format!("{}sendMessage", self.prefix))
                    .json(&body),
                true,
            )
            .await?;
        Self::message_result(&response, chat_id)
    }

    /// Rejection is returned to the engine; it decides whether sending a new
    /// message is appropriate. This method never falls back or replays writes.
    pub async fn edit_message(
        &self,
        chat_id: &str,
        message_id: &str,
        text: &str,
        keyboard: &[Vec<TelegramButton>],
    ) -> Result<TelegramMessage> {
        if numeric_id(message_id, true).is_none() {
            return Err(input_error());
        }
        let mut body = Self::message_body(chat_id, text, keyboard)?;
        body["message_id"] = json!(message_id.parse::<i64>().map_err(|_| input_error())?);
        let response = self
            .request(
                self.client
                    .post(format!("{}editMessageText", self.prefix))
                    .json(&body),
                true,
            )
            .await?;
        let message = Self::message_result(&response, chat_id)?;
        if message.message_id != message_id {
            return Err(uncertain());
        }
        Ok(message)
    }

    pub async fn answer_callback(&self, callback_id: &str, text: Option<&str>) -> Result<()> {
        if bounded_opaque(&json!(callback_id), 128).is_none()
            || text.is_some_and(|text| !text_valid(text, 200, true))
        {
            return Err(input_error());
        }
        let mut body = json!({"callback_query_id":callback_id,"show_alert":false});
        if let Some(text) = text {
            body["text"] = json!(text);
        }
        let result = self
            .request(
                self.client
                    .post(format!("{}answerCallbackQuery", self.prefix))
                    .json(&body),
                true,
            )
            .await?;
        if result != true {
            return Err(uncertain());
        }
        Ok(())
    }
}
