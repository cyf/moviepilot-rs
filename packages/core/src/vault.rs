use crate::{AppError, Result};

pub const SECRET_KEYS: [&str; 12] = [
    "tmdb_token",
    "prowlarr_key",
    "qbittorrent_password",
    "transmission_password",
    "rtorrent_password",
    "media_server_key",
    "opensubtitles_key",
    "tvdb_token",
    "fanart_api_key",
    "theaudiodb_api_key",
    "acoustid_api_key",
    "http_proxy_password",
];
pub trait Vault: Send + Sync {
    fn get(&self, key: &str) -> Result<String>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
}
pub struct SystemVault;
impl Vault for SystemVault {
    fn get(&self, key: &str) -> Result<String> {
        validate(key)?;
        let entry = keyring::Entry::new("org.moviepilot.desktop", key).map_err(vault_error)?;
        let value = if binary_secret(key) {
            entry.get_secret().and_then(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|err| keyring::Error::BadEncoding(err.into_bytes()))
            })
        } else {
            entry.get_password()
        };
        match value {
            Ok(value) => Ok(value),
            Err(keyring::Error::NoEntry) => Err(AppError::new(
                "credentials",
                format!("Configure {key} in Settings."),
            )),
            Err(e) => Err(vault_error(e)),
        }
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        validate(key)?;
        let entry = keyring::Entry::new("org.moviepilot.desktop", key).map_err(vault_error)?;
        if value.is_empty() {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(vault_error(e)),
            }
        } else if binary_secret(key) {
            entry.set_secret(value.as_bytes()).map_err(vault_error)
        } else {
            entry.set_password(value).map_err(vault_error)
        }
    }
}

fn binary_secret(key: &str) -> bool {
    key.starts_with("storage_alipan_credential:") || key.starts_with("notification_clawbot_")
}

fn validate(key: &str) -> Result<()> {
    if key.strip_prefix("server_credential:").is_some_and(|rest| {
        rest.split_once(':').is_some_and(|(id, revision)| {
            uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
        })
    }) || key
        .strip_prefix("downloader_credential:")
        .is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
        || SECRET_KEYS.contains(&key)
        || key == "remote_client_token"
        || key
            .strip_prefix("mcp_client_credential:")
            .is_some_and(|rest| {
                rest.split_once(':').is_some_and(|(id, revision)| {
                    uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
                })
            })
        || key.strip_prefix("model_credential:").is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
        || key
            .strip_prefix("storage_webdav_credential:")
            .or_else(|| key.strip_prefix("storage_alipan_credential:"))
            .is_some_and(|rest| {
                rest.split_once(':').is_some_and(|(id, revision)| {
                    uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
                })
            })
        || key
            .strip_prefix("mcp_token:")
            .is_some_and(|revision| uuid::Uuid::parse_str(revision).is_ok())
        || key
            .strip_prefix("media_server_callback_token:")
            .is_some_and(|revision| uuid::Uuid::parse_str(revision).is_ok())
        || key
            .strip_prefix("cookiecloud_credential:")
            .is_some_and(|revision| uuid::Uuid::parse_str(revision).is_ok())
        || key
            .strip_prefix("rss_url:")
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
        || key.strip_prefix("rss_credential:").is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
        || key.strip_prefix("site_credential:").is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
        || key
            .strip_prefix("notification_credential:")
            .is_some_and(|rest| {
                rest.split_once(':').is_some_and(|(id, revision)| {
                    uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
                })
            })
        || key
            .strip_prefix("notification_clawbot_context:")
            .or_else(|| key.strip_prefix("notification_clawbot_cursor:"))
            .or_else(|| key.strip_prefix("notification_clawbot_login:"))
            .is_some_and(|revision| uuid::Uuid::parse_str(revision).is_ok())
        || key.strip_prefix("webhook_credential:").is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
        || key.strip_prefix("plugin_credential:").is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                !id.is_empty()
                    && id.len() <= 64
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
    {
        Ok(())
    } else {
        Err(AppError::new("validation", "Unknown credential key."))
    }
}
fn vault_error(_: keyring::Error) -> AppError {
    AppError::new(
        "credential_store",
        "OS credential store unavailable. Unlock your keychain or start a Secret Service on Linux.",
    )
}

#[cfg(test)]
#[path = "../tests/unit/vault.rs"]
mod tests;
