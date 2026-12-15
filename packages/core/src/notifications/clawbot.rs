use super::transport::HttpNotifications;
use crate::{
    models::{NotificationChannel, NotificationChannelKind, NotificationCredential},
    providers::endpoint,
    service::lock,
    AppError, Engine, Result,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

pub(super) fn context_key(channel: &NotificationChannel) -> String {
    format!("notification_clawbot_context:{}", channel.revision)
}

pub(super) fn cursor_key(channel: &NotificationChannel) -> String {
    format!("notification_clawbot_cursor:{}", channel.revision)
}

fn login_key(channel: &NotificationChannel) -> String {
    format!("notification_clawbot_login:{}", channel.revision)
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
struct Login {
    ticket: String,
    url: String,
    status: String,
    created_at: i64,
    updated_at: i64,
}

fn login_response() -> AppError {
    AppError::new(
        "clawbot_login",
        "The ClawBot service did not return a usable login response.",
    )
}

fn field<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| {
        value[*key]
            .as_str()
            .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
    })
}

fn login_data(response: &Value) -> Result<&Value> {
    if !response.is_object()
        || response["success"] == false
        || response["ok"] == false
        || ["ret", "errcode", "code"].iter().any(|key| {
            response.get(key).is_some_and(|code| {
                !code.is_null()
                    && code.as_i64() != Some(0)
                    && !matches!(code.as_str(), Some("0" | "ok" | "success"))
            })
        })
    {
        return Err(login_response());
    }
    Ok(response
        .get("data")
        .filter(|data| data.is_object())
        .or_else(|| response["result"].as_object().map(|_| &response["result"]))
        .unwrap_or(response))
}

fn login_endpoint(configured: &str, response: &Value) -> Option<String> {
    let returned = field(response, &["baseurl", "base_url"])?;
    endpoint(returned, "").ok()?;
    let original = url::Url::parse(configured).ok()?;
    let candidate = url::Url::parse(returned).ok()?;
    let wechat = |url: &url::Url| {
        url.scheme() == "https"
            && url.port().is_none()
            && url
                .host_str()
                .is_some_and(|host| host.ends_with(".weixin.qq.com"))
    };
    (candidate.origin() == original.origin() || wechat(&original) && wechat(&candidate))
        .then(|| returned.trim_end_matches('/').into())
}

fn invalid() -> AppError {
    AppError::retryable(
        "clawbot_poll",
        "The ClawBot update service could not be read.",
    )
}

pub(super) fn clear_state(engine: &Engine, channel: &NotificationChannel) {
    if channel.config.kind == NotificationChannelKind::WechatClawBot {
        for key in [
            cursor_key(channel),
            context_key(channel),
            login_key(channel),
        ] {
            if engine.vault.set(&key, "").is_err() {
                tracing::warn!("Unused ClawBot polling state could not be removed");
            }
        }
    }
}

impl Engine {
    pub(crate) async fn manage_clawbot_login(
        &self,
        source: Option<&str>,
        action: &str,
        refresh_remote: bool,
        auto_generate: bool,
        receive: bool,
    ) -> Result<Value> {
        let missing = || AppError::new("clawbot_login", "Choose a saved WeChat ClawBot channel.");
        let mut channels = self.notification_channels()?.into_iter().filter(|channel| {
            channel.config.kind == NotificationChannelKind::WechatClawBot
                && source.is_none_or(|source| {
                    source == channel.config.id || source == channel.config.name
                })
        });
        let channel = channels
            .next()
            .filter(|_| channels.next().is_none())
            .ok_or_else(missing)?;
        let key = login_key(&channel);
        let status = |channel: &NotificationChannel, login: Option<&Login>, account: &str| {
            json!({
                "success": true, "connected": channel.credential_saved,
                "account_id": (!account.is_empty()).then_some(account),
                "qrcode": login.map(|login| &login.ticket),
                "qrcode_url": login.map(|login| &login.url),
                "qrcode_status": login.map(|login| &login.status),
                "qrcode_updated_at": login.map(|login| login.updated_at),
                "known_targets": [], "default_target": channel.config.target,
                "base_url": channel.config.endpoint,
            })
        };
        let check_current = || {
            if self
                .db
                .get::<NotificationChannel>("notification_channels", &channel.config.id)?
                .is_some_and(|current| current.revision == channel.revision)
            {
                Ok(())
            } else {
                Err(AppError::new(
                    "clawbot_login",
                    "Reload the ClawBot channel and try again.",
                ))
            }
        };
        if action == "logout" {
            let _gate = lock(&self.notification_config_gate)?;
            check_current()?;
            self.vault.set(&super::key(&channel), "")?;
            let mut current = channel.clone();
            current.credential_saved = false;
            self.db
                .put("notification_channels", &current.config.id, &current)?;
            clear_state(self, &channel);
            self.notification_wakeup.notify_one();
            return Ok(json!({"success": true, "message": "Signed out of WeChat ClawBot."}));
        }
        let secret = if channel.credential_saved {
            serde_json::from_str::<NotificationCredential>(&self.vault.get(&super::key(&channel))?)?
        } else {
            NotificationCredential::default()
        };
        if action == "test_connection" {
            if secret.token.is_empty() {
                return Err(AppError::new(
                    "clawbot_login",
                    "Sign in to WeChat ClawBot first.",
                ));
            }
            let client = HttpNotifications::new(channel.config.clone(), secret, None)?;
            let response = client
                .request_json(
                    client
                        .client
                        .post(endpoint(&channel.config.endpoint, "ilink/bot/getconfig")?)
                        .header("AuthorizationType", "ilink_bot_token")
                        .header(
                            "X-WECHAT-UIN",
                            STANDARD.encode(&uuid::Uuid::new_v4().as_bytes()[..4]),
                        )
                        .bearer_auth(&client.credential.token)
                        .json(&json!({})),
                    true,
                )
                .await?;
            if !field(&response, &["errmsg", "message"]).is_some_and(|message| {
                message
                    .to_ascii_lowercase()
                    .contains("ilink_user_id required")
            }) {
                login_data(&response)?;
            }
            return Ok(json!({"success": true, "message": "ClawBot connection is available."}));
        }
        if !matches!(action, "status" | "refresh_qrcode") {
            return Err(AppError::new(
                "clawbot_login",
                "Choose a supported ClawBot login action.",
            ));
        }
        if channel.credential_saved {
            return Ok(status(&channel, None, &secret.app_id));
        }
        let read_login = || -> Result<Option<Login>> {
            match self.vault.get(&key) {
                Ok(value) if !value.is_empty() => Ok(Some(serde_json::from_str(&value)?)),
                Ok(_) => Ok(None),
                Err(error) if error.code == "credentials" => Ok(None),
                Err(error) => Err(error),
            }
        };
        let previous = read_login()?;
        let now = chrono::Utc::now().timestamp();
        let expired = previous.as_ref().is_none_or(|login| {
            login.status == "expired" || !(0..240).contains(&(now - login.created_at))
        });
        let generate = action == "refresh_qrcode" || auto_generate && expired;
        if !generate && (!refresh_remote || expired) {
            return Ok(status(&channel, previous.as_ref(), ""));
        }
        let client = HttpNotifications::new(channel.config.clone(), secret, None)?;
        let request = if generate {
            client
                .client
                .get(endpoint(
                    &channel.config.endpoint,
                    "ilink/bot/get_bot_qrcode",
                )?)
                .query(&[("bot_type", "3")])
        } else {
            let ticket = &previous.as_ref().ok_or_else(login_response)?.ticket;
            client
                .client
                .get(endpoint(
                    &channel.config.endpoint,
                    "ilink/bot/get_qrcode_status",
                )?)
                .query(&[("qrcode", ticket)])
        };
        let response = client
            .request_json(
                request
                    .timeout(Duration::from_secs(30))
                    .header("Accept", "application/json"),
                true,
            )
            .await?;
        let data = login_data(&response)?;
        let _gate = lock(&self.notification_config_gate)?;
        check_current()?;
        if read_login()? != previous {
            return Err(AppError::new(
                "clawbot_login",
                "The login code changed. Reload its status.",
            ));
        }
        if !generate {
            if let Some(token) = field(data, &["bot_token", "token", "access_token"]) {
                let account = field(
                    data,
                    &["account_id", "ilink_bot_id", "wxid", "uid", "user_id"],
                )
                .unwrap_or_default();
                let mut config = channel.config.clone();
                if let Some(endpoint) = login_endpoint(&config.endpoint, data)
                    .or_else(|| login_endpoint(&config.endpoint, &response))
                {
                    config.endpoint = endpoint;
                }
                let channel = self.save_notification_channel_locked(
                    config,
                    Some(NotificationCredential {
                        token: token.into(),
                        app_id: account.into(),
                        clawbot_receive: Some(receive),
                        ..Default::default()
                    }),
                )?;
                return Ok(status(&channel, None, account));
            }
        }
        let mut login = if generate {
            let ticket = field(data, &["qrcode", "qr_code", "qrcode_id", "ticket"])
                .filter(|ticket| ticket.len() <= 512)
                .ok_or_else(login_response)?;
            let mut url = url::Url::parse("https://liteapp.weixin.qq.com/q/7GiQu1")
                .map_err(|_| login_response())?;
            url.query_pairs_mut()
                .append_pair("qrcode", ticket)
                .append_pair("bot_type", "3");
            Login {
                ticket: ticket.into(),
                url: url.into(),
                status: "waiting".into(),
                created_at: now,
                updated_at: now,
            }
        } else {
            previous.ok_or_else(login_response)?
        };
        if let Some(url) = field(data, &["qrcode_url", "qrcode_img_content", "qr_url", "url"])
            .filter(|url| url.len() <= 1024)
            .and_then(|url| url::Url::parse(url).ok())
            .filter(|url| {
                url.scheme() == "https"
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
            })
        {
            login.url = url.into();
        }
        login.status = field(data, &["status", "state", "scan_status"])
            .filter(|status| status.len() <= 64)
            .unwrap_or(&login.status)
            .to_owned();
        login.updated_at = now;
        self.vault.set(&key, &serde_json::to_string(&login)?)?;
        Ok(status(&channel, Some(&login), ""))
    }

    pub(super) async fn receive_clawbot_messages(
        &self,
        channels: Vec<NotificationChannel>,
        credential: NotificationCredential,
    ) -> Result<()> {
        let first = channels.first().ok_or_else(invalid)?;
        let client = HttpNotifications::new(first.config.clone(), credential, None)?;
        let endpoint = endpoint(&first.config.endpoint, "ilink/bot/getupdates")?;
        let key = cursor_key(first);
        let mut cursor = self.vault.get(&key).unwrap_or_default();
        loop {
            let uin = STANDARD.encode(&uuid::Uuid::new_v4().as_bytes()[..4]);
            let response = client
                .request_bytes(
                    client
                        .client
                        .post(&endpoint)
                        .timeout(Duration::from_secs(60))
                        .header("AuthorizationType", "ilink_bot_token")
                        .header("X-WECHAT-UIN", uin)
                        .bearer_auth(&client.credential.token)
                        .json(&json!({
                            "get_updates_buf": cursor,
                            "base_info": {"channel_version": "1.0.2"}
                        })),
                    true,
                )
                .await?;
            let response: Value = serde_json::from_slice(&response).map_err(|_| invalid())?;
            if ["ret", "errcode", "code"].iter().any(|key| {
                response.get(key).is_some_and(|code| {
                    !code.is_null()
                        && code.as_i64() != Some(0)
                        && !matches!(code.as_str(), Some("0" | "ok" | "success"))
                })
            }) || response["success"] == false
                || response["ok"] == false
            {
                return Err(invalid());
            }
            let messages = response["msgs"].as_array().ok_or_else(invalid)?;
            for row in messages {
                let message = row.get("message").or_else(|| row.get("msg")).unwrap_or(row);
                self.consume_clawbot_message(&channels, message)?;
            }
            if let Some(next) = ["get_updates_buf", "sync_buf", "syncBuf"]
                .iter()
                .find_map(|field| response.get(field)?.as_str())
                .filter(|next| next.len() <= 16_384 && *next != cursor)
            {
                self.save_clawbot_state(first, &key, next)?;
                cursor = next.into();
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    fn save_clawbot_state(
        &self,
        channel: &NotificationChannel,
        key: &str,
        value: &str,
    ) -> Result<()> {
        let _configuration = lock(&self.notification_config_gate)?;
        if self
            .db
            .get::<NotificationChannel>("notification_channels", &channel.config.id)?
            .is_some_and(|current| current.revision == channel.revision && current.config.enabled)
        {
            self.vault.set(key, value)?;
        }
        Ok(())
    }

    fn consume_clawbot_message(
        &self,
        channels: &[NotificationChannel],
        message: &Value,
    ) -> Result<()> {
        if message["message_type"]
            .as_u64()
            .is_some_and(|kind| kind != 1)
            || ["chat_id", "room_id", "conversation_id"]
                .iter()
                .any(|field| {
                    message
                        .get(field)
                        .is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
                })
        {
            return Ok(());
        }
        let Some(actor) = message["from_user_id"]
            .as_str()
            .filter(|actor| !actor.is_empty())
        else {
            return Ok(());
        };
        let Some(event) = ["message_id", "msg_id", "id", "client_id"]
            .iter()
            .find_map(|key| {
                let id = message.get(key)?;
                id.as_str()
                    .map(str::to_owned)
                    .or_else(|| id.as_u64().map(|id| id.to_string()))
            })
        else {
            return Ok(());
        };
        let text = message["item_list"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| item["type"] == 1)
            .filter_map(|item| item["text_item"]["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            return Ok(());
        }
        for channel in channels.iter().filter(|channel| {
            channel
                .config
                .target
                .strip_prefix("user:")
                .unwrap_or(&channel.config.target)
                == actor
        }) {
            if let Some(context) = message["context_token"].as_str().filter(|token| {
                !token.is_empty() && token.len() <= 4096 && !token.chars().any(char::is_control)
            }) {
                self.save_clawbot_state(channel, &context_key(channel), context)?;
            }
            match self.admit_notification_message(crate::notifications::InboundMessage {
                source: &channel.config.id,
                kind: NotificationChannelKind::WechatClawBot,
                actor,
                group: None,
                provider_token: Some(&channel.revision),
                event: &event,
                text: &text,
            }) {
                Ok(()) => {}
                Err(error)
                    if matches!(error.code.as_str(), "message_forbidden" | "message_input") => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}
