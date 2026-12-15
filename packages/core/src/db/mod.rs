//! Fjall-backed persistence: document store, claims, indexes, and event log.
mod blocking;
mod codec;
mod events;
mod indexes;
pub(crate) mod keys;
pub(crate) mod spaces;
mod tx;

pub use blocking::run_blocking;
pub use events::{
    delete_payload, delete_webhook_receipt, get_event, get_payload, get_webhook_receipt,
    get_webhook_receipt_by_request, get_webhook_receipt_by_sequence, insert_event,
    list_webhook_receipts, max_sequence, prune_payloads, put_webhook_receipt, read_max_sequence,
    record_payload, scan_events_after, StoredEvent, WebhookReceiptRecord,
};
pub use tx::WriteTxn;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct VideoOrganizationRecord {
    #[serde(flatten)]
    pub item: LibraryItem,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_source: Option<crate::storage_browser::StorageFileDownloadRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<crate::storage_browser::StorageTransferTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_destination: Option<crate::storage_browser::StorageFileDownloadRequest>,
}

#[derive(Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub(crate) struct OrganizedDownloadFile {
    pub fingerprint: String,
    pub library_item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_revision: Option<String>,
}

const ORGANIZED_DOWNLOAD_FILES: &str = "organized_download_files";
type WorkflowEventFilter<'a> = dyn Fn(&StoredEvent, Option<&serde_json::Value>) -> bool + 'a;

use crate::{models::*, AppError, Result};
use codec as errmap;
use fjall::{OptimisticTxDatabase, PersistMode, Readable};
use serde::{de::DeserializeOwned, Serialize};
use spaces::Keyspaces;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

/// Application storage format version for the Fjall layout (independent of legacy SQLite).
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

static REGISTRY: Mutex<Option<HashMap<PathBuf, Weak<DatabaseInner>>>> = Mutex::new(None);

#[derive(Clone, Default)]
pub struct WriteFailure {
    pub reject_put: Option<(String, Option<String>)>,
    pub reject_delete: Option<(String, Option<String>)>,
}

impl WriteFailure {
    pub fn check_put(&self, collection: &str, id: &str) -> Result<()> {
        if let Some((c, i)) = &self.reject_put {
            if c == collection && i.as_deref().is_none_or(|want| want == id) {
                return Err(AppError::new("database", "injected write failure"));
            }
        }
        Ok(())
    }
    pub fn check_delete(&self, collection: &str, id: &str) -> Result<()> {
        if let Some((c, i)) = &self.reject_delete {
            if c == collection && i.as_deref().is_none_or(|want| want == id) {
                return Err(AppError::new("database", "injected delete failure"));
            }
        }
        Ok(())
    }
}

struct DatabaseInner {
    db: OptimisticTxDatabase,
    spaces: Keyspaces,
    path: PathBuf,
    fail: Mutex<Option<WriteFailure>>,
    // Field order drops Fjall before releasing the profile lease.
    _lease: crate::profile::Lease,
}

pub struct Database {
    inner: Arc<DatabaseInner>,
}

impl Clone for Database {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        let parent = path.parent().ok_or_else(|| {
            AppError::new(
                "profile_lock",
                "Choose a database inside a profile directory.",
            )
        })?;
        let canonical_parent = parent.canonicalize().or_else(|_| {
            std::fs::create_dir_all(parent)?;
            parent.canonicalize()
        })?;
        let path = canonical_parent.join(
            path.file_name()
                .ok_or_else(|| AppError::new("profile_lock", "Invalid database path."))?,
        );

        {
            let mut guard = REGISTRY
                .lock()
                .map_err(|_| AppError::new("database", "Database registry unavailable"))?;
            let map = guard.get_or_insert_with(HashMap::new);
            if let Some(existing) = map.get(&path).and_then(|w| w.upgrade()) {
                return Ok(Self { inner: existing });
            }
        }

        crate::backups::offline::ensure_startup_ready(path.parent().ok_or_else(|| {
            AppError::new(
                "profile_lock",
                "Choose a database inside a profile directory.",
            )
        })?)?;
        let lease = crate::profile::Lease::shared(&path)?;
        std::fs::create_dir_all(&path)?;
        let db = OptimisticTxDatabase::builder(&path)
            .open()
            .map_err(errmap::map_err)?;
        let spaces = Keyspaces::open(&db)?;
        let inner = Arc::new(DatabaseInner {
            db,
            spaces,
            path: path.clone(),
            fail: Mutex::new(None),
            _lease: lease,
        });
        Self::ensure_schema(&inner)?;
        {
            let mut guard = REGISTRY
                .lock()
                .map_err(|_| AppError::new("database", "Database registry unavailable"))?;
            let map = guard.get_or_insert_with(HashMap::new);
            map.insert(path, Arc::downgrade(&inner));
        }
        Ok(Self { inner })
    }

    fn ensure_schema(inner: &DatabaseInner) -> Result<()> {
        let version = match inner
            .db
            .read_tx()
            .get(&inner.spaces.meta, keys::meta_schema())
            .map_err(errmap::map_err)?
        {
            Some(bytes) => {
                let text = std::str::from_utf8(&bytes)
                    .map_err(|e| AppError::new("database", e.to_string()))?;
                text.parse::<u32>()
                    .map_err(|e| AppError::new("database", e.to_string()))?
            }
            None => 0,
        };
        if version > CURRENT_SCHEMA_VERSION {
            return Err(AppError::new(
                "database_version",
                "This database was created by a newer version of MoviePilot Desktop. Upgrade the app before opening it.",
            ));
        }
        if version == 0 {
            tx::with_write_once(&inner.db, &inner.spaces, None, |tx| {
                tx.meta_put(
                    keys::meta_schema(),
                    CURRENT_SCHEMA_VERSION.to_string().into_bytes(),
                );
                if tx.meta_get(keys::meta_event_seq())?.is_none() {
                    tx.meta_put(keys::meta_event_seq(), 1u64.to_be_bytes());
                }
                tx.set_durable(true);
                Ok(())
            })?;
        }
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    pub fn inject_failure(&self, failure: Option<WriteFailure>) {
        if let Ok(mut guard) = self.inner.fail.lock() {
            *guard = failure;
        }
    }

    fn fail(&self) -> Option<WriteFailure> {
        self.inner.fail.lock().ok().and_then(|g| g.clone())
    }

    pub fn write<T>(&self, body: impl FnMut(&mut WriteTxn) -> Result<T>) -> Result<T> {
        tx::with_write(
            &self.inner.db,
            &self.inner.spaces,
            self.fail().as_ref(),
            body,
        )
    }

    pub fn write_once<T>(&self, body: impl FnOnce(&mut WriteTxn) -> Result<T>) -> Result<T> {
        tx::with_write_once(
            &self.inner.db,
            &self.inner.spaces,
            self.fail().as_ref(),
            body,
        )
    }

    pub(crate) fn read_tx(&self) -> fjall::Snapshot {
        self.inner.db.read_tx()
    }

    pub(crate) fn spaces(&self) -> &spaces::Keyspaces {
        &self.inner.spaces
    }

    pub(crate) fn fjall(&self) -> &OptimisticTxDatabase {
        &self.inner.db
    }

    pub fn persist(&self) -> Result<()> {
        self.inner
            .db
            .persist(PersistMode::SyncAll)
            .map_err(errmap::map_err)
    }

    pub fn put<T: Serialize>(&self, collection: &str, id: &str, value: &T) -> Result<()> {
        self.write_once(|tx| tx.put(collection, id, value))
    }

    pub(crate) fn replace_setting<T: Serialize + DeserializeOwned + Default>(
        &self,
        collection: &str,
        id: &str,
        value: &T,
        expected_revision: Option<&str>,
    ) -> Result<T> {
        self.write(|tx| {
            let previous = tx.get::<T>(collection, id)?.unwrap_or_default();
            check_setting_revision(&previous, expected_revision)?;
            tx.put(collection, id, value)?;
            Ok(previous)
        })
    }

    pub fn get<T: DeserializeOwned>(&self, collection: &str, id: &str) -> Result<Option<T>> {
        let space = self.inner.spaces.for_collection(collection);
        match self
            .inner
            .db
            .read_tx()
            .get(space, keys::doc(collection, id))
            .map_err(errmap::map_err)?
        {
            Some(bytes) => Ok(Some(codec::decode(&bytes)?)),
            None => Ok(None),
        }
    }

    pub(crate) fn get_at<T: DeserializeOwned>(
        &self,
        snapshot: &fjall::Snapshot,
        collection: &str,
        id: &str,
    ) -> Result<Option<T>> {
        let space = self.inner.spaces.for_collection(collection);
        match snapshot
            .get(space, keys::doc(collection, id))
            .map_err(errmap::map_err)?
        {
            Some(bytes) => Ok(Some(codec::decode(&bytes)?)),
            None => Ok(None),
        }
    }

    pub(crate) fn list_at<T: DeserializeOwned>(
        &self,
        snapshot: &fjall::Snapshot,
        collection: &str,
    ) -> Result<Vec<T>> {
        let space = self.inner.spaces.for_collection(collection);
        let prefix = keys::doc_prefix(collection);
        let mut values = Vec::new();
        for item in snapshot.prefix(space, &prefix) {
            let (_, value) = item.into_inner().map_err(errmap::map_err)?;
            values.push(codec::decode(&value)?);
        }
        values.reverse();
        Ok(values)
    }

    pub fn list<T: DeserializeOwned>(&self, collection: &str) -> Result<Vec<T>> {
        let space = self.inner.spaces.for_collection(collection);
        let prefix = keys::doc_prefix(collection);
        let mut values = Vec::new();
        for item in self.inner.db.read_tx().prefix(space, &prefix) {
            let (_, value) = item.into_inner().map_err(errmap::map_err)?;
            values.push(codec::decode(&value)?);
        }
        values.reverse();
        Ok(values)
    }

    /// Count documents in a collection without decoding bodies (quota / retention helpers).
    pub fn collection_len(&self, collection: &str) -> Result<usize> {
        let space = self.inner.spaces.for_collection(collection);
        let prefix = keys::doc_prefix(collection);
        let mut count = 0usize;
        for item in self.inner.db.read_tx().prefix(space, &prefix) {
            item.into_inner().map_err(errmap::map_err)?;
            count += 1;
        }
        Ok(count)
    }

    pub fn delete(&self, collection: &str, id: &str) -> Result<()> {
        self.write_once(|tx| tx.delete(collection, id))
    }

    pub fn update<T: Serialize + DeserializeOwned>(
        &self,
        collection: &str,
        id: &str,
        update: impl FnOnce(&mut T),
    ) -> Result<()> {
        self.write_once(|tx| {
            if let Some(mut value) = tx.get::<T>(collection, id)? {
                update(&mut value);
                tx.put(collection, id, &value)?;
            }
            Ok(())
        })
    }

    pub fn claim(&self, key: &str) -> Result<bool> {
        self.write_once(|tx| tx.claim(key))
    }

    pub fn unclaim(&self, key: &str) -> Result<()> {
        self.write_once(|tx| tx.unclaim(key))
    }

    pub fn has_claim(&self, key: &str) -> Result<bool> {
        self.inner
            .db
            .read_tx()
            .contains_key(&self.inner.spaces.claims, keys::claim(key))
            .map_err(errmap::map_err)
    }

    pub fn media_acquisitions(&self, kind: &str, id: u32) -> Result<Vec<SubscriptionAcquisition>> {
        let prefix = keys::idx_acq_media_prefix(kind, id);
        let snap = self.inner.db.read_tx();
        let mut out = Vec::new();
        for item in snap.prefix(&self.inner.spaces.idx, &prefix) {
            let (_, value) = item.into_inner().map_err(errmap::map_err)?;
            let acq_id = std::str::from_utf8(&value)
                .map_err(|e| AppError::new("database", e.to_string()))?;
            if let Some(record) =
                self.get::<SubscriptionAcquisition>("subscription_acquisitions", acq_id)?
            {
                out.push(record);
            }
        }
        out.reverse();
        Ok(out)
    }

    /// Persist the claim, job, task and acquisition before any external write.
    pub(crate) fn begin_download(
        &self,
        task: &DownloadTask,
        job: &Job,
        acquisition: Option<&SubscriptionAcquisition>,
        workflow_key: Option<&str>,
        music: Option<crate::downloads::MusicSubmission<'_>>,
        subtitle_source: Option<&crate::sites::TrackerSubtitleSource>,
    ) -> Result<()> {
        self.write_once(|tx| {
            if !tx.claim(&format!("download:{}", task.release_id))? {
                return Err(AppError::new(
                    "duplicate",
                    "This release was already submitted or needs review.",
                ));
            }
            tx.put("download_tasks", &task.id, task)?;
            if let Some(source) = subtitle_source {
                tx.put("download_subtitle_sources", &task.id, source)?;
            }
            tx.put("jobs", &job.id, job)?;
            if let Some(key) = workflow_key {
                tx.put("workflow_download_attempts", key, &task.id)?;
            }
            if let Some(record) = acquisition {
                tx.put("subscription_acquisitions", &record.id, record)?;
            }
            if let Some(music) = music {
                music.persist(tx, task)?;
            }
            Ok(())
        })
    }

    pub(crate) fn commit_downloads(
        &self,
        tasks: &[DownloadTask],
        job: Option<&Job>,
        monitor: Option<&DownloadMonitor>,
    ) -> Result<()> {
        self.write_once(|tx| {
            for task in tasks {
                if task.state == DownloadTaskState::Completed {
                    events::insert_event(
                        tx,
                        &format!("download_completed:{}", task.id),
                        WorkflowEventKind::DownloadCompleted,
                        &task.id,
                        &task.release_title,
                    )?;
                    events::record_payload(
                        tx,
                        &format!("download_completed:{}", task.id),
                        &serde_json::json!({
                            "download": {"id":task.id,"title":task.release_title,"media":task.media,"torrent_hash":task.torrent_hash,"content_path":task.content_path,"completed_at":task.checked_at}
                        }),
                    )?;
                }
                write_download_task(tx, task)?;
                update_task_acquisitions(tx, task)?;
                if crate::downloads::terminal(task.state) {
                    release_download_claim(tx, &task.release_id)?;
                }
            }
            if let Some(job) = job {
                tx.put("jobs", &job.id, job)?;
            }
            if let Some(monitor) = monitor {
                tx.put("download_monitor", "latest", monitor)?;
            }
            Ok(())
        })
    }

    pub(crate) fn commit_torrent_settings<T: Serialize>(
        &self,
        id: &str,
        record: &T,
        tasks: &[DownloadTask],
    ) -> Result<()> {
        self.write_once(|tx| {
            tx.put("torrent_settings", id, record)?;
            tx.put("organization_epoch", "current", &id)?;
            for task in tasks {
                write_download_task(tx, task)?;
                update_task_acquisitions(tx, task)?;
            }
            Ok(())
        })
    }

    pub(crate) fn commit_download_removal<T: Serialize>(
        &self,
        id: &str,
        record: &T,
        tasks: &[DownloadTask],
    ) -> Result<()> {
        self.write_once(|tx| {
            tx.put("download_removals", id, record)?;
            for task in tasks {
                write_download_task(tx, task)?;
                update_task_acquisitions(tx, task)?;
            }
            Ok(())
        })
    }

    pub(crate) fn commit_acquisition_review(
        &self,
        record: &SubscriptionAcquisition,
        task: Option<&DownloadTask>,
    ) -> Result<()> {
        self.write_once(|tx| {
            if let Some(task) = task {
                write_download_task(tx, task)?;
                update_task_acquisitions(tx, task)?;
            }
            tx.put("subscription_acquisitions", &record.id, record)?;
            if record.state == AcquisitionState::Ignored {
                release_download_claim(tx, &record.release_id)?;
            }
            Ok(())
        })
    }

    pub(crate) fn import_download_task(
        &self,
        task: &DownloadTask,
        record: &SubscriptionAcquisition,
    ) -> Result<()> {
        self.write_once(|tx| {
            let Some(mut current) = tx.get::<SubscriptionAcquisition>(
                "subscription_acquisitions",
                &record.id,
            )?
            else {
                return Ok(());
            };
            if current.download_task_id.is_none()
                && !matches!(
                    current.state,
                    AcquisitionState::Failed | AcquisitionState::Ignored
                )
            {
                let existing = active_task_for_release(tx, &task.release_id)?;
                current.download_task_id = Some(if let Some(existing) = existing {
                    let compatible = match (&existing.media, &task.media) {
                        (Some(known), Some(selected)) => {
                            known.id == selected.id
                                && known.kind == selected.kind
                                && known.provider == selected.provider
                                && known.same_episode_order(selected)
                        }
                        (None, None) => true,
                        _ => false,
                    };
                    if !compatible {
                        return Err(AppError::new("download_order_conflict", "This release already belongs to a different media identity or episode ordering. Review the existing download."));
                    }
                    existing.id
                } else {
                    tx.put("download_tasks", &task.id, task)?;
                    task.id.clone()
                });
                tx.put("subscription_acquisitions", &current.id, &current)?;
            }
            Ok(())
        })
    }

    pub(crate) fn record_organized_file(
        &self,
        key: &str,
        record: &VideoOrganizationRecord,
        task_ids: &[String],
        file: Option<OrganizedDownloadFile>,
        collection_member: bool,
    ) -> Result<()> {
        let item = &record.item;
        self.write_once(|tx| {
            tx.put("organized_files", key, &true)?;
            tx.put("library", &item.id, item)?;
            tx.put("video_organization_history", &item.id, record)?;
            if let Some(destination) = &record.storage_destination {
                tx.put(
                    "storage_organized_videos",
                    &crate::library::path_key(Path::new(&item.path)),
                    &(&item.id, &destination.revision),
                )?;
                tx.put("storage_transfer_destinations", &item.id, destination)?;
            }
            if let Some(mut file) = file {
                file.library_item_id = Some(item.id.clone());
                tx.put(ORGANIZED_DOWNLOAD_FILES, &item.path, &file)?;
                tx.put(
                    ORGANIZED_DOWNLOAD_FILES,
                    &crate::library::absolute_key(Path::new(&item.path)),
                    &file,
                )?;
            }
            Self::link_downloads_to_library(tx, item, task_ids, collection_member)
        })
    }

    pub(crate) fn organized_download_file(
        &self,
        destination: &str,
    ) -> Result<Option<OrganizedDownloadFile>> {
        if let Some(record) = self.get(ORGANIZED_DOWNLOAD_FILES, destination)? {
            return Ok(Some(record));
        }
        self.get(
            ORGANIZED_DOWNLOAD_FILES,
            &crate::library::absolute_key(Path::new(destination)),
        )
    }

    pub(crate) fn record_organized_companion(
        &self,
        key: &str,
        destination: &str,
        file: Option<OrganizedDownloadFile>,
    ) -> Result<()> {
        self.write_once(|tx| {
            tx.put("organized_files", key, &true)?;
            if let Some(file) = file {
                tx.put(ORGANIZED_DOWNLOAD_FILES, destination, &file)?;
            }
            Ok(())
        })
    }

    pub(crate) fn record_reused_download_file(
        &self,
        key: &str,
        destination: &str,
        media: &Media,
        record: &OrganizedDownloadFile,
        task_ids: &[String],
        collection_member: bool,
    ) -> Result<()> {
        self.write_once(|tx| {
            if let Some(id) = &record.library_item_id {
                let item: LibraryItem = tx
                    .get("library", id)?
                    .filter(|item| {
                        crate::organize::download_history::matches_media(item, destination, media)
                    })
                    .ok_or_else(crate::organize::download_history::destination_changed)?;
                Self::link_downloads_to_library(tx, &item, task_ids, collection_member)?;
            }
            tx.put("organized_files", key, &true)
        })
    }

    fn link_downloads_to_library(
        tx: &mut WriteTxn,
        item: &LibraryItem,
        task_ids: &[String],
        collection_member: bool,
    ) -> Result<()> {
        for task_id in task_ids {
            let Some(mut task) = tx.get::<DownloadTask>("download_tasks", task_id)? else {
                continue;
            };
            if collection_member {
                if task
                    .media
                    .as_ref()
                    .is_none_or(|known| known.kind == "movie")
                    && !task.library_item_ids.contains(&item.id)
                {
                    task.library_item_ids.push(item.id.clone());
                    tx.put("download_tasks", task_id, &task)?;
                }
                continue;
            }
            if task.media.as_ref().is_some_and(|known| {
                known.id != item.media.id
                    || known.kind != item.media.kind
                    || known.provider != item.media.provider
                    || !known.same_episode_order(&item.media)
                    || known
                        .episode_order_revision
                        .as_ref()
                        .is_some_and(|revision| {
                            item.media.episode_order_revision.as_ref() != Some(revision)
                        })
            }) {
                continue;
            }
            if task.media.is_none() {
                task.media = Some(item.media.clone());
            } else if let Some(media) = &mut task.media {
                if media.episode_order_revision.is_none() {
                    media.episode_order_revision = item.media.episode_order_revision.clone();
                }
            }
            if task.classification.is_none() {
                task.classification = item.classification.clone();
            }
            if !task.library_item_ids.contains(&item.id) {
                task.library_item_ids.push(item.id.clone());
            }
            tx.put("download_tasks", task_id, &task)?;
        }
        Ok(())
    }

    pub(crate) fn video_organization_history(&self) -> Result<Vec<VideoOrganizationRecord>> {
        let tx = self.inner.db.read_tx();
        let history = "video_organization_history";
        let mut receipts = HashMap::new();
        let mut recorded_paths = std::collections::HashSet::new();
        for item in tx.prefix(
            self.inner.spaces.for_collection(history),
            keys::doc_prefix(history),
        ) {
            let (_, value) = item.into_inner().map_err(errmap::map_err)?;
            let record: VideoOrganizationRecord = codec::decode(&value)?;
            recorded_paths.insert(record.item.path.clone());
            receipts.insert(record.item.id.clone(), record);
        }

        // Older profiles only recorded a completion marker for each published path.
        let markers = "organized_files";
        let prefix = keys::doc_prefix(markers);
        let mut paths = std::collections::HashSet::new();
        for item in tx.prefix(self.inner.spaces.for_collection(markers), &prefix) {
            let (key, _) = item.into_inner().map_err(errmap::map_err)?;
            if let Some((_, path)) = std::str::from_utf8(&key)
                .ok()
                .and_then(|key| key.strip_prefix(&prefix))
                .and_then(|key| key.split_once(':'))
            {
                paths.insert(path.to_owned());
            }
        }
        for item in tx.prefix(
            self.inner.spaces.for_collection("library"),
            keys::doc_prefix("library"),
        ) {
            let (_, value) = item.into_inner().map_err(errmap::map_err)?;
            let item: LibraryItem = codec::decode(&value)?;
            if paths.contains(&item.path) && !recorded_paths.contains(&item.path) {
                receipts
                    .entry(item.id.clone())
                    .or_insert(VideoOrganizationRecord {
                        item,
                        source: None,
                        storage_source: None,
                        moved_to: None,
                        storage_destination: None,
                    });
            }
        }
        Ok(receipts.into_values().collect())
    }

    pub(crate) fn commit_library_scan(
        &self,
        files: &[LibraryFile],
        items: &[LibraryItem],
        report: &LibraryScanReport,
        revisions: &crate::library::renames::FileRevisions,
        progress: crate::library::ScanProgress<'_>,
    ) -> Result<()> {
        self.write_once(|tx| {
            let settings: Settings = tx.get("settings", "main")?.unwrap_or_default();
            if settings.library_path != progress.library_path
                || (progress.import_nfo && !settings.library_auto_import_nfo)
            {
                return Err(AppError::new(
                    "source_changed",
                    "Library settings changed during scanning. Scan again.",
                ));
            }
            if let Some(revision) = progress.policy_revision {
                let policy: ClassificationState =
                    tx.get("classification", "state")?.unwrap_or_default();
                if policy.policy.revision != revision {
                    return Err(AppError::new(
                        "classification_changed",
                        "Classification policy changed during scanning. Scan again.",
                    ));
                }
            }
            for item in progress.imported {
                tx.put("library", &item.id, item)?;
            }
            tx.clear_collection("library_files")?;
            for file in files {
                tx.put("library_files", &file.id, file)?;
            }
            for item in items {
                if tx.get_raw("library", &item.id)?.is_some() {
                    tx.put("library", &item.id, item)?;
                }
            }
            tx.put("library_scan", "latest", report)?;
            tx.put("library_scan", "file_revisions", revisions)?;
            if let Some(next_path) = progress.next_nfo_path {
                tx.put("library_scan", "nfo_cursor", &(&report.root, next_path))?;
            } else {
                tx.delete("library_scan", "nfo_cursor")?;
            }
            Ok(())
        })
    }

    pub(crate) fn identify_library_file(
        &self,
        file: &LibraryFile,
        item: &LibraryItem,
    ) -> Result<()> {
        self.write_once(|tx| {
            tx.put("library", &item.id, item)?;
            tx.put("library_files", &file.id, file)?;
            Ok(())
        })
    }

    pub fn recover(&self) -> Result<()> {
        self.recover_plugin_events()?;
        self.recover_workflows()?;
        for mut delivery in self.list::<NotificationDelivery>("notification_deliveries")? {
            if delivery.state == NotificationDeliveryState::Sending {
                delivery.state = NotificationDeliveryState::Uncertain;
                delivery.error_code = Some("notification_interrupted".into());
                delivery.updated_at = crate::service::now();
                self.put("notification_deliveries", &delivery.id, &delivery)?;
            }
        }
        for mut record in self.list::<PostprocessTask>("postprocess")? {
            if record.state == PostprocessState::Running {
                record.state = PostprocessState::Review;
                record.error_code = Some("postprocess_interrupted".into());
                record.updated_at = crate::service::now();
                self.put("postprocess", &record.id, &record)?;
            }
        }
        for mut task in self.list::<DownloadTask>("download_tasks")? {
            if task.state == DownloadTaskState::Submitting {
                task.state = DownloadTaskState::Uncertain;
                task.error_code
                    .get_or_insert_with(|| "download_interrupted".into());
                self.commit_downloads(&[task], None, None)?;
            }
        }
        for mut acquisition in self.list::<SubscriptionAcquisition>("subscription_acquisitions")? {
            if acquisition.state == AcquisitionState::Pending {
                acquisition.state = AcquisitionState::Uncertain;
                self.put("subscription_acquisitions", &acquisition.id, &acquisition)?;
            }
        }
        let resumable = self.resumable_subscription_search_batch_ids()?;
        for mut job in self.list::<Job>("jobs")? {
            if job.state == "running" || job.state == "queued" {
                let resume = job
                    .subscription_search
                    .as_ref()
                    .and_then(|search| search.batch_id.as_ref())
                    .is_some_and(|batch_id| resumable.contains(batch_id));
                if resume {
                    if job.state == "running" {
                        job.state = "queued".into();
                        if let Some(search) = &mut job.subscription_search {
                            search.finished_at = None;
                            search.error_code = None;
                        }
                        self.put("jobs", &job.id, &job)?;
                    }
                    continue;
                }
                job.state = "interrupted".into();
                job.detail =
                    "Interrupted by application shutdown. Review external state before retrying."
                        .into();
                job.localized_detail = Some(LocalizedMessage::Interrupted);
                if let Some(search) = &mut job.subscription_search {
                    search.finished_at = Some(crate::service::now());
                    search.error_code = Some("subscription_search_interrupted".into());
                }
                self.put("jobs", &job.id, &job)?;
            }
        }
        self.close_interrupted_subscription_search_batches()?;
        Ok(())
    }

    pub(crate) fn next_workflow_event(
        &self,
        cursor: u32,
        kind: WorkflowEventKind,
        subject: Option<&str>,
        filter: Option<&WorkflowEventFilter<'_>>,
    ) -> Result<Option<crate::models::WorkflowEvent>> {
        let snap = self.inner.db.read_tx();
        for item in snap.prefix(&self.inner.spaces.events, "seq/") {
            let (_, value) = item.into_inner().map_err(errmap::map_err)?;
            let event: StoredEvent = codec::decode(&value)?;
            if event.sequence <= u64::from(cursor) {
                continue;
            }
            if event.kind != kind {
                continue;
            }
            if subject.is_some_and(|s| s != event.subject_id) {
                continue;
            }
            if let Some(filter) = filter {
                let payload = snap
                    .get(
                        &self.inner.spaces.events,
                        keys::event_payload(event.sequence),
                    )
                    .map_err(errmap::map_err)?
                    .map(|bytes| serde_json::from_slice(&bytes))
                    .transpose()?;
                if !filter(&event, payload.as_ref()) {
                    continue;
                }
            }
            return Ok(Some(event.to_workflow_event()));
        }
        Ok(None)
    }

    pub fn event_max_sequence(&self) -> Result<u64> {
        let snap = self.inner.db.read_tx();
        events::read_max_sequence(&snap, &self.inner.spaces.meta)
    }

    pub fn scan_events_after(
        &self,
        cursor: u64,
        end: Option<u64>,
        limit: usize,
    ) -> Result<Vec<(StoredEvent, Option<serde_json::Value>)>> {
        let snap = self.inner.db.read_tx();
        events::scan_events_after(&snap, &self.inner.spaces.events, cursor, end, limit)
    }

    /// Count sequenced workflow/plugin events (test and diagnostics helper).
    pub fn event_count(&self) -> Result<usize> {
        Ok(self.scan_events_after(0, None, usize::MAX)?.len())
    }

    /// Count event payloads currently stored alongside the event log.
    pub fn payload_count(&self) -> Result<usize> {
        Ok(self
            .scan_events_after(0, None, usize::MAX)?
            .into_iter()
            .filter(|(_, payload)| payload.is_some())
            .count())
    }

    pub(crate) fn webhook_receipts_for(
        &self,
        webhook_id: &str,
    ) -> Result<Vec<WebhookReceiptRecord>> {
        let snap = self.inner.db.read_tx();
        let mut receipts = events::list_webhook_receipts(&snap, &self.inner.spaces.events)?;
        receipts.retain(|r| r.webhook_id == webhook_id);
        receipts.sort_by(|a, b| {
            b.event_sequence
                .cmp(&a.event_sequence)
                .then(b.id.cmp(&a.id))
        });
        Ok(receipts)
    }

    pub(crate) fn webhook_receipt_by_sequence(
        &self,
        sequence: u64,
    ) -> Result<Option<WebhookReceiptRecord>> {
        let snap = self.inner.db.read_tx();
        events::get_webhook_receipt_by_sequence(&snap, &self.inner.spaces.events, sequence)
    }

    pub(crate) fn pending_webhook_for_workflow(
        &self,
        workflow_id: &str,
        after_sequence: u32,
    ) -> Result<bool> {
        let snap = self.inner.db.read_tx();
        for receipt in events::list_webhook_receipts(&snap, &self.inner.spaces.events)? {
            if receipt.event_sequence <= u64::from(after_sequence) {
                continue;
            }
            if let Ok(body) = receipt.as_receipt() {
                if body.workflow_id == workflow_id {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub(crate) fn list_id_prefix<T: DeserializeOwned>(
        &self,
        collection: &str,
        id_prefix: &str,
    ) -> Result<Vec<(String, T)>> {
        let space = self.inner.spaces.for_collection(collection);
        let prefix = format!("{}{id_prefix}", keys::doc_prefix(collection));
        let mut values = Vec::new();
        for item in self.inner.db.read_tx().prefix(space, &prefix) {
            let (key, value) = item.into_inner().map_err(errmap::map_err)?;
            let key =
                std::str::from_utf8(&key).map_err(|e| AppError::new("database", e.to_string()))?;
            let id = key
                .strip_prefix(&keys::doc_prefix(collection))
                .unwrap_or(key)
                .to_string();
            values.push((id, codec::decode(&value)?));
        }
        Ok(values)
    }
}

pub(crate) fn read_document<T: DeserializeOwned>(
    db: &Database,
    collection: &str,
    id: &str,
) -> Result<Option<T>> {
    db.get(collection, id)
}

pub(crate) fn write_document<T: Serialize>(
    tx: &mut WriteTxn,
    collection: &str,
    id: &str,
    value: &T,
) -> Result<()> {
    tx.put(collection, id, value)
}

fn release_download_claim(tx: &mut WriteTxn, release_id: &str) -> Result<()> {
    let active = !tx
        .idx_prefix(keys::idx_dl_release_prefix(release_id))?
        .is_empty();
    if !active {
        // Also check documents in case index is stale during transition.
        let tasks = tx.list::<DownloadTask>("download_tasks")?;
        let still = tasks
            .iter()
            .any(|t| t.release_id == release_id && !crate::downloads::terminal(t.state));
        if !still {
            tx.unclaim(&format!("download:{release_id}"))?;
        }
    }
    Ok(())
}

fn update_task_acquisitions(tx: &mut WriteTxn, task: &DownloadTask) -> Result<()> {
    let indexed = tx.idx_prefix(keys::idx_acq_task_prefix(&task.id))?;
    let mut ids: Vec<String> = indexed
        .into_iter()
        .filter_map(|(_, v)| String::from_utf8(v.to_vec()).ok())
        .collect();
    if ids.is_empty() {
        ids = tx
            .list::<SubscriptionAcquisition>("subscription_acquisitions")?
            .into_iter()
            .filter(|r| r.download_task_id.as_deref() == Some(task.id.as_str()))
            .map(|r| r.id)
            .collect();
    }
    for id in ids {
        let Some(mut record) =
            tx.get::<SubscriptionAcquisition>("subscription_acquisitions", &id)?
        else {
            continue;
        };
        if record.state == AcquisitionState::Ignored {
            continue;
        }
        record.state = crate::downloads::acquisition_state(task, &record.scope);
        record.error_code = task.error_code.clone();
        tx.put("subscription_acquisitions", &record.id, &record)?;
    }
    Ok(())
}

fn write_download_task(tx: &mut WriteTxn, task: &DownloadTask) -> Result<()> {
    let mut merged = task.clone();
    if let Some(current) = tx.get::<DownloadTask>("download_tasks", &task.id)? {
        merged.media = current.media.or(merged.media);
        merged.library_item_ids = current.library_item_ids;
        merged.organized_at = current.organized_at;
    }
    tx.put("download_tasks", &task.id, &merged)
}

fn active_task_for_release(tx: &WriteTxn, release_id: &str) -> Result<Option<DownloadTask>> {
    for (_, value) in tx.idx_prefix(keys::idx_dl_release_prefix(release_id))? {
        let id =
            std::str::from_utf8(&value).map_err(|e| AppError::new("database", e.to_string()))?;
        if let Some(task) = tx.get::<DownloadTask>("download_tasks", id)? {
            if !crate::downloads::terminal(task.state) {
                return Ok(Some(task));
            }
        }
    }
    for task in tx.list::<DownloadTask>("download_tasks")? {
        if task.release_id == release_id && !crate::downloads::terminal(task.state) {
            return Ok(Some(task));
        }
    }
    Ok(None)
}

impl Drop for DatabaseInner {
    fn drop(&mut self) {
        let _ = self.db.persist(PersistMode::SyncAll);
        if let Ok(mut guard) = REGISTRY.lock() {
            if let Some(map) = guard.as_mut() {
                map.remove(&self.path);
            }
        }
    }
}
pub(crate) fn setting_revision<T: serde::Serialize>(value: &T) -> crate::Result<String> {
    Ok(crate::cache::digest_hex(&crate::cache::sha256_json(value)?))
}

pub(crate) fn check_setting_revision<T: serde::Serialize>(
    value: &T,
    expected: Option<&str>,
) -> crate::Result<()> {
    if let Some(expected) = expected {
        if setting_revision(value)? != expected {
            return Err(crate::AppError::new(
                "setting_changed",
                "The setting changed. Reload it before saving.",
            ));
        }
    }
    Ok(())
}
