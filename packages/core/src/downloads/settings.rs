//! Reviewed per-torrent settings. Private tracker URLs exist only in expiring memory.
use super::source::{SourceContext, SourceOrganizationSummary, TorrentRootRename};
use crate::{
    models::*,
    service::{id, lock, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TorrentOperation {
    Tags,
    RemoveTags,
    Trackers,
    DownloadLimit,
    UploadLimit,
    Category,
    SeedingPolicy,
    SavePath,
    RenameRoot,
    PrepareDownloadLimit,
    PrepareUploadLimit,
    ActivateLimits,
    RebindDirectory,
}
impl TorrentOperation {
    fn affects_path(self) -> bool {
        matches!(
            self,
            Self::SavePath | Self::RenameRoot | Self::RebindDirectory
        )
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TorrentSettingsWarning {
    PauseForLimits,
    GlobalDownloadUnlimited,
    GlobalUploadUnlimited,
    DownloadLimitUnobserved,
    UploadLimitUnobserved,
    DownloadLimitPrecision,
    UploadLimitPrecision,
    SpeedMethodsUnavailable,
    PauseForDirectory,
    DirectoryUsesTorrentFolder,
    DirectoryPathUnconfirmed,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TorrentDirectoryLocation {
    /// Actual root returned by the downloader, including a multi-file torrent folder.
    pub directory: String,
    pub multi_file: bool,
    /// The reported content path agrees with the configured root.
    pub confirmed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TorrentSettings {
    pub download: Download,
    pub save_path: String,
    /// Units are reported by the provider; zero disables the per-torrent limit.
    pub speed_unit: String,
    pub download_limit: u32,
    pub upload_limit: u32,
    /// -2 inherits the global policy; -1 is unlimited.
    pub ratio_limit: f64,
    pub seeding_time_limit: i32,
    /// qBittorrent total seeding time; Transmission idle seeding time.
    pub seeding_time_kind: String,
    pub capabilities: Vec<TorrentOperation>,
    pub tracker_count: u32,
    /// Digest of stable settings, including private trackers; excludes transfer progress.
    pub revision: String,
    /// Limits which must be explicitly chosen when editing speed settings.
    #[serde(default)]
    pub explicit_limits: Vec<TorrentOperation>,
    #[serde(default)]
    pub warnings: Vec<TorrentSettingsWarning>,
    #[serde(default)]
    pub directory_location: Option<TorrentDirectoryLocation>,
    #[serde(skip)]
    #[ts(skip)]
    pub inactive_seeding_time_limit: i32,
}
#[derive(Clone, Default, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct TorrentSettingsPatch {
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub remove_tags: Option<Vec<String>>,
    #[serde(default)]
    pub trackers: Vec<String>,
    pub download_limit: Option<u32>,
    pub upload_limit: Option<u32>,
    pub category: Option<String>,
    pub ratio_limit: Option<f64>,
    pub seeding_time_limit: Option<i32>,
    pub save_path: Option<String>,
    pub rename_root: Option<TorrentRootRename>,
    pub rebind_directory: Option<String>,
}
impl std::fmt::Debug for TorrentSettingsPatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TorrentSettingsPatch")
            .field("tracker_count", &self.trackers.len())
            .finish_non_exhaustive()
    }
}
impl TorrentSettingsPatch {
    pub(crate) fn tags_to_remove(&self) -> &[String] {
        self.remove_tags.as_deref().unwrap_or_default()
    }
    fn affects_path(&self) -> bool {
        self.operations().iter().any(|op| op.affects_path())
    }
    fn destination(&self) -> Option<&str> {
        self.save_path
            .as_deref()
            .or(self.rebind_directory.as_deref())
    }
    pub fn checked_operations(&self, current: &TorrentSettings) -> Result<Vec<TorrentOperation>> {
        self.validate()?;
        let operations = self.operations();
        if operations
            .iter()
            .any(|op| !current.capabilities.contains(op))
        {
            return Err(failure("torrent_settings_unsupported"));
        }
        Ok(operations)
    }
    pub fn operations(&self) -> Vec<TorrentOperation> {
        use TorrentOperation::*;
        [
            (!self.tags.is_empty(), Tags),
            (!self.tags_to_remove().is_empty(), RemoveTags),
            (!self.trackers.is_empty(), Trackers),
            (self.download_limit.is_some(), DownloadLimit),
            (self.upload_limit.is_some(), UploadLimit),
            (self.category.is_some(), Category),
            (
                self.ratio_limit.is_some() || self.seeding_time_limit.is_some(),
                SeedingPolicy,
            ),
            (self.rename_root.is_some(), RenameRoot),
            (self.save_path.is_some(), SavePath),
            (self.rebind_directory.is_some(), RebindDirectory),
        ]
        .into_iter()
        .filter_map(|(present, operation)| present.then_some(operation))
        .collect()
    }
    pub fn validate(&self) -> Result<()> {
        let text =
            |s: &str, max| s.len() <= max && !s.chars().any(char::is_control) && s.trim() == s;
        if self.operations().is_empty()
            || self.rebind_directory.is_some()
                && (self.save_path.is_some() || self.rename_root.is_some())
            || self.tags.len() > 32
            || self.tags_to_remove().len() > 32
            || self.trackers.len() > 32
            || self
                .tags
                .iter()
                .chain(self.tags_to_remove())
                .any(|v| v.is_empty() || !text(v, 128) || v.contains(','))
            || self.tags_to_remove().iter().any(|tag| {
                let normalized = tag.to_ascii_lowercase();
                normalized == "moviepilot"
                    || normalized.starts_with("moviepilot-")
                    || self.tags.contains(tag)
            })
            || self
                .category
                .as_ref()
                .is_some_and(|v| !text(v, 128) || v.contains(['/', '\\']))
            || self.download_limit.is_some_and(|v| v > 2_000_000)
            || self.upload_limit.is_some_and(|v| v > 2_000_000)
            || self.ratio_limit.is_some_and(|v| {
                !v.is_finite() || !(v == -2.0 || v == -1.0 || (0.0..=100_000.0).contains(&v))
            })
            || self
                .seeding_time_limit
                .is_some_and(|v| !(v == -2 || v == -1 || (1..=10_000_000).contains(&v)))
        {
            return Err(failure("torrent_settings_validation"));
        }
        super::directory::validate(self.save_path.as_deref())?;
        super::directory::validate(self.rebind_directory.as_deref())?;
        if let Some(rename) = &self.rename_root {
            super::source::validate_rename(rename)?;
        }
        for tracker in &self.trackers {
            let url =
                url::Url::parse(tracker).map_err(|_| failure("torrent_settings_validation"))?;
            if !text(tracker, 4096)
                || url.host_str().is_none()
                || !matches!(url.scheme(), "http" | "https" | "udp")
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
            {
                return Err(failure("torrent_settings_validation"));
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TorrentSettingsReview {
    pub id: String,
    pub downloader_id: Option<String>,
    pub current: TorrentSettings,
    pub operations: Vec<TorrentOperation>,
    pub destination: Option<String>,
    pub rename_root: Option<TorrentRootRename>,
    pub source: Option<SourceOrganizationSummary>,
    pub expires_at: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TorrentOperationState {
    Pending,
    Applying,
    Accepted,
    Review,
    Skipped,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TorrentOperationResult {
    pub operation: TorrentOperation,
    pub state: TorrentOperationState,
    pub error_code: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TorrentSettingsResult {
    pub id: String,
    pub downloader_id: Option<String>,
    pub hash: String,
    pub name: String,
    pub operations: Vec<TorrentOperationResult>,
    pub destination: Option<String>,
    pub rename_root: Option<TorrentRootRename>,
    pub source: Option<SourceOrganizationSummary>,
    pub move_pending: bool,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TorrentSettingsHistory {
    pub items: Vec<TorrentSettingsResult>,
    pub page: u32,
    pub total: u32,
}
#[derive(Clone, Serialize, Deserialize)]
struct StoredResult {
    result: TorrentSettingsResult,
    account_key: String,
    connection_key: String,
    task_ids: Vec<String>,
    #[serde(default)]
    original_save_path: Option<String>,
}
#[derive(Clone)]
struct Pending {
    review: TorrentSettingsReview,
    patch: TorrentSettingsPatch,
    account_key: String,
    connection_key: String,
    source: Option<SourceContext>,
}
#[derive(Default)]
pub(crate) struct Reviews {
    pending: HashMap<String, Pending>,
}
pub(crate) fn failure(code: &str) -> AppError {
    AppError::new(code, "Reload the torrent settings and review changes. Interrupted writes are never replayed. Check a pending location change before organizing files.")
}
pub(crate) fn revision(current: &TorrentSettings, trackers: &[String]) -> Result<String> {
    let d = &current.download;
    let mut tags = d.tags.clone();
    tags.sort();
    let mut trackers = trackers.to_vec();
    trackers.sort();
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(&(
        &d.hash,
        &d.name,
        d.size,
        &d.content_path,
        &d.category,
        tags,
        &current.save_path,
        &current.speed_unit,
        current.download_limit,
        current.upload_limit,
        current.ratio_limit,
        current.seeding_time_limit,
        current.inactive_seeding_time_limit,
        &current.capabilities,
        trackers,
    ))?)))
}
fn validate_id(id: &str) -> Result<()> {
    uuid::Uuid::parse_str(id).map_err(|_| failure("validation"))?;
    Ok(())
}
impl Engine {
    pub async fn torrent_settings(
        &self,
        hash: &str,
        selected: Option<&str>,
    ) -> Result<TorrentSettings> {
        super::removal::validate_hash(hash)?;
        let connection = self.resolve_downloader(selected)?;
        let current = self
            .downloader_connection(&connection)
            .await?
            .torrent_settings(hash)
            .await?;
        self.check_downloader(selected, &connection)?;
        Ok(current)
    }
    pub async fn preview_torrent_settings(
        &self,
        hash: &str,
        selected: Option<&str>,
        expected_revision: &str,
        patch: TorrentSettingsPatch,
    ) -> Result<TorrentSettingsReview> {
        super::removal::validate_hash(hash)?;
        patch.validate()?;
        let _downloads = self
            .download_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let connection = self.resolve_downloader(selected)?;
        let provider = self.downloader_connection(&connection).await?;
        let current = provider.torrent_settings(hash).await?;
        self.check_downloader(selected, &connection)?;
        if current.revision != expected_revision {
            return Err(failure("torrent_settings_changed"));
        }
        let operations = provider.torrent_operations(&current, &patch)?;
        self.validate_root_change(provider.as_ref(), &connection, &current, &patch)
            .await?;
        self.check_downloader(selected, &connection)?;
        if patch.affects_path() && self.torrent_move_blocked(&connection.key()?, hash)? {
            return Err(failure("torrent_move_pending"));
        }
        let review = TorrentSettingsReview {
            id: id(),
            downloader_id: connection.id.clone(),
            current,
            operations,
            destination: patch.destination().map(str::to_owned),
            rename_root: patch.rename_root.clone(),
            source: None,
            expires_at: (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
        };
        let mut reviews = lock(&self.torrent_settings_reviews)?;
        reviews
            .pending
            .retain(|_, value| value.review.expires_at > now());
        if reviews.pending.len() >= 8 {
            return Err(failure("torrent_settings_limit"));
        }
        reviews.pending.insert(
            review.id.clone(),
            Pending {
                review: review.clone(),
                patch,
                account_key: connection.account_key()?,
                connection_key: connection.key()?,
                source: None,
            },
        );
        Ok(review)
    }
    pub(crate) fn attach_source_review(
        &self,
        review_id: &str,
        context: SourceContext,
    ) -> Result<()> {
        let mut reviews = lock(&self.torrent_settings_reviews)?;
        let pending = reviews
            .pending
            .get_mut(review_id)
            .ok_or_else(|| failure("torrent_settings_expired"))?;
        pending.review.source = Some(context.summary.clone());
        pending.source = Some(context);
        Ok(())
    }
    async fn validate_root_change(
        &self,
        provider: &dyn crate::providers::DownloadProvider,
        connection: &super::connections::Connection,
        current: &TorrentSettings,
        patch: &TorrentSettingsPatch,
    ) -> Result<()> {
        if patch.rename_root.is_none() && patch.save_path.is_none() {
            return Ok(());
        }
        let mut destinations = vec![];
        if let Some(rename) = &patch.rename_root {
            let root = provider.root_folder(current).await?;
            if root.name != rename.old_name || root.revision != rename.revision {
                return Err(super::source::failure("source_root_changed"));
            }
            for directory in [Some(current.save_path.as_str()), patch.save_path.as_deref()]
                .into_iter()
                .flatten()
            {
                destinations.push(super::source::joined(
                    directory,
                    std::slice::from_ref(&rename.new_name),
                ));
            }
        } else if let Some(target) = &patch.save_path {
            let content = super::source::normalized(&current.download.content_path);
            let prefix = format!(
                "{}/",
                super::source::normalized(&current.save_path).trim_end_matches('/')
            );
            if let Some(relative) = content.strip_prefix(&prefix).filter(|v| !v.is_empty()) {
                let destination = super::source::joined(target, &[relative.to_owned()]);
                super::directory::validate(Some(&destination))?;
                destinations.push(destination);
            }
        }
        if destinations.is_empty() {
            return Ok(());
        }
        let snapshot = provider.snapshot().await?;
        for destination in destinations {
            if snapshot.iter().any(|v| {
                v.hash != current.download.hash
                    && (super::source::normalized(&v.content_path) == destination
                        || super::source::normalized(&v.content_path)
                            .starts_with(&format!("{destination}/"))
                        || !v.content_path.is_empty()
                            && destination.starts_with(&format!(
                                "{}/",
                                super::source::normalized(&v.content_path)
                            )))
            }) {
                return Err(super::source::failure("source_destination_exists"));
            }
            super::source::check_local_destination(
                &destination,
                &connection.settings.path_mappings,
            )?;
        }
        Ok(())
    }
    pub fn discard_torrent_settings(&self, review_id: &str) -> Result<()> {
        validate_id(review_id)?;
        lock(&self.torrent_settings_reviews)?
            .pending
            .remove(review_id);
        Ok(())
    }
    pub fn torrent_settings_history(&self, page: u32) -> Result<TorrentSettingsHistory> {
        if !(1..=500).contains(&page) {
            return Err(failure("validation"));
        }
        let mut records = self.db.list::<StoredResult>("torrent_settings")?;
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
        Ok(TorrentSettingsHistory { items, page, total })
    }
    pub(crate) fn torrent_move_blocked(&self, key: &str, hash: &str) -> Result<bool> {
        Ok(self
            .db
            .list::<StoredResult>("torrent_settings")?
            .iter()
            .any(|v| {
                v.result.move_pending
                    && v.connection_key == key
                    && v.result.hash.eq_ignore_ascii_case(hash)
            }))
    }
    pub(crate) fn torrent_move_tasks(&self) -> Result<HashSet<String>> {
        Ok(self
            .db
            .list::<StoredResult>("torrent_settings")?
            .into_iter()
            .filter(|v| v.result.move_pending)
            .flat_map(|v| v.task_ids)
            .collect())
    }
    pub async fn confirm_torrent_settings(
        &self,
        review_id: &str,
        confirmed_move: bool,
    ) -> Result<TorrentSettingsResult> {
        validate_id(review_id)?;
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
        if let Some(saved) = self.db.get::<StoredResult>("torrent_settings", review_id)? {
            return Ok(saved.result);
        }
        let pending = lock(&self.torrent_settings_reviews)?
            .pending
            .get(review_id)
            .filter(|v| v.review.expires_at > now())
            .cloned()
            .ok_or_else(|| failure("torrent_settings_expired"))?;
        if pending.patch.affects_path() && !confirmed_move {
            return Err(failure(if pending.patch.rebind_directory.is_some() {
                "torrent_rebind_confirmation"
            } else {
                "torrent_move_confirmation"
            }));
        }
        let selected = pending
            .review
            .downloader_id
            .as_deref()
            .unwrap_or(super::connections::LEGACY);
        let connection = self.resolve_downloader(Some(selected))?;
        if connection.account_key()? != pending.account_key {
            return Err(failure("torrent_settings_changed"));
        }
        let provider = self.downloader_connection(&connection).await?;
        let current = provider
            .torrent_settings(&pending.review.current.download.hash)
            .await?;
        self.check_downloader(Some(selected), &connection)?;
        if pending.review.expires_at <= now() || current.revision != pending.review.current.revision
        {
            return Err(failure("torrent_settings_changed"));
        }
        if provider.torrent_operations(&current, &pending.patch)? != pending.review.operations {
            return Err(failure("torrent_settings_changed"));
        }
        if pending.patch.affects_path()
            && self.torrent_move_blocked(&pending.connection_key, &current.download.hash)?
        {
            return Err(failure("torrent_move_pending"));
        }
        self.validate_root_change(provider.as_ref(), &connection, &current, &pending.patch)
            .await?;
        if let Some(context) = &pending.source {
            self.check_source_context(selected, &current, context)?;
        }
        self.check_downloader(Some(selected), &connection)?;
        let mut tasks = self
            .db
            .list::<DownloadTask>("download_tasks")?
            .into_iter()
            .filter(|task| {
                !super::terminal(task.state)
                    && task.connection_key.as_deref() == Some(&pending.connection_key)
                    && !super::candidates(task, std::slice::from_ref(&current.download)).is_empty()
            })
            .collect::<Vec<_>>();
        let mut record = StoredResult {
            result: TorrentSettingsResult {
                id: review_id.into(),
                downloader_id: connection.id.clone(),
                hash: current.download.hash.clone(),
                name: current.download.name.clone(),
                operations: pending
                    .review
                    .operations
                    .iter()
                    .map(|operation| TorrentOperationResult {
                        operation: *operation,
                        state: TorrentOperationState::Pending,
                        error_code: None,
                    })
                    .collect(),
                destination: pending.patch.destination().map(str::to_owned),
                rename_root: pending.patch.rename_root.clone(),
                source: pending.source.as_ref().map(|v| v.summary.clone()),
                move_pending: false,
                created_at: now(),
                updated_at: now(),
            },
            account_key: pending.account_key,
            connection_key: pending.connection_key,
            task_ids: tasks.iter().map(|v| v.id.clone()).collect(),
            original_save_path: Some(current.save_path.clone()),
        };
        let prior_tasks = tasks.clone();
        self.db.put("torrent_settings", review_id, &record)?;
        lock(&self.torrent_settings_reviews)?
            .pending
            .remove(review_id);
        for index in 0..record.result.operations.len() {
            let op = record.result.operations[index].operation;
            if matches!(
                op,
                TorrentOperation::PrepareUploadLimit | TorrentOperation::ActivateLimits
            ) && record.result.operations[..index].iter().any(|prior| {
                matches!(
                    prior.operation,
                    TorrentOperation::PrepareDownloadLimit | TorrentOperation::PrepareUploadLimit
                ) && prior.state != TorrentOperationState::Accepted
            }) {
                record.result.operations[index].state = TorrentOperationState::Skipped;
                record.result.operations[index].error_code =
                    Some("rtorrent_limits_unprepared".into());
                self.db.put("torrent_settings", review_id, &record)?;
                continue;
            }
            if self.check_downloader(Some(selected), &connection).is_err()
                || pending.source.as_ref().is_some_and(|context| {
                    self.check_source_context(selected, &current, context)
                        .is_err()
                })
            {
                for value in &mut record.result.operations[index..] {
                    value.state = TorrentOperationState::Skipped;
                    value.error_code = Some("torrent_settings_changed".into());
                }
                self.db.put("torrent_settings", review_id, &record)?;
                break;
            }
            let prior_hold = record.result.move_pending;
            let changes_path = op.affects_path();
            record.result.operations[index].state = TorrentOperationState::Applying;
            if changes_path {
                record.result.move_pending = true;
                for task in &mut tasks {
                    task.state = DownloadTaskState::Uncertain;
                    task.error_code = Some("torrent_move_pending".into());
                }
                self.db
                    .commit_torrent_settings(review_id, &record, &tasks)?;
            } else {
                self.db.put("torrent_settings", review_id, &record)?;
            }
            let result = provider.update_torrent(&current, &pending.patch, op).await;
            let value = &mut record.result.operations[index];
            match result {
                Ok(()) => value.state = TorrentOperationState::Accepted,
                Err(error) => {
                    value.state = TorrentOperationState::Review;
                    if changes_path
                        && !prior_hold
                        && [
                            "authentication",
                            "validation",
                            "torrent_settings_unsupported",
                        ]
                        .contains(&error.code.as_str())
                    {
                        record.result.move_pending = false;
                    }
                    value.error_code = Some(error.code);
                }
            }
            record.result.updated_at = now();
            if changes_path && !record.result.move_pending {
                self.db
                    .commit_torrent_settings(review_id, &record, &prior_tasks)?;
            } else {
                self.db.put("torrent_settings", review_id, &record)?;
            }
            if op == TorrentOperation::RenameRoot
                && record.result.operations[index].state != TorrentOperationState::Accepted
            {
                for value in &mut record.result.operations[index + 1..] {
                    value.state = TorrentOperationState::Skipped;
                    value.error_code = Some("source_root_unconfirmed".into());
                }
                self.db.put("torrent_settings", review_id, &record)?;
                break;
            }
        }
        self.emit("downloads", "Torrent settings updated");
        Ok(record.result)
    }
    /// Read-only verification. In particular, this never retries a relocation.
    pub async fn check_torrent_settings(&self, result_id: &str) -> Result<TorrentSettingsResult> {
        validate_id(result_id)?;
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
            .get::<StoredResult>("torrent_settings", result_id)?
            .ok_or_else(|| failure("not_found"))?;
        // Acquiring the gates proves no confirmation write is running. A cancelled
        // future can leave a durable intent in this process, without a restart.
        let mut interrupted = false;
        for operation in &mut record.result.operations {
            if operation.state == TorrentOperationState::Applying {
                operation.state = TorrentOperationState::Review;
                operation.error_code = Some("torrent_settings_interrupted".into());
                interrupted = true;
            } else if operation.state == TorrentOperationState::Pending {
                operation.state = TorrentOperationState::Skipped;
                interrupted = true;
            }
        }
        if interrupted {
            record.result.updated_at = now();
            self.db.put("torrent_settings", result_id, &record)?;
        }
        if !record.result.move_pending {
            return Ok(record.result);
        }
        let selected = record
            .result
            .downloader_id
            .as_deref()
            .unwrap_or(super::connections::LEGACY);
        let connection = self.resolve_downloader(Some(selected))?;
        if connection.account_key()? != record.account_key {
            return Err(failure("torrent_settings_changed"));
        }
        let provider = self.downloader_connection(&connection).await?;
        let current = provider.torrent_settings(&record.result.hash).await?;
        let rejected = |op: &TorrentOperationResult| {
            matches!(
                op.state,
                TorrentOperationState::Skipped | TorrentOperationState::Pending
            ) || op.error_code.as_deref().is_some_and(|code| {
                [
                    "authentication",
                    "validation",
                    "torrent_settings_unsupported",
                ]
                .contains(&code)
            })
        };
        let location_sent = record.result.operations.iter().any(|v| {
            matches!(
                v.operation,
                TorrentOperation::SavePath | TorrentOperation::RebindDirectory
            ) && !rejected(v)
        });
        let destination = if location_sent {
            record.result.destination.as_ref()
        } else {
            record.original_save_path.as_ref()
        };
        let same_path = destination.is_some_and(|v| {
            super::source::normalized(v) == super::source::normalized(&current.save_path)
        });
        let rename_sent = record
            .result
            .operations
            .iter()
            .any(|v| v.operation == TorrentOperation::RenameRoot && !rejected(v));
        let same_root = if rename_sent {
            let root = provider.root_folder(&current).await?;
            record
                .result
                .rename_root
                .as_ref()
                .is_some_and(|v| v.new_name == root.name)
        } else {
            true
        };
        self.check_downloader(Some(selected), &connection)?;
        if same_path
            && same_root
            && current
                .directory_location
                .as_ref()
                .is_none_or(|location| location.confirmed)
            && current.download.state != "moving"
            && current.download.name == record.result.name
        {
            record.result.move_pending = false;
            for op in &mut record.result.operations {
                if op.operation.affects_path() && !rejected(op) {
                    op.state = TorrentOperationState::Accepted;
                    op.error_code = None;
                }
            }
            record.result.updated_at = now();
            self.db.put("torrent_settings", result_id, &record)?;
        }
        Ok(record.result)
    }
    pub(crate) fn recover_torrent_settings(&self) -> Result<()> {
        for mut record in self.db.list::<StoredResult>("torrent_settings")? {
            let mut changed = false;
            for op in &mut record.result.operations {
                if op.state == TorrentOperationState::Applying {
                    op.state = TorrentOperationState::Review;
                    op.error_code = Some("torrent_settings_interrupted".into());
                    changed = true;
                } else if op.state == TorrentOperationState::Pending {
                    op.state = TorrentOperationState::Skipped;
                    changed = true;
                }
            }
            if changed {
                record.result.updated_at = now();
                self.db
                    .put("torrent_settings", &record.result.id, &record)?;
            }
        }
        Ok(())
    }
}
