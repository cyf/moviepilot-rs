use crate::{AppError, Result};
use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rand::{rngs::SysRng, TryRng};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

const SERVICE: &str = "rs.moviepilot";
const VAULT_DIRECTORY: &str = "vault";
const VAULT_KEY: &str = "key";
const VAULT_DATA: &str = "secrets.json";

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
/// OS credential store access for the desktop client's own remote-server token.
/// The desktop may require a Secret Service; the headless daemon never uses
/// this vault and therefore has no keyring or D-Bus runtime dependency.
pub struct SystemVault;
impl Vault for SystemVault {
    fn get(&self, key: &str) -> Result<String> {
        validate(key)?;
        keyring_get(key)
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        validate(key)?;
        keyring_set(key, value)
    }
}

fn configure(key: &str) -> AppError {
    AppError::new("credentials", format!("Configure {key} in Settings."))
}

fn keyring_get(key: &str) -> Result<String> {
    let entry = keyring::Entry::new(SERVICE, key).map_err(vault_error)?;
    let value = if binary_secret(key) {
        entry.get_secret().and_then(|bytes| {
            String::from_utf8(bytes).map_err(|err| keyring::Error::BadEncoding(err.into_bytes()))
        })
    } else {
        entry.get_password()
    };
    match value {
        Ok(value) => Ok(value),
        Err(keyring::Error::NoEntry) => Err(configure(key)),
        Err(error) => Err(vault_error(error)),
    }
}

fn keyring_set(key: &str, value: &str) -> Result<()> {
    let entry = keyring::Entry::new(SERVICE, key).map_err(vault_error)?;
    if value.is_empty() {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(vault_error(error)),
        }
    } else if binary_secret(key) {
        entry.set_secret(value.as_bytes()).map_err(vault_error)
    } else {
        entry.set_password(value).map_err(vault_error)
    }
}

fn store_error() -> AppError {
    AppError::new(
        "credential_store",
        "The profile credential store is unavailable or corrupt.",
    )
}

/// Encrypted profile-local secrets for the headless daemon. The random AES-256
/// key lives beside the data with owner-only permissions; this matches the
/// privacy of the profile database, which is not encrypted either. Unlike
/// [`SystemVault`], this store works without a Secret Service or D-Bus.
pub struct ProfileVault {
    root: PathBuf,
    key: OnceLock<[u8; 32]>,
    gate: Mutex<()>,
}
impl ProfileVault {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            key: OnceLock::new(),
            gate: Mutex::new(()),
        }
    }
    fn directory(&self) -> PathBuf {
        self.root.join(VAULT_DIRECTORY)
    }
    fn key_path(&self) -> PathBuf {
        self.directory().join(VAULT_KEY)
    }
    fn data_path(&self) -> PathBuf {
        self.directory().join(VAULT_DATA)
    }
    fn read(&self, key: &str) -> Result<String> {
        let Some(store_key) = self.read_key()? else {
            return Err(configure(key));
        };
        let encoded = self
            .read_data()?
            .get(key)
            .cloned()
            .ok_or_else(|| configure(key))?;
        let raw = STANDARD.decode(encoded).map_err(|_| store_error())?;
        let (nonce, ciphertext) = raw.split_at_checked(12).ok_or_else(store_error)?;
        let nonce: [u8; 12] = nonce.try_into().map_err(|_| store_error())?;
        let cipher = Aes256Gcm::new_from_slice(&store_key).map_err(|_| store_error())?;
        let plain = cipher
            .decrypt(
                (&nonce).into(),
                Payload {
                    msg: ciphertext,
                    aad: key.as_bytes(),
                },
            )
            .map_err(|_| store_error())?;
        String::from_utf8(plain).map_err(|_| store_error())
    }
    fn write(&self, key: &str, value: &str) -> Result<()> {
        let _guard = self.gate.lock().map_err(|_| store_error())?;
        if value.is_empty() && !self.data_path().exists() {
            return Ok(());
        }
        let store_key = self.ensure_key()?;
        let mut data = self.read_data()?;
        if value.is_empty() {
            if data.remove(key).is_none() {
                return Ok(());
            }
        } else {
            let cipher = Aes256Gcm::new_from_slice(&store_key).map_err(|_| store_error())?;
            let mut nonce = [0u8; 12];
            SysRng
                .try_fill_bytes(&mut nonce)
                .map_err(|_| store_error())?;
            let encrypted = cipher
                .encrypt(
                    (&nonce).into(),
                    Payload {
                        msg: value.as_bytes(),
                        aad: key.as_bytes(),
                    },
                )
                .map_err(|_| store_error())?;
            data.insert(
                key.to_owned(),
                STANDARD.encode([nonce.as_slice(), encrypted.as_slice()].concat()),
            );
        }
        self.write_data(&data)
    }
    fn read_key(&self) -> Result<Option<[u8; 32]>> {
        if let Some(key) = self.key.get() {
            return Ok(Some(*key));
        }
        match fs::read(self.key_path()) {
            Ok(bytes) => {
                let key: [u8; 32] = bytes.try_into().map_err(|_| store_error())?;
                let _ = self.key.set(key);
                Ok(Some(key))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(store_error()),
        }
    }
    fn ensure_key(&self) -> Result<[u8; 32]> {
        if let Some(key) = self.read_key()? {
            return Ok(key);
        }
        if self.data_path().exists() {
            // Never mint a new key over existing ciphertext: that would
            // silently orphan every secret already in the store.
            return Err(store_error());
        }
        let directory = self.directory();
        create_private_directory(&directory)?;
        let mut key = [0u8; 32];
        SysRng.try_fill_bytes(&mut key).map_err(|_| store_error())?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(self.key_path()) {
            Ok(mut file) => {
                file.write_all(&key).map_err(|_| store_error())?;
                file.sync_all().map_err(|_| store_error())?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                return self.read_key()?.ok_or_else(store_error);
            }
            Err(_) => return Err(store_error()),
        }
        let _ = self.key.set(key);
        Ok(key)
    }
    fn read_data(&self) -> Result<BTreeMap<String, String>> {
        match fs::read(self.data_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| store_error()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(_) => Err(store_error()),
        }
    }
    fn write_data(&self, data: &BTreeMap<String, String>) -> Result<()> {
        let directory = self.directory();
        create_private_directory(&directory)?;
        let mut temporary =
            tempfile::NamedTempFile::new_in(&directory).map_err(|_| store_error())?;
        serde_json::to_writer(&mut temporary, data).map_err(|_| store_error())?;
        temporary.as_file().sync_all().map_err(|_| store_error())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temporary
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|_| store_error())?;
        }
        temporary
            .persist(self.data_path())
            .map_err(|_| store_error())?;
        Ok(())
    }
}

impl Vault for ProfileVault {
    fn get(&self, key: &str) -> Result<String> {
        validate(key)?;
        self.read(key)
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        validate(key)?;
        self.write(key, value)
    }
}

fn create_private_directory(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|_| store_error())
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
