//! qBittorrent Web API adapter.
use super::{checked, endpoint, get, string, DownloadProvider, TorrentAdd};
use crate::{
    models::{Download, DownloaderStatistics, Release},
    AppError, Result,
};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::Value;

pub struct Qbittorrent {
    pub client: Client,
    pub base: String,
}
impl Qbittorrent {
    /// Reconciliation includes all categories so moving a torrent cannot make it look absent.
    pub async fn snapshot(&self) -> Result<Vec<Download>> {
        self.read_downloads(false).await
    }
    async fn read_downloads(&self, category_only: bool) -> Result<Vec<Download>> {
        let query = if category_only {
            vec![("category", "moviepilot")]
        } else {
            vec![]
        };
        let response = get(
            &self.client,
            &endpoint(&self.base, "api/v2/torrents/info")?,
            &[],
            &query,
        )
        .await?;
        let bytes = crate::metadata::bounded_bytes(response, 16 * 1024 * 1024)
            .await
            .map_err(|error| {
                if error.code == "metadata_limit" {
                    AppError::new(
                        "download_response",
                        "Downloader snapshot exceeds its size limit.",
                    )
                } else {
                    error
                }
            })?;
        let values: Vec<Value> = serde_json::from_slice(&bytes).map_err(|_| {
            AppError::new(
                "download_response",
                "Downloader returned an invalid torrent list.",
            )
        })?;
        let mut result = Vec::new();
        let mut hashes = std::collections::HashSet::new();
        for v in values {
            let download = parse_download(&v)?;
            if !hashes.insert(download.hash.clone()) {
                return Err(AppError::new(
                    "download_response",
                    "Downloader returned duplicate torrent entries.",
                ));
            }
            if !category_only || download.category == "moviepilot" {
                result.push(download);
            }
        }
        Ok(result)
    }
    async fn add(
        &self,
        release: &Release,
        reference: Option<&str>,
        directory: Option<&str>,
        labels: &[String],
    ) -> Result<()> {
        crate::downloads::directory::validate(directory)?;
        super::validate_download_labels(labels)?;
        let mut fields = vec![
            ("urls", release.download_url.as_str()),
            ("category", "moviepilot"),
        ];
        let tags = reference
            .into_iter()
            .chain(labels.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(",");
        if !tags.is_empty() {
            fields.push(("tags", tags.as_str()));
        }
        if let Some(directory) = directory {
            fields.push(("savepath", directory));
            fields.push(("autoTMM", "false"));
        }
        let body = checked(
            self.client
                .post(endpoint(&self.base, "api/v2/torrents/add")?)
                .form(&fields)
                .send()
                .await?,
        )
        .await?
        .text()
        .await?;
        if body.trim() != "Ok." {
            return Err(AppError::new(
                "download_rejected",
                "qBittorrent did not accept the release.",
            ));
        }
        Ok(())
    }
    pub async fn login(&self, username: &str, password: &str) -> Result<()> {
        let text = checked(
            self.client
                .post(endpoint(&self.base, "api/v2/auth/login")?)
                .form(&[("username", username), ("password", password)])
                .send()
                .await?,
        )
        .await?
        .text()
        .await?;
        if text.trim() != "Ok." {
            return Err(AppError::new(
                "authentication",
                "qBittorrent rejected the login.",
            ));
        }
        Ok(())
    }

    async fn webapi_version(&self) -> Result<String> {
        let response = checked(
            self.client
                .get(endpoint(&self.base, "api/v2/app/webapiVersion")?)
                .send()
                .await?,
        )
        .await?;
        let bytes = crate::metadata::bounded_bytes(response, 64)
            .await
            .map_err(|_| {
                AppError::new(
                    "download_response",
                    "qBittorrent returned an invalid WebAPI version.",
                )
            })?;
        let version = std::str::from_utf8(&bytes).map_err(|_| {
            AppError::new(
                "download_response",
                "qBittorrent returned an invalid WebAPI version.",
            )
        })?;
        let version = version.trim();
        if version.is_empty() || version.len() > 32 || version.chars().any(char::is_control) {
            return Err(AppError::new(
                "download_response",
                "qBittorrent returned an invalid WebAPI version.",
            ));
        }
        Ok(version.to_string())
    }

    async fn add_metainfo(
        &self,
        metainfo: &[u8],
        options: TorrentAdd<'_>,
        pause: bool,
    ) -> Result<()> {
        options.validate_labels()?;
        let part = reqwest::multipart::Part::bytes(metainfo.to_vec())
            .file_name("moviepilot.torrent")
            .mime_str("application/x-bittorrent")?;
        let mut form = reqwest::multipart::Form::new()
            .text("category", "moviepilot")
            .text("tags", options.tags())
            .part("torrents", part);
        if pause {
            let field = if prefers_stopped(&self.webapi_version().await?) {
                "stopped"
            } else {
                "paused"
            };
            form = form.text(field, "true");
        }
        if let Some(directory) = options.directory {
            form = form
                .text("savepath", directory.to_owned())
                .text("autoTMM", "false");
        }
        let response = checked(
            self.client
                .post(endpoint(&self.base, "api/v2/torrents/add")?)
                .multipart(form)
                .send()
                .await?,
        )
        .await?;
        let bytes = crate::metadata::bounded_bytes(response, 64 * 1024).await?;
        if bytes.trim_ascii() != b"Ok." {
            return Err(AppError::new(
                "download_rejected",
                "qBittorrent did not accept the torrent file.",
            ));
        }
        Ok(())
    }

    async fn add_paused_url(&self, release: &Release, options: TorrentAdd<'_>) -> Result<()> {
        options.validate_labels()?;
        let directory = options.directory;
        crate::downloads::directory::validate(directory)?;
        let pause_field = if prefers_stopped(&self.webapi_version().await?) {
            "stopped"
        } else {
            "paused"
        };
        let tags = options.tags();
        let mut fields = vec![
            ("urls", release.download_url.as_str()),
            ("category", "moviepilot"),
            ("tags", tags.as_str()),
            (pause_field, "true"),
        ];
        if directory.is_some() {
            fields.push(("autoTMM", "false"));
        }
        let directory = directory.unwrap_or("");
        if !directory.is_empty() {
            fields.push(("savepath", directory));
        }
        let body = checked(
            self.client
                .post(endpoint(&self.base, "api/v2/torrents/add")?)
                .form(&fields)
                .send()
                .await?,
        )
        .await?
        .text()
        .await?;
        if body.trim() != "Ok." {
            return Err(AppError::new(
                "download_rejected",
                "qBittorrent did not accept the release.",
            ));
        }
        Ok(())
    }

    async fn listed_files(
        &self,
        hash: &str,
        attempts: u32,
        delay_ms: u64,
    ) -> Result<Vec<(u32, String)>> {
        let attempts = attempts.max(1);
        for attempt in 0..attempts {
            let response = get(
                &self.client,
                &endpoint(&self.base, "api/v2/torrents/files")?,
                &[],
                &[("hash", hash)],
            )
            .await
            .map_err(|_| crate::downloads::selection::selection_failed())?;
            let bytes = crate::metadata::bounded_bytes(response, 4 * 1024 * 1024)
                .await
                .map_err(|_| crate::downloads::selection::selection_failed())?;
            let values: Vec<Value> = serde_json::from_slice(&bytes)
                .map_err(|_| crate::downloads::selection::selection_failed())?;
            if !values.is_empty() {
                let mut files = Vec::new();
                let mut seen = std::collections::HashSet::new();
                for value in values {
                    let index = value["index"]
                        .as_u64()
                        .ok_or_else(crate::downloads::selection::selection_failed)?;
                    let name = value["name"]
                        .as_str()
                        .ok_or_else(crate::downloads::selection::selection_failed)?;
                    if index > u32::MAX as u64
                        || !seen.insert(index)
                        || name.is_empty()
                        || name.len() > 8192
                        || name.chars().any(char::is_control)
                    {
                        return Err(crate::downloads::selection::selection_failed());
                    }
                    files.push((index as u32, name.to_string()));
                }
                return Ok(files);
            }
            if attempt + 1 < attempts {
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            }
        }
        Err(crate::downloads::selection::selection_failed())
    }

    async fn set_file_priority(&self, hash: &str, ids: &[u32], priority: u8) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let priority = priority.to_string();
        for chunk in ids.chunks(100) {
            let id = chunk
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join("|");
            checked(
                self.client
                    .post(endpoint(&self.base, "api/v2/torrents/filePrio")?)
                    .form(&[
                        ("hash", hash),
                        ("id", id.as_str()),
                        ("priority", priority.as_str()),
                    ])
                    .send()
                    .await?,
            )
            .await?;
        }
        Ok(())
    }
}
fn prefers_stopped(version: &str) -> bool {
    let mut parts = version.trim().trim_start_matches(['v', 'V']).split('.');
    let major = parts
        .next()
        .and_then(|part| part.parse::<u32>().ok())
        .unwrap_or(0);
    let minor = parts
        .next()
        .and_then(|part| part.parse::<u32>().ok())
        .unwrap_or(0);
    (major, minor) >= (2, 11)
}
pub(super) fn parse_download(v: &Value) -> Result<Download> {
    let hash = string(v, "hash").to_ascii_lowercase();
    let invalid_entry = || {
        AppError::new(
            "download_response",
            "Downloader returned an invalid torrent entry.",
        )
    };
    let progress = v["progress"]
        .as_f64()
        .filter(|p| (0.0..=1.0).contains(p))
        .ok_or_else(invalid_entry)?;
    let name = string(v, "name");
    let state = string(v, "state");
    if ![40, 64].contains(&hash.len())
        || !hash.bytes().all(|c| c.is_ascii_hexdigit())
        || name.is_empty()
        || state.is_empty()
    {
        return Err(invalid_entry());
    }
    Ok(Download {
        hash,
        name,
        state,
        progress,
        size: v["size"].as_f64().unwrap_or_default(),
        speed: v["dlspeed"].as_f64().unwrap_or_default(),
        content_path: string(v, "content_path"),
        category: string(v, "category"),
        tags: string(v, "tags")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
    })
}
#[async_trait]
impl DownloadProvider for Qbittorrent {
    async fn transfer_statistics(&self) -> Result<DownloaderStatistics> {
        let response = get(
            &self.client,
            &endpoint(&self.base, "api/v2/transfer/info")?,
            &[],
            &[],
        )
        .await?;
        let bytes = crate::metadata::bounded_bytes(response, 64 * 1024).await?;
        let value: Value = serde_json::from_slice(&bytes)?;
        let count = |key: &str| {
            value[key]
                .as_u64()
                .map(|value| value as f64)
                .ok_or_else(|| {
                    AppError::new(
                        "download_response",
                        "Invalid qBittorrent transfer statistics.",
                    )
                })
        };
        Ok(DownloaderStatistics {
            download_speed: count("dl_info_speed")?,
            upload_speed: count("up_info_speed")?,
            downloaded: count("dl_info_data")?,
            uploaded: count("up_info_data")?,
            free_space: None,
        })
    }

    async fn root_folder(
        &self,
        current: &crate::downloads::settings::TorrentSettings,
    ) -> Result<crate::downloads::source::TorrentRootFolder> {
        super::torrent_settings::qb_root(self, current).await
    }
    async fn torrent_settings(
        &self,
        hash: &str,
    ) -> Result<crate::downloads::settings::TorrentSettings> {
        super::torrent_settings::qb_read(self, hash).await
    }
    async fn update_torrent(
        &self,
        current: &crate::downloads::settings::TorrentSettings,
        patch: &crate::downloads::settings::TorrentSettingsPatch,
        operation: crate::downloads::settings::TorrentOperation,
    ) -> Result<()> {
        super::torrent_settings::qb_update(self, current, patch, operation).await
    }
    async fn remove(&self, hash: &str, delete_files: bool) -> Result<()> {
        crate::downloads::removal::validate_hash(hash)?;
        checked(
            self.client
                .post(endpoint(&self.base, "api/v2/torrents/delete")?)
                .form(&[
                    ("hashes", hash),
                    ("deleteFiles", if delete_files { "true" } else { "false" }),
                ])
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }
    async fn snapshot(&self) -> Result<Vec<Download>> {
        self.read_downloads(false).await
    }
    async fn downloads(&self) -> Result<Vec<Download>> {
        self.read_downloads(true).await
    }
    async fn submit(&self, release: &Release) -> Result<()> {
        self.add(release, None, None, &[]).await
    }
    async fn submit_link_with(&self, release: &Release, options: TorrentAdd<'_>) -> Result<()> {
        self.add(
            release,
            Some(options.reference),
            options.directory,
            options.labels,
        )
        .await
    }
    async fn submit_torrent_with(
        &self,
        release: &Release,
        metainfo: &[u8],
        options: TorrentAdd<'_>,
    ) -> Result<()> {
        crate::downloads::directory::validate(options.directory)?;
        let (hash, sha256) = crate::torrent::verified_hashes(release, metainfo)?;
        if self.snapshot().await?.iter().any(|download| {
            crate::torrent::matches_hash(Some(&hash), sha256.as_deref(), &download.hash)
        }) {
            return Err(AppError::new(
                "download_present",
                "This torrent is already in qBittorrent. Inspect it before matching or retrying.",
            ));
        }
        self.add_metainfo(metainfo, options, false).await
    }
    async fn add_paused_link_with(
        &self,
        release: &Release,
        options: TorrentAdd<'_>,
    ) -> Result<String> {
        let hash = crate::recognize::info_hash(release)
            .ok_or_else(crate::subscriptions::packs::unverified)?;
        let sha256 = crate::recognize::magnet_sha256(release);
        if self.snapshot().await?.iter().any(|download| {
            crate::torrent::matches_hash(Some(&hash), sha256.as_deref(), &download.hash)
        }) {
            return Err(AppError::new(
                "download_present",
                "This torrent is already in qBittorrent. Inspect it before matching or retrying.",
            ));
        }
        self.add_paused_url(release, options).await?;
        Ok(hash)
    }
    async fn link_files(&self, hash: &str) -> Result<Vec<(u32, String)>> {
        self.listed_files(hash, 8, 400).await
    }
    async fn content_files(
        &self,
        hash: &str,
    ) -> Result<Vec<crate::downloads::files::TorrentContentFile>> {
        let response = get(
            &self.client,
            &endpoint(&self.base, "api/v2/torrents/files")?,
            &[],
            &[("hash", hash)],
        )
        .await
        .map_err(|_| {
            AppError::new(
                "torrent_files_unavailable",
                "The downloader did not return a usable file list for this torrent.",
            )
        })?;
        let bytes = crate::metadata::bounded_bytes(response, 4 * 1024 * 1024)
            .await
            .map_err(|_| {
                AppError::new(
                    "torrent_files_unavailable",
                    "The downloader did not return a usable file list for this torrent.",
                )
            })?;
        let values: Vec<Value> = serde_json::from_slice(&bytes).map_err(|_| {
            AppError::new(
                "torrent_files_unavailable",
                "The downloader did not return a usable file list for this torrent.",
            )
        })?;
        let mut files = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for value in values {
            let index = value["index"].as_u64().ok_or_else(|| {
                AppError::new(
                    "torrent_files_unavailable",
                    "The downloader did not return a usable file list for this torrent.",
                )
            })?;
            let name = value["name"].as_str().ok_or_else(|| {
                AppError::new(
                    "torrent_files_unavailable",
                    "The downloader did not return a usable file list for this torrent.",
                )
            })?;
            if index > u32::MAX as u64
                || !seen.insert(index)
                || name.is_empty()
                || name.len() > 8192
                || name.chars().any(char::is_control)
            {
                return Err(AppError::new(
                    "torrent_files_unavailable",
                    "The downloader did not return a usable file list for this torrent.",
                ));
            }
            files.push(crate::downloads::files::TorrentContentFile {
                index: index as u32,
                name: name.to_string(),
                size: value["size"].as_u64().unwrap_or(0),
                priority: value["priority"]
                    .as_u64()
                    .and_then(|priority| u32::try_from(priority).ok())
                    .ok_or_else(crate::downloads::files::unavailable)?,
                progress_percent: value["progress"]
                    .as_f64()
                    .filter(|progress| (0.0..=1.0).contains(progress))
                    .map(|progress| (progress * 100.0) as u8),
            });
        }
        Ok(files)
    }
    async fn assign_link_files(&self, hash: &str, wanted: &[u32], unwanted: &[u32]) -> Result<()> {
        self.set_file_priority(hash, unwanted, 0)
            .await
            .map_err(|_| crate::downloads::selection::selection_failed())?;
        self.set_file_priority(hash, wanted, 1)
            .await
            .map_err(|_| crate::downloads::selection::selection_failed())
    }
    async fn submit_episode_files_with(
        &self,
        release: &Release,
        metainfo: &[u8],
        options: TorrentAdd<'_>,
        plan: &crate::downloads::selection::EpisodeFilePlan,
    ) -> Result<()> {
        crate::downloads::directory::validate(options.directory)?;
        let (hash, sha256) = crate::torrent::verified_hashes(release, metainfo)?;
        if self.snapshot().await?.iter().any(|download| {
            crate::torrent::matches_hash(Some(&hash), sha256.as_deref(), &download.hash)
        }) {
            return Err(AppError::new(
                "download_present",
                "This torrent is already in qBittorrent. Inspect it before matching or retrying.",
            ));
        }
        self.add_metainfo(metainfo, options, true).await?;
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
        if !hash.chars().all(|c| c.is_ascii_hexdigit()) || hash.len() < 32 {
            return Err(AppError::new("validation", "Invalid torrent hash."));
        }
        let action = match action {
            "pause" => "stop",
            "resume" => "start",
            "recheck" => "recheck",
            _ => return Err(AppError::new("validation", "Unsupported download action.")),
        };
        // qBittorrent 5 uses stop/start; fall back for 4.x.
        let response = self
            .client
            .post(endpoint(&self.base, &format!("api/v2/torrents/{action}"))?)
            .form(&[("hashes", hash)])
            .send()
            .await?;
        if matches!(action, "stop" | "start") && response.status().as_u16() == 404 {
            let legacy = if action == "stop" { "pause" } else { "resume" };
            checked(
                self.client
                    .post(endpoint(&self.base, &format!("api/v2/torrents/{legacy}"))?)
                    .form(&[("hashes", hash)])
                    .send()
                    .await?,
            )
            .await?;
        } else {
            checked(response).await?;
        }
        Ok(())
    }
    async fn queue_control(&self, hash: &str, action: &str) -> Result<()> {
        if !hash.chars().all(|c| c.is_ascii_hexdigit()) || hash.len() < 32 {
            return Err(AppError::new("validation", "Invalid torrent hash."));
        }
        let operation = match action {
            "top" => "topPrio",
            "up" => "increasePrio",
            "down" => "decreasePrio",
            "bottom" => "bottomPrio",
            _ => return Err(AppError::new("validation", "Unsupported queue action.")),
        };
        checked(
            self.client
                .post(endpoint(
                    &self.base,
                    &format!("api/v2/torrents/{operation}"),
                )?)
                .form(&[("hashes", hash)])
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/providers/qbittorrent.rs"]
mod tests;
