//! Local file manager. Remote downloader paths are never treated as local paths.
mod export;
pub(crate) mod filesystem;
mod transfer;
pub(crate) use transfer::{
    storage_transfer_job_id, OrganizationVideo, UploadSource, MANUAL_ORGANIZATION_PREFIX,
    ORGANIZATION_TRANSFERS,
};
mod webdav;
use crate::{
    library::{path_key, trusted_root},
    models::Job,
    service::{lock, now},
    AppError, Engine, Result,
};
pub use export::{StorageExportChunk, StorageExportChunkRequest, StorageExportManifest};
pub use filesystem::{StorageDeleteReview, StorageEntry, StorageEntryKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
pub use transfer::{
    StorageTransferMode, StorageTransferRequest, StorageTransferReview, StorageTransferTarget,
};
use ts_rs::TS;
pub(crate) use webdav::is_remote_root;
pub(crate) use webdav::AliPanRuntime;
pub(crate) use webdav::U115Pending;
pub use webdav::{AliPanAuthorization, AliPanAuthorizationStatus};
pub use webdav::{
    StorageConnection, StorageConnectionConfig, StorageConnectionCredentials,
    StorageRemoteFileDownloadRequest, StorageRemoteListRequest,
};

/// Synchronous base64 download responses stay under the control transport limit.
pub const INLINE_DOWNLOAD_LIMIT: u64 = 16 * 1024 * 1024;
/// Durable chunked exports raise the intentional file-manager download ceiling.
pub const MAX_EXPORT_BYTES: u64 = 512 * 1024 * 1024;
/// Raw chunk size; base64 stays under the 16 MiB command response bound.
pub const EXPORT_CHUNK_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum StorageRootKind {
    Library,
    Downloads,
    Intake,
    Remote,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageRoot {
    pub id: String,
    pub kind: StorageRootKind,
    pub name: String,
    pub path: String,
    pub available: bool,
    pub revision: String,
    /// When true, the file manager hides create/rename/delete for this root.
    #[serde(default)]
    pub read_only: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StoragePage {
    pub root: StorageRoot,
    pub path: String,
    pub entries: Vec<StorageEntry>,
    pub truncated: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageUsage {
    pub total: f64,
    pub available: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageOption {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageCatalogEntry {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    pub name_i18n: String,
    pub icon: String,
    pub remote: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StorageListRequest {
    pub root_id: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub show_hidden: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StorageCreateDirectoryRequest {
    pub root_id: String,
    pub root_revision: String,
    #[serde(default)]
    pub path: String,
    pub name: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StorageRenameRequest {
    pub root_id: String,
    pub root_revision: String,
    pub path: String,
    pub revision: String,
    pub name: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StorageImagePreviewRequest {
    pub root_id: String,
    pub root_revision: String,
    pub path: String,
    pub revision: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageImagePreview {
    pub mime_type: String,
    pub data: String,
    pub revision: String,
    pub width: u32,
    pub height: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StorageFileDownloadRequest {
    pub root_id: String,
    pub root_revision: String,
    pub path: String,
    pub revision: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageFileDownload {
    pub name: String,
    pub mime_type: String,
    pub data: String,
    pub size: u64,
    pub revision: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StorageDeleteRequest {
    pub root_id: String,
    pub root_revision: String,
    pub path: String,
    /// Exact bounded tree snapshot returned by preview_storage_delete.
    pub revision: String,
    pub confirmed: bool,
}

fn failure(code: &str) -> AppError {
    let message = match code {
        "storage_path" => "Choose a relative path inside an available configured local directory.",
        "storage_name" => {
            "Choose a portable file name without separators, reserved names or special characters."
        }
        "storage_changed" => {
            "The directory, file or configured root changed. Refresh and review it again."
        }
        "storage_exists" => "The destination already exists. No file was overwritten.",
        "storage_limit" => "This directory exceeds the file manager's depth or entry limits.",
        "storage_link" => "Links, junctions and special files cannot be modified or traversed.",
        "storage_confirmation" => "Review the deletion snapshot and confirm before deleting files.",
        "storage_protected" => {
            "Configured roots and the application profile cannot be renamed or deleted."
        }
        "storage_image" => "Only valid JPEG and PNG images can be previewed.",
        "storage_size" => "Images larger than 4 MiB cannot be previewed.",
        "storage_download_size" => {
            "Files larger than 16 MiB require a chunked export job from the file manager."
        }
        "storage_export_size" => {
            "Files larger than 512 MiB cannot be exported from the file manager."
        }
        "storage_export" => {
            "The file export is unavailable. Start a new export after the job completes."
        }
        _ => "The configured local directory is unavailable. Check Settings and filesystem access.",
    };
    AppError::new(code, message)
}
pub(super) fn digest(value: &impl Serialize) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(value)?)))
}
fn display(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
pub(crate) fn contains(parent: &Path, child: &Path) -> bool {
    let parent = path_key(parent);
    let child = path_key(child);
    parent == child || child.starts_with(&format!("{}/", parent.trim_end_matches('/')))
}
fn mime_type(name: &str) -> String {
    let extension = Path::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase());
    match extension.as_deref() {
        Some("txt") | Some("log") => "text/plain",
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        Some("html") | Some("htm") => "text/html",
        Some("csv") => "text/csv",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        Some("m4a") => "audio/mp4",
        Some("mp4") => "video/mp4",
        Some("mkv") => "video/x-matroska",
        Some("webm") => "video/webm",
        Some("pdf") => "application/pdf",
        Some("zip") => "application/zip",
        Some("gz") => "application/gzip",
        _ => "application/octet-stream",
    }
    .into()
}

fn image_preview(bytes: &[u8], name: &str, revision: String) -> Result<StorageImagePreview> {
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(failure("storage_size"));
    }
    let mime = mime_type(name);
    let format = match mime.as_str() {
        "image/jpeg" => image::ImageFormat::Jpeg,
        "image/png" => image::ImageFormat::Png,
        _ => return Err(failure("storage_image")),
    };
    if image::guess_format(bytes).ok() != Some(format) {
        return Err(failure("storage_image"));
    }
    let (width, height) = image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
        .into_dimensions()
        .map_err(|_| failure("storage_image"))?;
    use base64::Engine as _;
    Ok(StorageImagePreview {
        mime_type: mime,
        data: base64::engine::general_purpose::STANDARD.encode(bytes),
        revision,
        width,
        height,
    })
}
pub(super) struct CancelOnDrop(pub(super) Arc<AtomicBool>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Engine {
    pub fn storage_catalog(&self) -> Vec<StorageCatalogEntry> {
        [
            ("local", "本地", "Local", "mdi-folder-multiple-outline"),
            ("alipan", "阿里云盘", "AliPan", "mdi-cloud-outline"),
            ("u115", "115网盘", "115", "mdi-cloud-outline"),
            ("rclone", "RClone", "RClone", "mdi-server-network-outline"),
            (
                "alist",
                "OpenList",
                "OpenList",
                "mdi-server-network-outline",
            ),
            ("alistgo", "AList", "AList", "mdi-server-network-outline"),
            ("smb", "SMB网络共享", "SMB", "mdi-folder-network-outline"),
            ("webdav", "WebDAV", "WebDAV", "mdi-folder-network-outline"),
        ]
        .into_iter()
        .map(|(kind, name, name_i18n, icon)| StorageCatalogEntry {
            kind: kind.into(),
            name: name.into(),
            name_i18n: name_i18n.into(),
            icon: icon.into(),
            remote: kind != "local",
        })
        .collect()
    }

    pub fn storage_options(&self) -> Result<Vec<StorageOption>> {
        let mut options = vec![StorageOption {
            name: "Local".into(),
            kind: "local".into(),
        }];
        options.extend(
            self.storage_connections()?
                .into_iter()
                .filter(|connection| connection.config.enabled)
                .map(|connection| StorageOption {
                    name: connection.config.name,
                    kind: connection.config.kind,
                }),
        );
        Ok(options)
    }

    pub async fn storage_usage(self: &Arc<Self>) -> Result<Option<StorageUsage>> {
        let engine = Arc::clone(self);
        crate::db::run_blocking(move || {
            let paths = engine
                .storage_roots()?
                .into_iter()
                .filter(|root| {
                    root.available
                        && matches!(
                            root.kind,
                            StorageRootKind::Library | StorageRootKind::Downloads
                        )
                })
                .map(|root| PathBuf::from(root.path));
            Ok(crate::downloads::space::usage(paths)
                .map(|(total, available)| StorageUsage { total, available }))
        })
        .await
    }

    /// Library roots, approved intake roots and local mapping endpoints only.
    /// `download_directory` belongs to a remote downloader and is excluded.
    pub fn storage_roots(&self) -> Result<Vec<StorageRoot>> {
        let settings = self.settings()?;
        let mut candidates = vec![(
            "library".to_string(),
            StorageRootKind::Library,
            String::new(),
            settings.library_path,
        )];
        for (index, mapping) in settings.path_mappings.iter().enumerate() {
            candidates.push((
                format!("download:legacy:{index}"),
                StorageRootKind::Downloads,
                String::new(),
                mapping.local.clone(),
            ));
        }
        for connection in self.downloader_connections()?.instances {
            for (index, mapping) in connection.config.path_mappings.iter().enumerate() {
                candidates.push((
                    format!("download:{}:{index}", connection.config.id),
                    StorageRootKind::Downloads,
                    connection.config.name.clone(),
                    mapping.local.clone(),
                ));
            }
        }
        for source in self.intake_sources()? {
            candidates.push((
                format!("intake:{}", source.id),
                StorageRootKind::Intake,
                source.name,
                source.source_path,
            ));
        }
        let mut roots = Vec::new();
        for (id, kind, name, path) in candidates {
            if path.is_empty() {
                continue;
            }
            let identity = trusted_root(&path).ok();
            let available = identity.as_ref().is_some_and(|(root, _)| {
                let profile = self
                    .root
                    .canonicalize()
                    .unwrap_or_else(|_| self.root.clone());
                !contains(&profile, root) && !contains(root, &profile)
            });
            let revision = digest(&(&id, &path, identity.as_ref().map(|(_, identity)| identity)))?;
            roots.push(StorageRoot {
                id,
                kind,
                name,
                path,
                available,
                revision,
                read_only: false,
            });
        }
        roots.extend(self.storage_remote_roots()?);
        Ok(roots)
    }
    pub(crate) fn storage_root(
        &self,
        id: &str,
        revision: Option<&str>,
    ) -> Result<(StorageRoot, PathBuf)> {
        let root = self
            .storage_roots()?
            .into_iter()
            .find(|root| root.id == id && root.available && !root.read_only)
            .ok_or_else(|| failure("storage_unavailable"))?;
        if revision.is_some_and(|revision| revision != root.revision) {
            return Err(failure("storage_changed"));
        }
        let (path, identity) =
            trusted_root(&root.path).map_err(|_| failure("storage_unavailable"))?;
        if digest(&(&root.id, &root.path, Some(&identity)))? != root.revision {
            return Err(failure("storage_changed"));
        }
        Ok((root, path))
    }
    pub fn storage_list(&self, request: StorageListRequest) -> Result<StoragePage> {
        let (root, root_path) = self.storage_root(&request.root_id, None)?;
        let relative = filesystem::relative(&request.path)?;
        let directory = filesystem::existing(&root_path, &relative)?;
        let (entries, truncated) = filesystem::list(&directory, &relative, request.show_hidden)?;
        Ok(StoragePage {
            root,
            path: display(&relative),
            entries,
            truncated,
        })
    }
    pub fn preview_storage_image(
        &self,
        request: StorageImagePreviewRequest,
    ) -> Result<StorageImagePreview> {
        let (_, root) = self.storage_root(&request.root_id, Some(&request.root_revision))?;
        let relative = filesystem::relative(&request.path)?;
        let path = filesystem::existing(&root, &relative)?;
        let metadata = fs::metadata(&path)?;
        if !metadata.is_file() {
            return Err(failure("storage_image"));
        }
        let revision = filesystem::signature(&path)?;
        if revision != request.revision {
            return Err(failure("storage_changed"));
        }
        if metadata.len() > 4 * 1024 * 1024 {
            return Err(failure("storage_size"));
        }
        use std::io::Read;
        let mut bytes = Vec::new();
        fs::File::open(&path)?
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        if filesystem::signature(&path)? != revision {
            return Err(failure("storage_changed"));
        }
        image_preview(&bytes, &display(&path), revision)
    }
    pub fn download_storage_file(
        &self,
        request: StorageFileDownloadRequest,
    ) -> Result<StorageFileDownload> {
        let (path, bytes, revision) = self.read_storage_file(&request, INLINE_DOWNLOAD_LIMIT)?;
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| failure("storage_path"))?;
        use base64::Engine as _;
        Ok(StorageFileDownload {
            name: name.to_owned(),
            mime_type: mime_type(name),
            data: base64::engine::general_purpose::STANDARD.encode(&bytes),
            size: bytes.len() as u64,
            revision,
        })
    }

    pub(crate) fn read_storage_file(
        &self,
        request: &StorageFileDownloadRequest,
        limit: u64,
    ) -> Result<(PathBuf, Vec<u8>, String)> {
        let (_, root) = self.storage_root(&request.root_id, Some(&request.root_revision))?;
        let relative = filesystem::relative(&request.path)?;
        let path = filesystem::existing(&root, &relative)?;
        let metadata = fs::metadata(&path)?;
        if !metadata.is_file() {
            return Err(failure("storage_link"));
        }
        if metadata.len() > limit {
            return Err(failure("storage_download_size"));
        }
        let revision = filesystem::signature(&path)?;
        if revision != request.revision {
            return Err(failure("storage_changed"));
        }
        use std::io::Read;
        let mut bytes = Vec::new();
        fs::File::open(&path)?
            .take(limit + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err(failure("storage_download_size"));
        }
        let final_revision = filesystem::signature(&path)?;
        if final_revision != request.revision {
            return Err(failure("storage_changed"));
        }
        Ok((path, bytes, final_revision))
    }
    pub fn create_storage_directory(&self, request: StorageCreateDirectoryRequest) -> Result<()> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another filesystem operation is running."))?;
        let _configuration = lock(&self.intake_config_gate)?;
        let _downloaders = lock(&self.downloader_config_gate)?;
        let (_, root) = self.storage_root(&request.root_id, Some(&request.root_revision))?;
        filesystem::name(&request.name)?;
        let relative = filesystem::relative(&request.path)?;
        let parent = filesystem::existing(&root, &relative)?;
        let target = parent.join(&request.name);
        fs::create_dir(target).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                failure("storage_exists")
            } else {
                error.into()
            }
        })?;
        self.emit("storage", "Directory created");
        Ok(())
    }
    pub(crate) fn storage_mutable(&self, root: &Path, relative: &Path) -> Result<PathBuf> {
        if relative.as_os_str().is_empty() {
            return Err(failure("storage_protected"));
        }
        let path = filesystem::existing(root, relative)?;
        for configured in self
            .storage_roots()?
            .into_iter()
            .filter(|root| !matches!(root.kind, StorageRootKind::Remote))
        {
            if filesystem::protected_paths(Path::new(&configured.path))?
                .iter()
                .any(|configured| contains(&path, configured))
            {
                return Err(failure("storage_protected"));
            }
        }
        for source in self.intake_sources()? {
            if filesystem::protected_paths(Path::new(&source.destination_path))?
                .iter()
                .any(|destination| contains(&path, destination))
            {
                return Err(failure("storage_protected"));
            }
        }
        Ok(path)
    }
    pub fn rename_storage_entry(&self, request: StorageRenameRequest) -> Result<()> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another filesystem operation is running."))?;
        let _configuration = lock(&self.intake_config_gate)?;
        let _downloaders = lock(&self.downloader_config_gate)?;
        let (_, root) = self.storage_root(&request.root_id, Some(&request.root_revision))?;
        let relative = filesystem::relative(&request.path)?;
        let source = self.storage_mutable(&root, &relative)?;
        filesystem::name(&request.name)?;
        if filesystem::signature(&source)? != request.revision {
            return Err(failure("storage_changed"));
        }
        let target = source
            .parent()
            .ok_or_else(|| failure("storage_path"))?
            .join(&request.name);
        filesystem::rename_noreplace(&source, &target)?;
        self.emit(
            "storage",
            "Entry renamed; scan to reconcile library history",
        );
        Ok(())
    }
    pub fn preview_storage_delete(
        &self,
        request: StorageListRequest,
    ) -> Result<StorageDeleteReview> {
        self.preview_local_storage_delete(request, None)
    }
    pub(crate) fn preview_local_storage_delete(
        &self,
        request: StorageListRequest,
        file_revision: Option<&str>,
    ) -> Result<StorageDeleteReview> {
        let (root, root_path) = self.storage_root(&request.root_id, None)?;
        let relative = filesystem::relative(&request.path)?;
        let target = self.storage_mutable(&root_path, &relative)?;
        if let Some(revision) = file_revision {
            if !target.is_file() || filesystem::signature(&target)? != revision {
                return Err(failure("storage_changed"));
            }
        }
        let snapshot = filesystem::tree(&root_path, &relative, &AtomicBool::new(false))?;
        if file_revision.is_some_and(|revision| {
            snapshot.entries.len() != 1
                || snapshot.entries[0].directory
                || snapshot.entries[0].signature != revision
        }) {
            return Err(failure("storage_changed"));
        }
        Ok(StorageDeleteReview {
            root_id: root.id,
            root_revision: root.revision,
            path: display(&relative),
            revision: snapshot.revision,
            files: snapshot.files,
            directories: snapshot.directories,
            bytes: snapshot.bytes,
            created_at: now(),
        })
    }
    pub fn delete_storage_entry(self: &Arc<Self>, request: StorageDeleteRequest) -> Result<Job> {
        if is_remote_root(&request.root_id) {
            return self.delete_storage_remote_entry(request);
        }
        if !request.confirmed {
            return Err(failure("storage_confirmation"));
        }
        if request.revision.is_empty() {
            return Err(failure("storage_confirmation"));
        }
        let permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another filesystem operation is running."))?;
        let (_, root) = self.storage_root(&request.root_id, Some(&request.root_revision))?;
        let relative = filesystem::relative(&request.path)?;
        self.storage_mutable(&root, &relative)?;
        let job = self.job("storage_delete", &request.path)?;
        // Durable audit input only: interrupted destructive jobs are never
        // replayed. Database recovery marks their running job interrupted.
        if let Err(error) = self.db.put("storage_deletions", &job.id, &request) {
            let _ = self.finish(job, &Err(error.clone()));
            return Err(error);
        }
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let running = job.clone();
        tokio::spawn(async move {
            let _cancel_on_drop = CancelOnDrop(flag.clone());
            let worker = engine.clone();
            let job_id = running.id.clone();
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let _configuration = lock(&worker.intake_config_gate)?;
                let _downloaders = lock(&worker.downloader_config_gate)?;
                worker.perform_storage_delete(&request, &flag, &job_id)
            })
            .await
            .unwrap_or_else(|_| Err(AppError::new("internal", "The deletion worker stopped.")));
            let latest = engine
                .db
                .get::<Job>("jobs", &running.id)
                .ok()
                .flatten()
                .unwrap_or(running);
            if let Err(error) = engine.finish(latest.clone(), &result) {
                tracing::error!(code=%error.code, "Storage deletion result could not be persisted");
            }
            if let Ok(mut cancellations) = lock(&engine.cancellations) {
                cancellations.remove(&latest.id);
            }
        });
        Ok(job)
    }
    fn perform_storage_delete(
        &self,
        request: &StorageDeleteRequest,
        flag: &AtomicBool,
        job_id: &str,
    ) -> Result<()> {
        filesystem::cancel(flag)?;
        let (_, root) = self.storage_root(&request.root_id, Some(&request.root_revision))?;
        let relative = filesystem::relative(&request.path)?;
        self.storage_mutable(&root, &relative)?;
        let snapshot = filesystem::tree(&root, &relative, flag)?;
        if snapshot.revision != request.revision {
            return Err(failure("storage_changed"));
        }
        let mut job: Job = self
            .db
            .get("jobs", job_id)?
            .ok_or_else(|| AppError::new("not_found", "The deletion job is unavailable."))?;
        let mut completed_entries = 0;
        let result = filesystem::remove_reviewed(&root, &relative, &snapshot, flag, |completed| {
            completed_entries = completed;
            if completed % 32 == 0 || completed == snapshot.entries.len() {
                job.detail = format!(
                    "Deleted {completed} of {} reviewed entries.",
                    snapshot.entries.len()
                );
                self.db.put("jobs", job_id, &job)?;
                self.emit("jobs", "Reviewed deletion progress updated");
            }
            Ok(())
        });
        if result.is_err() {
            job.detail = format!(
                "Deleted {completed_entries} of {} reviewed entries; review remaining files before retrying.",
                snapshot.entries.len()
            );
            self.db.put("jobs", job_id, &job)?;
        }
        result?;
        self.emit(
            "storage",
            "Reviewed entries deleted; scan to reconcile library history",
        );
        Ok(())
    }
}
