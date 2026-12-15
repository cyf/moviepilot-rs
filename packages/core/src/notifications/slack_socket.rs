use super::{key, transport::HttpNotifications};
use crate::{
    models::{NotificationChannel, NotificationChannelKind, NotificationCredential},
    providers::endpoint,
    AppError, Engine, Result,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::task::{AbortHandle, JoinSet};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
};

pub(super) fn identifier(value: &str, prefixes: impl IntoIterator<Item = char>) -> bool {
    (2..=32).contains(&value.len())
        && prefixes.into_iter().any(|prefix| value.starts_with(prefix))
        && value
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

fn unavailable() -> AppError {
    AppError::retryable("slack_socket", "Slack Socket Mode could not connect.")
}

impl Engine {
    pub async fn run_notification_sockets(self: Arc<Self>) {
        let mut workers = JoinSet::new();
        let mut sockets = HashMap::<String, (Vec<String>, AbortHandle)>::new();
        let mut interval = tokio::time::interval(Duration::from_secs(15));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            while workers.try_join_next().is_some() {}
            let Ok(channels) = self.db.list::<NotificationChannel>("notification_channels") else {
                continue;
            };
            let mut apps = HashMap::<_, (NotificationCredential, Vec<NotificationChannel>)>::new();
            for channel in channels.into_iter().filter(|channel| {
                channel.config.enabled
                    && channel.credential_saved
                    && match channel.config.kind {
                        NotificationChannelKind::Slack => {
                            identifier(&channel.config.target, ['C', 'D', 'G'])
                        }
                        NotificationChannelKind::Discord => {
                            super::positive_id(&channel.config.target).is_some()
                        }
                        NotificationChannelKind::WechatClawBot => true,
                        _ => false,
                    }
            }) {
                let Ok(stored) = self.vault.get(&key(&channel)) else {
                    continue;
                };
                let Ok(credential) = serde_json::from_str::<NotificationCredential>(&stored) else {
                    continue;
                };
                let token = match channel.config.kind {
                    NotificationChannelKind::Slack => credential.slack_app_token.as_deref(),
                    NotificationChannelKind::Discord
                        if credential.discord_receive == Some(true) =>
                    {
                        Some(credential.token.as_str())
                    }
                    NotificationChannelKind::WechatClawBot
                        if credential.clawbot_receive == Some(true) =>
                    {
                        Some(credential.token.as_str())
                    }
                    _ => None,
                };
                let Some(token) = token else {
                    continue;
                };
                let socket = format!(
                    "{:?}:{}:{}",
                    channel.config.kind,
                    channel.config.endpoint,
                    hex::encode(Sha256::digest(token))
                );
                apps.entry(socket)
                    .or_insert_with(|| (credential, Vec::new()))
                    .1
                    .push(channel);
            }
            sockets.retain(|id, (revisions, task)| {
                let active = !task.is_finished()
                    && apps.get(id).is_some_and(|(_, channels)| {
                        channels.len() == revisions.len()
                            && channels
                                .iter()
                                .all(|channel| revisions.contains(&channel.revision))
                    });
                if !active {
                    task.abort();
                }
                active
            });
            for (id, (credential, mut channels)) in apps {
                if sockets.contains_key(&id) {
                    continue;
                }
                channels.sort_by(|left, right| left.config.id.cmp(&right.config.id));
                let revisions = channels
                    .iter()
                    .map(|channel| channel.revision.clone())
                    .collect();
                let engine = self.clone();
                let task = workers.spawn(async move {
                    let result = match channels[0].config.kind {
                        NotificationChannelKind::Discord => {
                            engine.receive_discord_messages(channels, credential).await
                        }
                        NotificationChannelKind::WechatClawBot => {
                            engine.receive_clawbot_messages(channels, credential).await
                        }
                        _ => engine.receive_slack_messages(channels, credential).await,
                    };
                    if let Err(error) = result {
                        tracing::warn!(code = %error.code, "Notification connection stopped");
                    }
                });
                sockets.insert(id, (revisions, task));
            }
        }
    }

    async fn receive_slack_messages(
        &self,
        channels: Vec<NotificationChannel>,
        mut credential: NotificationCredential,
    ) -> Result<()> {
        let app_token = credential.slack_app_token.take().ok_or_else(unavailable)?;
        let config = channels.first().ok_or_else(unavailable)?.config.clone();
        let client = HttpNotifications::new(config.clone(), credential, None)?;
        let response = client
            .request_bytes(
                client
                    .client
                    .post(endpoint(&config.endpoint, "apps.connections.open")?)
                    .bearer_auth(app_token),
                true,
            )
            .await?;
        let response: Value = serde_json::from_slice(&response).map_err(|_| unavailable())?;
        let address = response["url"]
            .as_str()
            .map(reqwest::Url::parse)
            .transpose()
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        if response["ok"].as_bool() != Some(true)
            || address.scheme() != "wss"
            || !address.username().is_empty()
            || address.password().is_some()
            || !address.host_str().is_some_and(|host| {
                host.ends_with(".slack.com") || host.ends_with(".slack-msgs.com")
            })
        {
            return Err(unavailable());
        }
        let config = WebSocketConfig::default()
            .max_message_size(Some(256 * 1024))
            .max_frame_size(Some(256 * 1024));
        let (mut socket, _) = tokio::time::timeout(
            Duration::from_secs(15),
            connect_async_with_config(address.as_str(), Some(config), false),
        )
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
        while let Some(message) = tokio::time::timeout(Duration::from_secs(120), socket.next())
            .await
            .map_err(|_| unavailable())?
        {
            let message = message.map_err(|_| unavailable())?;
            let Message::Text(message) = message else {
                continue;
            };
            let event: Value = serde_json::from_str(&message).map_err(|_| unavailable())?;
            if event["type"] == "disconnect" {
                break;
            }
            let Some(envelope) = event["envelope_id"]
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= 128)
            else {
                continue;
            };
            if event["type"] == "events_api" {
                let payload = &event["payload"];
                let incoming = &payload["event"];
                let direct = incoming["type"] == "message" && incoming["channel_type"] == "im";
                if (direct || incoming["type"] == "app_mention")
                    && incoming["bot_id"].is_null()
                    && incoming["subtype"].is_null()
                {
                    let target = incoming["channel"].as_str().unwrap_or_default();
                    let actor = incoming["user"].as_str().unwrap_or_default();
                    let event_id = payload["event_id"].as_str().unwrap_or(envelope);
                    let text = incoming["text"].as_str().unwrap_or_default();
                    let text = text.trim_start();
                    let text = if direct {
                        text
                    } else {
                        text.strip_prefix("<@")
                            .and_then(|value| value.split_once('>'))
                            .map_or(text, |(_, text)| text.trim_start())
                    };
                    if let Some(channel) = channels
                        .iter()
                        .find(|channel| channel.config.target == target)
                    {
                        if let Err(error) =
                            self.admit_notification_message(crate::notifications::InboundMessage {
                                source: &channel.config.id,
                                kind: NotificationChannelKind::Slack,
                                actor,
                                group: Some(target),
                                provider_token: Some(&channel.revision),
                                event: event_id,
                                text,
                            })
                        {
                            if error.code == "message_busy" {
                                return Err(error);
                            }
                        }
                    }
                }
            }
            tokio::time::timeout(
                Duration::from_secs(3),
                socket.send(Message::Text(
                    json!({"envelope_id": envelope}).to_string().into(),
                )),
            )
            .await
            .map_err(|_| unavailable())?
            .map_err(|_| unavailable())?;
        }
        Ok(())
    }
}
