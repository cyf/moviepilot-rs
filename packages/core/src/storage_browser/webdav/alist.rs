use super::{
    bounded_body, checked, endpoint, error, join_remote, listing::Entry, validate_segment,
    StorageConnectionConfig, StorageConnectionCredentials, StorageEntry, StorageEntryKind,
    MAX_ENTRIES, MAX_RESPONSE_BYTES,
};
use crate::{
    storage_browser::{digest, failure, transfer::check_cancelled},
    AppError, Engine, Result,
};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use reqwest::{
    header::{self, HeaderValue},
    Body, Response,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashSet, sync::atomic::AtomicBool, time::Duration};
use url::Url;

const PAGE_SIZE: usize = 500;

#[derive(Deserialize)]
struct Envelope {
    code: u16,
    data: Option<Value>,
}

#[derive(Deserialize)]
struct Page {
    content: Option<Vec<Item>>,
    total: usize,
    filtered_total: Option<usize>,
}

#[derive(Deserialize)]
struct Item {
    name: String,
    is_dir: bool,
    size: Option<u64>,
    modified: Option<String>,
    created: Option<String>,
    hash_info: Option<Value>,
}

pub(super) struct Session<'a> {
    engine: &'a Engine,
    config: &'a StorageConnectionConfig,
    token: Option<HeaderValue>,
}

fn invalid() -> AppError {
    error(
        "storage_remote",
        "The AList service returned an invalid response.",
    )
}

impl<'a> Session<'a> {
    pub(super) async fn open(
        engine: &'a Engine,
        config: &'a StorageConnectionConfig,
        credentials: Option<&StorageConnectionCredentials>,
    ) -> Result<Self> {
        let mut session = Self {
            engine,
            config,
            token: None,
        };
        if let Some(credentials) = credentials {
            let data = session.post("api/auth/login", json!(credentials)).await?;
            let token = data["token"]
                .as_str()
                .filter(|token| !token.is_empty())
                .ok_or_else(invalid)?;
            let mut token = HeaderValue::from_str(token).map_err(|_| invalid())?;
            token.set_sensitive(true);
            session.token = Some(token);
        }
        Ok(session)
    }

    async fn post(&self, route: &str, body: Value) -> Result<Value> {
        let mut request = self
            .engine
            .http
            .post(endpoint(&self.config.url, route)?)
            .json(&body);
        if let Some(token) = &self.token {
            request = request.header(header::AUTHORIZATION, token);
        }
        let response = request.send().await.map_err(|_| {
            AppError::retryable("storage_remote", "The AList service could not be reached.")
        })?;
        Self::response(response).await
    }

    async fn response(response: Response) -> Result<Value> {
        let response = checked(response).await?;
        let bytes = bounded_body(response, MAX_RESPONSE_BYTES as u64, invalid()).await?;
        let envelope: Envelope = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        match envelope.code {
            200 => Ok(envelope.data.unwrap_or(Value::Null)),
            401 | 403 => Err(error("authentication", "The AList service refused access.")),
            404 => Err(error(
                "storage_remote_missing",
                "The remote entry no longer exists.",
            )),
            _ => Err(error(
                "storage_remote",
                "The AList service could not complete the request.",
            )),
        }
    }

    fn absolute_path(&self, path: &str) -> String {
        if path.is_empty() {
            format!("/{}", self.config.base_path)
        } else {
            format!("/{}", join_remote(&self.config.base_path, path))
        }
    }

    pub(super) async fn list(&self, path: &str) -> Result<Vec<Entry>> {
        self.list_directory(path, false).await
    }

    pub(super) async fn fresh_list(&self, path: &str) -> Result<Vec<Entry>> {
        self.list_directory(path, true).await
    }

    async fn list_directory(&self, path: &str, refresh: bool) -> Result<Vec<Entry>> {
        let mut entries = Vec::new();
        let mut names = HashSet::new();
        let mut expected_total = None;
        let absolute = self.absolute_path(path);
        for page in 1..=20 {
            let data = self
                .post(
                    "api/fs/list",
                    json!({
                    "path": absolute, "page": page, "per_page": PAGE_SIZE, "refresh": refresh,
                    }),
                )
                .await?;
            let data: Page = serde_json::from_value(data).map_err(|_| invalid())?;
            let total = data.filtered_total.unwrap_or(data.total);
            if total > MAX_ENTRIES {
                return Err(error(
                    "storage_remote_limit",
                    "The AList directory has too many entries.",
                ));
            }
            if expected_total
                .replace(total)
                .is_some_and(|expected| expected != total)
            {
                return Err(super::super::failure("storage_changed"));
            }
            let items = data.content.unwrap_or_default();
            if (items.is_empty() && entries.len() < total) || entries.len() + items.len() > total {
                return Err(invalid());
            }
            for item in items {
                validate_segment(&item.name)?;
                if !names.insert(item.name.clone()) {
                    return Err(super::super::failure("storage_changed"));
                }
                let path = join_remote(path, &item.name);
                let length = item.size.filter(|_| !item.is_dir);
                let revision = digest(&(
                    &self.config.revision,
                    &path,
                    item.is_dir,
                    length,
                    &item.modified,
                    &item.created,
                    &item.hash_info,
                ))?;
                let modified_at = item
                    .modified
                    .as_deref()
                    .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
                    .map(|value| value.with_timezone(&chrono::Utc).to_rfc3339());
                entries.push(Entry {
                    public: StorageEntry {
                        path,
                        hidden: item.name.starts_with('.'),
                        name: item.name,
                        kind: if item.is_dir {
                            StorageEntryKind::Directory
                        } else {
                            StorageEntryKind::File
                        },
                        size: length.unwrap_or_default() as f64,
                        modified_at,
                        revision,
                    },
                    etag: None,
                    length,
                });
            }
            if entries.len() == total {
                entries.sort_by_key(|entry| {
                    (
                        !matches!(entry.public.kind, StorageEntryKind::Directory),
                        entry.public.name.to_lowercase(),
                        entry.public.name.clone(),
                    )
                });
                return Ok(entries);
            }
        }
        Err(error(
            "storage_remote_limit",
            "The AList directory has too many pages.",
        ))
    }

    pub(super) async fn mkdir(&self, path: &str) -> Result<()> {
        self.post("api/fs/mkdir", json!({ "path": self.absolute_path(path) }))
            .await?;
        Ok(())
    }

    pub(super) async fn rename(&self, path: &str, name: &str) -> Result<()> {
        self.post("api/fs/rename", json!({
            "path": self.absolute_path(path), "name": name, "overwrite": false, "follow_seed": false,
        })).await?;
        Ok(())
    }

    pub(super) async fn remove(&self, path: &str) -> Result<()> {
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        self.post(
            "api/fs/remove",
            json!({
                "dir": self.absolute_path(parent), "names": [name], "follow_seed": false,
            }),
        )
        .await?;
        Ok(())
    }

    pub(super) async fn move_file(
        &self,
        path: &str,
        revision: &str,
        directory: &str,
        name: &str,
    ) -> Result<()> {
        let (parent, old_name) = path.rsplit_once('/').unwrap_or(("", path));
        let source = self.fresh_list(parent).await?;
        if !source
            .iter()
            .any(|entry| entry.public.path == path && entry.public.revision == revision)
        {
            return Err(super::super::failure("storage_changed"));
        }
        if parent != directory
            && self
                .fresh_list(directory)
                .await?
                .iter()
                .any(|entry| entry.public.name == name)
        {
            return Err(super::super::failure("storage_exists"));
        }
        self.engine.validate_storage_connection(self.config)?;
        if old_name != name {
            if source
                .iter()
                .any(|entry| entry.public.path != path && entry.public.name == name)
            {
                return Err(super::super::failure("storage_exists"));
            }
            self.rename(path, name).await?;
        }
        if parent != directory {
            self.post(
                "api/fs/move",
                json!({
                    "src_dir": self.absolute_path(parent), "dst_dir": self.absolute_path(directory),
                    "names": [name], "overwrite": false, "follow_seed": false,
                }),
            )
            .await?;
        }
        Ok(())
    }

    pub(super) async fn copy_file(
        &self,
        path: &str,
        revision: &str,
        directory: &str,
        name: &str,
        size: u64,
        cancelled: &AtomicBool,
    ) -> Result<()> {
        let (parent, old_name) = path.rsplit_once('/').unwrap_or(("", path));
        let source_matches = |entry: &Entry| {
            entry.public.path == path
                && entry.public.revision == revision
                && matches!(entry.public.kind, StorageEntryKind::File)
                && entry.length == Some(size)
        };
        if !self.fresh_list(parent).await?.iter().any(source_matches) {
            return Err(failure("storage_changed"));
        }
        check_cancelled(cancelled)?;
        let staging = join_remote(directory, &format!("mp-transfer-{}", crate::service::id()));
        self.mkdir(&staging).await?;
        if !self.fresh_list(&staging).await?.is_empty() {
            return Err(failure("storage_changed"));
        }
        self.engine.validate_storage_connection(self.config)?;
        check_cancelled(cancelled)?;
        self.post(
            "api/fs/copy",
            json!({
                "src_dir": self.absolute_path(parent), "dst_dir": self.absolute_path(&staging),
                "names": [old_name], "overwrite": false,
            }),
        )
        .await?;
        let copy = self
            .wait_for_copy(&staging, old_name, size, cancelled)
            .await?;
        if !self.fresh_list(parent).await?.iter().any(source_matches) {
            return Err(failure("storage_changed"));
        }
        check_cancelled(cancelled)?;
        self.move_file(&copy.public.path, &copy.public.revision, directory, name)
            .await?;
        self.wait_for_copy(directory, name, size, cancelled).await?;
        if self
            .fresh_list(&staging)
            .await
            .is_ok_and(|entries| entries.is_empty())
        {
            let _ = self.remove(&staging).await;
        }
        Ok(())
    }

    async fn wait_for_copy(
        &self,
        directory: &str,
        name: &str,
        size: u64,
        cancelled: &AtomicBool,
    ) -> Result<Entry> {
        for attempt in 0..10 {
            check_cancelled(cancelled)?;
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            if let Some(entry) = self
                .fresh_list(directory)
                .await?
                .into_iter()
                .find(|entry| entry.public.name == name)
            {
                if matches!(entry.public.kind, StorageEntryKind::File) && entry.length == Some(size)
                {
                    return Ok(entry);
                }
                return Err(failure("storage_changed"));
            }
        }
        Err(failure("storage_changed"))
    }

    pub(super) async fn upload(
        &self,
        path: &str,
        body: Body,
        size: u64,
        flag: &AtomicBool,
    ) -> Result<()> {
        let path = self.absolute_path(path);
        let mut request = self
            .engine
            .http
            .put(endpoint(&self.config.url, "api/fs/put")?)
            .timeout(Duration::from_secs(15 * 60))
            .header(
                "File-Path",
                utf8_percent_encode(&path, NON_ALPHANUMERIC).to_string(),
            )
            .header("As-Task", "false")
            .header("Overwrite", "false")
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, size)
            .body(body);
        if let Some(token) = &self.token {
            request = request.header(header::AUTHORIZATION, token);
        }
        Self::response(super::transfer::send_upload(request, flag).await?).await?;
        Ok(())
    }

    pub(super) async fn download(&self, path: &str) -> Result<reqwest::Response> {
        let data = self
            .post("api/fs/get", json!({ "path": self.absolute_path(path) }))
            .await?;
        let base = Url::parse(&endpoint(&self.config.url, "")?).map_err(|_| invalid())?;
        let url = match data["raw_url"].as_str().filter(|value| !value.is_empty()) {
            Some(raw_url) => base.join(raw_url).map_err(|_| invalid())?,
            None => {
                let mut url = base.clone();
                url.path_segments_mut()
                    .map_err(|_| invalid())?
                    .pop_if_empty()
                    .push("d")
                    .extend(self.absolute_path(path).trim_start_matches('/').split('/'));
                if let Some(sign) = data["sign"].as_str().filter(|sign| !sign.is_empty()) {
                    url.query_pairs_mut().append_pair("sign", sign);
                }
                url
            }
        };
        if url.origin() != base.origin()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(error(
                "storage_remote_proxy",
                "Enable download proxying on the AList service to open this file.",
            ));
        }
        let response = self
            .engine
            .http
            .get(url)
            .header(header::ACCEPT_ENCODING, "identity")
            .send()
            .await
            .map_err(|_| error("storage_remote", "The AList file could not be fetched."))?;
        if response.status().is_redirection() {
            return Err(error(
                "storage_remote_proxy",
                "Enable download proxying on the AList service to open this file.",
            ));
        }
        Ok(response)
    }
}
