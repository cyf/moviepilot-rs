//! Persistent outbound notifications. Credentials never enter the inbox or delivery journal.
mod clawbot;
mod discord_gateway;
mod enterprise;
mod inbound;
pub(crate) use inbound::InboundMessage;
mod slack_socket;
mod transport;
mod wechat_callback;
use crate::providers::NotificationProvider;
use crate::{
    db::{write_document, WriteTxn},
    models::*,
    service::{id, lock, now},
    AppError, Engine, Result,
};
use base64::Engine as _;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use transport::HttpNotifications;
pub(crate) use transport::TokenCache;
pub(crate) use wechat_callback::WechatCallback;

#[derive(Clone, Copy, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InboxScope {
    #[default]
    All,
    System,
    Media,
}

const INBOX_WATERMARKS: [&str; 3] = ["cleared_through", "cleared_system", "cleared_media"];

impl Engine {
    pub fn notifications(&self) -> Result<Vec<Notification>> {
        use chrono::{DateTime, Utc};
        let mut notifications = self.db.list::<Notification>("notifications")?;
        let [all, system, media] =
            INBOX_WATERMARKS.map(|key| self.db.get::<DateTime<Utc>>("notification_inbox", key));
        let (all, system, media) = (all?, system?, media?);
        notifications.retain(|item| {
            let scope = if item
                .artwork
                .as_deref()
                .is_some_and(|image| !image.is_empty())
            {
                media
            } else {
                system
            };
            all.max(scope).is_none_or(|before| {
                DateTime::parse_from_rfc3339(&item.created_at).is_ok_and(|date| date > before)
            })
        });
        Ok(notifications)
    }

    pub fn clear_notification_inbox(&self) -> Result<()> {
        self.clear_notification_scope(InboxScope::All)?;
        Ok(())
    }

    pub(crate) fn clear_notification_scope(&self, scope: InboxScope) -> Result<[i64; 3]> {
        use chrono::{DateTime, Utc};
        let before = chrono::Utc::now();
        let selected = match scope {
            InboxScope::All => 0,
            InboxScope::System => 1,
            InboxScope::Media => 2,
        };
        let watermarks = self.db.write(|tx| {
            let mut watermarks = [0; 3];
            for (index, key) in INBOX_WATERMARKS.into_iter().enumerate() {
                let mut value = tx.get::<DateTime<Utc>>("notification_inbox", key)?;
                if index == selected && value.is_none_or(|date| date < before) {
                    tx.put("notification_inbox", key, &before)?;
                    value = Some(before);
                }
                watermarks[index] = value.map_or(0, |date| date.timestamp_millis());
            }
            Ok(watermarks)
        })?;
        self.emit("notifications", "Notification inbox cleared");
        Ok(watermarks)
    }
}

/// Implemented by the desktop host; the engine has no Tauri dependency.
pub trait DesktopNotifier: Send + Sync {
    fn show(&self, title: &str, body: &str) -> Result<()>;
}
fn invalid() -> AppError {
    AppError::new(
        "notification_configuration",
        "Check the channel name, API address, target, levels and timeout (3–60 seconds).",
    )
}
fn key(channel: &NotificationChannel) -> String {
    format!(
        "notification_credential:{}:{}",
        channel.config.id, channel.revision
    )
}
fn validate(config: &NotificationChannelConfig) -> Result<()> {
    use NotificationChannelKind::*;
    if config.name.trim().is_empty()
        || config.name.len() > 160
        || config.name.chars().any(char::is_control)
        || !(3..=60).contains(&config.timeout_seconds)
        || config.levels.is_empty()
        || config.levels.len() > 4
        || config
            .levels
            .iter()
            .any(|level| !["info", "success", "warning", "error"].contains(&level.as_str()))
        || config.target.len() > 160
        || config.target.chars().any(char::is_control)
        || config.endpoint.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    if matches!(
        config.kind,
        Telegram | Slack | Discord | Qq | Wechat | WechatClawBot | Feishu | VoceChat
    ) {
        crate::providers::endpoint(&config.endpoint, "").map_err(|_| invalid())?;
        if config.endpoint.len() > 2048
            || !matches!(config.kind, Wechat) && config.target.is_empty()
        {
            return Err(invalid());
        }
        if config.kind == Discord && !config.target.bytes().all(|c| c.is_ascii_digit()) {
            return Err(invalid());
        }
        if config.kind == Qq {
            let target = config
                .target
                .strip_prefix("group:")
                .unwrap_or(&config.target);
            if target.is_empty()
                || target.len() > 160
                || !target
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
            {
                return Err(invalid());
            }
        }
    } else if config.kind == WebPush {
        if !config.endpoint.is_empty() || config.target.trim().is_empty() {
            return Err(invalid());
        }
    } else if !config.endpoint.is_empty()
        || config.kind != SynologyChat && !config.target.is_empty()
    {
        return Err(invalid());
    }
    if config.kind == SynologyChat
        && !config.target.is_empty()
        && positive_id(&config.target).is_none()
    {
        return Err(invalid());
    }
    if config.kind == VoceChat {
        voce_target(&config.target)?;
    }
    if config.kind != Feishu && config.feishu_recipient_type != FeishuRecipientType::ChatId {
        return Err(invalid());
    }
    Ok(())
}
fn positive_id(value: &str) -> Option<i64> {
    value
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0 && value.bytes().all(|b| b.is_ascii_digit()))
}
fn voce_target(value: &str) -> Result<(&str, i64)> {
    let (action, id) = if let Some(id) = value.strip_prefix("UID#") {
        ("send_to_user", id)
    } else {
        ("send_to_group", value.strip_prefix("GID#").unwrap_or(value))
    };
    Ok((action, positive_id(id).ok_or_else(invalid)?))
}
impl NotificationCredential {
    fn is_empty(&self) -> bool {
        [
            &self.token,
            &self.webhook_url,
            &self.signing_secret,
            &self.app_id,
            &self.app_secret,
        ]
        .iter()
        .all(|value| value.is_empty())
            && self.wechat_callback.is_none()
            && self.slack_app_token.is_none()
            && !self.discord_receive.unwrap_or(false)
            && !self.clawbot_receive.unwrap_or(false)
    }
}
fn validate_credential(
    kind: NotificationChannelKind,
    secret: &NotificationCredential,
) -> Result<()> {
    use NotificationChannelKind::*;
    if [&secret.token, &secret.signing_secret, &secret.app_secret]
        .iter()
        .any(|value| value.len() > 4096 || value.chars().any(char::is_control))
        || secret.app_id.len() > 160
        || secret.app_id.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    if kind == WebPush {
        if secret.webhook_url.len() > 16384 || secret.webhook_url.chars().any(char::is_control) {
            return Err(invalid());
        }
    } else if matches!(kind, Webhook | DingTalk | SynologyChat) {
        let url = url::Url::parse(&secret.webhook_url).map_err(|_| invalid())?;
        if secret.webhook_url.len() > 8192
            || secret.webhook_url.chars().any(char::is_control)
            || !["http", "https"].contains(&url.scheme())
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || kind == DingTalk
                && secret.signing_secret.is_empty()
                && url
                    .query_pairs()
                    .any(|(key, _)| key == "timestamp" || key == "sign")
        {
            return Err(invalid());
        }
    } else if !secret.webhook_url.is_empty() {
        return Err(invalid());
    }
    let valid = match kind {
        Desktop => secret.is_empty(),
        Webhook | DingTalk => {
            secret.token.is_empty() && secret.app_id.is_empty() && secret.app_secret.is_empty()
        }
        WebPush => {
            !secret.token.trim().is_empty()
                && !secret.webhook_url.trim().is_empty()
                && secret.app_secret.is_empty()
                && secret.signing_secret.is_empty()
        }
        Feishu => {
            !secret.app_id.trim().is_empty()
                && !secret.app_secret.trim().is_empty()
                && secret.token.is_empty()
        }
        Telegram | Slack | Discord | VoceChat | SynologyChat => {
            !secret.token.trim().is_empty()
                && secret.app_id.is_empty()
                && secret.app_secret.is_empty()
        }
        Qq => {
            !secret.app_id.trim().is_empty()
                && !secret.app_secret.trim().is_empty()
                && secret.token.is_empty()
        }
        Wechat => {
            !secret.token.trim().is_empty()
                && !secret.app_id.trim().is_empty()
                && !secret.app_secret.trim().is_empty()
        }
        WechatClawBot => !secret.token.trim().is_empty() && secret.app_secret.is_empty(),
    };
    if !valid
        || kind != DingTalk && !secret.signing_secret.is_empty()
        || secret
            .wechat_callback
            .as_ref()
            .is_some_and(|callback| kind != Wechat || !wechat_callback::valid(callback))
        || secret.slack_app_token.as_ref().is_some_and(|token| {
            kind != Slack
                || !token.starts_with("xapp-")
                || token.len() > 512
                || !token
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
        || (secret.discord_receive == Some(true) && kind != Discord)
        || (secret.clawbot_receive == Some(true) && kind != WechatClawBot)
        || kind == Telegram
            && !secret
                .token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b":_-".contains(&b))
    {
        return Err(invalid());
    }
    if kind == WebPush {
        let raw: serde_json::Value =
            serde_json::from_str(&secret.webhook_url).map_err(|_| invalid())?;
        let endpoint = raw
            .get("endpoint")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| url::Url::parse(value).ok())
            .is_some_and(|value| value.scheme().eq_ignore_ascii_case("https"));
        let _: web_push_native::WebPushBuilder =
            serde_json::from_str(&secret.webhook_url).map_err(|_| invalid())?;
        if !endpoint
            || web_push_native::jwt_simple::algorithms::ES256KeyPair::from_bytes(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .decode(&secret.token)
                    .map_err(|_| invalid())?,
            )
            .is_err()
        {
            return Err(invalid());
        }
    }
    Ok(())
}
pub(crate) fn enqueue_notification(
    tx: &mut WriteTxn,
    notification: &Notification,
    only_channel: Option<&str>,
) -> Result<()> {
    enqueue_notification_for(tx, notification, |channel| {
        only_channel.map_or(
            channel.config.enabled && channel.config.levels.contains(&notification.level),
            |id| channel.config.id == id,
        )
    })
    .map(|_| ())
}

fn enqueue_notification_for(
    tx: &mut WriteTxn,
    notification: &Notification,
    matches: impl Fn(&NotificationChannel) -> bool,
) -> Result<usize> {
    let language = tx
        .get::<Settings>("settings", "main")?
        .map(|settings| settings.language)
        .unwrap_or_else(|| "en".into());
    let language = if matches!(language.as_str(), "zh" | "zh-Hans") {
        "zh-Hans"
    } else {
        "en"
    };
    let channels = tx.list::<NotificationChannel>("notification_channels")?;
    write_document(tx, "notifications", &notification.id, notification)?;
    let mut queued = 0;
    for channel in channels {
        if matches(&channel) {
            let delivery = NotificationDelivery {
                id: id(),
                notification_id: notification.id.clone(),
                channel_id: channel.config.id.clone(),
                channel_name: channel.config.name.clone(),
                channel_revision: channel.revision,
                language: language.into(),
                state: NotificationDeliveryState::Pending,
                attempts: 0,
                error_code: None,
                next_attempt_at: now(),
                created_at: now(),
                updated_at: now(),
            };
            write_document(tx, "notification_deliveries", &delivery.id, &delivery)?;
            queued += 1;
        }
    }
    Ok(queued)
}

impl crate::db::Database {
    pub(crate) fn queue_notification(
        &self,
        notification: &Notification,
        only_channel: Option<&str>,
    ) -> Result<()> {
        self.write_once(|tx| enqueue_notification(tx, notification, only_channel))
    }
    // Claim before a send, and never overwrite newer recovery/retry/cancellation state.
    pub(crate) fn transition_notification_delivery(
        &self,
        delivery: &NotificationDelivery,
        expected_state: &str,
        expected_attempts: u32,
    ) -> Result<bool> {
        self.write_once(|tx| {
            let Some(current) =
                tx.get::<NotificationDelivery>("notification_deliveries", &delivery.id)?
            else {
                return Ok(false);
            };
            let state = serde_json::to_value(current.state)?;
            if state.as_str() != Some(expected_state)
                || current.attempts != expected_attempts
                || current.channel_revision != delivery.channel_revision
            {
                return Ok(false);
            }
            write_document(tx, "notification_deliveries", &delivery.id, delivery)?;
            Ok(true)
        })
    }
}

impl Engine {
    pub(crate) fn queue_browser_push(
        &self,
        payload: serde_json::Value,
        message: String,
    ) -> Result<usize> {
        let _gate = lock(&self.notification_config_gate)?;
        let notification = Notification {
            id: id(),
            level: "info".into(),
            message,
            localized_message: Some(LocalizedMessage::BrowserPush { payload }),
            artwork: None,
            created_at: now(),
        };
        let count = self.db.write_once(|tx| {
            enqueue_notification_for(tx, &notification, |channel| {
                channel.config.enabled && channel.config.kind == NotificationChannelKind::WebPush
            })
        })?;
        if count > 0 {
            self.notification_wakeup.notify_one();
            self.emit("notifications", "Browser notification queued");
        }
        Ok(count)
    }
}

pub(crate) fn catalog_artwork(value: Option<&str>) -> Option<String> {
    let url = url::Url::parse(value?).ok()?;
    let file = url.path().strip_prefix("/t/p/")?;
    if url.scheme() != "https"
        || url.host_str() != Some("image.tmdb.org")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !file
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte))
        || url.as_str().len() > 512
    {
        return None;
    }
    Some(url.into())
}

impl Engine {
    /// Caller holds notification_config_gate, keeping the channel and vault
    /// revision together without a second lock in the receiver configuration.
    pub(crate) fn telegram_notification_channel(
        &self,
        channel_id: &str,
    ) -> Result<(NotificationChannel, NotificationCredential)> {
        let channel = self
            .db
            .get::<NotificationChannel>("notification_channels", channel_id)?
            .ok_or_else(|| {
                AppError::new(
                    "telegram_channel",
                    "Select a saved Telegram notification channel.",
                )
            })?;
        if channel.config.kind != NotificationChannelKind::Telegram || !channel.credential_saved {
            return Err(AppError::new(
                "telegram_channel",
                "Save a Telegram channel and its bot credential first.",
            ));
        }
        validate(&channel.config)?;
        let credential: NotificationCredential =
            serde_json::from_str(&self.vault.get(&key(&channel))?).map_err(|_| {
                AppError::new(
                    "notification_credentials",
                    "Saved notification credentials could not be read.",
                )
            })?;
        validate_credential(channel.config.kind, &credential)?;
        Ok((channel, credential))
    }
    pub fn set_desktop_notifier(&self, notifier: Arc<dyn DesktopNotifier>) -> Result<()> {
        *lock(&self.desktop_notifier)? = Some(notifier);
        Ok(())
    }
    pub fn notification_channels(&self) -> Result<Vec<NotificationChannel>> {
        let mut channels = self
            .db
            .list::<NotificationChannel>("notification_channels")?;
        for channel in &mut channels {
            channel.credential_saved = if channel.config.kind == NotificationChannelKind::Desktop {
                false
            } else {
                match self.vault.get(&key(channel)) {
                    Ok(value) => !value.is_empty(),
                    Err(error) if error.code == "credentials" => false,
                    Err(error) => return Err(error),
                }
            };
        }
        channels
            .sort_by(|a, b| (&a.config.name, &a.config.id).cmp(&(&b.config.name, &b.config.id)));
        Ok(channels)
    }
    pub fn save_notification_channel(
        &self,
        config: NotificationChannelConfig,
        credential: Option<NotificationCredential>,
    ) -> Result<NotificationChannel> {
        let _gate = lock(&self.notification_config_gate)?;
        self.save_notification_channel_locked(config, credential)
    }

    fn save_notification_channel_locked(
        &self,
        mut config: NotificationChannelConfig,
        credential: Option<NotificationCredential>,
    ) -> Result<NotificationChannel> {
        validate(&config)?;
        let old = if config.id.is_empty() {
            if self
                .db
                .list::<NotificationChannel>("notification_channels")?
                .len()
                >= 32
            {
                return Err(AppError::new(
                    "notification_limit",
                    "At most 32 notification channels are supported.",
                ));
            }
            config.id = id();
            None
        } else {
            if uuid::Uuid::parse_str(&config.id).is_err() {
                return Err(invalid());
            }
            Some(
                self.db
                    .get::<NotificationChannel>("notification_channels", &config.id)?
                    .ok_or_else(|| AppError::new("not_found", "Channel was removed."))?,
            )
        };
        let secret = if let Some(secret) = credential {
            Some(secret)
        } else if let Some(old) = &old {
            if old.credential_saved
                && (old.config.kind != config.kind || old.config.endpoint != config.endpoint)
            {
                return Err(AppError::new(
                    "notification_credentials",
                    "Replace or clear credentials when changing a channel's provider or address.",
                ));
            }
            if old.credential_saved {
                Some(
                    serde_json::from_str::<NotificationCredential>(&self.vault.get(&key(old))?)
                        .map_err(|_| {
                            AppError::new(
                                "notification_credentials",
                                "Saved notification credentials could not be read.",
                            )
                        })?,
                )
            } else {
                None
            }
        } else {
            None
        };
        let secret = secret.filter(|value| !value.is_empty());
        if let Some(secret) = &secret {
            validate_credential(config.kind, secret)?;
            if secret.slack_app_token.is_some()
                && !slack_socket::identifier(&config.target, ['C', 'D', 'G'])
            {
                return Err(AppError::new(
                    "notification_configuration",
                    "Enter a Slack conversation ID to receive messages.",
                ));
            }
            if secret.discord_receive == Some(true) && positive_id(&config.target).is_none() {
                return Err(AppError::new(
                    "notification_configuration",
                    "Enter a Discord channel ID to receive messages.",
                ));
            }
        }
        let channel = NotificationChannel {
            config,
            revision: id(),
            credential_saved: secret.is_some(),
        };
        if let Some(secret) = secret {
            self.vault
                .set(&key(&channel), &serde_json::to_string(&secret)?)?;
        }
        if let Err(error) = self
            .db
            .put("notification_channels", &channel.config.id, &channel)
        {
            if channel.credential_saved {
                let _ = self.vault.set(&key(&channel), "");
            }
            return Err(error);
        }
        if let Some(old) = old.as_ref() {
            self.notification_tokens.remove(&old.revision)?;
            clawbot::clear_state(self, old);
        }
        if let Some(old) = old.filter(|channel| channel.credential_saved) {
            if self.vault.set(&key(&old), "").is_err() {
                tracing::warn!("Unused notification credential version could not be removed");
            }
        }
        self.notification_wakeup.notify_one();
        self.emit("notification_channels", "Notification channel saved");
        Ok(channel)
    }
    pub fn delete_notification_channel(&self, channel_id: &str) -> Result<()> {
        let _gate = lock(&self.notification_config_gate)?;
        let channel = self
            .db
            .get::<NotificationChannel>("notification_channels", channel_id)?
            .ok_or_else(|| AppError::new("not_found", "Channel was removed."))?;
        self.db.delete("notification_channels", channel_id)?;
        self.notification_tokens.remove(&channel.revision)?;
        clawbot::clear_state(self, &channel);
        if channel.credential_saved {
            self.vault.set(&key(&channel), "")?;
        }
        self.notification_wakeup.notify_one();
        self.emit("notification_channels", "Notification channel removed");
        Ok(())
    }
    pub fn notification_deliveries(&self, page: u32) -> Result<NotificationDeliveryPage> {
        if page > 100000 {
            return Err(invalid());
        }
        let mut items = self
            .db
            .list::<NotificationDelivery>("notification_deliveries")?;
        items.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        let total = u32::try_from(items.len()).map_err(|_| invalid())?;
        let start = usize::try_from(page)
            .unwrap_or(usize::MAX)
            .saturating_mul(50);
        Ok(NotificationDeliveryPage {
            items: items.into_iter().skip(start).take(50).collect(),
            total,
        })
    }
    pub fn test_notification_channel(&self, channel_id: &str) -> Result<NotificationDelivery> {
        let _gate = lock(&self.notification_config_gate)?;
        let channel = self
            .db
            .get::<NotificationChannel>("notification_channels", channel_id)?
            .ok_or_else(|| AppError::new("not_found", "Channel was removed."))?;
        if !channel.config.enabled {
            return Err(AppError::new(
                "notification_disabled",
                "Enable the saved channel before sending a test.",
            ));
        }
        let chinese = self.settings()?.language == "zh-Hans";
        let notification = Notification {
            artwork: None,
            id: id(),
            level: "info".into(),
            message: if chinese {
                "MoviePilot Desktop 测试通知"
            } else {
                "MoviePilot Desktop test notification"
            }
            .into(),
            localized_message: None,
            created_at: now(),
        };
        self.db
            .queue_notification(&notification, Some(channel_id))?;
        self.notification_wakeup.notify_one();
        self.emit("notifications", "Test notification queued");
        self.db
            .list::<NotificationDelivery>("notification_deliveries")?
            .into_iter()
            .find(|delivery| delivery.notification_id == notification.id)
            .ok_or_else(|| {
                AppError::new("notification_changed", "Channel changed during test setup.")
            })
    }
    pub fn retry_notification_delivery(&self, delivery_id: &str, confirmed: bool) -> Result<()> {
        if !confirmed {
            return Err(AppError::new(
                "notification_confirmation",
                "Confirm that another send may duplicate an earlier notification.",
            ));
        }
        let _gate = lock(&self.notification_config_gate)?;
        let mut delivery = self
            .db
            .get::<NotificationDelivery>("notification_deliveries", delivery_id)?
            .ok_or_else(|| AppError::new("not_found", "Delivery was removed."))?;
        if !matches!(
            delivery.state,
            NotificationDeliveryState::Failed
                | NotificationDeliveryState::Uncertain
                | NotificationDeliveryState::Cancelled
        ) {
            return Err(AppError::new(
                "notification_state",
                "Only failed, uncertain or cancelled deliveries may be retried.",
            ));
        }
        let channel = self
            .db
            .get::<NotificationChannel>("notification_channels", &delivery.channel_id)?
            .filter(|channel| channel.config.enabled)
            .ok_or_else(|| {
                AppError::new(
                    "notification_disabled",
                    "Enable the saved channel before retrying.",
                )
            })?;
        delivery.channel_revision = channel.revision;
        delivery.channel_name = channel.config.name;
        delivery.state = NotificationDeliveryState::Pending;
        delivery.error_code = None;
        delivery.next_attempt_at = now();
        delivery.updated_at = now();
        self.db
            .put("notification_deliveries", delivery_id, &delivery)?;
        self.notification_wakeup.notify_one();
        self.emit("notification_delivery", "Notification retry queued");
        Ok(())
    }
    pub fn cancel_notification_delivery(&self, delivery_id: &str) -> Result<()> {
        let _gate = lock(&self.notification_config_gate)?;
        let mut delivery = self
            .db
            .get::<NotificationDelivery>("notification_deliveries", delivery_id)?
            .ok_or_else(|| AppError::new("not_found", "Delivery was removed."))?;
        match delivery.state {
            NotificationDeliveryState::Pending => {
                delivery.state = NotificationDeliveryState::Cancelled;
                delivery.updated_at = now();
                self.db
                    .put("notification_deliveries", delivery_id, &delivery)?;
            }
            NotificationDeliveryState::Sending => {
                if let Some(flag) = lock(&self.cancellations)?.get(delivery_id) {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            _ => {
                return Err(AppError::new(
                    "notification_state",
                    "This delivery is no longer active.",
                ))
            }
        }
        self.emit("notification_delivery", "Notification delivery cancelled");
        Ok(())
    }
    pub async fn process_notification_queue(self: &Arc<Self>) -> Result<u32> {
        let Ok(_permit) = self.notification_gate.try_acquire() else {
            return Ok(0);
        };
        let due = now();
        let mut pending: Vec<_> = self
            .db
            .list::<NotificationDelivery>("notification_deliveries")?
            .into_iter()
            .filter(|delivery| {
                delivery.state == NotificationDeliveryState::Pending
                    && delivery.next_attempt_at <= due
            })
            .collect();
        pending.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        let ids: Vec<_> = pending
            .into_iter()
            .take(32)
            .map(|delivery| delivery.id)
            .collect();
        let mut tasks = tokio::task::JoinSet::new();
        let mut count = 0;
        let mut failure = None;
        for delivery_id in ids {
            let engine = self.clone();
            tasks.spawn(async move { engine.deliver_notification(&delivery_id).await });
            if tasks.len() >= 4 {
                if let Err(error) = tasks
                    .join_next()
                    .await
                    .ok_or_else(invalid)?
                    .unwrap_or_else(|_| Err(AppError::new("internal", "Notification task failed.")))
                {
                    failure = Some(error);
                    break;
                }
                count += 1;
            }
        }
        while let Some(task) = tasks.join_next().await {
            if let Err(error) =
                task.unwrap_or_else(|_| Err(AppError::new("internal", "Notification task failed.")))
            {
                failure.get_or_insert(error);
            }
            count += 1;
        }
        failure.map_or(Ok(count), Err)
    }
    async fn deliver_notification(&self, delivery_id: &str) -> Result<()> {
        let prepared = (|| -> Result<_> {
            let _gate = lock(&self.notification_config_gate)?;
            let mut delivery = self
                .db
                .get::<NotificationDelivery>("notification_deliveries", delivery_id)?
                .ok_or_else(invalid)?;
            if delivery.state != NotificationDeliveryState::Pending {
                return Ok(None);
            }
            let channel = self
                .db
                .get::<NotificationChannel>("notification_channels", &delivery.channel_id)?;
            let Some(channel) = channel.filter(|channel| {
                channel.config.enabled && channel.revision == delivery.channel_revision
            }) else {
                delivery.state = NotificationDeliveryState::Cancelled;
                delivery.error_code = Some("notification_changed".into());
                delivery.updated_at = now();
                self.db.transition_notification_delivery(
                    &delivery,
                    "pending",
                    delivery.attempts,
                )?;
                self.emit("notification_delivery", "Notification target changed");
                return Ok(None);
            };
            let notification = self
                .db
                .get::<Notification>("notifications", &delivery.notification_id)?
                .ok_or_else(invalid)?;
            let language = delivery.language.clone();
            let flag = Arc::new(AtomicBool::new(false));
            delivery.state = NotificationDeliveryState::Sending;
            delivery.attempts += 1;
            delivery.updated_at = now();
            if !self.db.transition_notification_delivery(
                &delivery,
                "pending",
                delivery.attempts - 1,
            )? {
                return Ok(None);
            }
            lock(&self.cancellations)?.insert(delivery.id.clone(), flag.clone());
            let token = if matches!(
                channel.config.kind,
                NotificationChannelKind::Feishu
                    | NotificationChannelKind::Qq
                    | NotificationChannelKind::Wechat
            ) {
                Some(self.notification_tokens.slot(&channel.revision)?)
            } else {
                None
            };
            Ok(Some((
                delivery,
                channel,
                notification,
                flag,
                language,
                token,
            )))
        })()?;
        let Some((mut delivery, channel, notification, flag, language, token)) = prepared else {
            return Ok(());
        };
        let send = async {
            if channel.config.kind == NotificationChannelKind::Desktop {
                let notifier = lock(&self.desktop_notifier)?.clone().ok_or_else(|| {
                    AppError::new(
                        "notification_desktop",
                        "Desktop notifications are unavailable in this host.",
                    )
                })?;
                let body = transport::message(&notification, &language);
                tokio::task::spawn_blocking(move || notifier.show("MoviePilot Desktop", &body))
                    .await
                    .map_err(|_| {
                        AppError::new("notification_desktop", "Desktop notification failed.")
                    })?
            } else {
                let credential = self.vault.get(&key(&channel))?;
                let credential: NotificationCredential = serde_json::from_str(&credential)
                    .map_err(|_| {
                        AppError::new(
                            "notification_credentials",
                            "Saved notification credentials could not be read.",
                        )
                    })?;
                validate_credential(channel.config.kind, &credential)?;
                let mut client = HttpNotifications::new(channel.config.clone(), credential, token)?;
                if channel.config.kind == NotificationChannelKind::WechatClawBot {
                    client.clawbot_context = self
                        .vault
                        .get(&clawbot::context_key(&channel))
                        .ok()
                        .filter(|value| !value.is_empty());
                }
                client.send(&notification, &language).await
            }
        };
        let result = tokio::select! { result=send=>result, _=async {while !flag.load(Ordering::Relaxed){tokio::time::sleep(Duration::from_millis(25)).await;}}=>Err(AppError::new("notification_uncertain","Delivery cancelled during a send; the recipient may have received it.")) };
        lock(&self.cancellations)?.remove(delivery_id);
        delivery.updated_at = now();
        delivery.error_code = result.as_ref().err().map(|error| error.code.clone());
        match result {
            Ok(()) => delivery.state = NotificationDeliveryState::Sent,
            Err(error) if error.retryable && delivery.attempts < 3 => {
                delivery.state = NotificationDeliveryState::Pending;
                delivery.next_attempt_at = (chrono::Utc::now()
                    + chrono::Duration::seconds(30 * i64::from(delivery.attempts)))
                .to_rfc3339();
            }
            Err(error)
                if [
                    "notification_uncertain",
                    "timeout",
                    "network",
                    "notification_response",
                ]
                .contains(&error.code.as_str()) =>
            {
                delivery.state = NotificationDeliveryState::Uncertain
            }
            Err(_) => delivery.state = NotificationDeliveryState::Failed,
        }
        self.db
            .transition_notification_delivery(&delivery, "sending", delivery.attempts)?;
        self.emit("notification_delivery", "Notification delivery updated");
        Ok(())
    }
    pub async fn run_notification_worker(self: Arc<Self>) {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {_=interval.tick()=>{},_=self.notification_wakeup.notified()=>{}}
            if let Err(error) = self.process_inbound_messages() {
                tracing::warn!(code=%error.code,"Incoming messages could not be processed");
            }
            if let Err(error) = self.process_notification_queue().await {
                tracing::warn!(code=%error.code,"Notification delivery cycle failed");
            }
        }
    }
}
