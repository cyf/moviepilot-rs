//! Named downloader connections. Persist identities independently of the current default.
use crate::{
    models::*,
    service::{id, lock},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ts_rs::TS;

pub const LEGACY: &str = "legacy";

pub(crate) fn downloader_type_name(kind: DownloaderKind) -> &'static str {
    match kind {
        DownloaderKind::Qbittorrent => "Qbittorrent",
        DownloaderKind::Transmission => "Transmission",
        DownloaderKind::Rtorrent => "Rtorrent",
    }
}

pub fn validate_selection(selected: Option<&str>) -> Result<()> {
    if let Some(id) = selected.filter(|v| *v != LEGACY) {
        uuid::Uuid::parse_str(id).map_err(|_| error("downloader_missing"))?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloaderConfig {
    pub id: String,
    pub revision: String,
    pub name: String,
    pub kind: DownloaderKind,
    pub url: String,
    pub username: String,
    pub enabled: bool,
    pub download_directory: Option<String>,
    pub path_mappings: Vec<PathMapping>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloaderInstance {
    pub config: DownloaderConfig,
    pub credential_saved: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloaderConnections {
    pub instances: Vec<DownloaderInstance>,
    pub default_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadDestination {
    pub downloader_id: String,
    pub name: String,
    pub default_directory: Option<String>,
    pub requested_directory: Option<String>,
    pub fingerprint: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    config: DownloaderConfig,
    credential_revision: Option<String>,
}
pub(crate) struct Connection {
    pub id: Option<String>,
    pub settings: Settings,
    revision: Option<String>,
    pub credential_key: String,
}
impl Connection {
    pub fn key(&self) -> Result<String> {
        let key = super::connection_key(&self.settings)?;
        Ok(match &self.id {
            None => key,
            Some(id) => hex::encode(Sha256::digest(format!(
                "{id}\0{key}\0{}",
                super::workflow_connection_key(&self.settings)?
            ))),
        })
    }
    pub fn account_key(&self) -> Result<String> {
        let key = super::workflow_connection_key(&self.settings)?;
        Ok(match &self.id {
            None => key,
            Some(id) => hex::encode(Sha256::digest(format!(
                "{id}\0{key}\0{}",
                self.revision.as_deref().unwrap_or_default()
            ))),
        })
    }
}
fn error(code: &str) -> AppError {
    AppError::new(code, "Review the saved downloader connection, default selection and its credentials in Settings.")
}
fn secret_key(id: &str, revision: &str) -> String {
    format!("downloader_credential:{id}:{revision}")
}
impl Engine {
    /// Caller holds the downloader configuration gate when publishing a reference.
    pub(crate) fn validate_downloader_reference(&self, selected: Option<&str>) -> Result<()> {
        validate_selection(selected)?;
        if let Some(id) = selected.filter(|id| *id != LEGACY) {
            if !self.saved_downloader(id)?.config.enabled {
                return Err(error("downloader_disabled"));
            }
        }
        Ok(())
    }
    pub(crate) fn release_downloader_selection(
        &self,
        selected: Option<&str>,
        origin: Option<&crate::service::SiteReference>,
    ) -> Result<Option<String>> {
        // Validate the source even when the action explicitly overrides its route.
        let site = origin
            .map(|origin| self.site_downloader(origin))
            .transpose()?
            .flatten();
        Ok(selected.map(str::to_owned).or(site))
    }
    pub(crate) fn destination_fingerprint(
        connection: &Connection,
        directory: Option<&str>,
    ) -> Result<String> {
        Ok(hex::encode(Sha256::digest(serde_json::to_vec(&(
            connection.account_key()?,
            directory,
        ))?)))
    }
    pub fn download_destination(
        &self,
        release_id: &str,
        selected: Option<&str>,
        directory: Option<&str>,
    ) -> Result<DownloadDestination> {
        let cached = lock(&self.releases)?
            .get(release_id)
            .cloned()
            .ok_or_else(|| {
                AppError::new("expired_search", "Search again to refresh this resource.")
            })?;
        let selected = self.release_downloader_selection(selected, cached.origin.as_ref())?;
        let connection = self.resolve_downloader(selected.as_deref())?;
        let requested_directory = super::directory::resolve(
            connection.settings.download_directory.as_deref(),
            directory,
        )?;
        let fingerprint =
            Self::destination_fingerprint(&connection, requested_directory.as_deref())?;
        let name = match &connection.id {
            Some(id) => self.saved_downloader(id)?.config.name,
            None => String::new(),
        };
        Ok(DownloadDestination {
            downloader_id: connection.id.unwrap_or_else(|| LEGACY.into()),
            name,
            default_directory: connection.settings.download_directory,
            requested_directory,
            fingerprint,
        })
    }
    fn saved_downloader(&self, id: &str) -> Result<Saved> {
        uuid::Uuid::parse_str(id).map_err(|_| error("downloader_missing"))?;
        self.db
            .get("downloader_connections", id)?
            .ok_or_else(|| error("downloader_missing"))
    }
    pub fn downloader_connections(&self) -> Result<DownloaderConnections> {
        let mut instances = self
            .db
            .list::<Saved>("downloader_connections")?
            .into_iter()
            .map(|saved| {
                let credential_saved = match &saved.credential_revision {
                    None => false,
                    Some(revision) => match self.vault.get(&secret_key(&saved.config.id, revision))
                    {
                        Ok(value) => !value.is_empty(),
                        Err(e) if e.code == "credentials" => false,
                        Err(e) => return Err(e),
                    },
                };
                Ok(DownloaderInstance {
                    config: saved.config,
                    credential_saved,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        instances.sort_by(|a, b| {
            a.config
                .name
                .cmp(&b.config.name)
                .then(a.config.id.cmp(&b.config.id))
        });
        Ok(DownloaderConnections {
            instances,
            default_id: self.db.get("downloader_default", "main")?.flatten(),
        })
    }
    pub fn save_downloader_connection(
        &self,
        mut config: DownloaderConfig,
        password: Option<String>,
    ) -> Result<DownloaderInstance> {
        let _gate = lock(&self.downloader_config_gate)?;
        if config.name.trim().is_empty()
            || config.name.len() > 100
            || config.name.chars().any(char::is_control)
            || config.url.len() > 4096
            || config.username.len() > 256
            || config.username.chars().any(char::is_control)
            || config.path_mappings.len() > 100
            || password
                .as_ref()
                .is_some_and(|v| v.len() > 8192 || v.chars().any(char::is_control))
        {
            return Err(error("downloader_validation"));
        }
        config.name = config.name.trim().into();
        super::directory::validate(config.download_directory.as_deref())?;
        for mapping in &config.path_mappings {
            super::directory::validate(Some(&mapping.remote))?;
            if !std::path::Path::new(&mapping.local).is_absolute()
                || mapping.local.chars().any(char::is_control)
            {
                return Err(error("path_mapping"));
            }
        }
        match config.kind {
            DownloaderKind::Rtorrent => {
                crate::providers::rtorrent::rpc_endpoint(&config.url)?;
            }
            DownloaderKind::Transmission => {
                crate::providers::transmission::rpc_endpoint(&config.url)?;
            }
            DownloaderKind::Qbittorrent => {
                crate::providers::endpoint(&config.url, "")?;
            }
        }
        let all = self.db.list::<Saved>("downloader_connections")?;
        if all
            .iter()
            .any(|v| v.config.id != config.id && v.config.name.eq_ignore_ascii_case(&config.name))
        {
            return Err(error("downloader_name"));
        }
        let old = if config.id.is_empty() {
            if !config.revision.is_empty() || all.len() >= 32 {
                return Err(error("downloader_validation"));
            }
            config.id = id();
            None
        } else {
            let old = self.saved_downloader(&config.id)?;
            if old.config.revision != config.revision {
                return Err(error("downloader_changed"));
            }
            if old.credential_revision.is_some()
                && password.is_none()
                && (old.config.kind != config.kind
                    || old.config.url != config.url
                    || old.config.username != config.username)
            {
                return Err(error("downloader_credential_target"));
            }
            Some(old)
        };
        if !config.enabled
            && self
                .db
                .get::<Option<String>>("downloader_default", "main")?
                .flatten()
                .as_deref()
                == Some(&config.id)
        {
            return Err(error("downloader_default"));
        }
        config.revision = id();
        let mut saved = Saved {
            config,
            credential_revision: old.as_ref().and_then(|v| v.credential_revision.clone()),
        };
        if let Some(value) = password.as_deref().filter(|value| !value.is_empty()) {
            let revision = id();
            let key = secret_key(&saved.config.id, &revision);
            // Journal the vault key before writing it, so failed commits and process exits can be cleaned up.
            self.db.put("downloader_credentials", &key, &key)?;
            self.vault.set(&key, value)?;
            saved.credential_revision = Some(revision);
        } else if password.is_some() {
            saved.credential_revision = None;
        }
        self.db
            .put("downloader_connections", &saved.config.id, &saved)?;
        self.cleanup_downloader_credentials()?;
        self.emit("downloader_connections", "Downloader saved");
        Ok(DownloaderInstance {
            config: saved.config,
            credential_saved: saved.credential_revision.is_some(),
        })
    }
    pub fn set_default_downloader(&self, selected: Option<&str>) -> Result<()> {
        let _gate = lock(&self.downloader_config_gate)?;
        let selected = selected.filter(|v| *v != LEGACY);
        if let Some(id) = selected {
            if !self.saved_downloader(id)?.config.enabled {
                return Err(error("downloader_disabled"));
            }
        }
        self.db.put("downloader_default", "main", &selected)?;
        self.emit("downloader_connections", "Default downloader saved");
        Ok(())
    }
    pub fn delete_downloader_connection(&self, selected: &str, revision: &str) -> Result<()> {
        let _gate = lock(&self.downloader_config_gate)?;
        let saved = self.saved_downloader(selected)?;
        if saved.config.revision != revision {
            return Err(error("downloader_changed"));
        }
        if self
            .db
            .get::<Option<String>>("downloader_default", "main")?
            .flatten()
            .as_deref()
            == Some(selected)
            || self
                .db
                .list::<DownloadTask>("download_tasks")?
                .iter()
                .any(|v| v.downloader_id.as_deref() == Some(selected) && !super::terminal(v.state))
            || self
                .subscriptions()?
                .iter()
                .any(|v| v.downloader_id.as_deref() == Some(selected))
            || self
                .db
                .list::<Site>("sites")?
                .iter()
                .any(|site| site.config.downloader_id.as_deref() == Some(selected))
        {
            return Err(error("downloader_in_use"));
        }
        // Workflow/history references intentionally fail closed after explicit deletion; IDs are never reused.
        self.db.delete("downloader_connections", selected)?;
        self.cleanup_downloader_credentials()?;
        self.emit("downloader_connections", "Downloader removed");
        Ok(())
    }
    pub(crate) fn cleanup_downloader_credentials(&self) -> Result<()> {
        let active = self
            .db
            .list::<Saved>("downloader_connections")?
            .into_iter()
            .filter_map(|v| v.credential_revision.map(|r| secret_key(&v.config.id, &r)))
            .collect::<std::collections::HashSet<_>>();
        for key in self.db.list::<String>("downloader_credentials")? {
            if !active.contains(&key) && self.vault.set(&key, "").is_ok() {
                self.db.delete("downloader_credentials", &key)?;
            }
        }
        Ok(())
    }
    /// None inherits the default. Use LEGACY explicitly for pre-instance tasks.
    pub(crate) fn resolve_downloader(&self, selected: Option<&str>) -> Result<Connection> {
        let _gate = lock(&self.downloader_config_gate)?;
        self.resolve_downloader_locked(selected)
    }
    pub(super) fn resolve_downloader_locked(&self, selected: Option<&str>) -> Result<Connection> {
        let inherited: Option<String> = self.db.get("downloader_default", "main")?.flatten();
        let selected = selected.or(inherited.as_deref()).filter(|v| *v != LEGACY);
        let mut settings = self.settings()?;
        let Some(selected) = selected else {
            let key = match settings.downloader_kind {
                DownloaderKind::Qbittorrent => "qbittorrent_password",
                DownloaderKind::Transmission => "transmission_password",
                DownloaderKind::Rtorrent => "rtorrent_password",
            };
            return Ok(Connection {
                id: None,
                settings,
                revision: None,
                credential_key: key.into(),
            });
        };
        let saved = self.saved_downloader(selected)?;
        if !saved.config.enabled {
            return Err(error("downloader_disabled"));
        }
        settings.downloader_kind = saved.config.kind;
        match saved.config.kind {
            DownloaderKind::Qbittorrent => {
                settings.qbittorrent_url = saved.config.url;
                settings.qbittorrent_username = saved.config.username;
            }
            DownloaderKind::Transmission => {
                settings.transmission_url = saved.config.url;
                settings.transmission_username = saved.config.username;
            }
            DownloaderKind::Rtorrent => {
                settings.rtorrent_url = saved.config.url;
                settings.rtorrent_username = saved.config.username;
            }
        }
        settings.download_directory = saved.config.download_directory;
        settings.path_mappings = saved.config.path_mappings;
        Ok(Connection {
            id: Some(selected.into()),
            settings,
            revision: Some(saved.config.revision),
            credential_key: saved
                .credential_revision
                .map(|r| secret_key(selected, &r))
                .unwrap_or_default(),
        })
    }
    pub(crate) fn task_downloader(&self, task: &DownloadTask) -> Result<Connection> {
        self.resolve_downloader(Some(task.downloader_id.as_deref().unwrap_or(LEGACY)))
    }
    pub(crate) fn check_downloader(
        &self,
        selected: Option<&str>,
        connection: &Connection,
    ) -> Result<()> {
        if self.resolve_downloader(selected)?.account_key()? != connection.account_key()? {
            return Err(error("download_connection_changed"));
        }
        Ok(())
    }
    pub async fn test_downloader_connection(&self, selected: &str) -> Result<String> {
        let connection = self.resolve_downloader(Some(selected))?;
        self.downloader_connection(&connection)
            .await?
            .snapshot()
            .await?;
        self.check_downloader(Some(selected), &connection)?;
        Ok("Connection successful".into())
    }

    pub async fn downloader_statistics(&self) -> Result<Option<DownloaderStatistics>> {
        self.downloader_statistics_for(None).await
    }

    pub(crate) async fn downloader_statistics_for(
        &self,
        selected: Option<&str>,
    ) -> Result<Option<DownloaderStatistics>> {
        use futures_util::{stream, StreamExt};
        if let Some(selected) = selected {
            let (mut stats, connection) = self.downloader_statistics_on(selected).await?;
            if let Some(directory) = connection.settings.download_directory {
                stats.free_space = crate::db::run_blocking(move || {
                    Ok(super::space::free_space(vec![(
                        directory,
                        connection.settings.path_mappings,
                    )]))
                })
                .await?;
            }
            return Ok(Some(stats));
        }
        let mut targets = Vec::new();
        if !self.settings()?.downloader_url().is_empty() {
            targets.push(LEGACY.to_owned());
        }
        for saved in self.db.list::<Saved>("downloader_connections")? {
            if saved.config.enabled {
                targets.push(saved.config.id);
            }
        }
        let mut requests = Vec::new();
        for target in &targets {
            requests.push(self.downloader_statistics_on(target));
        }
        let mut results = stream::iter(requests).buffer_unordered(4);
        let mut total = None;
        let mut directories = Vec::new();
        while let Some(result) = results.next().await {
            if let Ok((counts, connection)) = result {
                let stats = total.get_or_insert_with(DownloaderStatistics::default);
                stats.download_speed += counts.download_speed;
                stats.upload_speed += counts.upload_speed;
                stats.downloaded += counts.downloaded;
                stats.uploaded += counts.uploaded;
                if let Some(directory) = connection.settings.download_directory {
                    directories.push((directory, connection.settings.path_mappings));
                }
            }
        }
        if let Some(stats) = &mut total {
            stats.free_space =
                crate::db::run_blocking(move || Ok(super::space::free_space(directories))).await?;
        }
        Ok(total)
    }

    async fn downloader_statistics_on(
        &self,
        selected: &str,
    ) -> Result<(DownloaderStatistics, Connection)> {
        let connection = self.resolve_downloader(Some(selected))?;
        let counts = self
            .downloader_connection(&connection)
            .await?
            .transfer_statistics()
            .await?;
        self.check_downloader(Some(selected), &connection)?;
        Ok((counts, connection))
    }
}
