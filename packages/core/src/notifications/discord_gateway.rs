use crate::{
    models::{NotificationChannel, NotificationChannelKind, NotificationCredential},
    AppError, Engine, Result,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::time::Duration;
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
};

fn disconnected() -> AppError {
    AppError::retryable("discord_gateway", "The Discord Gateway connection stopped.")
}

impl Engine {
    pub(super) async fn receive_discord_messages(
        &self,
        channels: Vec<NotificationChannel>,
        credential: NotificationCredential,
    ) -> Result<()> {
        let config = WebSocketConfig::default()
            .max_message_size(Some(256 * 1024))
            .max_frame_size(Some(256 * 1024));
        let (mut socket, _) = tokio::time::timeout(
            Duration::from_secs(15),
            connect_async_with_config(
                "wss://gateway.discord.gg/?v=10&encoding=json",
                Some(config),
                false,
            ),
        )
        .await
        .map_err(|_| disconnected())?
        .map_err(|_| disconnected())?;
        let hello = tokio::time::timeout(Duration::from_secs(10), socket.next())
            .await
            .map_err(|_| disconnected())?
            .and_then(|message| message.ok())
            .and_then(|message| match message {
                Message::Text(message) => serde_json::from_str::<Value>(&message).ok(),
                _ => None,
            })
            .ok_or_else(disconnected)?;
        let interval = hello["d"]["heartbeat_interval"]
            .as_u64()
            .filter(|ms| (1000..=120000).contains(ms))
            .ok_or_else(disconnected)?;
        if hello["op"] != 10 {
            return Err(disconnected());
        }
        let send = |value: Value| Message::Text(value.to_string().into());
        tokio::time::timeout(Duration::from_secs(5), socket.send(send(json!({"op": 2, "d": {
            "token": credential.token, "intents": (1 << 0) | (1 << 9) | (1 << 12) | (1 << 15),
            "properties": {"os": std::env::consts::OS, "browser": "MoviePilot", "device": "MoviePilot"}
        }})))).await.map_err(|_| disconnected())?.map_err(|_| disconnected())?;
        let interval = Duration::from_millis(interval);
        let mut heartbeat =
            tokio::time::interval_at(tokio::time::Instant::now() + interval / 2, interval);
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut sequence = None;
        let mut acknowledged = true;
        let mut bot = String::new();
        loop {
            let message = tokio::select! {
                _ = heartbeat.tick() => {
                    if !acknowledged { return Err(disconnected()); }
                    acknowledged = false;
                    tokio::time::timeout(Duration::from_secs(5), socket.send(send(json!({"op": 1, "d": sequence})))).await.map_err(|_| disconnected())?.map_err(|_| disconnected())?;
                    continue;
                }
                message = socket.next() => message.ok_or_else(disconnected)?.map_err(|_| disconnected())?,
            };
            let Message::Text(message) = message else {
                continue;
            };
            let event: Value = serde_json::from_str(&message).map_err(|_| disconnected())?;
            sequence = event["s"].as_u64().or(sequence);
            match event["op"].as_u64() {
                Some(1) => {
                    tokio::time::timeout(
                        Duration::from_secs(5),
                        socket.send(send(json!({"op": 1, "d": sequence}))),
                    )
                    .await
                    .map_err(|_| disconnected())?
                    .map_err(|_| disconnected())?;
                    acknowledged = false;
                }
                Some(7 | 9) => return Err(disconnected()),
                Some(11) => acknowledged = true,
                Some(0) => match event["t"].as_str() {
                    Some("READY") => {
                        bot = event["d"]["user"]["id"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned()
                    }
                    Some("MESSAGE_CREATE") if !bot.is_empty() => {
                        self.admit_discord_message(&channels, &bot, &event["d"])
                    }
                    _ => (),
                },
                _ => (),
            }
        }
    }

    fn admit_discord_message(&self, channels: &[NotificationChannel], bot: &str, event: &Value) {
        if event["author"]["bot"].as_bool() == Some(true) || !event["webhook_id"].is_null() {
            return;
        }
        let Some(target) = event["channel_id"].as_str() else {
            return;
        };
        let Some(channel) = channels
            .iter()
            .find(|channel| channel.config.target == target)
        else {
            return;
        };
        if !event["guild_id"].is_null()
            && !event["mentions"].as_array().is_some_and(|mentions| {
                mentions
                    .iter()
                    .any(|mention| mention["id"].as_str() == Some(bot))
            })
        {
            return;
        }
        let actor = event["author"]["id"].as_str().unwrap_or_default();
        let id = event["id"].as_str().unwrap_or_default();
        let text = event["content"]
            .as_str()
            .unwrap_or_default()
            .replace(&format!("<@{bot}>"), "")
            .replace(&format!("<@!{bot}>"), "");
        if let Err(error) = self.admit_notification_message(crate::notifications::InboundMessage {
            source: &channel.config.id,
            kind: NotificationChannelKind::Discord,
            actor,
            group: Some(target),
            provider_token: Some(&channel.revision),
            event: id,
            text: &text,
        }) {
            if error.code == "message_busy" {
                tracing::warn!(code = %error.code, "Discord message could not be admitted");
            }
        }
    }
}
