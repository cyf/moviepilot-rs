//! Independently revisioned media-server configurations and OS-vault credentials.
use super::ServerConnection;
use crate::{
    models::*,
    providers::{
        endpoint, EmbyAccount, EmbyAccountKind, Jellyfin, Kodi, MediaServerProvider, Navidrome,
        Plex, TrimeMedia, Ugreen, Vyo,
    },
    service::{id, lock},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ts_rs::TS;

pub const LEGACY: &str = "legacy";

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MediaServerConfig {
    pub id: String,
    pub revision: String,
    pub name: String,
    pub kind: String,
    pub url: String,
    pub enabled: bool,
    pub sync_enabled: bool,
    pub sync_interval_minutes: u32,
    /// Empty or `all` means all supported libraries.
    pub sync_libraries: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scan_paths: Option<Vec<PathMapping>>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MediaServerInstance {
    pub config: MediaServerConfig,
    pub credential_saved: bool,
}
#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    config: MediaServerConfig,
    credential_revision: Option<String>,
}
pub(super) fn error(code: &str) -> AppError {
    AppError::new(
        code,
        "Review the media server connection, library selection and credentials in Settings.",
    )
}
fn secret_key(id: &str, revision: &str) -> String {
    format!("server_credential:{id}:{revision}")
}
pub(super) fn selected(id: Option<&str>) -> &str {
    id.unwrap_or(LEGACY)
}
pub(super) fn document_id(id: &str, name: &str) -> String {
    if id == LEGACY {
        name.into()
    } else {
        format!("{id}:{name}")
    }
}
pub(super) fn item_collection(id: &str) -> String {
    if id == LEGACY {
        "server_items".into()
    } else {
        format!("server_items:{id}")
    }
}
impl Engine {
    fn saved_media_server(&self, key: &str) -> Result<Saved> {
        uuid::Uuid::parse_str(key).map_err(|_| error("server_missing"))?;
        self.db
            .get("media_server_connections", key)?
            .ok_or_else(|| error("server_missing"))
    }
    pub(super) fn validate_server_target(&self, key: &str) -> Result<()> {
        if key != LEGACY {
            self.saved_media_server(key)?;
        }
        Ok(())
    }
    pub(super) fn server_sync_options(&self, key: &str) -> Result<(String, bool, u32)> {
        if key == LEGACY {
            let s = self.settings()?;
            Ok((
                s.media_server_kind,
                s.media_server_sync_enabled && !s.media_server_url.is_empty(),
                30,
            ))
        } else {
            let s = self.saved_media_server(key)?.config;
            Ok((s.kind, s.enabled && s.sync_enabled, s.sync_interval_minutes))
        }
    }
    pub fn media_server_connections(&self) -> Result<Vec<MediaServerInstance>> {
        let _gate = lock(&self.server_config_gate)?;
        let mut result = self
            .db
            .list::<Saved>("media_server_connections")?
            .into_iter()
            .map(|saved| {
                let credential_saved = match &saved.credential_revision {
                    None => false,
                    Some(revision) => match self.vault.get(&secret_key(&saved.config.id, revision))
                    {
                        Ok(token) => !token.is_empty(),
                        Err(e) if e.code == "credentials" => false,
                        Err(e) => return Err(e),
                    },
                };
                Ok(MediaServerInstance {
                    config: saved.config,
                    credential_saved,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        result.sort_by(|a, b| {
            a.config
                .name
                .cmp(&b.config.name)
                .then(a.config.id.cmp(&b.config.id))
        });
        Ok(result)
    }
    pub fn save_media_server_connection(
        &self,
        mut config: MediaServerConfig,
        token: Option<String>,
    ) -> Result<MediaServerInstance> {
        let _gate = lock(&self.server_config_gate)?;
        if config.name.trim().is_empty()
            || config.name.len() > 100
            || config.name.chars().any(char::is_control)
            || !matches!(
                config.kind.as_str(),
                "jellyfin"
                    | "emby"
                    | "plex"
                    | "kodi"
                    | "navidrome"
                    | "vyo"
                    | "trimemedia"
                    | "zspace"
                    | "ugreen"
                    | "ugreen_internal"
            )
            || config.url.len() > 4096
            || !(1..=10080).contains(&config.sync_interval_minutes)
            || config.sync_libraries.len() > 256
            || config
                .sync_libraries
                .iter()
                .any(|v| !crate::providers::media_servers::valid_id(v))
            || token
                .as_ref()
                .is_some_and(|v| v.len() > 8192 || v.chars().any(char::is_control))
        {
            return Err(error("server_validation"));
        }
        endpoint(&config.url, "")?;
        super::refresh::validate_scan_paths(config.scan_paths.as_deref().unwrap_or_default())?;
        config.name = config.name.trim().into();
        if config.sync_libraries.iter().any(|v| v == "all") {
            config.sync_libraries.clear();
        }
        config.sync_libraries.sort();
        config.sync_libraries.dedup();
        let all = self.db.list::<Saved>("media_server_connections")?;
        if all
            .iter()
            .any(|v| v.config.id != config.id && v.config.name.eq_ignore_ascii_case(&config.name))
        {
            return Err(error("server_name"));
        }
        let old = if config.id.is_empty() {
            if !config.revision.is_empty() || all.len() >= 32 {
                return Err(error("server_validation"));
            }
            config.id = id();
            None
        } else {
            let old = self.saved_media_server(&config.id)?;
            if old.config.revision != config.revision {
                return Err(error("server_changed"));
            }
            if old.credential_revision.is_some()
                && token.is_none()
                && (old.config.url != config.url || old.config.kind != config.kind)
            {
                return Err(error("server_credential_target"));
            }
            Some(old)
        };
        config.revision = id();
        let mut saved = Saved {
            config,
            credential_revision: old.and_then(|s| s.credential_revision),
        };
        if let Some(token) = &token {
            saved.credential_revision = if token.is_empty() {
                None
            } else {
                let revision = id();
                let key = secret_key(&saved.config.id, &revision);
                self.db.put("server_credentials", &key, &key)?;
                self.vault.set(&key, token)?;
                Some(revision)
            };
        }
        self.db
            .put("media_server_connections", &saved.config.id, &saved)?;
        self.cleanup_server_credentials()?;
        self.emit("media_server_connections", "Media server saved");
        Ok(MediaServerInstance {
            config: saved.config,
            credential_saved: saved.credential_revision.is_some(),
        })
    }
    pub fn delete_media_server_connection(&self, key: &str, revision: &str) -> Result<()> {
        let _gate = lock(&self.server_config_gate)?;
        let saved = self.saved_media_server(key)?;
        if saved.config.revision != revision {
            return Err(error("server_changed"));
        }
        // Do not let a running job recreate an explicitly deleted inventory/monitor.
        if self.server_sync_gate.available_permits() == 0 {
            return Err(error("busy"));
        }
        self.db.write_once(|tx| {
            tx.delete("media_server_connections", key)?;
            tx.clear_collection(&item_collection(key))?;
            for name in ["snapshot", "monitor"] {
                tx.delete("server_library", &document_id(key, name))?;
            }
            Ok(())
        })?;
        self.cleanup_server_credentials()?;
        self.emit("media_server_connections", "Media server removed");
        Ok(())
    }
    pub(crate) fn cleanup_server_credentials(&self) -> Result<()> {
        let active = self
            .db
            .list::<Saved>("media_server_connections")?
            .into_iter()
            .filter_map(|s| s.credential_revision.map(|r| secret_key(&s.config.id, &r)))
            .collect::<std::collections::HashSet<_>>();
        for key in self.db.list::<String>("server_credentials")? {
            if !active.contains(&key) && self.vault.set(&key, "").is_ok() {
                self.db.delete("server_credentials", &key)?;
            }
        }
        Ok(())
    }
    /// Caller holds server_config_gate when capturing or validating a publication.
    pub(crate) fn media_server_connection_on(
        &self,
        selected: Option<&str>,
    ) -> Result<ServerConnection> {
        let selected = selected.unwrap_or(LEGACY);
        let (kind, url, token, revision, libraries, sync_enabled, interval, name, scan_paths) =
            if selected == LEGACY {
                let settings = self.settings()?;
                if settings.media_server_url.is_empty() {
                    return Err(error("configuration"));
                }
                (
                    settings.media_server_kind,
                    settings.media_server_url,
                    self.vault.get("media_server_key")?,
                    String::new(),
                    vec![],
                    settings.media_server_sync_enabled,
                    30,
                    String::new(),
                    settings.media_server_scan_paths,
                )
            } else {
                let saved = self.saved_media_server(selected)?;
                if !saved.config.enabled {
                    return Err(error("server_disabled"));
                }
                let token = match &saved.credential_revision {
                    Some(r) => self.vault.get(&secret_key(selected, r))?,
                    None => String::new(),
                };
                (
                    saved.config.kind,
                    saved.config.url,
                    token,
                    saved.config.revision,
                    saved.config.sync_libraries,
                    saved.config.sync_enabled,
                    saved.config.sync_interval_minutes,
                    saved.config.name,
                    saved.config.scan_paths,
                )
            };
        let base = endpoint(&url, "")?;
        // Preserve legacy snapshot fingerprints while named identities include config revisions and selections.
        let inventory_version = match kind.as_str() {
            "jellyfin" | "emby" | "plex" => "video-quality-v2",
            _ => "music-v1",
        };
        let key = if selected == LEGACY {
            hex::encode(Sha256::digest(format!(
                "{inventory_version}\n{kind}\n{base}\n{token}"
            )))
        } else {
            hex::encode(Sha256::digest(serde_json::to_vec(&(
                selected,
                &revision,
                &kind,
                base.as_str(),
                &token,
                &libraries,
                inventory_version,
            ))?))
        };
        let callback_host = base;
        let callback_credential = token.clone();
        let provider: Box<dyn MediaServerProvider> = match kind.as_str() {
            "jellyfin" | "emby" => Box::new(Jellyfin {
                client: self.http.clone(),
                base: url,
                key: token,
            }),
            "plex" => Box::new(Plex {
                client: self.http.clone(),
                base: url,
                key: token,
            }),
            "kodi" => {
                let (username, password) = token
                    .split_once(':')
                    .map(|(username, password)| (username.to_owned(), password.to_owned()))
                    .unwrap_or_else(|| (token.clone(), String::new()));
                Box::new(Kodi {
                    client: self.http.clone(),
                    base: url,
                    username,
                    password,
                })
            }
            "navidrome" => {
                let (username, password) = token
                    .split_once(':')
                    .map(|(username, password)| (username.to_owned(), password.to_owned()))
                    .unwrap_or_else(|| (String::new(), token.clone()));
                Box::new(Navidrome {
                    client: self.http.clone(),
                    base: Navidrome::rest_base(&url)?,
                    username,
                    password,
                    catalog: std::sync::Arc::new(tokio::sync::Mutex::new(
                        std::collections::HashMap::new(),
                    )),
                })
            }
            "vyo" => Box::new(Vyo::new(self.http.clone(), url, token)),
            "trimemedia" => Box::new(TrimeMedia::new(url, &token)?),
            "ugreen_internal" => Box::new(Ugreen::new(self.http.clone(), url, &token)?),
            "zspace" | "ugreen" => {
                let provider = if kind == "zspace" {
                    EmbyAccountKind::ZSpace
                } else {
                    EmbyAccountKind::Ugreen
                };
                Box::new(EmbyAccount::new(self.http.clone(), url, &token, provider)?)
            }
            _ => return Err(error("configuration")),
        };
        Ok(ServerConnection {
            provider,
            key,
            kind,
            id: selected.into(),
            name,
            libraries,
            scan_paths: scan_paths.unwrap_or_default(),
            sync_enabled,
            interval,
            host: callback_host,
            credential: callback_credential,
            revision,
        })
    }
    pub(crate) fn server_targets(&self, coverage_only: bool) -> Result<Vec<String>> {
        let mut result = Vec::new();
        let settings = self.settings()?;
        if (coverage_only && settings.media_server_sync_enabled)
            || (!coverage_only && !settings.media_server_url.is_empty())
        {
            result.push(LEGACY.into());
        }
        let mut named = self.db.list::<Saved>("media_server_connections")?;
        named.sort_by(|a, b| a.config.id.cmp(&b.config.id));
        result.extend(
            named
                .into_iter()
                .filter(|s| s.config.enabled && (!coverage_only || s.config.sync_enabled))
                .map(|s| s.config.id),
        );
        Ok(result)
    }
    pub(crate) fn has_media_servers(&self) -> Result<bool> {
        Ok(!self.server_targets(false)?.is_empty())
    }
    /// Caller holds server_config_gate. Detect configuration and credential changes across coverage reads.
    pub(crate) fn server_coverage_key(&self) -> Result<Vec<(String, String)>> {
        self.server_targets(true)?
            .into_iter()
            .map(|id| {
                let c = self.media_server_connection_on(Some(&id))?;
                Ok((id, c.key))
            })
            .collect()
    }
    pub async fn test_media_server_connection(&self, id: &str) -> Result<()> {
        let connection = {
            let _gate = lock(&self.server_config_gate)?;
            self.media_server_connection_on(Some(id))?
        };
        connection.provider.test().await?;
        let _gate = lock(&self.server_config_gate)?;
        if self.media_server_connection_on(Some(id))?.key != connection.key {
            return Err(error("server_changed"));
        }
        Ok(())
    }
    pub async fn media_server_libraries(&self, id: &str) -> Result<Vec<ServerLibrary>> {
        let connection = {
            let _gate = lock(&self.server_config_gate)?;
            self.media_server_connection_on(Some(id))?
        };
        let libraries = connection.provider.libraries().await?;
        let _gate = lock(&self.server_config_gate)?;
        if self.media_server_connection_on(Some(id))?.key != connection.key {
            return Err(error("server_changed"));
        }
        Ok(libraries)
    }
    /// Resolve a provider-owned item link without exposing its credential to
    /// the desktop client or persisting it in the returned URL.
    pub async fn server_media_playback_link(
        &self,
        request: ServerMediaPlaybackRequest,
    ) -> Result<ServerMediaPlaybackLink> {
        if !crate::providers::media_servers::valid_id(&request.item_id) {
            return Err(error("server_validation"));
        }
        let target = selected(request.server_id.as_deref());
        let connection = {
            let _gate = lock(&self.server_config_gate)?;
            self.media_server_connection_on(Some(target))?
        };
        let url = connection.provider.play_url(&request.item_id).await?;
        let _gate = lock(&self.server_config_gate)?;
        if self.media_server_connection_on(Some(target))?.key != connection.key {
            return Err(error("server_changed"));
        }
        Ok(ServerMediaPlaybackLink {
            server_id: connection.id,
            server_name: connection.name,
            server_kind: connection.kind,
            item_id: request.item_id,
            url,
        })
    }
    pub async fn refresh_server_library_on(&self, id: &str) -> Result<()> {
        let connection = {
            let _gate = lock(&self.server_config_gate)?;
            self.media_server_connection_on(Some(id))?
        };
        connection.provider.refresh().await?;
        self.emit("library", "Media server refreshed");
        Ok(())
    }

    pub async fn refresh_selected_server_library(&self, id: &str, library_id: &str) -> Result<()> {
        if !crate::providers::media_servers::valid_id(library_id) {
            return Err(error("server_validation"));
        }
        let connection = {
            let _gate = lock(&self.server_config_gate)?;
            self.media_server_connection_on(Some(id))?
        };
        if !connection
            .provider
            .libraries()
            .await?
            .iter()
            .any(|library| library.id == library_id)
        {
            return Err(error("server_validation"));
        }
        {
            let _gate = lock(&self.server_config_gate)?;
            if self.media_server_connection_on(Some(id))?.key != connection.key {
                return Err(error("server_changed"));
            }
        }
        connection.provider.refresh_library(library_id).await?;
        self.emit("library", "Media server library refreshed");
        Ok(())
    }
}
