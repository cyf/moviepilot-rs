//! Revisioned, default-off Telegram receiver configuration. Never stores a bot token.
use super::{telegram::TelegramTransport, types::*};
use crate::{
    models::NotificationChannelKind,
    service::{id, lock},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const COLLECTION: &str = "telegram_config";
const DOCUMENT: &str = "main";

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct StoredTelegramConfig {
    pub(crate) config: TelegramConfig,
    pub(crate) channel_revision: Option<String>,
    /// A nonsecret digest binds explicit receiver consent to the exact saved
    /// channel credential. Old documents without it require an explicit save.
    #[serde(default)]
    pub(crate) credential_fingerprint: Option<String>,
}

// No Debug/Serialize implementation: the transport retains a credential-bearing
// request prefix, and its fingerprint is only an internal revocation check.
pub(crate) struct TelegramConnection {
    pub(crate) revision: String,
    pub(crate) channel_id: String,
    pub(crate) channel_revision: String,
    pub(crate) allowed_pairs: Vec<TelegramAllowedPair>,
    pub(crate) transport: TelegramTransport,
    fingerprint: [u8; 32],
    require_enabled: bool,
}

fn changed() -> AppError {
    AppError::new(
        "telegram_changed",
        "Telegram receiver or channel settings changed. Reload and save the receiver before continuing.",
    )
}

fn invalid() -> AppError {
    AppError::new(
        "telegram_configuration",
        "Select a Telegram channel and at most 64 distinct authorized chat/user pairs using canonical decimal IDs.",
    )
}

fn storage() -> AppError {
    AppError::new(
        "telegram_storage",
        "Saved Telegram receiver configuration could not be read or updated.",
    )
}

fn credential_fingerprint(
    channel: &crate::models::NotificationChannel,
    credential: &crate::models::NotificationCredential,
) -> Result<String> {
    let mut digest = Sha256::new();
    digest.update(serde_json::to_vec(&channel.config).map_err(|_| invalid())?);
    digest.update([0]);
    digest.update(credential.token.as_bytes());
    let mut encoded = String::with_capacity(64);
    for byte in digest.finalize() {
        encoded.push_str(&format!("{byte:02x}"));
    }
    Ok(encoded)
}

pub(crate) fn canonical_telegram_id(value: &str, positive: bool) -> bool {
    value
        .parse::<i64>()
        .is_ok_and(|number| number != 0 && (!positive || number > 0) && number.to_string() == value)
}

fn validate(config: &TelegramConfig) -> Result<()> {
    if config.allowed_pairs.len() > 64
        || config.enabled && (config.channel_id.is_none() || config.allowed_pairs.is_empty())
        || config.channel_id.as_deref().is_some_and(|value| {
            !uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string() == value)
        })
    {
        return Err(invalid());
    }
    let mut pairs = HashSet::new();
    for pair in &config.allowed_pairs {
        if !canonical_telegram_id(&pair.chat_id, false)
            || !canonical_telegram_id(&pair.user_id, true)
            || !pairs.insert(pair)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

impl TelegramConnection {
    /// Check the full pair on every text command and callback, including groups.
    pub(crate) fn authorized(&self, chat_id: &str, user_id: &str) -> bool {
        canonical_telegram_id(chat_id, false)
            && canonical_telegram_id(user_id, true)
            && self
                .allowed_pairs
                .iter()
                .any(|pair| pair.chat_id == chat_id && pair.user_id == user_id)
    }

    /// Re-resolve the selected channel and its existing vault entry before each
    /// action. Receiver saves, channel rotation/removal and vault changes revoke
    /// previously accepted snapshots without copying secrets into durable state.
    pub(crate) fn current(&self, engine: &Engine) -> Result<bool> {
        let _messaging = lock(&engine.messaging_config_gate)?;
        let _notifications = lock(&engine.notification_config_gate)?;
        let stored = engine.stored_telegram_config()?;
        let current = match engine.telegram_connection_locked(&stored, self.require_enabled) {
            Ok(current) => current,
            Err(error) if error.code == "telegram_storage" || error.code == "internal" => {
                return Err(error)
            }
            Err(_) => return Ok(false),
        };
        Ok(self.matches(&current))
    }

    fn matches(&self, current: &Self) -> bool {
        self.revision == current.revision
            && self.channel_id == current.channel_id
            && self.channel_revision == current.channel_revision
            && self.allowed_pairs == current.allowed_pairs
            && self.fingerprint == current.fingerprint
    }

    /// Atomically authorize a synchronous local commit against receiver/channel
    /// changes. The closure must not await or reacquire either configuration gate.
    pub(crate) fn guard<T>(
        &self,
        engine: &Engine,
        operation: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let _messaging = lock(&engine.messaging_config_gate)?;
        let _notifications = lock(&engine.notification_config_gate)?;
        let stored = engine.stored_telegram_config()?;
        match engine.telegram_connection_locked(&stored, self.require_enabled) {
            Ok(current) if self.matches(&current) => operation(),
            Err(error) if error.code == "telegram_storage" || error.code == "internal" => {
                Err(error)
            }
            _ => Err(changed()),
        }
    }
}

impl Engine {
    pub(crate) fn stored_telegram_config(&self) -> Result<StoredTelegramConfig> {
        self.db
            .get::<StoredTelegramConfig>(COLLECTION, DOCUMENT)
            .map(|stored| stored.unwrap_or_default())
            .map_err(|_| storage())
    }

    // Caller must hold messaging_config_gate followed by notification_config_gate.
    fn telegram_connection_locked(
        &self,
        stored: &StoredTelegramConfig,
        require_enabled: bool,
    ) -> Result<TelegramConnection> {
        validate(&stored.config)?;
        if require_enabled && !stored.config.enabled {
            return Err(AppError::new(
                "telegram_disabled",
                "Enable the saved Telegram receiver before receiving commands.",
            ));
        }
        let channel_id = stored.config.channel_id.as_deref().ok_or_else(invalid)?;
        let (channel, credential) = self.telegram_notification_channel(channel_id)?;
        if channel.config.kind != NotificationChannelKind::Telegram || !channel.config.enabled {
            return Err(AppError::new(
                "telegram_channel",
                "Select an enabled Telegram notification channel.",
            ));
        }
        if stored.channel_revision.as_deref() != Some(channel.revision.as_str()) {
            return Err(changed());
        }
        let fingerprint = credential_fingerprint(&channel, &credential)?;
        if stored.credential_fingerprint.as_deref() != Some(fingerprint.as_str()) {
            return Err(changed());
        }
        Ok(TelegramConnection {
            revision: stored.config.revision.clone(),
            channel_id: channel_id.into(),
            channel_revision: channel.revision,
            allowed_pairs: stored.config.allowed_pairs.clone(),
            transport: TelegramTransport::new(
                &channel.config.endpoint,
                &credential.token,
                channel.config.timeout_seconds,
            )?,
            fingerprint: Sha256::digest(fingerprint.as_bytes()).into(),
            require_enabled,
        })
    }

    pub(crate) fn telegram_connection(&self) -> Result<Option<TelegramConnection>> {
        let _messaging = lock(&self.messaging_config_gate)?;
        let _notifications = lock(&self.notification_config_gate)?;
        let stored = self.stored_telegram_config()?;
        if !stored.config.enabled {
            return Ok(None);
        }
        self.telegram_connection_locked(&stored, true).map(Some)
    }

    fn telegram_status_locked(&self, stored: &StoredTelegramConfig) -> Result<TelegramStatus> {
        let channel_name = match &stored.config.channel_id {
            Some(channel_id) => self
                .db
                .get::<crate::models::NotificationChannel>("notification_channels", channel_id)
                .map_err(|_| storage())?
                .filter(|channel| channel.config.kind == NotificationChannelKind::Telegram)
                .map(|channel| channel.config.name),
            None => None,
        };
        let (ready, error_code) = if stored.config.enabled {
            match self.telegram_connection_locked(stored, true) {
                Ok(_) => (true, None),
                Err(error) => (false, Some(error.code)),
            }
        } else if stored.credential_fingerprint.is_some() {
            // A disabled receiver with a bound channel still reports external
            // channel/vault changes, while an unbound disabled draft remains
            // freely disarmable and has no setup error to expose.
            match self.telegram_connection_locked(stored, false) {
                Ok(_) => (false, None),
                Err(error) => (false, Some(error.code)),
            }
        } else {
            (false, None)
        };
        let mut status = TelegramStatus {
            config: stored.config.clone(),
            ready,
            channel_name,
            error_code,
            polling: false,
            last_poll_at: None,
            bot: None,
            pending: 0,
            uncertain_replies: 0,
        };
        self.telegram_runtime_status(&mut status)?;
        Ok(status)
    }

    pub fn telegram_status(&self) -> Result<TelegramStatus> {
        let _messaging = lock(&self.messaging_config_gate)?;
        let _notifications = lock(&self.notification_config_gate)?;
        self.telegram_status_locked(&self.stored_telegram_config()?)
    }

    pub fn save_telegram_config(&self, mut config: TelegramConfig) -> Result<TelegramStatus> {
        let status = {
            let _messaging = lock(&self.messaging_config_gate)?;
            let _notifications = lock(&self.notification_config_gate)?;
            let previous = self.stored_telegram_config()?;
            if config.revision != previous.config.revision {
                return Err(changed());
            }
            validate(&config)?;
            // A disabled receiver must remain disarmable after its channel is
            // removed. Enabling requires a usable current channel and credential.
            let (channel_revision, credential_fingerprint) = match config.channel_id.as_deref() {
                Some(channel_id) => match self.telegram_notification_channel(channel_id) {
                    Ok((channel, credential)) => {
                        if channel.config.enabled
                            && channel.config.kind == NotificationChannelKind::Telegram
                        {
                            (
                                Some(channel.revision.clone()),
                                Some(credential_fingerprint(&channel, &credential)?),
                            )
                        } else if config.enabled {
                            return Err(changed());
                        } else {
                            (Some(channel.revision), None)
                        }
                    }
                    Err(_) if !config.enabled => (None, None),
                    Err(error) => return Err(error),
                },
                None => (None, None),
            };
            if config.enabled && (channel_revision.is_none() || credential_fingerprint.is_none()) {
                return Err(changed());
            }
            config.revision = id();
            let stored = StoredTelegramConfig {
                config,
                channel_revision,
                credential_fingerprint,
            };
            if stored.config.enabled {
                self.telegram_connection_locked(&stored, true)?;
            }
            let status = self.telegram_status_locked(&stored)?;
            self.db
                .put(COLLECTION, DOCUMENT, &stored)
                .map_err(|_| storage())?;
            status
        };
        self.messaging_wakeup.notify_one();
        self.emit("messaging", "Telegram receiver settings saved");
        Ok(status)
    }

    /// Read-only getMe check. It does not enable polling, alter its cursor or send
    /// a chat message, and it rejects a result accepted under revoked settings.
    pub async fn test_telegram_connection(&self) -> Result<TelegramConnectionTest> {
        let connection = {
            let _messaging = lock(&self.messaging_config_gate)?;
            let _notifications = lock(&self.notification_config_gate)?;
            self.telegram_connection_locked(&self.stored_telegram_config()?, false)?
        };
        let bot = connection.transport.get_me().await?;
        if !connection.current(self)? {
            return Err(changed());
        }
        Ok(TelegramConnectionTest {
            bot_id: bot.id,
            bot_username: bot.username,
        })
    }
}
