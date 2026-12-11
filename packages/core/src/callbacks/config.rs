//! Stable, explicitly enabled callback configuration and independently versioned secrets.
use super::listener;
use crate::{
    service::{id, lock},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{net::IpAddr, sync::Arc};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct CallbackConfig {
    pub revision: String,
    pub enabled: bool,
    pub bind_address: String,
    pub port: u16,
    /// When enabled, identical authenticated payloads reuse the prior receipt
    /// instead of admitting a duplicate delivery. Off by default.
    pub body_dedup: bool,
}

impl Default for CallbackConfig {
    fn default() -> Self {
        Self {
            revision: String::new(),
            enabled: false,
            bind_address: "127.0.0.1".into(),
            port: 33262,
            body_dedup: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CallbackStatus {
    pub config: CallbackConfig,
    pub token_saved: bool,
    pub running: bool,
    pub endpoint: Option<String>,
    pub error_code: Option<String>,
}

#[derive(Debug, Serialize, TS)]
pub struct CallbackToken {
    pub status: CallbackStatus,
    pub token: String,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Stored {
    pub config: CallbackConfig,
    pub token_revision: Option<String>,
}

fn secret_key(revision: &str) -> String {
    format!("media_server_callback_token:{revision}")
}

fn changed() -> AppError {
    AppError::new(
        "callback_changed",
        "Callback settings changed. Reload them before saving or rotating the token.",
    )
}

fn valid_token(token: &str) -> bool {
    (16..=256).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_graphic())
}

pub(super) fn authentication() -> AppError {
    AppError::new(
        "callback_authentication",
        "The callback access token is invalid.",
    )
}

impl Engine {
    pub(super) fn stored_media_server_callbacks(&self) -> Result<Stored> {
        Ok(self
            .db
            .get("media_server_callbacks", "server")?
            .unwrap_or_default())
    }

    pub(super) fn callback_secret(&self, stored: &Stored) -> Result<Option<String>> {
        let Some(revision) = &stored.token_revision else {
            return Ok(None);
        };
        match self.vault.get(&secret_key(revision)) {
            Ok(token) if valid_token(&token) => Ok(Some(token)),
            Ok(_) => Ok(None),
            Err(error) if error.code == "credentials" => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn media_server_callbacks(&self) -> Result<CallbackStatus> {
        let stored = self.stored_media_server_callbacks()?;
        let token_saved = self.callback_secret(&stored)?.is_some();
        let runtime = lock(&self.callback_runtime)?;
        let running = stored.config.enabled
            && token_saved
            && runtime.matches(&stored.config)
            && runtime.is_running();
        Ok(CallbackStatus {
            endpoint: running.then(|| {
                let mut address = runtime.address.expect("a running listener has an address");
                if address.ip().is_unspecified() {
                    address.set_ip(match address.ip() {
                        IpAddr::V4(_) => IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                        IpAddr::V6(_) => IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
                    });
                }
                format!("http://{address}/api/v1/webhook/")
            }),
            config: stored.config,
            token_saved,
            running,
            error_code: runtime.error_code.clone(),
        })
    }

    /// Saves stage a replacement socket and vault entry before committing public settings.
    /// A busy address therefore leaves both the previous endpoint and its token usable.
    pub async fn save_media_server_callbacks(
        self: &Arc<Self>,
        mut config: CallbackConfig,
        token: Option<String>,
    ) -> Result<CallbackStatus> {
        let _configuration = self.callback_config_gate.write().await;
        let address = config.bind_address.trim().parse::<IpAddr>().map_err(|_| {
            AppError::new(
                "callback_validation",
                "Enter an explicit IPv4 or IPv6 bind address.",
            )
        })?;
        if config.port < 1024
            || address.is_multicast()
            || address == IpAddr::V4(std::net::Ipv4Addr::BROADCAST)
        {
            return Err(AppError::new(
                "callback_validation",
                "Choose a local IP address and a port from 1024 to 65535.",
            ));
        }
        config.bind_address = address.to_string();
        let mut stored = self.stored_media_server_callbacks()?;
        if stored.config.revision != config.revision {
            return Err(changed());
        }
        if token.as_ref().is_some_and(|token| !valid_token(token)) {
            return Err(AppError::new(
                "callback_credential",
                "Use an access token of 16–256 visible ASCII characters.",
            ));
        }
        let credential_ready = token.is_some() || self.callback_secret(&stored)?.is_some();
        if config.enabled && !credential_ready {
            return Err(AppError::new(
                "callback_credential",
                "Save or generate a callback access token before enabling the listener.",
            ));
        }
        let prepared = listener::prepare(self, &config, credential_ready).await?;
        let previous_token = stored.token_revision.clone();
        let staged = token.as_ref().map(|_| id());
        if let (Some(token), Some(revision)) = (&token, &staged) {
            self.vault.set(&secret_key(revision), token)?;
            stored.token_revision = Some(revision.clone());
        }
        config.revision = id();
        stored.config = config;
        if let Err(error) = self.db.put("media_server_callbacks", "server", &stored) {
            if let Some(revision) = &staged {
                let _ = self.vault.set(&secret_key(revision), "");
            }
            return Err(error);
        }
        listener::publish(self, prepared).await?;
        if staged.is_some() {
            self.retire_callback_secret(previous_token);
        }
        self.emit("callbacks", "Media-server callback settings saved");
        self.media_server_callbacks()
    }

    pub async fn rotate_media_server_callback_token(
        self: &Arc<Self>,
        revision: &str,
    ) -> Result<CallbackToken> {
        let _configuration = self.callback_config_gate.write().await;
        let mut stored = self.stored_media_server_callbacks()?;
        if stored.config.revision != revision {
            return Err(changed());
        }
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let prepared = listener::prepare(self, &stored.config, true).await?;
        let previous = stored.token_revision.clone();
        let revision = id();
        self.vault.set(&secret_key(&revision), &token)?;
        stored.token_revision = Some(revision.clone());
        stored.config.revision = id();
        if let Err(error) = self.db.put("media_server_callbacks", "server", &stored) {
            let _ = self.vault.set(&secret_key(&revision), "");
            return Err(error);
        }
        listener::publish(self, prepared).await?;
        self.retire_callback_secret(previous);
        self.emit("callbacks", "Media-server callback access token rotated");
        Ok(CallbackToken {
            status: self.media_server_callbacks()?,
            token,
        })
    }

    fn retire_callback_secret(&self, revision: Option<String>) {
        if let Some(revision) = revision {
            if self.vault.set(&secret_key(&revision), "").is_err() {
                tracing::warn!("Could not remove an obsolete media-server callback token");
            }
        }
    }

    /// The request is checked again when its durable receipt is accepted.
    pub fn authorize_media_server_callback(&self, token: &str) -> Result<()> {
        if !valid_token(token) {
            return Err(authentication());
        }
        let stored = self.stored_media_server_callbacks()?;
        if !stored.config.enabled {
            return Err(authentication());
        }
        let expected = self.callback_secret(&stored)?.ok_or_else(authentication)?;
        let presented = Sha256::digest(token.as_bytes());
        let expected = Sha256::digest(expected.as_bytes());
        let difference = presented
            .iter()
            .zip(expected)
            .fold(0_u8, |difference, (left, right)| {
                difference | (left ^ right)
            });
        if difference != 0 {
            return Err(authentication());
        }
        let runtime = lock(&self.callback_runtime)?;
        if !runtime.is_running() || !runtime.matches(&stored.config) {
            return Err(authentication());
        }
        Ok(())
    }
}
