//! Reviewed file selection for a torrent that is already in the downloader.
use super::removal::validate_hash;
use crate::{service::now, AppError, Engine, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TorrentContentFile {
    pub index: u32,
    pub name: String,
    pub size: u64,
    /// Zero means the downloader will not download this file.
    pub priority: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub progress_percent: Option<u8>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TorrentContent {
    pub hash: String,
    pub revision: String,
    pub files: Vec<TorrentContentFile>,
    pub read_at: String,
}

pub(crate) fn revision(files: &[TorrentContentFile]) -> String {
    let mut hasher = Sha256::new();
    for file in files {
        hasher.update(file.index.to_be_bytes());
        hasher.update(file.size.to_be_bytes());
        hasher.update(file.priority.to_be_bytes());
        hasher.update(file.name.as_bytes());
        hasher.update([0xff]);
    }
    hex::encode(hasher.finalize())
}

pub(crate) fn organization_files(
    root: &Path,
    remote_root: &str,
    kind: crate::models::DownloaderKind,
    files: &[TorrentContentFile],
) -> Result<HashMap<String, bool>> {
    if files.len() > 10_000 {
        return Err(unavailable());
    }
    let remote_root = remote_root.trim_end_matches(['/', '\\']);
    let root_name = remote_root.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut paths = Vec::with_capacity(files.len());
    for file in files {
        let relative =
            crate::storage_browser::filesystem::relative(&file.name).map_err(|_| unavailable())?;
        if relative.as_os_str().is_empty() {
            return Err(unavailable());
        }
        paths.push((relative, file));
    }
    let prefixed = kind != crate::models::DownloaderKind::Rtorrent
        && !root_name.is_empty()
        && paths.iter().all(|(path, _)| {
            path.strip_prefix(root_name)
                .is_ok_and(|path| !path.as_os_str().is_empty())
        });
    let mut scope = HashMap::new();
    for (relative, file) in paths {
        let relative = if prefixed {
            relative
                .strip_prefix(root_name)
                .map_err(|_| unavailable())?
        } else {
            &relative
        };
        let path = root.join(relative);
        let complete =
            file.priority > 0 && file.progress_percent.is_none_or(|percent| percent == 100);
        if file.priority > 0 && crate::library::supported(&path) {
            if !complete {
                return Err(AppError::new(
                    "incomplete",
                    "Wait until the selected torrent videos are complete.",
                ));
            }
            if !crate::library::checked_file(root, &path).is_ok_and(|path| {
                std::fs::metadata(path).is_ok_and(|metadata| metadata.len() == file.size)
            }) {
                return Err(AppError::new(
                    "source_changed",
                    "A selected torrent video is missing or its size changed. Check the download and preview again.",
                ));
            }
        }
        if scope
            .insert(crate::library::path_key(&path), complete)
            .is_some()
        {
            return Err(unavailable());
        }
    }
    Ok(scope)
}

pub(crate) fn unavailable() -> AppError {
    AppError::new(
        "torrent_files_unavailable",
        "The downloader did not return a usable file list for this torrent.",
    )
}

pub(crate) fn progress_percent(completed: u64, total: u64) -> Option<u8> {
    (total > 0 && completed <= total)
        .then(|| ((u128::from(completed) * 100) / u128::from(total)) as u8)
}

fn unconfirmed() -> AppError {
    AppError::new(
        "torrent_files_unconfirmed",
        "The file selection could not be confirmed. Reload the file list before trying again.",
    )
}

fn content(
    hash: &str,
    account: &str,
    mut files: Vec<TorrentContentFile>,
) -> Result<TorrentContent> {
    if files.is_empty() || files.len() > 10_000 {
        return Err(unavailable());
    }
    files.sort_by_key(|file| file.index);
    if files.windows(2).any(|pair| pair[0].index == pair[1].index) {
        return Err(unavailable());
    }
    let hash = hash.to_ascii_lowercase();
    let revision = hex::encode(Sha256::digest(format!(
        "{account}\0{hash}\0{}",
        revision(&files)
    )));
    Ok(TorrentContent {
        hash,
        revision,
        files,
        read_at: now(),
    })
}

impl Engine {
    pub async fn torrent_content(
        &self,
        hash: &str,
        selected: Option<&str>,
    ) -> Result<TorrentContent> {
        validate_hash(hash)?;
        let connection = self.resolve_downloader(selected)?;
        let provider = self.downloader_connection(&connection).await?;
        self.check_downloader(selected, &connection)?;
        content(
            hash,
            &connection.account_key()?,
            provider.content_files(hash).await?,
        )
    }

    pub async fn set_torrent_content(
        &self,
        hash: &str,
        revision: &str,
        wanted: &[u32],
        confirmed: bool,
        selected: Option<&str>,
    ) -> Result<TorrentContent> {
        validate_hash(hash)?;
        if !confirmed {
            return Err(AppError::new(
                "torrent_files_confirmation",
                "Confirm which torrent files should download before applying the change.",
            ));
        }
        if revision.len() != 64 || !revision.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(AppError::new(
                "validation",
                "Reload the torrent file list before changing it.",
            ));
        }
        if wanted.is_empty() || wanted.len() > 10_000 {
            return Err(AppError::new(
                "torrent_files_empty",
                "Keep at least one file selected for download.",
            ));
        }
        let wanted = wanted.iter().copied().collect::<BTreeSet<_>>();
        let _downloads = self.download_gate.try_acquire().map_err(|_| {
            AppError::new(
                "busy",
                "Another download operation is running. Try again shortly.",
            )
        })?;
        let connection = self.resolve_downloader(selected)?;
        let provider = self.downloader_connection(&connection).await?;
        self.check_downloader(selected, &connection)?;
        let account = connection.account_key()?;
        let current = content(hash, &account, provider.content_files(hash).await?)?;
        if current.revision != revision {
            return Err(AppError::new(
                "torrent_files_changed",
                "The torrent file list changed. Reload it before applying a new selection.",
            ));
        }
        let known = current
            .files
            .iter()
            .map(|file| file.index)
            .collect::<BTreeSet<_>>();
        if !wanted.is_subset(&known) {
            return Err(AppError::new(
                "torrent_files_changed",
                "The torrent file list changed. Reload it before applying a new selection.",
            ));
        }
        let currently_wanted = current
            .files
            .iter()
            .filter(|file| file.priority > 0)
            .map(|file| file.index)
            .collect::<BTreeSet<_>>();
        if currently_wanted == wanted {
            return Ok(current);
        }
        let _organization = self.organization_gate.try_acquire().map_err(|_| {
            AppError::new(
                "busy",
                "Another organization is running. Try again shortly.",
            )
        })?;
        let disable = currently_wanted
            .difference(&wanted)
            .copied()
            .collect::<Vec<_>>();
        let enable = wanted
            .difference(&currently_wanted)
            .copied()
            .collect::<Vec<_>>();
        self.check_downloader(selected, &connection)?;
        provider
            .assign_link_files(hash, &enable, &disable)
            .await
            .map_err(|_| unconfirmed())?;
        let files = provider
            .content_files(hash)
            .await
            .map_err(|_| unconfirmed())?;
        let updated = content(hash, &account, files).map_err(|_| unconfirmed())?;
        if updated.files.len() != current.files.len()
            || current
                .files
                .iter()
                .zip(&updated.files)
                .any(|(before, after)| {
                    before.index != after.index
                        || before.name != after.name
                        || before.size != after.size
                        || (after.priority > 0) != wanted.contains(&after.index)
                })
        {
            return Err(unconfirmed());
        }
        Ok(updated)
    }
}
