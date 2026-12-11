//! Reviewed, single-write torrent removal. Recovery only observes; it never replays a removal.
use super::{
    candidates,
    connections::{Connection, LEGACY},
    terminal,
};
use crate::{
    models::*,
    service::{id, lock, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use ts_rs::TS;

mod source;
use source::ReviewedSource;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadRemovalPreview {
    #[serde(default)]
    pub downloader_id: Option<String>,
    pub id: String,
    pub download: Download,
    pub downloader_kind: DownloaderKind,
    pub delete_files_supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub local_source_path: Option<String>,
    pub expires_at: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DownloadRemovalState {
    Removing,
    Review,
    Removed,
    Failed,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadRemoval {
    #[serde(default)]
    pub downloader_id: Option<String>,
    pub id: String,
    pub download: Download,
    pub downloader_kind: DownloaderKind,
    pub delete_files: bool,
    pub state: DownloadRemovalState,
    pub error_code: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadRemovalPage {
    pub items: Vec<DownloadRemoval>,
    pub page: u32,
    pub total: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadRemovalBatchPreview {
    pub id: String,
    #[serde(default)]
    pub downloader_id: Option<String>,
    pub downloads: Vec<Download>,
    pub missing: Vec<String>,
    pub downloader_kind: DownloaderKind,
    pub delete_files_supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub local_source_paths: Option<Vec<String>>,
    pub expires_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadRemovalBatchFailure {
    pub hash: String,
    pub error_code: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadRemovalBatchResult {
    pub id: String,
    pub delete_files: bool,
    pub removals: Vec<DownloadRemoval>,
    pub failures: Vec<DownloadRemovalBatchFailure>,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StoredRemoval {
    result: DownloadRemoval,
    connection_key: String,
    account_key: String,
    task_ids: Vec<String>,
    #[serde(default)]
    local_cleanup_pending: bool,
}
#[derive(Clone)]
struct Pending {
    preview: DownloadRemovalPreview,
    connection_key: String,
    account_key: String,
    task_ids: Vec<String>,
    local_source: Option<ReviewedSource>,
}
#[derive(Clone)]
struct PendingBatch {
    id: String,
    downloads: Vec<Download>,
    missing: Vec<String>,
    connection_key: String,
    account_key: String,
    downloader_id: Option<String>,
    downloader_kind: DownloaderKind,
    delete_files_supported: bool,
    task_ids: HashMap<String, Vec<String>>,
    local_sources: HashMap<String, ReviewedSource>,
    attempt_ids: HashMap<String, String>,
    expires_at: String,
}
#[derive(Default)]
pub(crate) struct Reviews {
    pending: HashMap<String, Pending>,
    batch: Option<PendingBatch>,
}
fn failure(code: &str) -> AppError {
    AppError::new(code, "Review the current torrent and downloader connection before confirming removal. Interrupted removals are never replayed automatically.")
}
pub(crate) fn validate_hash(hash: &str) -> Result<()> {
    if ![40, 64].contains(&hash.len()) || !hash.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Err(AppError::new(
            "validation",
            "Select one valid torrent hash.",
        ));
    }
    Ok(())
}
fn validate_id(value: &str) -> Result<()> {
    uuid::Uuid::parse_str(value).map_err(|_| failure("validation"))?;
    Ok(())
}
fn same_torrent(a: &Download, b: &Download) -> bool {
    let mut a_tags = a.tags.clone();
    a_tags.sort();
    let mut b_tags = b.tags.clone();
    b_tags.sort();
    a.hash.eq_ignore_ascii_case(&b.hash)
        && a.name == b.name
        && a.content_path == b.content_path
        && a.category == b.category
        && a.size == b.size
        && a_tags == b_tags
}
fn target<'a>(snapshot: &'a [Download], hash: &str) -> Result<&'a Download> {
    snapshot
        .iter()
        .find(|v| v.hash.eq_ignore_ascii_case(hash))
        .ok_or_else(|| failure("download_removal_changed"))
}
impl Engine {
    fn removal_task_ids(&self, key: &str, download: &Download) -> Result<Vec<String>> {
        let mut ids = self
            .db
            .list::<DownloadTask>("download_tasks")?
            .into_iter()
            .filter(|task| {
                !terminal(task.state)
                    && task.connection_key.as_deref() == Some(key)
                    && !candidates(task, std::slice::from_ref(download)).is_empty()
            })
            .map(|task| task.id)
            .collect::<Vec<_>>();
        ids.sort();
        Ok(ids)
    }
    fn removal_connection(&self, selected: Option<&str>, account: &str) -> Result<Connection> {
        let connection = self.resolve_downloader(Some(selected.unwrap_or(LEGACY)))?;
        if connection.account_key()? != account {
            return Err(failure("download_removal_connection"));
        }
        Ok(connection)
    }
    pub async fn preview_download_removal(&self, hash: &str) -> Result<DownloadRemovalPreview> {
        self.preview_download_removal_on(hash, None).await
    }
    pub async fn preview_download_removal_on(
        &self,
        hash: &str,
        selected: Option<&str>,
    ) -> Result<DownloadRemovalPreview> {
        validate_hash(hash)?;
        let _gate = self
            .download_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let connection = self.resolve_downloader(selected)?;
        let settings = &connection.settings;
        let account_key = connection.account_key()?;
        let key = connection.key()?;
        let provider = self.downloader_connection(&connection).await?;
        let snapshot = provider.snapshot().await?;
        let download = target(&snapshot, hash)?.clone();
        let local_source = if settings.downloader_kind == DownloaderKind::Rtorrent {
            source::review(self, &connection, provider.as_ref(), &download, &snapshot)
                .await
                .ok()
        } else {
            None
        };
        self.check_downloader(selected, &connection)?;
        let task_ids = self.removal_task_ids(&key, &download)?;
        let preview = DownloadRemovalPreview {
            downloader_id: connection.id.clone(),
            id: id(),
            download,
            downloader_kind: settings.downloader_kind,
            delete_files_supported: settings.downloader_kind != DownloaderKind::Rtorrent
                || local_source.is_some(),
            local_source_path: local_source.as_ref().map(ReviewedSource::path),
            expires_at: (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
        };
        let mut reviews = lock(&self.download_removal_reviews)?;
        reviews
            .pending
            .retain(|_, value| value.preview.expires_at > now());
        if reviews.pending.len() >= 8 {
            return Err(failure("download_removal_limit"));
        }
        reviews.pending.insert(
            preview.id.clone(),
            Pending {
                preview: preview.clone(),
                connection_key: key,
                account_key,
                task_ids,
                local_source,
            },
        );
        Ok(preview)
    }
    pub fn discard_download_removal(&self, preview_id: &str) -> Result<()> {
        validate_id(preview_id)?;
        let mut reviews = lock(&self.download_removal_reviews)?;
        reviews.pending.remove(preview_id);
        if reviews
            .batch
            .as_ref()
            .is_some_and(|batch| batch.id == preview_id)
        {
            reviews.batch = None;
        }
        Ok(())
    }
    pub fn download_removals(&self, page: u32) -> Result<DownloadRemovalPage> {
        if !(1..=500).contains(&page) {
            return Err(failure("validation"));
        }
        let mut records = self.db.list::<StoredRemoval>("download_removals")?;
        records.sort_by(|left, right| {
            right
                .result
                .created_at
                .cmp(&left.result.created_at)
                .then(right.result.id.cmp(&left.result.id))
        });
        let total = records.len() as u32;
        let start = ((page - 1) * 20) as usize;
        let items = records
            .into_iter()
            .skip(start)
            .take(20)
            .map(|record| record.result)
            .collect();
        Ok(DownloadRemovalPage { items, page, total })
    }
    fn removal_tasks(
        &self,
        record: &StoredRemoval,
        state: DownloadTaskState,
        code: &str,
    ) -> Result<Vec<DownloadTask>> {
        let mut tasks = Vec::new();
        // Checking historical attempts must not supersede a newer reviewed removal.
        let newer = self.db.list::<StoredRemoval>("download_removals")?;
        for id in &record.task_ids {
            if newer.iter().any(|other| {
                other.result.state != DownloadRemovalState::Failed
                    && (&other.result.created_at, &other.result.id)
                        > (&record.result.created_at, &record.result.id)
                    && other.task_ids.contains(id)
            }) {
                continue;
            }
            if let Some(mut task) = self.db.get::<DownloadTask>("download_tasks", id)? {
                if terminal(task.state)
                    || task.connection_key.as_deref() != Some(&record.connection_key)
                {
                    continue;
                }
                task.state = state;
                task.error_code = Some(code.into());
                task.checked_at = Some(now());
                tasks.push(task);
            }
        }
        Ok(tasks)
    }
    fn publish_removal(
        &self,
        record: &StoredRemoval,
        restored: Option<&[DownloadTask]>,
    ) -> Result<()> {
        let (state, code) = if record.result.state == DownloadRemovalState::Removed {
            (DownloadTaskState::Missing, "download_removed")
        } else {
            (DownloadTaskState::Uncertain, "download_removal_review")
        };
        let tasks = if let Some(tasks) = restored {
            tasks.to_vec()
        } else {
            self.removal_tasks(record, state, code)?
        };
        self.db
            .commit_download_removal(&record.result.id, record, &tasks)?;
        self.emit("downloads", "Torrent removal state updated");
        self.emit("subscriptions", "Download removal needs acquisition review");
        Ok(())
    }
    pub async fn confirm_download_removal(
        &self,
        preview_id: &str,
        delete_files: bool,
        confirmed: bool,
        confirmed_files: bool,
    ) -> Result<DownloadRemoval> {
        validate_id(preview_id)?;
        if !confirmed || delete_files && !confirmed_files {
            return Err(failure("download_removal_confirmation"));
        }
        let _automation = self
            .automation_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let _downloads = self
            .download_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let _organization = self
            .organization_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let _processing = self
            .postprocess_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        if let Some(record) = self
            .db
            .get::<StoredRemoval>("download_removals", preview_id)?
        {
            if record.result.delete_files != delete_files {
                return Err(failure("download_removal_changed"));
            }
            return Ok(record.result);
        }
        let pending = lock(&self.download_removal_reviews)?
            .pending
            .get(preview_id)
            .filter(|value| value.preview.expires_at > now())
            .cloned()
            .ok_or_else(|| failure("download_removal_expired"))?;
        if delete_files && !pending.preview.delete_files_supported {
            return Err(failure("download_removal_unsupported"));
        }
        let settings = self.removal_connection(
            pending.preview.downloader_id.as_deref(),
            &pending.account_key,
        )?;
        let provider = self.downloader_connection(&settings).await?;
        let snapshot = provider.snapshot().await?;
        self.removal_connection(
            pending.preview.downloader_id.as_deref(),
            &pending.account_key,
        )?;
        if pending.preview.expires_at <= now()
            || !same_torrent(
                target(&snapshot, &pending.preview.download.hash)?,
                &pending.preview.download,
            )
            || self.removal_task_ids(&pending.connection_key, &pending.preview.download)?
                != pending.task_ids
        {
            return Err(failure("download_removal_changed"));
        }
        let local_source = if delete_files {
            if let Some(expected) = pending.local_source {
                let current = source::review(
                    self,
                    &settings,
                    provider.as_ref(),
                    &pending.preview.download,
                    &snapshot,
                )
                .await?;
                if current != expected || pending.preview.expires_at <= now() {
                    return Err(failure("download_removal_source_changed"));
                }
                self.removal_connection(
                    pending.preview.downloader_id.as_deref(),
                    &pending.account_key,
                )?;
                Some(current)
            } else {
                None
            }
        } else {
            None
        };
        let record = StoredRemoval {
            result: DownloadRemoval {
                downloader_id: pending.preview.downloader_id.clone(),
                id: preview_id.into(),
                download: pending.preview.download,
                downloader_kind: settings.settings.downloader_kind,
                delete_files,
                state: DownloadRemovalState::Removing,
                error_code: None,
                created_at: now(),
                updated_at: now(),
            },
            connection_key: pending.connection_key,
            account_key: pending.account_key,
            task_ids: pending.task_ids,
            local_cleanup_pending: local_source.is_some(),
        };
        self.execute_removal(
            provider.as_ref(),
            record,
            local_source.as_ref(),
            Some(preview_id),
        )
        .await
    }
    async fn execute_removal(
        &self,
        provider: &dyn crate::providers::DownloadProvider,
        mut record: StoredRemoval,
        local_source: Option<&ReviewedSource>,
        preview_id: Option<&str>,
    ) -> Result<DownloadRemoval> {
        let delete_files = record.result.delete_files;
        let prior_tasks = record
            .task_ids
            .iter()
            .map(|id| self.db.get::<DownloadTask>("download_tasks", id))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        // Commit intent and block automated acquisition/organization before the external write.
        self.publish_removal(&record, None)?;
        if let Some(preview_id) = preview_id {
            lock(&self.download_removal_reviews)?
                .pending
                .remove(preview_id);
        }
        let result = provider
            .remove(
                &record.result.download.hash,
                delete_files && local_source.is_none(),
            )
            .await;
        match result {
            Err(error) => {
                record.result.state = if [
                    "authentication",
                    "validation",
                    "download_removal_unsupported",
                ]
                .contains(&error.code.as_str())
                {
                    DownloadRemovalState::Failed
                } else {
                    DownloadRemovalState::Review
                };
                record.result.error_code = Some(error.code);
            }
            Ok(()) => {
                let observation = async {
                    let snapshot = provider.snapshot().await?;
                    self.removal_connection(
                        record.result.downloader_id.as_deref(),
                        &record.account_key,
                    )?;
                    Ok::<_, AppError>(snapshot)
                }
                .await;
                observe_result(
                    &mut record.result,
                    observation.as_deref().map_err(Clone::clone),
                );
                if let Some(source) =
                    local_source.filter(|_| record.result.state == DownloadRemovalState::Removed)
                {
                    let result = (|| -> Result<()> {
                        let _intake = lock(&self.intake_config_gate)?;
                        let _downloaders = lock(&self.downloader_config_gate)?;
                        let connection = self.resolve_downloader_locked(Some(
                            record.result.downloader_id.as_deref().unwrap_or(LEGACY),
                        ))?;
                        if connection.account_key()? != record.account_key {
                            return Err(failure("download_removal_connection"));
                        }
                        if !observation.as_ref().is_ok_and(|snapshot| {
                            source.exclusive(&connection, snapshot, &record.result.download.hash)
                        }) {
                            return Err(failure("download_removal_source_changed"));
                        }
                        source.remove(self, &connection, &record.result.download)
                    })();
                    record.local_cleanup_pending = result.is_err();
                    if record.local_cleanup_pending {
                        record.result.error_code = Some("download_removal_source_uncertain".into());
                    }
                }
            }
        }
        record.result.updated_at = now();
        let restore =
            (record.result.state == DownloadRemovalState::Failed).then_some(prior_tasks.as_slice());
        self.publish_removal(&record, restore)?;
        Ok(record.result)
    }
    pub async fn preview_download_removal_batch(
        &self,
        hashes: &[String],
        selected: Option<&str>,
    ) -> Result<DownloadRemovalBatchPreview> {
        if hashes.is_empty() || hashes.len() > 100 {
            return Err(AppError::new(
                "download_batch_limit",
                "Select between 1 and 100 torrents.",
            ));
        }
        let mut seen = std::collections::HashSet::new();
        for hash in hashes {
            validate_hash(hash)?;
            if !seen.insert(hash.to_ascii_lowercase()) {
                return Err(AppError::new(
                    "download_batch_duplicate",
                    "Each torrent can appear only once in a batch action.",
                ));
            }
        }
        let _gate = self
            .download_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let connection = self.resolve_downloader(selected)?;
        let settings = &connection.settings;
        let account_key = connection.account_key()?;
        let key = connection.key()?;
        let provider = self.downloader_connection(&connection).await?;
        let snapshot = provider.snapshot().await?;
        let mut downloads = Vec::new();
        let mut missing = Vec::new();
        let mut task_ids = HashMap::new();
        let mut local_sources = HashMap::new();
        for hash in hashes {
            match snapshot
                .iter()
                .find(|download| download.hash.eq_ignore_ascii_case(hash))
            {
                Some(download) => {
                    if settings.downloader_kind == DownloaderKind::Rtorrent {
                        if let Ok(source) = source::review(
                            self,
                            &connection,
                            provider.as_ref(),
                            download,
                            &snapshot,
                        )
                        .await
                        {
                            local_sources.insert(download.hash.to_ascii_lowercase(), source);
                        }
                    }
                    task_ids.insert(
                        download.hash.to_ascii_lowercase(),
                        self.removal_task_ids(&key, download)?,
                    );
                    downloads.push(download.clone());
                }
                None => missing.push(hash.clone()),
            }
        }
        self.check_downloader(selected, &connection)?;
        let local_source_paths = (!downloads.is_empty() && local_sources.len() == downloads.len())
            .then(|| {
                downloads
                    .iter()
                    .map(|download| local_sources[&download.hash.to_ascii_lowercase()].path())
                    .collect()
            });
        let preview = DownloadRemovalBatchPreview {
            id: id(),
            downloader_id: connection.id.clone(),
            downloads,
            missing,
            downloader_kind: settings.downloader_kind,
            delete_files_supported: settings.downloader_kind != DownloaderKind::Rtorrent
                || local_source_paths.is_some(),
            local_source_paths,
            expires_at: (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
        };
        lock(&self.download_removal_reviews)?.batch = Some(PendingBatch {
            id: preview.id.clone(),
            downloads: preview.downloads.clone(),
            missing: preview.missing.clone(),
            connection_key: key,
            account_key,
            downloader_id: preview.downloader_id.clone(),
            downloader_kind: preview.downloader_kind,
            delete_files_supported: preview.delete_files_supported,
            task_ids,
            local_sources,
            attempt_ids: preview
                .downloads
                .iter()
                .map(|download| (download.hash.to_ascii_lowercase(), id()))
                .collect(),
            expires_at: preview.expires_at.clone(),
        });
        Ok(preview)
    }
    pub async fn confirm_download_removal_batch(
        &self,
        preview_id: &str,
        delete_files: bool,
        confirmed: bool,
        confirmed_files: bool,
    ) -> Result<DownloadRemovalBatchResult> {
        validate_id(preview_id)?;
        if !confirmed || delete_files && !confirmed_files {
            return Err(failure("download_removal_confirmation"));
        }
        if let Some(saved) = self
            .db
            .get::<DownloadRemovalBatchResult>("download_removal_batches", preview_id)?
        {
            if saved.delete_files != delete_files {
                return Err(failure("download_removal_changed"));
            }
            return Ok(saved);
        }
        let _automation = self
            .automation_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let _downloads = self
            .download_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let _organization = self
            .organization_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let _processing = self
            .postprocess_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let pending = lock(&self.download_removal_reviews)?
            .batch
            .clone()
            .filter(|batch| batch.id == preview_id && batch.expires_at > now())
            .ok_or_else(|| failure("download_removal_expired"))?;
        if delete_files && !pending.delete_files_supported {
            return Err(failure("download_removal_unsupported"));
        }
        let mut prior = HashMap::new();
        for attempt in pending.attempt_ids.values() {
            if let Some(record) = self.db.get::<StoredRemoval>("download_removals", attempt)? {
                if record.result.delete_files != delete_files {
                    return Err(failure("download_removal_changed"));
                }
                prior.insert(attempt, record.result);
            }
        }
        let settings =
            self.removal_connection(pending.downloader_id.as_deref(), &pending.account_key)?;
        let provider = self.downloader_connection(&settings).await?;
        let snapshot = provider.snapshot().await?;
        self.removal_connection(pending.downloader_id.as_deref(), &pending.account_key)?;
        if pending.expires_at <= now() {
            return Err(failure("download_removal_expired"));
        }
        let mut removals = Vec::new();
        let mut failures = Vec::new();
        for download in &pending.downloads {
            let attempt = &pending.attempt_ids[&download.hash.to_ascii_lowercase()];
            if let Some(result) = prior.remove(attempt) {
                removals.push(result);
                continue;
            }
            let unchanged = snapshot
                .iter()
                .find(|item| item.hash.eq_ignore_ascii_case(&download.hash))
                .is_some_and(|item| same_torrent(item, download));
            let tasks = if unchanged {
                self.removal_task_ids(&pending.connection_key, download)?
            } else {
                Vec::new()
            };
            let expected = pending
                .task_ids
                .get(&download.hash.to_ascii_lowercase())
                .cloned()
                .unwrap_or_default();
            if !unchanged || tasks != expected {
                failures.push(DownloadRemovalBatchFailure {
                    hash: download.hash.clone(),
                    error_code: "download_removal_changed".into(),
                });
                continue;
            }
            let local_source = if delete_files {
                pending
                    .local_sources
                    .get(&download.hash.to_ascii_lowercase())
            } else {
                None
            };
            if let Some(expected) = local_source {
                let current =
                    source::review(self, &settings, provider.as_ref(), download, &snapshot).await;
                if !current.is_ok_and(|value| &value == expected) || pending.expires_at <= now() {
                    failures.push(DownloadRemovalBatchFailure {
                        hash: download.hash.clone(),
                        error_code: "download_removal_source_changed".into(),
                    });
                    continue;
                }
                self.removal_connection(pending.downloader_id.as_deref(), &pending.account_key)?;
            }
            let record = StoredRemoval {
                result: DownloadRemoval {
                    downloader_id: pending.downloader_id.clone(),
                    id: attempt.clone(),
                    download: download.clone(),
                    downloader_kind: pending.downloader_kind,
                    delete_files,
                    state: DownloadRemovalState::Removing,
                    error_code: None,
                    created_at: now(),
                    updated_at: now(),
                },
                connection_key: pending.connection_key.clone(),
                account_key: pending.account_key.clone(),
                task_ids: tasks,
                local_cleanup_pending: local_source.is_some(),
            };
            match self
                .execute_removal(provider.as_ref(), record, local_source, None)
                .await
            {
                Ok(removal) => removals.push(removal),
                Err(error) => {
                    failures.push(DownloadRemovalBatchFailure {
                        hash: download.hash.clone(),
                        error_code: error.code,
                    });
                    break;
                }
            }
        }
        failures.extend(
            pending
                .missing
                .into_iter()
                .map(|hash| DownloadRemovalBatchFailure {
                    hash,
                    error_code: "download_removal_changed".into(),
                }),
        );
        let result = DownloadRemovalBatchResult {
            id: preview_id.into(),
            delete_files,
            removals,
            failures,
        };
        self.db
            .put("download_removal_batches", preview_id, &result)?;
        let mut reviews = lock(&self.download_removal_reviews)?;
        if reviews
            .batch
            .as_ref()
            .is_some_and(|batch| batch.id == preview_id)
        {
            reviews.batch = None;
        }
        Ok(result)
    }
    pub async fn check_download_removal(&self, id: &str) -> Result<DownloadRemoval> {
        validate_id(id)?;
        let _automation = self
            .automation_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let _downloads = self
            .download_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let mut record = self
            .db
            .get::<StoredRemoval>("download_removals", id)?
            .ok_or_else(|| failure("not_found"))?;
        if matches!(
            record.result.state,
            DownloadRemovalState::Removed | DownloadRemovalState::Failed
        ) {
            return Ok(record.result);
        }
        let observation = async {
            let settings = self
                .removal_connection(record.result.downloader_id.as_deref(), &record.account_key)?;
            let snapshot = self
                .downloader_connection(&settings)
                .await?
                .snapshot()
                .await?;
            self.removal_connection(record.result.downloader_id.as_deref(), &record.account_key)?;
            Ok::<_, AppError>(snapshot)
        }
        .await;
        observe_result(
            &mut record.result,
            observation.as_deref().map_err(Clone::clone),
        );
        if record.local_cleanup_pending && record.result.state == DownloadRemovalState::Removed {
            record.result.error_code = Some("download_removal_source_uncertain".into());
        }
        record.result.updated_at = now();
        self.publish_removal(&record, None)?;
        Ok(record.result)
    }
    pub(crate) fn recover_download_removals(&self) -> Result<()> {
        for mut record in self.db.list::<StoredRemoval>("download_removals")? {
            if record.result.state == DownloadRemovalState::Removing {
                record.result.state = DownloadRemovalState::Review;
                record.result.error_code = Some("download_removal_interrupted".into());
                record.result.updated_at = now();
                self.publish_removal(&record, None)?;
            }
        }
        Ok(())
    }
    pub(crate) fn download_removal_task_states(
        &self,
    ) -> Result<HashMap<String, (DownloadTaskState, &'static str)>> {
        let mut records = self.db.list::<StoredRemoval>("download_removals")?;
        records.sort_by(|a, b| {
            (&a.result.created_at, &a.result.id).cmp(&(&b.result.created_at, &b.result.id))
        });
        let mut states = HashMap::new();
        for record in records {
            let state = match record.result.state {
                DownloadRemovalState::Failed => continue,
                DownloadRemovalState::Removed => (DownloadTaskState::Missing, "download_removed"),
                _ => (DownloadTaskState::Uncertain, "download_removal_review"),
            };
            for id in record.task_ids {
                states.insert(id, state);
            }
        }
        Ok(states)
    }
}
fn observe_result(record: &mut DownloadRemoval, observation: Result<&[Download]>) {
    match observation {
        Ok(snapshot)
            if !snapshot
                .iter()
                .any(|v| v.hash.eq_ignore_ascii_case(&record.download.hash)) =>
        {
            record.state = DownloadRemovalState::Removed;
            record.error_code = None;
        }
        Ok(_) => {
            record.state = DownloadRemovalState::Review;
            record.error_code = Some("download_removal_present".into());
        }
        Err(error) => {
            record.state = DownloadRemovalState::Review;
            record.error_code = Some(error.code);
        }
    }
}
