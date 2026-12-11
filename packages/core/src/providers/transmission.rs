//! Transmission RPC adapter. Wire formats stay behind DownloadProvider.
use crate::{
    metadata::bounded_bytes,
    models::{Download, DownloaderStatistics, Release},
    providers::{checked, endpoint, DownloadProvider, TorrentAdd},
    service::lock,
    AppError, Result,
};
use async_trait::async_trait;
use reqwest::{header::HeaderValue, Client};
use serde_json::{json, Value};
use std::{collections::HashSet, sync::Mutex, time::Duration};

const SESSION: &str = "X-Transmission-Session-Id";
const RPC_VERSION: &str = "X-Transmission-Rpc-Version";
const LIMIT: usize = 16 * 1024 * 1024;

/// A host-only URL uses the standard endpoint; an explicit path supports reverse proxies.
pub fn rpc_endpoint(base: &str) -> Result<String> {
    endpoint(base, "")?;
    let mut url = url::Url::parse(base)
        .map_err(|_| AppError::new("configuration", "Invalid Transmission RPC URL."))?;
    if url.path().is_empty() || url.path() == "/" {
        url.set_path("/transmission/rpc");
    } else {
        let path = url.path().trim_end_matches('/').to_owned();
        url.set_path(&path);
    }
    Ok(url.into())
}

pub struct Transmission {
    pub(super) speed_unit: String,
    client: Client,
    url: String,
    username: String,
    password: Option<String>,
    session: Mutex<Session>,
}

#[derive(Clone, Copy, Default)]
enum Protocol {
    #[default]
    Legacy,
    JsonRpc,
}

#[derive(Default)]
struct Session {
    header: Option<HeaderValue>,
    protocol: Protocol,
}

fn supports_json_rpc(version: &str) -> bool {
    version
        .split_once('.')
        .and_then(|(major, _)| major.parse::<u32>().ok())
        .is_some_and(|major| major >= 6)
}

fn snake_case(value: &str) -> String {
    let mut name = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '-' => name.push('_'),
            'A'..='Z' => {
                name.push('_');
                name.push(ch.to_ascii_lowercase());
            }
            _ => name.push(ch),
        }
    }
    name
}

fn json_rpc_params(arguments: &Value) -> Value {
    let mut params = serde_json::Map::new();
    if let Some(arguments) = arguments.as_object() {
        for (key, value) in arguments {
            let value = match (key.as_str(), value.as_array()) {
                ("fields", Some(fields)) => Value::Array(
                    fields
                        .iter()
                        .map(|field| {
                            field
                                .as_str()
                                .map_or_else(|| field.clone(), |name| json!(snake_case(name)))
                        })
                        .collect(),
                ),
                _ => value.clone(),
            };
            params.insert(snake_case(key), value);
        }
    }
    Value::Object(params)
}

// Shared downloader code consumes Transmission's original field names.
fn normalize_json_rpc(value: Value) -> Value {
    match value {
        Value::Object(object) => Value::Object(
            object
                .into_iter()
                .map(|(key, value)| {
                    let legacy = match key.as_str() {
                        "rpc_version" => "rpc-version",
                        "rpc_version_semver" => "rpc-version-semver",
                        "speed_bytes" => "speed-bytes",
                        "torrent_added" => "torrent-added",
                        "torrent_duplicate" => "torrent-duplicate",
                        "hash_string" => "hashString",
                        "percent_done" => "percentDone",
                        "total_size" => "totalSize",
                        "rate_download" => "rateDownload",
                        "download_dir" => "downloadDir",
                        "left_until_done" => "leftUntilDone",
                        "metadata_percent_complete" => "metadataPercentComplete",
                        "download_speed" => "downloadSpeed",
                        "upload_speed" => "uploadSpeed",
                        "current_stats" => "current-stats",
                        "downloaded_bytes" => "downloadedBytes",
                        "uploaded_bytes" => "uploadedBytes",
                        "file_stats" => "fileStats",
                        "bytes_completed" => "bytesCompleted",
                        "queue_position" => "queuePosition",
                        "download_limit" => "downloadLimit",
                        "download_limited" => "downloadLimited",
                        "upload_limit" => "uploadLimit",
                        "upload_limited" => "uploadLimited",
                        "seed_ratio_mode" => "seedRatioMode",
                        "seed_ratio_limit" => "seedRatioLimit",
                        "seed_idle_mode" => "seedIdleMode",
                        "seed_idle_limit" => "seedIdleLimit",
                        _ => return (key, normalize_json_rpc(value)),
                    };
                    (legacy.into(), normalize_json_rpc(value))
                })
                .collect(),
        ),
        Value::Array(values) => Value::Array(values.into_iter().map(normalize_json_rpc).collect()),
        other => other,
    }
}

impl Transmission {
    pub async fn connect(
        client: Client,
        base: &str,
        username: &str,
        password: Option<String>,
    ) -> Result<Self> {
        let mut provider = Self {
            speed_unit: "kB/s".into(),
            client,
            url: rpc_endpoint(base)?,
            username: username.into(),
            password,
            session: Mutex::new(Session::default()),
        };
        let session = provider.rpc("session-get", json!({}), true).await?;
        if session["rpc-version-semver"]
            .as_str()
            .is_some_and(supports_json_rpc)
        {
            lock(&provider.session)?.protocol = Protocol::JsonRpc;
        } else if session["rpc-version"].as_u64().is_none_or(|v| v < 17) {
            return Err(AppError::new(
                "downloader_version",
                "Transmission RPC v17 or later is required for persistent torrent labels (Transmission 3/4).",
            ));
        }
        provider.speed_unit = match session["units"]["speed-bytes"].as_u64() {
            Some(1024) => "KiB/s",
            Some(1000) | None => "kB/s",
            _ => {
                return Err(AppError::new(
                    "downloader_version",
                    "Unsupported Transmission speed units.",
                ))
            }
        }
        .into();
        Ok(provider)
    }

    pub(super) async fn rpc(&self, method: &str, arguments: Value, read: bool) -> Result<Value> {
        // POST reads may retry; add/control requests never retry after an ambiguous response.
        let attempts = if read { 3 } else { 1 };
        for attempt in 0..attempts {
            let result = self.exchange(method, &arguments, read).await;
            match result {
                Err(error) if error.retryable && attempt + 1 < attempts => {
                    tokio::time::sleep(Duration::from_millis(100 * (attempt + 1))).await;
                }
                other => return other,
            }
        }
        unreachable!()
    }

    async fn exchange(&self, method: &str, arguments: &Value, read: bool) -> Result<Value> {
        // HTTP 409 explicitly rejects the request before execution. Refresh its session header
        // once even for writes. Repeated/missing challenges fail rather than loop indefinitely.
        let mut refreshed_session = false;
        loop {
            let (protocol, session_header) = {
                let session = lock(&self.session)?;
                (session.protocol, session.header.clone())
            };
            let body = match protocol {
                Protocol::Legacy => json!({"method": method, "arguments": arguments, "tag": 1}),
                Protocol::JsonRpc => json!({
                    "jsonrpc": "2.0", "method": snake_case(method),
                    "params": json_rpc_params(arguments), "id": 1,
                }),
            };
            let mut request = self.client.post(&self.url).json(&body);
            if !self.username.is_empty() {
                request = request.basic_auth(&self.username, self.password.as_deref());
            }
            if let Some(header) = session_header {
                request = request.header(SESSION, header);
            }
            let response = request.send().await?;
            if response.status().as_u16() == 409 {
                if !refreshed_session {
                    if let Some(mut session) = response.headers().get(SESSION).cloned() {
                        if !session.is_empty() && session.as_bytes().len() <= 1024 {
                            session.set_sensitive(true);
                            let mut state = lock(&self.session)?;
                            state.header = Some(session);
                            refreshed_session = true;
                            if method == "session-get"
                                && response
                                    .headers()
                                    .get(RPC_VERSION)
                                    .and_then(|value| value.to_str().ok())
                                    .is_some_and(supports_json_rpc)
                            {
                                state.protocol = Protocol::JsonRpc;
                            }
                            continue;
                        }
                    }
                }
                return Err(AppError::new(
                    "download_session",
                    "Transmission did not accept session negotiation. Check the RPC endpoint and reverse proxy.",
                ));
            }
            let bytes = bounded_bytes(checked(response).await?, LIMIT)
                .await
                .map_err(|error| {
                    if error.code == "metadata_limit" {
                        response_error()
                    } else {
                        error
                    }
                })?;
            let mut body: Value = serde_json::from_slice(&bytes).map_err(|_| response_error())?;
            if method == "session-get"
                && matches!(protocol, Protocol::Legacy)
                && body["jsonrpc"] == "2.0"
                && body.get("id").is_some_and(Value::is_null)
                && body.get("result").is_none()
                && body["error"]["code"] == -32600
                && body["error"]["message"].is_string()
            {
                lock(&self.session)?.protocol = Protocol::JsonRpc;
                continue;
            }
            return match protocol {
                Protocol::Legacy
                    if body["tag"].as_u64() == Some(1) && body["arguments"].is_object() =>
                {
                    match body["result"].as_str() {
                        Some("success") => Ok(body["arguments"].take()),
                        Some(_) => Err(rejected(read)),
                        None => Err(response_error()),
                    }
                }
                Protocol::JsonRpc if body["jsonrpc"] == "2.0" && body["id"].as_u64() == Some(1) => {
                    match (body.get("result"), body.get("error")) {
                        (Some(result), None) if result.is_object() => {
                            Ok(normalize_json_rpc(body["result"].take()))
                        }
                        (None, Some(error))
                            if error["code"].as_i64().is_some() && error["message"].is_string() =>
                        {
                            Err(rejected(read))
                        }
                        _ => Err(response_error()),
                    }
                }
                _ => Err(response_error()),
            };
        }
    }

    async fn read_downloads(&self, category_only: bool) -> Result<Vec<Download>> {
        let body = self
            .rpc(
                "torrent-get",
                json!({"fields":["hashString","name","status","percentDone","totalSize",
                    "rateDownload","downloadDir","labels","error","leftUntilDone","metadataPercentComplete"]}),
                true,
            )
            .await?;
        let torrents = body["torrents"].as_array().ok_or_else(response_error)?;
        let mut downloads = Vec::new();
        let mut hashes = HashSet::new();
        for torrent in torrents {
            let download = parse_download(torrent)?;
            if !hashes.insert(download.hash.clone()) {
                return Err(response_error());
            }
            if !category_only || download.category == "moviepilot" {
                downloads.push(download);
            }
        }
        Ok(downloads)
    }

    async fn add(
        &self,
        release: &Release,
        options: Option<TorrentAdd<'_>>,
        metainfo: Option<&[u8]>,
        paused: bool,
    ) -> Result<String> {
        let directory = options.and_then(|options| options.directory);
        crate::downloads::directory::validate(directory)?;
        let (primary, sha256) = if let Some(data) = metainfo {
            let (primary, sha256) = crate::torrent::verified_hashes(release, data)?;
            (Some(primary), sha256)
        } else {
            (
                crate::recognize::info_hash(release),
                crate::recognize::magnet_sha256(release),
            )
        };
        let mut labels = vec!["moviepilot"];
        if let Some(options) = options {
            options.validate_labels()?;
            labels.push(options.reference);
            labels.extend(options.labels.iter().map(String::as_str));
        }
        let mut arguments = json!({"labels":labels,"paused":paused});
        if let Some(directory) = directory {
            arguments["download-dir"] = json!(directory);
        }
        if let Some(metainfo) = metainfo {
            use base64::Engine;
            arguments["metainfo"] =
                json!(base64::engine::general_purpose::STANDARD.encode(metainfo));
        } else {
            arguments["filename"] = json!(release.download_url);
        }
        let body = self.rpc("torrent-add", arguments, false).await?;
        if body.get("torrent-duplicate").is_some() {
            // Existing torrents are not relabeled or adopted without explicit review.
            return Err(AppError::new(
                "download_present",
                "Transmission already has this torrent. Inspect it before retrying or matching the existing torrent.",
            ));
        }
        let added = &body["torrent-added"];
        let hash = added["hashString"].as_str().ok_or_else(response_error)?;
        if !valid_hash(hash)
            || (primary.is_some() || sha256.is_some())
                && !crate::torrent::matches_hash(primary.as_deref(), sha256.as_deref(), hash)
        {
            return Err(response_error());
        }
        Ok(hash.to_ascii_lowercase())
    }
}

fn valid_hash(hash: &str) -> bool {
    [40, 64].contains(&hash.len()) && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}
fn response_error() -> AppError {
    AppError::new(
        "download_response",
        "Transmission returned an invalid or oversized RPC response.",
    )
}

fn rejected(read: bool) -> AppError {
    AppError::new(
        if read {
            "download_rpc"
        } else {
            "download_rejected"
        },
        "Transmission rejected the RPC request. Check the torrent or service configuration.",
    )
}

pub(super) fn parse_download(value: &Value) -> Result<Download> {
    let hash = value["hashString"].as_str().ok_or_else(response_error)?;
    let name = value["name"].as_str().ok_or_else(response_error)?;
    let directory = value["downloadDir"].as_str().ok_or_else(response_error)?;
    let progress = value["percentDone"].as_f64().ok_or_else(response_error)?;
    let metadata = value["metadataPercentComplete"]
        .as_f64()
        .ok_or_else(response_error)?;
    let left = value["leftUntilDone"].as_u64().ok_or_else(response_error)?;
    let status = value["status"].as_u64().ok_or_else(response_error)?;
    let error = value["error"].as_u64().ok_or_else(response_error)?;
    let size = value["totalSize"].as_u64().ok_or_else(response_error)?;
    let speed = value["rateDownload"].as_u64().ok_or_else(response_error)?;
    let labels = value["labels"].as_array().ok_or_else(response_error)?;
    let tags: Vec<String> = labels
        .iter()
        .map(|label| {
            label
                .as_str()
                .filter(|s| s.len() <= 1024 && !s.chars().any(char::is_control))
                .map(str::to_owned)
                .ok_or_else(response_error)
        })
        .collect::<Result<_>>()?;
    // Torrent display names are joined only as a single path component. No filesystem is
    // touched here; the organization service resolves explicit local directory mappings.
    if !valid_hash(hash)
        || name.is_empty()
        || name.len() > 4096
        || name.contains(['/', '\\'])
        || name == "."
        || name == ".."
        || name.chars().any(char::is_control)
        || directory.is_empty()
        || directory.len() > 8192
        || directory.chars().any(char::is_control)
        || !(0.0..=1.0).contains(&progress)
        || !(0.0..=1.0).contains(&metadata)
        || tags.len() > 1000
    {
        return Err(response_error());
    }
    let complete = progress >= 1.0 && left == 0 && metadata >= 1.0;
    let state = if error != 0 {
        "error"
    } else if matches!(status, 1 | 2) {
        "checkingDL"
    } else if metadata < 1.0 {
        "metaDL"
    } else {
        match status {
            0 if complete => "pausedUP",
            0 => "pausedDL",
            3 => "queuedDL",
            4 => "downloading",
            5 if complete => "queuedUP",
            6 if complete => "uploading",
            _ => "unknown",
        }
    };
    Ok(Download {
        hash: hash.to_ascii_lowercase(),
        name: name.into(),
        progress,
        state: state.into(),
        size: size as f64,
        speed: speed as f64,
        content_path: format!(
            "{}/{}",
            directory.replace('\\', "/").trim_end_matches('/'),
            name
        ),
        category: if tags.iter().any(|tag| tag == "moviepilot") {
            "moviepilot"
        } else {
            ""
        }
        .into(),
        tags,
    })
}

impl Transmission {
    async fn listed_files(
        &self,
        hash: &str,
        attempts: u32,
        delay_ms: u64,
    ) -> Result<Vec<(u32, String)>> {
        let attempts = attempts.max(1);
        for attempt in 0..attempts {
            let body = self
                .rpc(
                    "torrent-get",
                    json!({"ids":[hash], "fields":["hashString", "files"]}),
                    true,
                )
                .await
                .map_err(|_| crate::downloads::selection::selection_failed())?;
            let torrents = body["torrents"]
                .as_array()
                .ok_or_else(crate::downloads::selection::selection_failed)?;
            let Some(torrent) = torrents.iter().find(|torrent| {
                torrent["hashString"]
                    .as_str()
                    .is_some_and(|value| value.eq_ignore_ascii_case(hash))
            }) else {
                return Err(crate::downloads::selection::selection_failed());
            };
            let Some(files) = torrent["files"].as_array() else {
                return Err(crate::downloads::selection::selection_failed());
            };
            if !files.is_empty() {
                let mut listed = Vec::new();
                for (index, file) in files.iter().enumerate() {
                    let name = file["name"]
                        .as_str()
                        .ok_or_else(crate::downloads::selection::selection_failed)?;
                    if name.is_empty()
                        || name.len() > 8192
                        || name.chars().any(char::is_control)
                        || index > u32::MAX as usize
                    {
                        return Err(crate::downloads::selection::selection_failed());
                    }
                    listed.push((index as u32, name.to_string()));
                }
                return Ok(listed);
            }
            if attempt + 1 < attempts {
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            }
        }
        Err(crate::downloads::selection::selection_failed())
    }
}

#[async_trait]
impl DownloadProvider for Transmission {
    async fn transfer_statistics(&self) -> Result<DownloaderStatistics> {
        let value = self.rpc("session-stats", json!({}), true).await?;
        let count = |value: &Value| {
            value.as_u64().map(|value| value as f64).ok_or_else(|| {
                AppError::new(
                    "download_response",
                    "Invalid Transmission transfer statistics.",
                )
            })
        };
        Ok(DownloaderStatistics {
            download_speed: count(&value["downloadSpeed"])?,
            upload_speed: count(&value["uploadSpeed"])?,
            downloaded: count(&value["current-stats"]["downloadedBytes"])?,
            uploaded: count(&value["current-stats"]["uploadedBytes"])?,
            free_space: None,
        })
    }

    async fn torrent_settings(
        &self,
        hash: &str,
    ) -> Result<crate::downloads::settings::TorrentSettings> {
        super::torrent_settings::tr_read(self, hash).await
    }
    async fn update_torrent(
        &self,
        current: &crate::downloads::settings::TorrentSettings,
        patch: &crate::downloads::settings::TorrentSettingsPatch,
        operation: crate::downloads::settings::TorrentOperation,
    ) -> Result<()> {
        super::torrent_settings::tr_update(self, current, patch, operation).await
    }
    async fn remove(&self, hash: &str, delete_files: bool) -> Result<()> {
        if !valid_hash(hash) {
            return Err(AppError::new("validation", "Invalid torrent hash."));
        }
        self.rpc(
            "torrent-remove",
            json!({"ids":[hash],"delete-local-data":delete_files}),
            false,
        )
        .await?;
        Ok(())
    }
    async fn downloads(&self) -> Result<Vec<Download>> {
        self.read_downloads(true).await
    }
    async fn snapshot(&self) -> Result<Vec<Download>> {
        self.read_downloads(false).await
    }
    async fn submit(&self, release: &Release) -> Result<()> {
        self.add(release, None, None, false).await.map(|_| ())
    }
    async fn submit_link_with(&self, release: &Release, options: TorrentAdd<'_>) -> Result<()> {
        self.add(release, Some(options), None, false)
            .await
            .map(|_| ())
    }
    async fn submit_torrent_with(
        &self,
        release: &Release,
        metainfo: &[u8],
        options: TorrentAdd<'_>,
    ) -> Result<()> {
        self.add(release, Some(options), Some(metainfo), false)
            .await
            .map(|_| ())
    }
    async fn add_paused_link_with(
        &self,
        release: &Release,
        options: TorrentAdd<'_>,
    ) -> Result<String> {
        crate::recognize::info_hash(release).ok_or_else(crate::subscriptions::packs::unverified)?;
        self.add(release, Some(options), None, true).await
    }
    async fn link_files(&self, hash: &str) -> Result<Vec<(u32, String)>> {
        self.listed_files(hash, 8, 400).await
    }
    async fn content_files(
        &self,
        hash: &str,
    ) -> Result<Vec<crate::downloads::files::TorrentContentFile>> {
        let body = self
            .rpc(
                "torrent-get",
                json!({"ids":[hash], "fields":["hashString", "files", "fileStats"]}),
                true,
            )
            .await
            .map_err(|_| {
                AppError::new(
                    "torrent_files_unavailable",
                    "The downloader did not return a usable file list for this torrent.",
                )
            })?;
        let torrents = body["torrents"].as_array().ok_or_else(|| {
            AppError::new(
                "torrent_files_unavailable",
                "The downloader did not return a usable file list for this torrent.",
            )
        })?;
        let torrent = torrents
            .iter()
            .find(|torrent| {
                torrent["hashString"]
                    .as_str()
                    .is_some_and(|value| value.eq_ignore_ascii_case(hash))
            })
            .ok_or_else(|| {
                AppError::new(
                    "torrent_files_unavailable",
                    "The downloader did not return a usable file list for this torrent.",
                )
            })?;
        let files = torrent["files"].as_array().ok_or_else(|| {
            AppError::new(
                "torrent_files_unavailable",
                "The downloader did not return a usable file list for this torrent.",
            )
        })?;
        let stats = torrent["fileStats"].as_array();
        let mut listed = Vec::new();
        for (index, file) in files.iter().enumerate() {
            let name = file["name"].as_str().ok_or_else(|| {
                AppError::new(
                    "torrent_files_unavailable",
                    "The downloader did not return a usable file list for this torrent.",
                )
            })?;
            if name.is_empty()
                || name.len() > 8192
                || name.chars().any(char::is_control)
                || index > u32::MAX as usize
            {
                return Err(AppError::new(
                    "torrent_files_unavailable",
                    "The downloader did not return a usable file list for this torrent.",
                ));
            }
            let wanted = stats
                .and_then(|stats| stats.get(index))
                .and_then(|stat| stat["wanted"].as_bool())
                .ok_or_else(crate::downloads::files::unavailable)?;
            listed.push(crate::downloads::files::TorrentContentFile {
                index: index as u32,
                name: name.to_string(),
                size: file["length"].as_u64().unwrap_or(0),
                priority: u32::from(wanted),
                progress_percent: file["bytesCompleted"]
                    .as_u64()
                    .zip(file["length"].as_u64())
                    .and_then(|(completed, total)| {
                        crate::downloads::files::progress_percent(completed, total)
                    }),
            });
        }
        Ok(listed)
    }
    async fn assign_link_files(&self, hash: &str, wanted: &[u32], unwanted: &[u32]) -> Result<()> {
        let mut arguments = json!({"ids":[hash]});
        if !unwanted.is_empty() {
            arguments["files-unwanted"] = json!(unwanted);
        }
        if !wanted.is_empty() {
            arguments["files-wanted"] = json!(wanted);
        }
        self.rpc("torrent-set", arguments, false)
            .await
            .map_err(|_| crate::downloads::selection::selection_failed())?;
        Ok(())
    }
    async fn submit_episode_files_with(
        &self,
        release: &Release,
        metainfo: &[u8],
        options: TorrentAdd<'_>,
        plan: &crate::downloads::selection::EpisodeFilePlan,
    ) -> Result<()> {
        let hash = self
            .add(release, Some(options), Some(metainfo), true)
            .await?;
        let listed = self.listed_files(&hash, 5, 50).await?;
        let listed = listed
            .iter()
            .map(|(id, name)| (*id, name.as_str()))
            .collect::<Vec<_>>();
        let (wanted, unwanted) = crate::downloads::selection::assign_file_ids(&listed, plan)?;
        self.assign_link_files(&hash, &wanted, &unwanted).await?;
        crate::downloads::selection::confirm_and_resume(self, &hash, &listed, &wanted).await
    }
    async fn control(&self, hash: &str, action: &str) -> Result<()> {
        if !valid_hash(hash) {
            return Err(AppError::new("validation", "Invalid torrent hash."));
        }
        let method = match action {
            "pause" => "torrent-stop",
            "resume" => "torrent-start",
            "recheck" => "torrent-verify",
            _ => return Err(AppError::new("validation", "Unsupported download action.")),
        };
        self.rpc(method, json!({"ids":[hash]}), false).await?;
        Ok(())
    }
    async fn queue_control(&self, hash: &str, action: &str) -> Result<()> {
        if !valid_hash(hash) {
            return Err(AppError::new("validation", "Invalid torrent hash."));
        }
        if !matches!(action, "top" | "up" | "down" | "bottom") {
            return Err(AppError::new("validation", "Unsupported queue action."));
        }
        let body = self
            .rpc(
                "torrent-get",
                json!({"fields":["hashString","queuePosition"]}),
                true,
            )
            .await?;
        let torrents = body["torrents"].as_array().ok_or_else(response_error)?;
        let mut current = None;
        let mut highest = None;
        for torrent in torrents {
            let Some(position) = torrent["queuePosition"]
                .as_i64()
                .filter(|position| *position >= 0)
            else {
                continue;
            };
            highest = Some(highest.map_or(position, |value: i64| value.max(position)));
            if torrent["hashString"]
                .as_str()
                .is_some_and(|value| value.eq_ignore_ascii_case(hash))
            {
                current = Some(position);
            }
        }
        let current = current.ok_or_else(|| {
            AppError::new(
                "download_queue_state",
                "Transmission did not report a queue position for this torrent. Enable download queueing before changing priority.",
            )
        })?;
        let target = match action {
            "top" => 0,
            "up" => current.saturating_sub(1),
            "down" => current.saturating_add(1).min(highest.unwrap_or(current)),
            "bottom" => highest.unwrap_or(current).saturating_add(1),
            _ => unreachable!(),
        };
        self.rpc(
            "torrent-set",
            json!({"ids":[hash],"queuePosition":target}),
            false,
        )
        .await?;
        Ok(())
    }
}
