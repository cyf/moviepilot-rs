//! Remote connections and revision-checked file operations.
mod alipan;
mod alist;
mod listing;
mod rclone;
mod smb;
mod transfer;
mod u115;
use super::{
    filesystem, StorageCreateDirectoryRequest, StorageDeleteRequest, StorageDeleteReview,
    StorageEntry, StorageEntryKind, StorageFileDownload, StorageListRequest, StorageRenameRequest,
    StorageRoot, StorageRootKind,
};
use crate::{
    models::Job,
    providers::{checked, endpoint},
    service::{id, lock, now},
    AppError, Engine, Result,
};
pub(crate) use alipan::Runtime as AliPanRuntime;
pub use alipan::{AliPanAuthorization, AliPanAuthorizationStatus};
use base64::Engine as _;
use percent_encoding::percent_decode_str;
use reqwest::{header, Method, StatusCode};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use ts_rs::TS;
pub(crate) use u115::Pending as U115Pending;
use url::Url;

const MAX_CONNECTIONS: usize = 32;
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_ENTRIES: usize = 2_000;
const MAX_TREE_ENTRIES: usize = 20_000;
const MAX_TREE_DEPTH: usize = 32;
use super::INLINE_DOWNLOAD_LIMIT as MAX_DOWNLOAD_BYTES;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageConnectionConfig {
    pub id: String,
    pub revision: String,
    pub name: String,
    pub kind: String,
    pub url: String,
    /// A relative folder within the storage service, without a leading slash.
    pub base_path: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageConnectionCredentials {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageConnection {
    pub config: StorageConnectionConfig,
    pub credential_saved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StorageRemoteListRequest {
    pub connection_id: String,
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StorageRemoteFileDownloadRequest {
    pub connection_id: String,
    pub path: String,
    pub revision: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    config: StorageConnectionConfig,
    credential_revision: Option<String>,
}

fn error(code: &str, message: impl Into<String>) -> AppError {
    AppError::new(code, message)
}

fn credential_key(config: &StorageConnectionConfig, revision: &str) -> String {
    let namespace = if matches!(config.kind.as_str(), "alipan" | "u115") {
        "storage_alipan_credential"
    } else {
        "storage_webdav_credential"
    };
    format!("{namespace}:{}:{revision}", config.id)
}

fn remote_id(config: &StorageConnectionConfig) -> String {
    format!("{}:{}", config.kind, config.id)
}

fn root_location(config: &StorageConnectionConfig) -> String {
    if config.kind == "alipan" {
        format!("AliPan:/{}", config.base_path)
    } else if config.kind == "u115" {
        format!("115:/{}", config.base_path)
    } else if config.kind == "rclone" {
        format!("{}:{}", config.url, config.base_path)
    } else {
        format!("{}/{}", config.url.trim_end_matches('/'), config.base_path)
    }
}

pub(crate) fn is_remote_root(root_id: &str) -> bool {
    connection_id(root_id).is_ok()
}

fn normalize_path(path: &str) -> Result<String> {
    if path.len() > 4096 || path.starts_with('/') || path.contains('\\') {
        return Err(error(
            "storage_path",
            "Choose a relative path inside the storage root.",
        ));
    }
    let segments = path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    for segment in &segments {
        validate_segment(segment)?;
    }
    Ok(segments.join("/"))
}

fn validate_segment(value: &str) -> Result<()> {
    if value.is_empty()
        || matches!(value, "." | "..")
        || value
            .chars()
            .any(|value| value.is_control() || matches!(value, '/' | '\\'))
    {
        return Err(error(
            "storage_path",
            "The storage path contains an unsafe segment.",
        ));
    }
    Ok(())
}

fn base_url(config: &StorageConnectionConfig) -> Result<Url> {
    let mut url = Url::parse(&endpoint(&config.url, "")?)
        .map_err(|_| error("storage_connection_validation", "Enter a valid WebDAV URL."))?;
    let mut segments = decoded_segments(&url)?;
    segments.extend(
        config
            .base_path
            .split('/')
            .filter(|part| !part.is_empty())
            .map(str::to_owned),
    );
    {
        let mut path = url.path_segments_mut().map_err(|_| {
            error(
                "storage_connection_validation",
                "The WebDAV URL cannot be used.",
            )
        })?;
        path.clear();
        path.extend(segments.iter().map(String::as_str));
    }
    Ok(url)
}

fn remote_url(config: &StorageConnectionConfig, path: &str) -> Result<Url> {
    let mut url = base_url(config)?;
    let path = normalize_path(path)?;
    if !path.is_empty() {
        let mut segments = decoded_segments(&url)?;
        segments.extend(path.split('/').map(str::to_owned));
        let mut target = url.path_segments_mut().map_err(|_| {
            error(
                "storage_connection_validation",
                "The WebDAV URL cannot be used.",
            )
        })?;
        target.clear();
        target.extend(segments.iter().map(String::as_str));
    }
    Ok(url)
}

fn decoded_segments(url: &Url) -> Result<Vec<String>> {
    url.path_segments()
        .into_iter()
        .flatten()
        .filter(|value| !value.is_empty())
        .map(|value| {
            let decoded = percent_decode_str(value)
                .decode_utf8()
                .map_err(|_| error("storage_path", "The WebDAV path is not valid UTF-8."))?
                .into_owned();
            validate_segment(&decoded)?;
            Ok(decoded)
        })
        .collect()
}

fn credential(value: Option<&str>) -> Result<Option<StorageConnectionCredentials>> {
    value
        .filter(|value| !value.is_empty())
        .map(|value| {
            serde_json::from_str(value).map_err(|_| {
                error(
                    "storage_credentials",
                    "Saved storage credentials are invalid.",
                )
            })
        })
        .transpose()
}

async fn request_propfind(
    engine: &Engine,
    config: &StorageConnectionConfig,
    credentials: Option<&StorageConnectionCredentials>,
    path: &str,
    depth: &str,
) -> Result<Vec<listing::Entry>> {
    let mut url = remote_url(config, path)?;
    url.path_segments_mut()
        .map_err(|_| error("storage_path", "The WebDAV directory URL is invalid."))?
        .push("");
    let parse_base = base_url(config)?;
    let mut request = engine
        .http
        .request(Method::from_bytes(b"PROPFIND").expect("valid WebDAV method"), url.clone())
        .header("Depth", depth)
        .header("Content-Type", "application/xml; charset=utf-8")
        .body(
            r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/><d:getlastmodified/><d:getetag/><d:displayname/></d:prop></d:propfind>"#,
        );
    if let Some(credentials) = credentials {
        request = request.basic_auth(&credentials.username, Some(&credentials.password));
    }
    let response = request
        .send()
        .await
        .map_err(|_| error("storage_remote", "The WebDAV server could not be reached."))?;
    if response.status() != StatusCode::MULTI_STATUS {
        checked(response).await?;
        return Err(error(
            "storage_remote",
            "The WebDAV server did not return a directory response.",
        ));
    }
    let body = bounded_body(
        response,
        MAX_RESPONSE_BYTES as u64,
        error(
            "storage_remote_limit",
            "The WebDAV directory response is too large.",
        ),
    )
    .await?;
    listing::parse(&body, &parse_base, path, &config.revision)
}

async fn bounded_body(
    response: reqwest::Response,
    limit: u64,
    limit_error: AppError,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stream_body(response, limit, limit_error, &mut bytes).await?;
    Ok(bytes)
}

async fn stream_body(
    mut response: reqwest::Response,
    limit: u64,
    limit_error: AppError,
    output: &mut (impl AsyncWrite + Unpin),
) -> Result<u64> {
    if response.content_length().is_some_and(|size| size > limit) {
        return Err(limit_error);
    }
    let mut written = 0;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| error("storage_remote", "The storage response could not be read."))?
    {
        written += chunk.len() as u64;
        if written > limit {
            return Err(limit_error);
        }
        output.write_all(&chunk).await?;
    }
    Ok(written)
}

async fn remote_listing(
    engine: &Engine,
    config: &StorageConnectionConfig,
    credentials: Option<&StorageConnectionCredentials>,
    alist: Option<&alist::Session<'_>>,
    path: &str,
) -> Result<Vec<listing::Entry>> {
    if let Some(session) = alist {
        session.list(path).await
    } else if config.kind == "u115" {
        u115::Session::open(engine, config).await?.list(path).await
    } else if config.kind == "alipan" {
        alipan::Session::open(engine, config)
            .await?
            .list(path)
            .await
    } else if config.kind == "rclone" {
        rclone::Remote(config).list(path).await
    } else if config.kind == "smb" {
        smb::Session::open(config, credentials)
            .await?
            .list(path)
            .await
    } else {
        request_propfind(engine, config, credentials, path, "1").await
    }
}

fn connection_id(root_id: &str) -> Result<&str> {
    root_id
        .split_once(':')
        .filter(|(kind, id)| {
            matches!(
                *kind,
                "webdav" | "alist" | "alistgo" | "rclone" | "smb" | "alipan" | "u115"
            ) && !id.is_empty()
        })
        .map(|(_, id)| id)
        .ok_or_else(|| super::failure("storage_path"))
}

fn join_remote(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

fn resource_url(config: &StorageConnectionConfig, path: &str, collection: bool) -> Result<Url> {
    let mut url = remote_url(config, path)?;
    if collection {
        url.path_segments_mut()
            .map_err(|_| error("storage_path", "The WebDAV directory URL is invalid."))?
            .push("");
    }
    Ok(url)
}

fn strong_etag(etag: Option<&str>) -> Option<&str> {
    etag.filter(|etag| {
        etag.len() >= 2
            && etag.starts_with('"')
            && etag.ends_with('"')
            && etag[1..etag.len() - 1]
                .bytes()
                .all(|b| b == 0x21 || (0x23..=0x7e).contains(&b))
    })
}

fn authorize(
    mut request: reqwest::RequestBuilder,
    credentials: Option<&StorageConnectionCredentials>,
) -> reqwest::RequestBuilder {
    if let Some(credentials) = credentials {
        request = request.basic_auth(&credentials.username, Some(&credentials.password));
    }
    request
}

async fn locate_entry(
    engine: &Engine,
    config: &StorageConnectionConfig,
    credentials: Option<&StorageConnectionCredentials>,
    path: &str,
) -> Result<listing::Entry> {
    let path = normalize_path(path)?;
    if path.is_empty() {
        return Err(super::failure("storage_protected"));
    }
    let parent = path
        .rsplit_once('/')
        .map(|(parent, _)| parent)
        .unwrap_or_default();
    request_propfind(engine, config, credentials, parent, "1")
        .await?
        .into_iter()
        .find(|entry| entry.public.path == path)
        .ok_or_else(|| {
            error(
                "storage_remote_missing",
                "The remote entry no longer exists.",
            )
        })
}

#[derive(serde::Serialize)]
struct RemoteTreePart {
    path: String,
    revision: String,
    directory: bool,
    size: u64,
}

struct RemoteTree {
    revision: String,
    files: u32,
    directories: u32,
    bytes: f64,
    parts: Vec<RemoteTreePart>,
}

async fn remote_tree(
    engine: &Engine,
    config: &StorageConnectionConfig,
    credentials: Option<&StorageConnectionCredentials>,
    path: &str,
    flag: &AtomicBool,
    alist: Option<&alist::Session<'_>>,
) -> Result<RemoteTree> {
    if flag.load(Ordering::Relaxed) {
        return Err(AppError::new("cancelled", "The operation was cancelled."));
    }
    let mut smb = if config.kind == "smb" {
        Some(smb::Session::open(config, credentials).await?)
    } else {
        None
    };
    let alipan = if config.kind == "alipan" {
        Some(alipan::Session::open(engine, config).await?)
    } else {
        None
    };
    let u115 = if config.kind == "u115" {
        Some(u115::Session::open(engine, config).await?)
    } else {
        None
    };
    let mut parents = async |directory: &str| match alist {
        Some(session) => session.fresh_list(directory).await,
        None if config.kind == "rclone" => rclone::Remote(config).list(directory).await,
        None if config.kind == "smb" => smb.as_mut().expect("SMB session").list(directory).await,
        None if config.kind == "u115" => u115.as_ref().expect("115 session").list(directory).await,
        None if config.kind == "alipan" => {
            alipan
                .as_ref()
                .expect("AliPan session")
                .list(directory)
                .await
        }
        None => request_propfind(engine, config, credentials, directory, "1").await,
    };
    let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
    let target = parents(parent)
        .await?
        .into_iter()
        .find(|entry| entry.public.path == path)
        .ok_or_else(|| {
            error(
                "storage_remote_missing",
                "The remote entry no longer exists.",
            )
        })?;
    let mut parts = Vec::new();
    let mut files = 0_u32;
    let mut directories = 0_u32;
    let mut bytes = 0_f64;
    let mut queue = Vec::new();
    match target.public.kind {
        StorageEntryKind::File => {
            files = 1;
            bytes = target.public.size;
            parts.push(RemoteTreePart {
                path: target.public.path.clone(),
                revision: target.public.revision.clone(),
                directory: false,
                size: target.length.unwrap_or_default(),
            });
        }
        StorageEntryKind::Directory => {
            directories = 1;
            parts.push(RemoteTreePart {
                path: target.public.path.clone(),
                revision: target.public.revision.clone(),
                directory: true,
                size: 0,
            });
            queue.push(target.public.path.clone());
        }
        _ => {
            return Err(error(
                "storage_remote_file",
                "Only remote files and directories can be modified.",
            ))
        }
    }
    let mut depth = 0_usize;
    while !queue.is_empty() {
        depth += 1;
        if depth > MAX_TREE_DEPTH || parts.len() > MAX_TREE_ENTRIES {
            return Err(super::failure("storage_limit"));
        }
        if flag.load(Ordering::Relaxed) {
            return Err(AppError::new("cancelled", "The operation was cancelled."));
        }
        let mut next = Vec::new();
        for directory in queue {
            if flag.load(Ordering::Relaxed) {
                return Err(AppError::new("cancelled", "The operation was cancelled."));
            }
            let children = parents(&directory).await?;
            if parts.len() + children.len() > MAX_TREE_ENTRIES {
                return Err(super::failure("storage_limit"));
            }
            for child in children {
                let directory = matches!(child.public.kind, StorageEntryKind::Directory);
                if !matches!(
                    child.public.kind,
                    StorageEntryKind::Directory | StorageEntryKind::File
                ) {
                    return Err(super::failure("storage_link"));
                }
                parts.push(RemoteTreePart {
                    path: child.public.path.clone(),
                    revision: child.public.revision.clone(),
                    directory,
                    size: child.length.unwrap_or_default(),
                });
                if directory {
                    directories += 1;
                    next.push(child.public.path);
                } else if matches!(child.public.kind, StorageEntryKind::File) {
                    files += 1;
                    bytes += child.public.size;
                }
            }
        }
        queue = next;
    }
    parts.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(RemoteTree {
        revision: super::digest(&(&config.revision, path, &parts))?,
        files,
        directories,
        bytes,
        parts,
    })
}

async fn send_mutation(
    engine: &Engine,
    method: Method,
    url: Url,
    credentials: Option<&StorageConnectionCredentials>,
    headers: &[(&str, &str)],
) -> Result<reqwest::Response> {
    let mut request = engine.http.request(method, url);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    authorize(request, credentials)
        .send()
        .await
        .map_err(|_| error("storage_remote", "The WebDAV server could not be reached."))
}

impl Engine {
    fn saved_storage_connection(&self, id: &str) -> Result<Saved> {
        uuid::Uuid::parse_str(id).map_err(|_| {
            error(
                "storage_connection_missing",
                "The storage connection is missing.",
            )
        })?;
        self.db.get("storage_connections", id)?.ok_or_else(|| {
            error(
                "storage_connection_missing",
                "The storage connection is missing.",
            )
        })
    }

    fn storage_credentials(&self, saved: &Saved) -> Result<Option<StorageConnectionCredentials>> {
        let Some(revision) = saved.credential_revision.as_deref() else {
            return Ok(None);
        };
        let value = self.vault.get(&credential_key(&saved.config, revision))?;
        credential(Some(&value))
    }

    pub fn storage_connections(&self) -> Result<Vec<StorageConnection>> {
        let _gate = lock(&self.storage_config_gate)?;
        let mut result = self
            .db
            .list::<Saved>("storage_connections")?
            .into_iter()
            .map(|saved| {
                let credential_saved = saved
                    .credential_revision
                    .as_deref()
                    .and_then(|revision| {
                        self.vault
                            .get(&credential_key(&saved.config, revision))
                            .ok()
                    })
                    .is_some_and(|value| !value.is_empty());
                Ok(StorageConnection {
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

    pub(crate) fn storage_remote_roots(&self) -> Result<Vec<StorageRoot>> {
        let _gate = lock(&self.storage_config_gate)?;
        Ok(self
            .db
            .list::<Saved>("storage_connections")?
            .into_iter()
            .filter(|connection| connection.config.enabled)
            .map(|connection| StorageRoot {
                id: remote_id(&connection.config),
                kind: StorageRootKind::Remote,
                path: root_location(&connection.config),
                name: connection.config.name,
                available: true,
                revision: connection.config.revision,
                read_only: false,
            })
            .collect())
    }

    pub(crate) fn with_current_remote_root<T>(
        &self,
        root_id: &str,
        revision: &str,
        operation: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let _gate = lock(&self.storage_config_gate)?;
        let config = self
            .saved_storage_connection(connection_id(root_id)?)?
            .config;
        if !config.enabled || remote_id(&config) != root_id || config.revision != revision {
            return Err(error(
                "storage_changed",
                "Refresh the remote storage connection and try again.",
            ));
        }
        operation()
    }

    pub fn save_storage_connection(
        &self,
        config: StorageConnectionConfig,
        credentials: Option<StorageConnectionCredentials>,
    ) -> Result<StorageConnection> {
        if matches!(config.kind.as_str(), "alipan" | "u115") && credentials.is_some() {
            return Err(error(
                "storage_connection_validation",
                "Authorize this storage connection by QR code.",
            ));
        }
        self.save_storage_connection_inner(config, credentials)
    }

    pub(crate) fn reset_storage_authorization(
        &self,
        config: StorageConnectionConfig,
    ) -> Result<()> {
        if !matches!(config.kind.as_str(), "alipan" | "u115") {
            return Err(error(
                "storage_connection_validation",
                "Choose an AliPan or 115 connection.",
            ));
        }
        self.save_storage_connection_inner(
            config,
            Some(StorageConnectionCredentials {
                username: String::new(),
                password: String::new(),
            }),
        )?;
        Ok(())
    }

    fn save_storage_connection_inner(
        &self,
        mut config: StorageConnectionConfig,
        credentials: Option<StorageConnectionCredentials>,
    ) -> Result<StorageConnection> {
        let _gate = lock(&self.storage_config_gate)?;
        if config.name.trim().is_empty()
            || config.name.len() > 100
            || config.name.chars().any(char::is_control)
            || !matches!(
                config.kind.as_str(),
                "webdav" | "alist" | "alistgo" | "rclone" | "smb" | "alipan" | "u115"
            )
            || config.url.len() > 4096
            || config.base_path.len() > 1024
            || credentials.as_ref().is_some_and(|credentials| {
                credentials.username.len() > 256
                    || credentials.password.len() > 8192
                    || credentials.username.chars().any(char::is_control)
                    || credentials.password.chars().any(char::is_control)
            })
        {
            return Err(error(
                "storage_connection_validation",
                "Review the storage connection name, URL, path and credentials.",
            ));
        }
        if config.kind == "rclone" {
            config.url = config.url.trim().trim_end_matches(':').into();
            if !rclone::valid_remote(&config.url)
                || credentials
                    .as_ref()
                    .is_some_and(|value| !value.username.is_empty() || !value.password.is_empty())
            {
                return Err(error(
                    "storage_connection_validation",
                    "Enter an rclone remote name. Configure its credentials in rclone.",
                ));
            }
        } else if config.kind == "alipan" {
            alipan::validate_app_id(&config.url)?;
        } else if config.kind == "u115" {
            u115::validate_app_id(&config.url)?;
        } else if config.kind == "smb" {
            smb::target(&config.url)?;
        } else {
            endpoint(&config.url, "")?;
        }
        config.base_path = normalize_path(&config.base_path)?;
        if !matches!(config.kind.as_str(), "rclone" | "smb" | "alipan" | "u115") {
            base_url(&config)?;
        }
        config.name = config.name.trim().into();
        let all = self.db.list::<Saved>("storage_connections")?;
        if all.iter().any(|saved| {
            saved.config.id != config.id && saved.config.name.eq_ignore_ascii_case(&config.name)
        }) {
            return Err(error(
                "storage_connection_name",
                "Use a unique storage connection name.",
            ));
        }
        let old = if config.id.is_empty() {
            if !config.revision.is_empty() || all.len() >= MAX_CONNECTIONS {
                return Err(error(
                    "storage_connection_validation",
                    "Too many storage connections.",
                ));
            }
            config.id = id();
            None
        } else {
            let old = self.saved_storage_connection(&config.id)?;
            if old.config.revision != config.revision {
                return Err(error(
                    "storage_connection_changed",
                    "Refresh the storage connection before saving.",
                ));
            }
            if old.credential_revision.is_some()
                && credentials.is_none()
                && (old.config.url != config.url
                    || (old.config.base_path != config.base_path
                        && !matches!(config.kind.as_str(), "alipan" | "u115"))
                    || old.config.kind != config.kind)
            {
                return Err(error(
                    "storage_credential_target",
                    "Supply new credentials when changing the storage connection target.",
                ));
            }
            Some(old)
        };
        config.revision = id();
        let mut saved = Saved {
            config,
            credential_revision: old
                .as_ref()
                .and_then(|saved| saved.credential_revision.clone()),
        };
        if let Some(credentials) = credentials {
            saved.credential_revision =
                if credentials.username.is_empty() && credentials.password.is_empty() {
                    None
                } else {
                    let revision = id();
                    let key = credential_key(&saved.config, &revision);
                    self.db.put("storage_credentials", &key, &key)?;
                    self.vault
                        .set(&key, &serde_json::to_string(&credentials)?)?;
                    Some(revision)
                };
        }
        self.db
            .put("storage_connections", &saved.config.id, &saved)?;
        self.cleanup_storage_credentials()?;
        self.emit("storage_connections", "Storage connection saved");
        Ok(StorageConnection {
            config: saved.config,
            credential_saved: saved.credential_revision.is_some(),
        })
    }

    pub fn delete_storage_connection(&self, id: &str, revision: &str) -> Result<()> {
        let _gate = lock(&self.storage_config_gate)?;
        let saved = self.saved_storage_connection(id)?;
        if saved.config.revision != revision {
            return Err(error(
                "storage_connection_changed",
                "Refresh the storage connection before deleting.",
            ));
        }
        let root_id = remote_id(&saved.config);
        self.db.write_once(|tx| {
            tx.delete("storage_connections", id)?;
            tx.delete(crate::library::remote::INVENTORIES, &root_id)?;
            tx.delete(crate::library::remote::WATCHED, &root_id)
        })?;
        self.cleanup_storage_credentials()?;
        self.emit("storage_connections", "Storage connection removed");
        Ok(())
    }

    pub(crate) fn cleanup_storage_credentials(&self) -> Result<()> {
        let active = self
            .db
            .list::<Saved>("storage_connections")?
            .into_iter()
            .filter_map(|saved| {
                saved
                    .credential_revision
                    .map(|r| credential_key(&saved.config, &r))
            })
            .collect::<HashSet<_>>();
        for key in self.db.list::<String>("storage_credentials")? {
            if !active.contains(&key) && self.vault.set(&key, "").is_ok() {
                self.db.delete("storage_credentials", &key)?;
            }
        }
        Ok(())
    }

    fn remote_target(
        &self,
        id: &str,
    ) -> Result<(
        StorageConnectionConfig,
        Option<StorageConnectionCredentials>,
    )> {
        let _gate = lock(&self.storage_config_gate)?;
        let saved = self.saved_storage_connection(id)?;
        if !saved.config.enabled {
            return Err(error(
                "storage_connection_disabled",
                "Enable the storage connection first.",
            ));
        }
        let credentials = self.storage_credentials(&saved)?;
        Ok((saved.config, credentials))
    }

    pub(crate) async fn remote_storage_usage(&self, id: &str) -> Result<super::StorageUsage> {
        let (config, credentials) = self.remote_target(id)?;
        let (total, available) = match config.kind.as_str() {
            "smb" => {
                smb::Session::open(&config, credentials.as_ref())
                    .await?
                    .usage()
                    .await?
            }
            "rclone" => rclone::Remote(&config).usage().await?,
            "alipan" => alipan::Session::open(self, &config).await?.usage().await?,
            "u115" => u115::Session::open(self, &config).await?.usage().await?,
            _ => (0, 0),
        };
        self.validate_storage_connection(&config)?;
        Ok(super::StorageUsage {
            total: total as f64,
            available: available as f64,
        })
    }

    fn validate_storage_connection(&self, config: &StorageConnectionConfig) -> Result<()> {
        let _gate = lock(&self.storage_config_gate)?;
        if self.saved_storage_connection(&config.id)?.config.revision != config.revision {
            return Err(error(
                "storage_connection_changed",
                "The storage connection changed. Refresh and try again.",
            ));
        }
        Ok(())
    }

    async fn alist_session<'a>(
        &'a self,
        config: &'a StorageConnectionConfig,
        credentials: Option<&StorageConnectionCredentials>,
    ) -> Result<Option<alist::Session<'a>>> {
        if !matches!(config.kind.as_str(), "alist" | "alistgo") {
            Ok(None)
        } else {
            Ok(Some(alist::Session::open(self, config, credentials).await?))
        }
    }

    pub async fn test_storage_connection(&self, id: &str) -> Result<String> {
        let (config, credentials) = self.remote_target(id)?;
        if config.kind == "u115" {
            u115::Session::open(self, &config).await?.list("").await?;
            self.validate_storage_connection(&config)?;
            return Ok("115 connection succeeded.".into());
        }
        if config.kind == "alipan" {
            alipan::Session::open(self, &config).await?.list("").await?;
            self.validate_storage_connection(&config)?;
            return Ok("AliPan connection succeeded.".into());
        }
        if config.kind == "smb" {
            smb::Session::open(&config, credentials.as_ref())
                .await?
                .list("")
                .await?;
            self.validate_storage_connection(&config)?;
            return Ok("SMB connection succeeded.".into());
        }
        if config.kind == "rclone" {
            rclone::Remote(&config).list("").await?;
            self.validate_storage_connection(&config)?;
            return Ok("rclone connection succeeded.".into());
        }
        if config.kind == "webdav" {
            request_propfind(self, &config, credentials.as_ref(), "", "0").await?;
        } else {
            alist::Session::open(self, &config, credentials.as_ref())
                .await?
                .list("")
                .await?;
        }
        self.validate_storage_connection(&config)?;
        Ok(if config.kind == "webdav" {
            "WebDAV connection succeeded."
        } else {
            "AList connection succeeded."
        }
        .into())
    }

    pub async fn storage_remote_list(
        &self,
        request: StorageRemoteListRequest,
    ) -> Result<super::StoragePage> {
        let (config, credentials) = self.remote_target(&request.connection_id)?;
        let path = normalize_path(&request.path)?;
        let entries = if config.kind == "u115" {
            u115::Session::open(self, &config)
                .await?
                .list(&path)
                .await?
        } else if config.kind == "alipan" {
            alipan::Session::open(self, &config)
                .await?
                .list(&path)
                .await?
        } else if config.kind == "smb" {
            smb::Session::open(&config, credentials.as_ref())
                .await?
                .list(&path)
                .await?
        } else if config.kind == "rclone" {
            rclone::Remote(&config).list(&path).await?
        } else if config.kind == "webdav" {
            request_propfind(self, &config, credentials.as_ref(), &path, "1").await?
        } else {
            alist::Session::open(self, &config, credentials.as_ref())
                .await?
                .list(&path)
                .await?
        };
        self.validate_storage_connection(&config)?;
        Ok(super::StoragePage {
            root: StorageRoot {
                id: remote_id(&config),
                kind: StorageRootKind::Remote,
                path: root_location(&config),
                name: config.name,
                available: true,
                revision: config.revision,
                read_only: false,
            },
            path,
            entries: entries.into_iter().map(|entry| entry.public).collect(),
            truncated: false,
        })
    }

    pub(crate) async fn read_storage_remote_file(
        &self,
        request: StorageRemoteFileDownloadRequest,
        root_revision: Option<&str>,
        limit: u64,
    ) -> Result<(StorageEntry, Vec<u8>, String)> {
        let mut bytes = Vec::new();
        let (entry, _, kind) = self
            .stream_storage_remote_file(request, root_revision, limit, &mut bytes)
            .await?;
        Ok((entry, bytes, kind))
    }

    pub(crate) async fn stream_storage_remote_file(
        &self,
        request: StorageRemoteFileDownloadRequest,
        root_revision: Option<&str>,
        limit: u64,
        output: &mut (impl AsyncWrite + Unpin + Send),
    ) -> Result<(StorageEntry, u64, String)> {
        let (config, credentials) = self.remote_target(&request.connection_id)?;
        if root_revision.is_some_and(|revision| revision != config.revision) {
            return Err(super::failure("storage_changed"));
        }
        let path = normalize_path(&request.path)?;
        if path.is_empty() {
            return Err(super::failure("storage_path"));
        }
        let parent = path
            .rsplit_once('/')
            .map(|(parent, _)| parent)
            .unwrap_or_default();
        let alist = self.alist_session(&config, credentials.as_ref()).await?;
        let entry = remote_listing(self, &config, credentials.as_ref(), alist.as_ref(), parent)
            .await?
            .into_iter()
            .find(|entry| entry.public.path == path)
            .ok_or_else(|| {
                error(
                    "storage_remote_missing",
                    "The remote file no longer exists.",
                )
            })?;
        if !matches!(entry.public.kind, StorageEntryKind::File) {
            return Err(error(
                "storage_remote_file",
                "Choose a remote file to open.",
            ));
        }
        if entry.public.revision != request.revision {
            return Err(super::failure("storage_changed"));
        }
        if entry.length.is_some_and(|length| length > limit) {
            return Err(super::failure(if limit == MAX_DOWNLOAD_BYTES {
                "storage_download_size"
            } else {
                "storage_size"
            }));
        }
        let length_error = || {
            super::failure(if limit == MAX_DOWNLOAD_BYTES {
                "storage_download_size"
            } else if limit == super::MAX_EXPORT_BYTES {
                "storage_export_size"
            } else {
                "storage_size"
            })
        };
        let written = if config.kind == "smb" {
            smb::Session::open(&config, credentials.as_ref())
                .await?
                .download(&path, limit, length_error(), output)
                .await?
        } else if config.kind == "rclone" {
            rclone::Remote(&config)
                .download(&path, limit, length_error(), output)
                .await?
        } else {
            let response = if config.kind == "u115" {
                u115::Session::open(self, &config)
                    .await?
                    .download(&path, &entry.public.revision)
                    .await?
            } else if config.kind == "alipan" {
                alipan::Session::open(self, &config)
                    .await?
                    .download(&path, &entry.public.revision)
                    .await?
            } else if let Some(session) = &alist {
                session.download(&path).await?
            } else {
                let mut get = self
                    .http
                    .get(remote_url(&config, &path)?)
                    .header(header::ACCEPT_ENCODING, "identity");
                // If-Match requires a strong validator. Weak/missing validators fall
                // back to matching the complete DAV snapshot before and after reading.
                let strong_etag = entry.etag.as_deref().filter(|etag| {
                    etag.len() >= 2
                        && etag.starts_with('"')
                        && etag.ends_with('"')
                        && etag[1..etag.len() - 1]
                            .bytes()
                            .all(|b| b == 0x21 || (0x23..=0x7e).contains(&b))
                });
                if let Some(etag) = strong_etag {
                    get = get.header(header::IF_MATCH, etag);
                }
                if let Some(credentials) = &credentials {
                    get = get.basic_auth(&credentials.username, Some(&credentials.password));
                }
                get.send()
                    .await
                    .map_err(|_| error("storage_remote", "The WebDAV file could not be fetched."))?
            };
            if response.status() == StatusCode::PRECONDITION_FAILED {
                return Err(super::failure("storage_changed"));
            }
            let response = checked(response).await?;
            if response.status() != StatusCode::OK {
                return Err(error(
                    "storage_remote",
                    "The storage server did not return a complete file.",
                ));
            }
            if let (Some(expected), Some(actual)) =
                (entry.etag.as_deref(), response.headers().get(header::ETAG))
            {
                if actual.to_str().ok() != Some(expected) {
                    return Err(super::failure("storage_changed"));
                }
            }
            if response
                .content_length()
                .is_some_and(|length| length > limit)
            {
                return Err(super::failure(if limit == MAX_DOWNLOAD_BYTES {
                    "storage_download_size"
                } else {
                    "storage_size"
                }));
            }
            stream_body(response, limit, length_error(), output).await?
        };
        if entry.length.is_some_and(|length| length != written) {
            return Err(super::failure("storage_changed"));
        }
        let current =
            remote_listing(self, &config, credentials.as_ref(), alist.as_ref(), parent).await?;
        if !current.iter().any(|current| {
            current.public.path == path && current.public.revision == request.revision
        }) {
            return Err(super::failure("storage_changed"));
        }
        self.validate_storage_connection(&config)?;
        Ok((entry.public, written, config.kind))
    }

    pub async fn download_storage_remote_file(
        &self,
        request: StorageRemoteFileDownloadRequest,
    ) -> Result<StorageFileDownload> {
        let (entry, bytes, _) = self
            .read_storage_remote_file(request, None, MAX_DOWNLOAD_BYTES)
            .await?;
        Ok(StorageFileDownload {
            name: entry.name.clone(),
            mime_type: super::mime_type(&entry.name),
            data: base64::engine::general_purpose::STANDARD.encode(&bytes),
            size: bytes.len() as u64,
            revision: entry.revision,
        })
    }

    pub async fn preview_storage_remote_image(
        &self,
        request: super::StorageImagePreviewRequest,
    ) -> Result<super::StorageImagePreview> {
        let connection_id = connection_id(&request.root_id)?;
        if !matches!(
            super::mime_type(&request.path).as_str(),
            "image/jpeg" | "image/png"
        ) {
            return Err(super::failure("storage_image"));
        }
        let (entry, bytes, _) = self
            .read_storage_remote_file(
                StorageRemoteFileDownloadRequest {
                    connection_id: connection_id.into(),
                    path: request.path,
                    revision: request.revision,
                },
                Some(&request.root_revision),
                4 * 1024 * 1024,
            )
            .await?;
        super::image_preview(&bytes, &entry.name, entry.revision)
    }

    pub async fn create_storage_remote_directory(
        &self,
        request: StorageCreateDirectoryRequest,
    ) -> Result<()> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another filesystem operation is running."))?;
        self.create_storage_remote_directory_locked(request).await
    }

    pub(super) async fn create_storage_remote_directory_locked(
        &self,
        request: StorageCreateDirectoryRequest,
    ) -> Result<()> {
        let connection_id = connection_id(&request.root_id)?;
        filesystem::name(&request.name)?;
        let (config, credentials) = self.remote_target(connection_id)?;
        if config.revision != request.root_revision {
            return Err(super::failure("storage_changed"));
        }
        let parent = normalize_path(&request.path)?;
        let target = join_remote(&parent, &request.name);
        if config.kind == "u115" {
            u115::Session::open(self, &config)
                .await?
                .mkdir(&parent, &request.name)
                .await?;
            self.validate_storage_connection(&config)?;
            self.emit("storage", "Remote directory created");
            return Ok(());
        }
        if config.kind == "alipan" {
            alipan::Session::open(self, &config)
                .await?
                .mkdir(self, &parent, &request.name)
                .await?;
            self.validate_storage_connection(&config)?;
            self.emit("storage", "Remote directory created");
            return Ok(());
        }
        if config.kind == "smb" {
            let mut session = smb::Session::open(&config, credentials.as_ref()).await?;
            self.validate_storage_connection(&config)?;
            session.mkdir(&target).await?;
            self.validate_storage_connection(&config)?;
            self.emit("storage", "Remote directory created");
            return Ok(());
        }
        if config.kind == "rclone" {
            let remote = rclone::Remote(&config);
            if remote
                .list(&parent)
                .await?
                .iter()
                .any(|entry| entry.public.name.eq_ignore_ascii_case(&request.name))
            {
                return Err(super::failure("storage_exists"));
            }
            self.validate_storage_connection(&config)?;
            remote.mutate("mkdir", &[], &[&target]).await?;
            self.validate_storage_connection(&config)?;
            self.emit("storage", "Remote directory created");
            return Ok(());
        }
        if let Some(session) = self.alist_session(&config, credentials.as_ref()).await? {
            let siblings = session.fresh_list(&parent).await?;
            if siblings
                .iter()
                .any(|entry| entry.public.name.eq_ignore_ascii_case(&request.name))
            {
                return Err(super::failure("storage_exists"));
            }
            self.validate_storage_connection(&config)?;
            session.mkdir(&target).await?;
            self.validate_storage_connection(&config)?;
            self.emit("storage", "Remote directory created");
            return Ok(());
        }
        // Confirm the parent collection still exists under this connection revision.
        request_propfind(self, &config, credentials.as_ref(), &parent, "1").await?;
        let response = send_mutation(
            self,
            Method::from_bytes(b"MKCOL").expect("valid WebDAV method"),
            resource_url(&config, &target, true)?,
            credentials.as_ref(),
            &[],
        )
        .await?;
        match response.status() {
            StatusCode::CREATED | StatusCode::OK => {}
            StatusCode::METHOD_NOT_ALLOWED | StatusCode::CONFLICT => {
                return Err(super::failure("storage_exists"));
            }
            _ => {
                checked(response).await?;
                return Err(error(
                    "storage_remote",
                    "The WebDAV server could not create the directory.",
                ));
            }
        }
        self.validate_storage_connection(&config)?;
        self.emit("storage", "Remote directory created");
        Ok(())
    }

    pub async fn rename_storage_remote_entry(&self, request: StorageRenameRequest) -> Result<()> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another filesystem operation is running."))?;
        self.rename_storage_remote_entry_locked(request).await
    }

    pub(crate) async fn rename_storage_remote_entry_locked(
        &self,
        request: StorageRenameRequest,
    ) -> Result<()> {
        let connection_id = connection_id(&request.root_id)?;
        filesystem::name(&request.name)?;
        let (config, credentials) = self.remote_target(connection_id)?;
        if config.revision != request.root_revision {
            return Err(super::failure("storage_changed"));
        }
        let path = normalize_path(&request.path)?;
        if path.is_empty() {
            return Err(super::failure("storage_protected"));
        }
        if config.kind == "u115" {
            u115::Session::open(self, &config)
                .await?
                .rename(&path, &request.revision, &request.name)
                .await?;
            self.validate_storage_connection(&config)?;
            self.emit("storage", "Remote entry renamed");
            return Ok(());
        }
        if config.kind == "alipan" {
            alipan::Session::open(self, &config)
                .await?
                .rename(self, &path, &request.revision, &request.name)
                .await?;
            self.validate_storage_connection(&config)?;
            self.emit("storage", "Remote entry renamed");
            return Ok(());
        }
        if config.kind == "smb" {
            let mut session = smb::Session::open(&config, credentials.as_ref()).await?;
            let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
            let entries = session.list(parent).await?;
            let entry = entries
                .iter()
                .find(|entry| {
                    entry.public.path == path && entry.public.revision == request.revision
                })
                .ok_or_else(|| super::failure("storage_changed"))?;
            let directory = match entry.public.kind {
                StorageEntryKind::Directory => true,
                StorageEntryKind::File => false,
                _ => return Err(super::failure("storage_link")),
            };
            if entry.public.name == request.name {
                return Ok(());
            }
            self.validate_storage_connection(&config)?;
            session
                .rename(&path, &join_remote(parent, &request.name), directory)
                .await?;
            self.validate_storage_connection(&config)?;
            self.emit("storage", "Remote entry renamed");
            return Ok(());
        }
        if config.kind == "rclone" {
            let remote = rclone::Remote(&config);
            let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
            let siblings = remote.list(parent).await?;
            let entry = siblings
                .iter()
                .find(|entry| {
                    entry.public.path == path && entry.public.revision == request.revision
                })
                .ok_or_else(|| super::failure("storage_changed"))?;
            if entry.public.name == request.name {
                return Ok(());
            }
            if siblings
                .iter()
                .any(|entry| entry.public.name.eq_ignore_ascii_case(&request.name))
            {
                return Err(super::failure("storage_exists"));
            }
            let destination = join_remote(parent, &request.name);
            self.validate_storage_connection(&config)?;
            remote
                .mutate(
                    "moveto",
                    &["--immutable", "--ignore-existing"],
                    &[&path, &destination],
                )
                .await?;
            let siblings = remote.list(parent).await?;
            if siblings.iter().any(|entry| entry.public.path == path)
                || !siblings
                    .iter()
                    .any(|entry| entry.public.path == destination)
            {
                return Err(super::failure("storage_changed"));
            }
            self.validate_storage_connection(&config)?;
            self.emit("storage", "Remote entry renamed");
            return Ok(());
        }
        if let Some(session) = self.alist_session(&config, credentials.as_ref()).await? {
            let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
            let siblings = session.fresh_list(parent).await?;
            let entry = siblings
                .iter()
                .find(|entry| entry.public.path == path)
                .ok_or_else(|| {
                    error(
                        "storage_remote_missing",
                        "The remote entry no longer exists.",
                    )
                })?;
            if entry.public.revision != request.revision {
                return Err(super::failure("storage_changed"));
            }
            if entry.public.name == request.name {
                return Ok(());
            }
            if siblings.iter().any(|other| {
                other.public.path != path && other.public.name.eq_ignore_ascii_case(&request.name)
            }) {
                return Err(super::failure("storage_exists"));
            }
            self.validate_storage_connection(&config)?;
            session.rename(&path, &request.name).await?;
            self.validate_storage_connection(&config)?;
            self.emit("storage", "Remote entry renamed");
            return Ok(());
        }
        let entry = locate_entry(self, &config, credentials.as_ref(), &path).await?;
        if entry.public.revision != request.revision {
            return Err(super::failure("storage_changed"));
        }
        let parent = path
            .rsplit_once('/')
            .map(|(parent, _)| parent)
            .unwrap_or_default();
        let destination_path = join_remote(parent, &request.name);
        if destination_path == path {
            return Ok(());
        }
        if request_propfind(self, &config, credentials.as_ref(), parent, "1")
            .await?
            .iter()
            .any(|entry| entry.public.path == destination_path)
        {
            return Err(super::failure("storage_exists"));
        }
        let collection = matches!(entry.public.kind, StorageEntryKind::Directory);
        let destination = resource_url(&config, &destination_path, collection)?;
        let mut headers = vec![("Destination", destination.as_str()), ("Overwrite", "F")];
        let etag = strong_etag(entry.etag.as_deref()).map(|etag| ("If-Match", etag));
        if let Some(header) = &etag {
            headers.push(*header);
        }
        let response = send_mutation(
            self,
            Method::from_bytes(b"MOVE").expect("valid WebDAV method"),
            resource_url(&config, &path, collection)?,
            credentials.as_ref(),
            &headers,
        )
        .await?;
        match response.status() {
            StatusCode::CREATED | StatusCode::NO_CONTENT | StatusCode::OK => {}
            StatusCode::PRECONDITION_FAILED | StatusCode::CONFLICT => {
                return Err(super::failure("storage_changed"));
            }
            _ => {
                checked(response).await?;
                return Err(error(
                    "storage_remote",
                    "The WebDAV server could not rename the entry.",
                ));
            }
        }
        self.validate_storage_connection(&config)?;
        self.emit("storage", "Remote entry renamed");
        Ok(())
    }

    pub async fn preview_storage_remote_delete(
        &self,
        request: StorageListRequest,
    ) -> Result<StorageDeleteReview> {
        let connection_id = connection_id(&request.root_id)?;
        let (config, credentials) = self.remote_target(connection_id)?;
        let path = normalize_path(&request.path)?;
        if path.is_empty() {
            return Err(super::failure("storage_protected"));
        }
        let session = self.alist_session(&config, credentials.as_ref()).await?;
        let tree = remote_tree(
            self,
            &config,
            credentials.as_ref(),
            &path,
            &AtomicBool::new(false),
            session.as_ref(),
        )
        .await?;
        self.validate_storage_connection(&config)?;
        Ok(StorageDeleteReview {
            root_id: remote_id(&config),
            root_revision: config.revision,
            path,
            revision: tree.revision,
            files: tree.files,
            directories: tree.directories,
            bytes: tree.bytes,
            created_at: now(),
        })
    }

    pub fn delete_storage_remote_entry(
        self: &Arc<Self>,
        request: StorageDeleteRequest,
    ) -> Result<Job> {
        if !request.confirmed || request.revision.is_empty() {
            return Err(super::failure("storage_confirmation"));
        }
        let connection_id = connection_id(&request.root_id)?.to_owned();
        let path = normalize_path(&request.path)?;
        if path.is_empty() {
            return Err(super::failure("storage_protected"));
        }
        let permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another filesystem operation is running."))?;
        let job = self.job("storage_delete", &path)?;
        if let Err(error) = self.db.put("storage_deletions", &job.id, &request) {
            let _ = self.finish(job, &Err(error.clone()));
            return Err(error);
        }
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let running = job.clone();
        tokio::spawn(async move {
            let _cancel_on_drop = super::CancelOnDrop(flag.clone());
            let _permit = permit;
            let result = async {
                if flag.load(Ordering::Relaxed) {
                    return Err(AppError::new("cancelled", "The operation was cancelled."));
                }
                let (config, credentials) = engine.remote_target(&connection_id)?;
                if config.revision != request.root_revision {
                    return Err(super::failure("storage_changed"));
                }
                let session = engine.alist_session(&config, credentials.as_ref()).await?;
                let tree = remote_tree(
                    &engine,
                    &config,
                    credentials.as_ref(),
                    &path,
                    &flag,
                    session.as_ref(),
                )
                .await?;
                if tree.revision != request.revision {
                    return Err(super::failure("storage_changed"));
                }
                if config.kind == "u115" {
                    let target = tree
                        .parts
                        .iter()
                        .find(|entry| entry.path == path)
                        .ok_or_else(|| super::failure("storage_changed"))?;
                    u115::Session::open(&engine, &config)
                        .await?
                        .delete(&path, &target.revision, &flag)
                        .await?;
                    engine.validate_storage_connection(&config)?;
                    engine.emit("storage", "Reviewed remote entry deleted");
                    return Ok(());
                }
                if config.kind == "alipan" {
                    let target = tree
                        .parts
                        .iter()
                        .find(|entry| entry.path == path)
                        .ok_or_else(|| super::failure("storage_changed"))?;
                    alipan::Session::open(&engine, &config)
                        .await?
                        .trash(&engine, &path, &target.revision, &flag)
                        .await?;
                    engine.validate_storage_connection(&config)?;
                    engine.emit("storage", "Reviewed remote entry moved to the recycle bin");
                    return Ok(());
                }
                if config.kind == "smb" {
                    let mut session = smb::Session::open(&config, credentials.as_ref()).await?;
                    for entry in tree.parts.iter().rev() {
                        if flag.load(Ordering::Relaxed) {
                            return Err(AppError::new("cancelled", "The operation was cancelled."));
                        }
                        engine.validate_storage_connection(&config)?;
                        if !entry.directory {
                            let parent =
                                entry.path.rsplit_once('/').map_or("", |(parent, _)| parent);
                            if !session.list(parent).await?.iter().any(|current| {
                                current.public.path == entry.path
                                    && current.public.revision == entry.revision
                            }) {
                                return Err(super::failure("storage_changed"));
                            }
                        }
                        session.remove(&entry.path, entry.directory).await?;
                    }
                    engine.validate_storage_connection(&config)?;
                    engine.emit("storage", "Reviewed remote entry deleted");
                    return Ok(());
                }
                if config.kind == "rclone" {
                    let remote = rclone::Remote(&config);
                    for entry in tree.parts.iter().rev() {
                        if flag.load(Ordering::Relaxed) {
                            return Err(AppError::new("cancelled", "The operation was cancelled."));
                        }
                        engine.validate_storage_connection(&config)?;
                        if entry.directory {
                            remote.mutate("rmdir", &[], &[&entry.path]).await?;
                        } else {
                            let parent =
                                entry.path.rsplit_once('/').map_or("", |(parent, _)| parent);
                            if !remote.list(parent).await?.iter().any(|current| {
                                current.public.path == entry.path
                                    && current.public.revision == entry.revision
                            }) {
                                return Err(super::failure("storage_changed"));
                            }
                            remote.mutate("deletefile", &[], &[&entry.path]).await?;
                        }
                    }
                    engine.validate_storage_connection(&config)?;
                    engine.emit("storage", "Reviewed remote entry deleted");
                    return Ok(());
                }
                if let Some(session) = session {
                    if flag.load(Ordering::Relaxed) {
                        return Err(AppError::new("cancelled", "The operation was cancelled."));
                    }
                    engine.validate_storage_connection(&config)?;
                    session.remove(&path).await?;
                    engine.validate_storage_connection(&config)?;
                    engine.emit("storage", "Reviewed remote entry deleted");
                    return Ok(());
                }
                let entry = locate_entry(&engine, &config, credentials.as_ref(), &path).await?;
                let collection = matches!(entry.public.kind, StorageEntryKind::Directory);
                let mut headers = Vec::new();
                let etag = strong_etag(entry.etag.as_deref()).map(|etag| ("If-Match", etag));
                if let Some(header) = &etag {
                    headers.push(*header);
                }
                let response = send_mutation(
                    &engine,
                    Method::DELETE,
                    resource_url(&config, &path, collection)?,
                    credentials.as_ref(),
                    &headers,
                )
                .await?;
                match response.status() {
                    StatusCode::NO_CONTENT | StatusCode::OK => {}
                    StatusCode::PRECONDITION_FAILED => {
                        return Err(super::failure("storage_changed"));
                    }
                    StatusCode::NOT_FOUND => {
                        return Err(error(
                            "storage_remote_missing",
                            "The remote entry no longer exists.",
                        ));
                    }
                    _ => {
                        checked(response).await?;
                        return Err(error(
                            "storage_remote",
                            "The WebDAV server could not delete the entry.",
                        ));
                    }
                }
                engine.validate_storage_connection(&config)?;
                engine.emit("storage", "Reviewed remote entry deleted");
                Ok(())
            }
            .await;
            let latest = engine
                .db
                .get::<Job>("jobs", &running.id)
                .ok()
                .flatten()
                .unwrap_or(running);
            if let Err(error) = engine.finish(latest.clone(), &result) {
                tracing::error!(code=%error.code, "Remote storage deletion result could not be persisted");
            }
            if let Ok(mut cancellations) = lock(&engine.cancellations) {
                cancellations.remove(&latest.id);
            }
        });
        Ok(job)
    }
}
