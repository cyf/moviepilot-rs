use super::{
    contains, digest, failure, filesystem, is_remote_root, CancelOnDrop, StorageEntry,
    StorageEntryKind, StorageFileDownloadRequest, StorageListRequest,
    StorageRemoteFileDownloadRequest, StorageRemoteListRequest,
};
use crate::{
    db::VideoOrganizationRecord,
    library::root_identity,
    models::{
        ClassificationSnapshot, Job, LibraryAvailability, LibraryItem, LocalizedMessage, Media,
        ReleaseRecognition,
    },
    service::{id, lock, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use ts_rs::TS;
mod folder_upload;
mod remote_folder;

pub(crate) const MANUAL_ORGANIZATION_PREFIX: &str = "manual-organization-";
pub(crate) const ORGANIZATION_TRANSFERS: &str = "storage_organization_transfers";

pub(crate) fn storage_transfer_job_id(
    run_id: &str,
    node_id: &str,
    review: &StorageTransferReview,
) -> Result<String> {
    let prefix = if run_id.starts_with(MANUAL_ORGANIZATION_PREFIX) {
        MANUAL_ORGANIZATION_PREFIX
    } else {
        "storage-"
    };
    Ok(format!("{prefix}{}", digest(&(run_id, node_id, review))?))
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum StorageTransferMode {
    Copy,
    Move,
    Link,
    Softlink,
    Reflink,
}

impl StorageTransferMode {
    fn local_link(self) -> bool {
        matches!(self, Self::Link | Self::Softlink | Self::Reflink)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StorageTransferTarget {
    pub root_id: String,
    pub root_revision: String,
    pub directory: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StorageTransferRequest {
    pub source: StorageFileDownloadRequest,
    pub target: StorageTransferTarget,
    pub mode: StorageTransferMode,
}

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
pub struct StorageTransferReview {
    pub request: StorageTransferRequest,
    pub revision: String,
    #[ts(type = "number")]
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub organization_parent: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct OrganizationVideo {
    pub media: Media,
    pub recognition: ReleaseRecognition,
    pub classification: Option<ClassificationSnapshot>,
    pub bluray: bool,
}

pub(crate) enum UploadSource {
    File(tempfile::NamedTempFile),
    Bytes(Vec<u8>),
}

pub(in crate::storage_browser) fn server_side_transfer(request: &StorageTransferRequest) -> bool {
    request.target.root_id.starts_with("webdav:")
        && request.source.root_id == request.target.root_id
}

pub(in crate::storage_browser) fn native_remote_move(request: &StorageTransferRequest) -> bool {
    matches!(request.mode, StorageTransferMode::Move)
        && request.source.root_id == request.target.root_id
        && ["smb:", "rclone:", "alist:", "alistgo:", "alipan:", "u115:"]
            .iter()
            .any(|prefix| request.source.root_id.starts_with(prefix))
}

pub(in crate::storage_browser) fn local_to_remote_move(request: &StorageTransferRequest) -> bool {
    matches!(request.mode, StorageTransferMode::Move)
        && !is_remote_root(&request.source.root_id)
        && is_remote_root(&request.target.root_id)
}

fn webdav_to_local_move(request: &StorageTransferRequest) -> bool {
    matches!(request.mode, StorageTransferMode::Move)
        && request.source.root_id.starts_with("webdav:")
        && !is_remote_root(&request.target.root_id)
}

fn link_file(mode: StorageTransferMode, source: &Path, destination: &Path) -> Result<()> {
    let result = match mode {
        StorageTransferMode::Link => fs::hard_link(source, destination),
        StorageTransferMode::Reflink => {
            reflink_copy::reflink_file_to_path(&File::open(source)?, destination)
        }
        #[cfg(unix)]
        StorageTransferMode::Softlink => std::os::unix::fs::symlink(source, destination),
        #[cfg(windows)]
        StorageTransferMode::Softlink => std::os::windows::fs::symlink_file(source, destination),
        _ => return Err(failure("storage_transfer_source")),
    };
    result.map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => failure("storage_exists"),
        std::io::ErrorKind::CrossesDevices => failure("storage_cross_device"),
        _ => error.into(),
    })
}

impl Engine {
    pub(crate) fn save_local_subtitle(
        &self,
        directory: &Path,
        name: &str,
        bytes: &[u8],
    ) -> Result<PathBuf> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another filesystem operation is running."))?;
        let _intake = lock(&self.intake_config_gate)?;
        let _downloaders = lock(&self.downloader_config_gate)?;
        let roots = self.storage_roots()?;
        let (root, relative) = roots
            .iter()
            .filter(|root| root.available && !matches!(root.kind, super::StorageRootKind::Remote))
            .filter_map(|root| {
                directory
                    .strip_prefix(&root.path)
                    .ok()
                    .map(|path| (root, path))
            })
            .min_by_key(|(_, relative)| relative.components().count())
            .ok_or_else(|| failure("storage_unavailable"))?;
        let target = StorageTransferTarget {
            root_id: root.id.clone(),
            root_revision: root.revision.clone(),
            directory: relative.to_string_lossy().replace('\\', "/"),
            name: name.to_owned(),
        };
        let (path, identity) = self.transfer_target(&target)?;
        let parent = path.parent().ok_or_else(|| failure("storage_path"))?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(bytes)?;
        staged.as_file().sync_all()?;
        if self.transfer_target(&target)? != (path.clone(), identity) {
            return Err(failure("storage_changed"));
        }
        staged.persist_noclobber(&path).map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                failure("storage_exists")
            } else {
                error.error.into()
            }
        })?;
        self.emit("storage", "Subtitle saved");
        Ok(path)
    }

    pub(crate) fn completed_storage_organization_copies(
        &self,
    ) -> Result<std::collections::HashMap<String, Option<StorageFileDownloadRequest>>> {
        let mut copies = std::collections::HashMap::new();
        for job in self.db.list::<Job>("jobs")? {
            if job.kind != "storage_transfer" || job.state != "completed" {
                continue;
            }
            if let Some(review) = self
                .db
                .get::<StorageTransferReview>("storage_transfers", &job.id)?
            {
                if matches!(review.request.mode, StorageTransferMode::Copy)
                    || review.request.mode.local_link()
                {
                    let file = self.db.get("storage_transfer_destinations", &job.id)?;
                    let saved = copies.entry(digest(&review.request)?).or_insert(None);
                    if file.is_some() {
                        *saved = file;
                    }
                }
            }
        }
        Ok(copies)
    }

    pub(crate) fn completed_storage_organization_paths(
        &self,
    ) -> Result<std::collections::HashSet<(String, String, String)>> {
        let mut paths = std::collections::HashSet::new();
        for job in self.db.list::<Job>("jobs")? {
            if job.kind != "storage_transfer" || job.state != "completed" {
                continue;
            }
            let Some(review) = self
                .db
                .get::<StorageTransferReview>("storage_transfers", &job.id)?
            else {
                continue;
            };
            if !job.id.starts_with(MANUAL_ORGANIZATION_PREFIX)
                && review.organization_parent.is_none()
                && self.db.get::<bool>(ORGANIZATION_TRANSFERS, &job.id)? != Some(true)
            {
                continue;
            }
            let request = review.request;
            paths.insert((
                request.source.root_id,
                request.source.root_revision,
                request.source.path,
            ));
            if matches!(request.mode, StorageTransferMode::Move) {
                let target = request.target;
                let path = if target.directory.is_empty() {
                    target.name
                } else {
                    format!("{}/{}", target.directory, target.name)
                };
                paths.insert((target.root_id, target.root_revision, path));
            }
        }
        Ok(paths)
    }

    pub(crate) fn create_local_sidecar(
        &self,
        source: &StorageFileDownloadRequest,
        target: &StorageTransferTarget,
        bytes: &[u8],
        previous: Option<&super::StorageEntry>,
        flag: &AtomicBool,
    ) -> Result<bool> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another filesystem operation is running."))?;
        let _intake = lock(&self.intake_config_gate)?;
        let _downloaders = lock(&self.downloader_config_gate)?;
        check_cancelled(flag)?;
        if source.root_id != target.root_id || source.root_revision != target.root_revision {
            return Err(failure("storage_changed"));
        }
        let request = StorageTransferRequest {
            source: source.clone(),
            target: target.clone(),
            mode: StorageTransferMode::Copy,
        };
        let reviewed_source = self.local_transfer_source(&request)?;
        let check_target = || {
            let (destination, identity) = self.transfer_target_path(target)?;
            match previous {
                Some(entry) => {
                    let (_, root) =
                        self.storage_root(&target.root_id, Some(&target.root_revision))?;
                    let original =
                        self.storage_mutable(&root, &filesystem::relative(&entry.path)?)?;
                    if !original.is_file()
                        || original != destination
                        || filesystem::signature(&original)? != entry.revision
                    {
                        return Err(failure("storage_changed"));
                    }
                }
                None => match destination.symlink_metadata() {
                    Ok(_) => return Ok(None),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                    Err(error) => return Err(error.into()),
                },
            }
            Ok(Some((destination, identity)))
        };
        let Some((destination, identity)) = check_target()? else {
            return Ok(false);
        };
        let parent = destination
            .parent()
            .ok_or_else(|| failure("storage_path"))?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(bytes)?;
        staged.as_file().sync_all()?;
        check_cancelled(flag)?;
        if self.local_transfer_source(&request)? != reviewed_source {
            return Err(failure("storage_changed"));
        }
        match check_target()? {
            None => return Ok(false),
            Some(current) if current != (destination.clone(), identity) => {
                return Err(failure("storage_changed"));
            }
            Some(_) => (),
        }
        let backup =
            previous.map(|_| parent.join(format!("moviepilot-{}.bak", crate::service::id())));
        if let Some(backup) = &backup {
            filesystem::rename_noreplace(&destination, backup)?;
        }
        match (staged.persist_noclobber(&destination), backup) {
            (Ok(_), _) => Ok(true),
            (Err(error), Some(backup)) => {
                filesystem::rename_noreplace(&backup, &destination).map_err(|_| {
                    AppError::new(
                        "storage_changed",
                        format!("The existing sidecar was saved to {}.", backup.display()),
                    )
                })?;
                Err(error.error.into())
            }
            (Err(error), None) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                Ok(false)
            }
            (Err(error), None) => Err(error.error.into()),
        }
    }

    fn directory_transfer_source(
        &self,
        request: &StorageTransferRequest,
        target: &Path,
        flag: &AtomicBool,
    ) -> Result<Option<(PathBuf, filesystem::Snapshot)>> {
        self.directory_transfer_snapshot(request, Some(target), flag)
    }

    fn directory_transfer_snapshot(
        &self,
        request: &StorageTransferRequest,
        target: Option<&Path>,
        flag: &AtomicBool,
    ) -> Result<Option<(PathBuf, filesystem::Snapshot)>> {
        if is_remote_root(&request.source.root_id) {
            return Ok(None);
        }
        let source = &request.source;
        let (_, root) = self.storage_root(&source.root_id, Some(&source.root_revision))?;
        let relative = filesystem::relative(&source.path)?;
        let path = filesystem::existing(&root, &relative)?;
        if !path.is_dir() {
            return Ok(None);
        }
        if relative.as_os_str().is_empty() {
            return Err(failure("storage_protected"));
        }
        if matches!(request.mode, StorageTransferMode::Move) {
            self.storage_mutable(&root, &relative)?;
        }
        if target.is_some_and(|target| contains(&path, target)) {
            return Err(AppError::new(
                "storage_transfer_target",
                "Choose a destination outside the source folder.",
            ));
        }
        if filesystem::signature(&path)? != source.revision {
            return Err(failure("storage_changed"));
        }
        let snapshot = filesystem::tree(&root, &relative, flag).map_err(|error| {
            if error.code == "cancelled" {
                transfer_cancelled()
            } else {
                error
            }
        })?;
        Ok(Some((path, snapshot)))
    }

    fn transfer_target(&self, target: &StorageTransferTarget) -> Result<(PathBuf, String)> {
        let (path, identity) = self.transfer_target_path(target)?;
        match fs::symlink_metadata(&path) {
            Ok(_) => Err(failure("storage_exists")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((path, identity)),
            Err(error) => Err(error.into()),
        }
    }

    fn transfer_target_path(&self, target: &StorageTransferTarget) -> Result<(PathBuf, String)> {
        filesystem::name(&target.name)?;
        let (_, root) = self.storage_root(&target.root_id, Some(&target.root_revision))?;
        let parent = filesystem::existing(&root, &filesystem::relative(&target.directory)?)?;
        if !parent.is_dir() {
            return Err(AppError::new(
                "storage_transfer_target",
                "Choose a destination folder.",
            ));
        }
        Ok((parent.join(&target.name), root_identity(&parent)?))
    }

    fn local_transfer_source(&self, request: &StorageTransferRequest) -> Result<(PathBuf, u64)> {
        let source = &request.source;
        let (_, root) = self.storage_root(&source.root_id, Some(&source.root_revision))?;
        let relative = filesystem::relative(&source.path)?;
        let path = match request.mode {
            StorageTransferMode::Move => self.storage_mutable(&root, &relative)?,
            _ => filesystem::existing(&root, &relative)?,
        };
        if filesystem::signature(&path)? != source.revision {
            return Err(failure("storage_changed"));
        }
        let metadata = fs::metadata(&path)?;
        if !metadata.is_file() {
            return Err(AppError::new(
                "storage_transfer_source",
                "Choose a file to transfer.",
            ));
        }
        Ok((path, metadata.len()))
    }

    pub async fn preview_storage_transfer(
        &self,
        request: StorageTransferRequest,
    ) -> Result<StorageTransferReview> {
        if request.mode.local_link()
            && (is_remote_root(&request.target.root_id) || is_remote_root(&request.source.root_id))
        {
            return Err(AppError::new(
                "storage_transfer_source",
                "Links require local files and destinations.",
            ));
        }
        if is_remote_root(&request.target.root_id) {
            if native_remote_move(&request) {
                return self.preview_native_remote_move(request).await;
            }
            if matches!(request.mode, StorageTransferMode::Copy) {
                if let Some(folder) = self
                    .folder_upload_source(&request, &AtomicBool::new(false))
                    .await?
                {
                    return self.preview_folder_upload(request, &folder).await;
                }
            }
            return if server_side_transfer(&request) {
                self.preview_webdav_transfer(request).await
            } else {
                self.preview_remote_upload(request).await
            };
        }
        let (target, identity) = self.transfer_target(&request.target)?;
        if webdav_to_local_move(&request) {
            self.webdav_move_source(&request.source).await?;
        }
        if is_remote_root(&request.source.root_id) {
            if let Some(folder) = self
                .remote_folder_snapshot(&request, &AtomicBool::new(false))
                .await?
            {
                return Ok(StorageTransferReview {
                    revision: folder.revision(&request, &identity)?,
                    size: folder.size,
                    request,
                    organization_parent: None,
                });
            }
        }
        if let Some((_, snapshot)) =
            self.directory_transfer_source(&request, &target, &AtomicBool::new(false))?
        {
            let size = snapshot
                .entries
                .iter()
                .filter(|entry| !entry.directory)
                .try_fold(0u64, |total, entry| {
                    total
                        .checked_add(entry.size)
                        .ok_or_else(|| failure("storage_limit"))
                })?;
            let revision = digest(&(&request, size, &identity, &snapshot.revision))?;
            return Ok(StorageTransferReview {
                request,
                revision,
                size,
                organization_parent: None,
            });
        }
        let size = self.transfer_source_size(&request).await?;
        let revision = digest(&(&request, size, identity))?;
        Ok(StorageTransferReview {
            request,
            revision,
            size,
            organization_parent: None,
        })
    }

    fn organization_destination(
        &self,
        target: &StorageTransferTarget,
    ) -> Result<(PathBuf, PathBuf, String)> {
        filesystem::name(&target.name)?;
        let (_, root) = self.storage_root(&target.root_id, Some(&target.root_revision))?;
        let directory = filesystem::relative(&target.directory)?;
        let mut parent = root.clone();
        for part in directory.iter() {
            let next = parent.join(part);
            match fs::symlink_metadata(&next) {
                Ok(metadata) if metadata.is_dir() && !crate::library::is_link(&metadata) => {
                    parent = next;
                }
                Ok(_) => return Err(failure("storage_path")),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Err(error) => return Err(error.into()),
            }
        }
        let relative = parent
            .strip_prefix(&root)
            .map_err(|_| failure("storage_path"))?;
        let parent = filesystem::existing(&root, relative)?;
        Ok((root, parent.clone(), root_identity(&parent)?))
    }

    pub(crate) async fn preview_storage_organization_transfer(
        &self,
        request: StorageTransferRequest,
    ) -> Result<StorageTransferReview> {
        if is_remote_root(&request.target.root_id) {
            if !matches!(request.mode, StorageTransferMode::Copy)
                && !server_side_transfer(&request)
                && !native_remote_move(&request)
                && !local_to_remote_move(&request)
            {
                return self.preview_storage_transfer(request).await;
            }
            return self
                .preview_remote_organization_transfer(request, None)
                .await;
        }
        if webdav_to_local_move(&request) {
            self.webdav_move_source(&request.source).await?;
        }
        let (root, parent, _) = self.organization_destination(&request.target)?;
        let directory = filesystem::relative(&request.target.directory)?;
        if parent == root.join(directory) {
            return self.preview_storage_transfer(request).await;
        }
        let anchor = parent
            .strip_prefix(&root)
            .map_err(|_| failure("storage_path"))?;
        let anchor = anchor.to_string_lossy().replace('\\', "/");
        self.preview_organization_copy(request, anchor).await
    }

    fn organization_anchor(
        &self,
        request: &StorageTransferRequest,
        anchor: &str,
    ) -> Result<String> {
        let directory = filesystem::relative(&request.target.directory)?;
        let anchor = filesystem::relative(anchor)?;
        if is_remote_root(&request.target.root_id)
            || anchor == directory
            || !directory.starts_with(&anchor)
        {
            return Err(failure("storage_changed"));
        }
        let (_, root) =
            self.storage_root(&request.target.root_id, Some(&request.target.root_revision))?;
        let anchor = filesystem::existing(&root, &anchor)?;
        if !anchor.is_dir() {
            return Err(failure("storage_changed"));
        }
        root_identity(&anchor)
    }

    async fn preview_organization_copy(
        &self,
        request: StorageTransferRequest,
        anchor: String,
    ) -> Result<StorageTransferReview> {
        let identity = self.organization_anchor(&request, &anchor)?;
        let (root, parent, _) = self.organization_destination(&request.target)?;
        let directory = root.join(filesystem::relative(&request.target.directory)?);
        if parent == directory {
            self.transfer_target(&request.target)?;
        }
        let folder = if !is_remote_root(&request.source.root_id)
            || matches!(request.mode, StorageTransferMode::Copy)
        {
            self.folder_upload_source(&request, &AtomicBool::new(false))
                .await?
        } else {
            None
        };
        let (size, revision) = if let Some(folder) = folder {
            if !is_remote_root(&request.source.root_id) {
                let (_, source) = self
                    .storage_root(&request.source.root_id, Some(&request.source.root_revision))?;
                let source =
                    filesystem::existing(&source, &filesystem::relative(&request.source.path)?)?;
                if contains(&source, &directory.join(&request.target.name)) {
                    return Err(AppError::new(
                        "storage_transfer_target",
                        "Choose a destination outside the source folder.",
                    ));
                }
            }
            (
                folder.size,
                digest(&(&request, folder.size, &anchor, &identity, &folder.revision))?,
            )
        } else {
            let size = self.transfer_source_size(&request).await?;
            (size, digest(&(&request, size, &anchor, &identity))?)
        };
        Ok(StorageTransferReview {
            request,
            revision,
            size,
            organization_parent: Some(anchor),
        })
    }

    pub(super) async fn transfer_source_size(
        &self,
        request: &StorageTransferRequest,
    ) -> Result<u64> {
        if is_remote_root(&request.source.root_id) {
            if !matches!(request.mode, StorageTransferMode::Copy)
                && !server_side_transfer(request)
                && !native_remote_move(request)
                && !webdav_to_local_move(request)
            {
                return Err(AppError::new(
                    "storage_transfer_source",
                    "Choose Copy for a remote source.",
                ));
            }
            let source = &request.source;
            let (_, connection_id) = source
                .root_id
                .split_once(':')
                .ok_or_else(|| failure("storage_changed"))?;
            let parent = source
                .path
                .rsplit_once('/')
                .map_or("", |(parent, _)| parent);
            let page = self
                .storage_remote_list(StorageRemoteListRequest {
                    connection_id: connection_id.into(),
                    path: parent.into(),
                })
                .await?;
            if page.root.id != source.root_id || page.root.revision != source.root_revision {
                return Err(failure("storage_changed"));
            }
            let entry = page
                .entries
                .into_iter()
                .find(|entry| entry.path == source.path && entry.revision == source.revision)
                .ok_or_else(|| failure("storage_changed"))?;
            if !matches!(entry.kind, StorageEntryKind::File) {
                return Err(AppError::new(
                    "storage_transfer_source",
                    "Choose a file to transfer.",
                ));
            }
            Ok(entry.size as u64)
        } else {
            Ok(self.local_transfer_source(request)?.1)
        }
    }

    async fn read_remote_transfer(
        &self,
        review: &StorageTransferReview,
        flag: &AtomicBool,
        output: &mut tokio::fs::File,
    ) -> Result<()> {
        check_cancelled(flag)?;
        let source = &review.request.source;
        let (_, connection_id) = source
            .root_id
            .split_once(':')
            .ok_or_else(|| failure("storage_changed"))?;
        let read = self.stream_storage_remote_file(
            StorageRemoteFileDownloadRequest {
                connection_id: connection_id.into(),
                path: source.path.clone(),
                revision: source.revision.clone(),
            },
            Some(&source.root_revision),
            review.size,
            output,
        );
        tokio::pin!(read);
        loop {
            tokio::select! {
                result = &mut read => {
                    let (_, written, _) = result?;
                    if written != review.size {
                        return Err(failure("storage_changed"));
                    }
                    return Ok(());
                }
                () = tokio::time::sleep(std::time::Duration::from_millis(200)) => check_cancelled(flag)?,
            }
        }
    }

    async fn stage_remote_transfer(
        &self,
        review: &StorageTransferReview,
        flag: &AtomicBool,
    ) -> Result<tempfile::NamedTempFile> {
        let staged = tempfile::NamedTempFile::new_in(&self.root)?;
        let mut output = tokio::fs::File::from_std(staged.reopen()?);
        self.read_remote_transfer(review, flag, &mut output).await?;
        output.sync_all().await?;
        Ok(staged)
    }

    pub async fn execute_storage_transfer(
        self: &Arc<Self>,
        review: StorageTransferReview,
    ) -> Result<Job> {
        Box::pin(self.start_storage_transfer(review, None))
            .await
            .map(|(job, _)| job)
    }

    pub(crate) async fn start_storage_transfer(
        self: &Arc<Self>,
        review: StorageTransferReview,
        parent: Option<Arc<AtomicBool>>,
    ) -> Result<(Job, tokio::task::JoinHandle<Result<()>>)> {
        self.start_storage_transfer_job(review, parent, id(), None, false)
            .await
    }

    pub(crate) async fn transfer_workflow_storage_batch(
        self: &Arc<Self>,
        run_id: &str,
        node_id: &str,
        reviews: &[StorageTransferReview],
        prerequisites: &[Option<usize>],
        videos: Option<&std::collections::HashMap<usize, OrganizationVideo>>,
        flag: &Arc<AtomicBool>,
    ) -> Result<Value> {
        let mut transfers: Vec<Value> = Vec::with_capacity(reviews.len());
        let mut all_completed = true;
        for (index, review) in reviews.iter().enumerate() {
            check_cancelled(flag)?;
            if let Some(Some(prerequisite)) = prerequisites.get(index) {
                if transfers
                    .get(*prerequisite)
                    .is_none_or(|transfer| transfer["state"] != "completed")
                {
                    all_completed = false;
                    transfers.push(json!({
                        "index": index, "job_id": null, "state": "skipped",
                        "error_code": "storage_transfer_source",
                    }));
                    continue;
                }
            }
            let job_id = storage_transfer_job_id(run_id, node_id, review)?;
            let job = self.db.get::<Job>("jobs", &job_id)?;
            let (job_id, state, error_code) = if let Some(job) = job {
                let code = match job.localized_detail {
                    Some(LocalizedMessage::Error { code, .. }) => Some(code),
                    _ => None,
                };
                (Some(job.id), job.state, code)
            } else {
                match self
                    .start_storage_transfer_job(
                        review.clone(),
                        Some(flag.clone()),
                        job_id,
                        videos.and_then(|videos| videos.get(&index)).cloned(),
                        videos.is_some(),
                    )
                    .await
                {
                    Ok((job, worker)) => match worker.await {
                        Ok(Ok(())) => (Some(job.id), "completed".into(), None),
                        Ok(Err(error)) if error.code == "cancelled" => return Err(error),
                        Ok(Err(error)) => (Some(job.id), "failed".into(), Some(error.code)),
                        Err(_) => (Some(job.id), "interrupted".into(), None),
                    },
                    Err(error) if error.code == "cancelled" => return Err(error),
                    Err(error) => (None, "failed".into(), Some(error.code)),
                }
            };
            all_completed &= state == "completed";
            transfers.push(
                json!({"index": index, "job_id": job_id, "state": state, "error_code": error_code}),
            );
        }
        Ok(json!({"transfers": transfers, "all_completed": all_completed}))
    }

    async fn start_storage_transfer_job(
        self: &Arc<Self>,
        review: StorageTransferReview,
        parent: Option<Arc<AtomicBool>>,
        job_id: String,
        video: Option<OrganizationVideo>,
        organization: bool,
    ) -> Result<(Job, tokio::task::JoinHandle<Result<()>>)> {
        let standalone = parent.is_none();
        let flag = parent.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        check_cancelled(&flag)?;
        let permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another filesystem operation is running."))?;
        let preview = async {
            match &review.organization_parent {
                Some(anchor) if is_remote_root(&review.request.target.root_id) => {
                    self.preview_remote_organization_transfer(review.request.clone(), Some(anchor))
                        .await
                }
                Some(anchor) => {
                    self.preview_organization_copy(review.request.clone(), anchor.clone())
                        .await
                }
                None => self.preview_storage_transfer(review.request.clone()).await,
            }
        };
        let current = crate::postprocess::preview_cancellable(&flag, preview).await?;
        check_cancelled(&flag)?;
        if current.revision != review.revision || current.size != review.size {
            return Err(failure("storage_changed"));
        }
        let job = Job {
            id: job_id,
            kind: "storage_transfer".into(),
            title: review.request.target.name.clone(),
            state: "running".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: now(),
            subscription_search: None,
        };
        self.db.write(|tx| {
            if tx.get::<Job>("jobs", &job.id)?.is_some() {
                return Err(failure("storage_changed"));
            }
            tx.put("jobs", &job.id, &job)?;
            tx.put("storage_transfers", &job.id, &review)?;
            if organization {
                tx.put(ORGANIZATION_TRANSFERS, &job.id, &true)?;
            }
            Ok(())
        })?;
        self.emit("jobs", "Job started");
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let running = job.clone();
        let worker = tokio::spawn(async move {
            let _permit = permit;
            let _cancel = standalone.then(|| CancelOnDrop(flag.clone()));
            let destination_review = (video.is_some()
                || (organization
                    && !matches!(review.request.mode, StorageTransferMode::Softlink)
                    && crate::library::supported(Path::new(&review.request.source.path))))
            .then(|| review.clone());
            let result = async {
                check_cancelled(&flag)?;
                if is_remote_root(&review.request.target.root_id) {
                    let prepared;
                    let review = if let Some(anchor) = &review.organization_parent {
                        prepared = engine
                            .prepare_remote_organization_destination(&review, anchor, &flag)
                            .await?;
                        &prepared
                    } else {
                        &review
                    };
                    if matches!(review.request.mode, StorageTransferMode::Copy) {
                        if let Some(folder) =
                            engine.folder_upload_source(&review.request, &flag).await?
                        {
                            return engine.upload_folder(review, folder, &flag).await;
                        }
                    }
                    if server_side_transfer(&review.request) {
                        return engine.perform_webdav_transfer(review, &flag).await;
                    }
                    if native_remote_move(&review.request) {
                        return engine.perform_native_remote_move(review, &flag).await;
                    }
                    if engine.copy_within_remote(review, &flag).await? {
                        return Ok(());
                    }
                    let payload = if is_remote_root(&review.request.source.root_id) {
                        UploadSource::File(engine.stage_remote_transfer(review, &flag).await?)
                    } else {
                        let worker = engine.clone();
                        let request = review.request.clone();
                        let size = review.size;
                        let worker_flag = flag.clone();
                        let staged = tokio::task::spawn_blocking(move || {
                            worker.stage_storage_upload(&request, size, &worker_flag)
                        })
                        .await
                        .map_err(|_| AppError::new("internal", "The transfer worker stopped."))??;
                        UploadSource::File(staged)
                    };
                    engine.perform_remote_upload(review, payload, &flag).await?;
                    if local_to_remote_move(&review.request) {
                        let downloaded = engine.verify_remote_move_copy(review, &flag).await?;
                        let request = review.request.clone();
                        let engine = engine.clone();
                        let flag = flag.clone();
                        tokio::task::spawn_blocking(move || {
                            engine.remove_uploaded_source(&request, downloaded, &flag)
                        })
                        .await
                        .map_err(|_| AppError::new("internal", "The transfer worker stopped."))??;
                    }
                    return Ok(());
                }
                let review = if let Some(anchor) = &review.organization_parent {
                    if !is_remote_root(&review.request.source.root_id)
                        || matches!(review.request.mode, StorageTransferMode::Copy)
                    {
                        if let Some(folder) =
                            engine.folder_upload_source(&review.request, &flag).await?
                        {
                            engine
                                .prepare_local_organization_folder(
                                    &review,
                                    anchor,
                                    &folder.revision,
                                    &flag,
                                )
                                .await?
                        } else {
                            review
                        }
                    } else {
                        review
                    }
                } else {
                    review
                };
                if is_remote_root(&review.request.source.root_id) {
                    if let Some(folder) = engine
                        .remote_folder_snapshot(&review.request, &flag)
                        .await?
                    {
                        return engine.copy_remote_folder(&review, folder, &flag).await;
                    }
                }
                let remote = if is_remote_root(&review.request.source.root_id) {
                    Some(engine.stage_remote_transfer(&review, &flag).await?)
                } else {
                    None
                };
                let worker = engine.clone();
                let worker_flag = flag.clone();
                let remove_remote =
                    webdav_to_local_move(&review.request).then(|| review.request.source.clone());
                tokio::task::spawn_blocking(move || {
                    let _configuration = lock(&worker.intake_config_gate)?;
                    let _downloaders = lock(&worker.downloader_config_gate)?;
                    worker.perform_storage_transfer(
                        &review,
                        remote.as_ref().map(|file| file.as_file()),
                        &worker_flag,
                    )?;
                    if webdav_to_local_move(&review.request) {
                        let (_, root) = worker.storage_root(
                            &review.request.target.root_id,
                            Some(&review.request.target.root_revision),
                        )?;
                        let relative = filesystem::relative(&review.request.target.directory)?
                            .join(&review.request.target.name);
                        let path = filesystem::existing(&root, &relative)?;
                        let staged = remote.as_ref().ok_or_else(|| failure("storage_changed"))?;
                        let digest = crate::music::organization::journal::digest;
                        if digest(&path, &worker_flag)? != digest(staged.path(), &worker_flag)? {
                            return Err(failure("storage_changed"));
                        }
                        #[cfg(unix)]
                        File::open(path.parent().ok_or_else(|| failure("storage_path"))?)?
                            .sync_all()?;
                    }
                    Ok(())
                })
                .await
                .map_err(|_| AppError::new("internal", "The transfer worker stopped."))??;
                if let Some(source) = remove_remote {
                    engine.remove_webdav_move_source(&source, &flag).await?;
                }
                Ok(())
            }
            .await;
            let result = async {
                result?;
                if let Some(review) = destination_review {
                    let file = engine
                        .organized_storage_destination(&review, video.as_ref())
                        .await?;
                    let target = &review.request.target;
                    if let Some(video) = video
                        .filter(|_| target.root_id == "library" || is_remote_root(&target.root_id))
                    {
                        engine.record_storage_library_video(&running, &review, &file, video)?;
                    } else {
                        engine
                            .db
                            .put("storage_transfer_destinations", &running.id, &file)?;
                    }
                }
                Ok(())
            }
            .await;
            let job_id = running.id.clone();
            let finished = engine.finish(running, &result);
            if let Err(error) = &finished {
                tracing::error!(code = %error.code, "Storage transfer result could not be persisted");
            }
            if let Ok(mut cancellations) = lock(&engine.cancellations) {
                cancellations.remove(&job_id);
            }
            result.and(finished.map(|_| ()))
        });
        Ok((job, worker))
    }

    async fn organized_storage_destination(
        self: &Arc<Self>,
        review: &StorageTransferReview,
        video: Option<&OrganizationVideo>,
    ) -> Result<StorageFileDownloadRequest> {
        let target = &review.request.target;
        let relative = [target.directory.as_str(), target.name.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        // A completed transfer is recorded even if the parent is cancelled here.
        let flag = AtomicBool::new(false);
        let entry = if video.is_some_and(|video| video.bluray) {
            self.bluray_stream(&target.root_id, &target.root_revision, relative, &flag)
                .await?
        } else if !is_remote_root(&target.root_id) {
            let engine = self.clone();
            let target = target.clone();
            let size = review.size;
            return tokio::task::spawn_blocking(move || {
                let (_, root) =
                    engine.storage_root(&target.root_id, Some(&target.root_revision))?;
                let path = crate::library::checked_file(
                    &root,
                    &root.join(filesystem::relative(&relative)?),
                )?;
                if path.metadata()?.len() != size {
                    return Err(failure("storage_changed"));
                }
                Ok(StorageFileDownloadRequest {
                    root_id: target.root_id,
                    root_revision: target.root_revision,
                    path: relative,
                    revision: filesystem::signature(&path)?,
                })
            })
            .await
            .map_err(|_| failure("storage_changed"))?;
        } else {
            let page = self
                .list_workflow_storage(
                    StorageListRequest {
                        root_id: target.root_id.clone(),
                        path: target.directory.clone(),
                        show_hidden: true,
                    },
                    &flag,
                )
                .await?;
            if page.truncated
                || page.root.id != target.root_id
                || page.root.revision != target.root_revision
            {
                return Err(failure("storage_changed"));
            }
            page.entries
                .into_iter()
                .find(|entry| {
                    entry.path == relative
                        && matches!(entry.kind, StorageEntryKind::File)
                        && entry.size == review.size as f64
                        && !entry.revision.is_empty()
                })
                .ok_or_else(|| failure("storage_changed"))?
        };
        Ok(StorageFileDownloadRequest {
            root_id: target.root_id.clone(),
            root_revision: target.root_revision.clone(),
            path: entry.path,
            revision: entry.revision,
        })
    }

    fn record_storage_library_video(
        &self,
        job: &Job,
        review: &StorageTransferReview,
        file: &StorageFileDownloadRequest,
        video: OrganizationVideo,
    ) -> Result<()> {
        let request = &review.request;
        let target = &request.target;
        let remote_source = is_remote_root(&request.source.root_id);
        let source = if remote_source {
            format!("{}:{}", request.source.root_id, request.source.path)
        } else {
            self.storage_root(&request.source.root_id, Some(&request.source.root_revision))
                .ok()
                .and_then(|(_, root)| {
                    filesystem::relative(&request.source.path)
                        .ok()
                        .map(|path| root.join(path).to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| request.source.path.clone())
        };
        let now = now();
        let mut record = VideoOrganizationRecord {
            item: LibraryItem {
                location: None,
                classification: video.classification,
                id: job.id.clone(),
                media: video.media,
                path: String::new(),
                added_at: now.clone(),
                recognition: Some(video.recognition),
                availability: LibraryAvailability::Present,
                checked_at: Some(now),
            },
            source: Some(source),
            storage_source: remote_source.then(|| request.source.clone()),
            moved_to: matches!(request.mode, StorageTransferMode::Move).then(|| target.clone()),
            storage_destination: Some(file.clone()),
        };
        if is_remote_root(&target.root_id) {
            record.item.path = format!("{}:{}", target.root_id, file.path);
            return self.record_organized_remote_video(file.clone(), &record);
        }
        let _configuration = lock(&self.intake_config_gate)?;
        let (_, root) = self.storage_root(&target.root_id, Some(&target.root_revision))?;
        let path =
            crate::library::checked_file(&root, &root.join(filesystem::relative(&file.path)?))?;
        record.item.path = path.to_string_lossy().into_owned();
        self.db.record_organized_file(
            &format!("{}:{}", job.id, record.item.path),
            &record,
            &[],
            None,
            false,
        )?;
        self.emit("library", "Video added to library");
        Ok(())
    }

    async fn prepare_local_organization_folder(
        &self,
        review: &StorageTransferReview,
        anchor: &str,
        folder_revision: &str,
        flag: &AtomicBool,
    ) -> Result<StorageTransferReview> {
        let request = &review.request;
        {
            let _configuration = lock(&self.intake_config_gate)?;
            let _downloaders = lock(&self.downloader_config_gate)?;
            let identity = self.organization_anchor(request, anchor)?;
            if digest(&(request, review.size, anchor, &identity, folder_revision))?
                != review.revision
            {
                return Err(failure("storage_changed"));
            }
            let (_, root) =
                self.storage_root(&request.target.root_id, Some(&request.target.root_revision))?;
            let destination = root
                .join(filesystem::relative(&request.target.directory)?)
                .join(&request.target.name);
            check_cancelled(flag)?;
            crate::organize::prepare_parent(&root, &destination)?;
        }
        let current = self.preview_storage_transfer(request.clone()).await?;
        let folder = self
            .folder_upload_source(request, flag)
            .await?
            .ok_or_else(|| failure("storage_changed"))?;
        if current.size != review.size || folder.revision != folder_revision {
            return Err(failure("storage_changed"));
        }
        Ok(current)
    }

    fn stage_storage_upload(
        &self,
        request: &StorageTransferRequest,
        size: u64,
        flag: &AtomicBool,
    ) -> Result<tempfile::NamedTempFile> {
        let _configuration = lock(&self.intake_config_gate)?;
        let _downloaders = lock(&self.downloader_config_gate)?;
        check_cancelled(flag)?;
        let (source, current_size) = self.local_transfer_source(request)?;
        if current_size != size {
            return Err(failure("storage_changed"));
        }
        let mut staged = tempfile::NamedTempFile::new_in(&self.root)?;
        copy_reviewed(File::open(&source)?, staged.as_file_mut(), size, flag)?;
        if self.local_transfer_source(request)? != (source, size) {
            return Err(failure("storage_changed"));
        }
        staged.rewind()?;
        Ok(staged)
    }

    fn remove_uploaded_source(
        &self,
        request: &StorageTransferRequest,
        downloaded: tempfile::NamedTempFile,
        flag: &AtomicBool,
    ) -> Result<()> {
        let _configuration = lock(&self.intake_config_gate)?;
        let _downloaders = lock(&self.downloader_config_gate)?;
        let (source, size) = self.local_transfer_source(request)?;
        let expected = crate::music::organization::journal::digest(downloaded.path(), flag)?;
        if crate::music::organization::journal::digest(&source, flag)? != expected
            || self.local_transfer_source(request)? != (source.clone(), size)
        {
            return Err(AppError::new(
                "storage_changed",
                "The uploaded copy could not be verified. The local source was kept.",
            ));
        }
        check_cancelled(flag)?;
        fs::remove_file(&source)?;
        self.emit("storage", "File move completed");
        Ok(())
    }

    fn perform_storage_transfer(
        &self,
        review: &StorageTransferReview,
        remote: Option<&File>,
        flag: &AtomicBool,
    ) -> Result<()> {
        check_cancelled(flag)?;
        let request = &review.request;
        if let Some(anchor) = &review.organization_parent {
            return self.perform_organization_copy(review, anchor, remote, flag);
        }
        let (target, identity) = self.transfer_target(&request.target)?;
        if let Some((source, snapshot)) = self.directory_transfer_source(request, &target, flag)? {
            if digest(&(request, review.size, &identity, &snapshot.revision))? != review.revision {
                return Err(failure("storage_changed"));
            }
            return self.perform_directory_transfer(
                review,
                &source,
                (&target, &identity),
                &snapshot,
                flag,
                filesystem::rename_noreplace,
            );
        }
        if digest(&(request, review.size, &identity))? != review.revision {
            return Err(failure("storage_changed"));
        }
        if request.mode.local_link() {
            let (source, size) = self.local_transfer_source(request)?;
            if size != review.size {
                return Err(failure("storage_changed"));
            }
            link_file(request.mode, &source, &target)?;
            self.emit("storage", "File transfer completed");
            return Ok(());
        }
        let parent = target.parent().ok_or_else(|| failure("storage_path"))?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        let source = if let Some(remote) = remote {
            copy_reviewed(remote, staged.as_file_mut(), review.size, flag)?;
            None
        } else {
            let (source, size) = self.local_transfer_source(request)?;
            if size != review.size {
                return Err(failure("storage_changed"));
            }
            copy_reviewed(File::open(&source)?, staged.as_file_mut(), size, flag)?;
            if self.local_transfer_source(request)?.0 != source {
                return Err(failure("storage_changed"));
            }
            Some(source)
        };
        staged.as_file().sync_all()?;
        check_cancelled(flag)?;
        if self.transfer_target(&request.target)? != (target.clone(), identity) {
            return Err(failure("storage_changed"));
        }
        staged.persist_noclobber(&target).map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                failure("storage_exists")
            } else {
                error.error.into()
            }
        })?;
        if let (StorageTransferMode::Move, Some(source)) = (request.mode, source) {
            #[cfg(unix)]
            File::open(parent)?.sync_all()?;
            check_cancelled(flag)?;
            if self.local_transfer_source(request)?.0 != source {
                return Err(failure("storage_changed"));
            }
            fs::remove_file(source).map_err(|_| {
                AppError::new(
                    "storage_transfer_source",
                    "The destination was saved. Review the source before removing it.",
                )
            })?;
        }
        if !webdav_to_local_move(request) {
            self.emit("storage", "File transfer completed");
        }
        Ok(())
    }

    fn perform_organization_copy(
        &self,
        review: &StorageTransferReview,
        anchor: &str,
        remote: Option<&File>,
        flag: &AtomicBool,
    ) -> Result<()> {
        let request = &review.request;
        let identity = self.organization_anchor(request, anchor)?;
        if digest(&(request, review.size, anchor, &identity))? != review.revision {
            return Err(failure("storage_changed"));
        }
        let placement = self.organization_destination(&request.target)?;
        let (root, parent, _) = &placement;
        let destination = root
            .join(filesystem::relative(&request.target.directory)?)
            .join(&request.target.name);
        let suffix = destination
            .strip_prefix(parent)
            .map_err(|_| failure("storage_path"))?;
        let first = suffix
            .iter()
            .next()
            .ok_or_else(|| failure("storage_path"))?;
        let staged = tempfile::tempdir_in(parent)?;
        let staged_file = staged.path().join(suffix);
        fs::create_dir_all(
            staged_file
                .parent()
                .ok_or_else(|| failure("storage_path"))?,
        )?;
        let source = if request.mode.local_link() {
            let (source, size) = self.local_transfer_source(request)?;
            if size != review.size {
                return Err(failure("storage_changed"));
            }
            link_file(request.mode, &source, &staged_file)?;
            if self.local_transfer_source(request)? != (source, size) {
                return Err(failure("storage_changed"));
            }
            None
        } else {
            let mut output = File::create_new(&staged_file)?;
            let source = if let Some(bytes) = remote {
                copy_reviewed(bytes, &mut output, review.size, flag)?;
                None
            } else {
                let (source, size) = self.local_transfer_source(request)?;
                if size != review.size {
                    return Err(failure("storage_changed"));
                }
                copy_reviewed(File::open(&source)?, &mut output, size, flag)?;
                if self.local_transfer_source(request)? != (source.clone(), size) {
                    return Err(failure("storage_changed"));
                }
                Some(source)
            };
            output.sync_all()?;
            source
        };
        check_cancelled(flag)?;
        if self.organization_anchor(request, anchor)? != identity
            || self.organization_destination(&request.target)? != placement
        {
            return Err(failure("storage_changed"));
        }
        filesystem::rename_noreplace(&staged.path().join(first), &parent.join(first))?;
        if let (StorageTransferMode::Move, Some(source)) = (request.mode, source) {
            #[cfg(unix)]
            File::open(parent)?.sync_all()?;
            check_cancelled(flag)?;
            if self.local_transfer_source(request)?.0 != source {
                return Err(failure("storage_changed"));
            }
            fs::remove_file(source).map_err(|_| {
                AppError::new(
                    "storage_transfer_source",
                    "The destination was saved. Review the source before removing it.",
                )
            })?;
        }
        if !webdav_to_local_move(request) {
            self.emit("storage", "File transfer completed");
        }
        Ok(())
    }

    fn perform_directory_transfer(
        &self,
        review: &StorageTransferReview,
        source: &Path,
        destination: (&Path, &str),
        snapshot: &filesystem::Snapshot,
        flag: &AtomicBool,
        try_move: impl FnOnce(&Path, &Path) -> Result<()>,
    ) -> Result<()> {
        let (target, identity) = destination;
        let request = &review.request;
        let parent = target.parent().ok_or_else(|| failure("storage_path"))?;
        let recheck = || {
            let renewed = self.directory_transfer_source(request, target, flag)?;
            if !renewed.is_some_and(|(path, current)| {
                path == source && current.revision == snapshot.revision
            }) || self.transfer_target(&request.target)?
                != (target.to_path_buf(), identity.to_owned())
            {
                return Err(failure("storage_changed"));
            }
            check_cancelled(flag)
        };
        let moving = matches!(request.mode, StorageTransferMode::Move);
        if moving {
            recheck()?;
            match try_move(source, target) {
                Ok(()) => {
                    self.emit("storage", "Folder transfer completed");
                    return Ok(());
                }
                Err(error) if error.code == "storage_cross_device" => (),
                Err(error) => return Err(error),
            }
        }
        let staged = tempfile::tempdir_in(parent)?;
        let payload = staged.path().join("folder");
        copy_directory(source, &payload, snapshot, request.mode, flag)?;
        recheck()?;
        filesystem::rename_noreplace(&payload, target)?;
        if moving {
            let cleanup = || -> Result<()> {
                #[cfg(unix)]
                File::open(parent)?.sync_all()?;
                let entry = &request.source;
                let (_, root) = self.storage_root(&entry.root_id, Some(&entry.root_revision))?;
                let relative = filesystem::relative(&entry.path)?;
                self.storage_mutable(&root, &relative)?;
                filesystem::remove_reviewed(&root, &relative, snapshot, flag, |_| Ok(()))
            };
            if let Err(error) = cleanup() {
                tracing::warn!(code = %error.code, "Folder transfer source cleanup stopped");
                return Err(AppError::new(
                    "storage_transfer_source",
                    "The destination folder was saved. Check it and review any remaining source files before removing them.",
                ));
            }
        }
        self.emit("storage", "Folder transfer completed");
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/storage_browser/transfer.rs"]
mod tests;

fn copy_directory(
    source: &Path,
    payload: &Path,
    snapshot: &filesystem::Snapshot,
    mode: StorageTransferMode,
    flag: &AtomicBool,
) -> Result<()> {
    for entry in &snapshot.entries {
        check_cancelled(flag)?;
        let path = filesystem::existing(source, &entry.relative)?;
        if filesystem::signature(&path)? != entry.signature {
            return Err(failure("storage_changed"));
        }
        let destination = payload.join(&entry.relative);
        if entry.directory {
            fs::create_dir(&destination)?;
        } else if mode.local_link() {
            link_file(mode, &path, &destination)?;
        } else {
            let mut output = File::create_new(&destination)?;
            copy_reviewed(File::open(path)?, &mut output, entry.size, flag)?;
            output.sync_all()?;
        }
    }
    #[cfg(unix)]
    for entry in snapshot
        .entries
        .iter()
        .rev()
        .filter(|entry| entry.directory)
    {
        File::open(payload.join(&entry.relative))?.sync_all()?;
    }
    Ok(())
}

pub(super) fn check_cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        return Err(transfer_cancelled());
    }
    Ok(())
}

fn transfer_cancelled() -> AppError {
    AppError::new("cancelled", "The transfer was cancelled.")
}

fn copy_reviewed(
    mut source: impl Read,
    destination: &mut File,
    expected: u64,
    flag: &AtomicBool,
) -> Result<()> {
    let mut buffer = vec![0_u8; 1024 * 1024];
    let mut total = 0;
    loop {
        check_cancelled(flag)?;
        let read = source.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > expected {
            return Err(failure("storage_changed"));
        }
        destination.write_all(&buffer[..read])?;
    }
    if total != expected {
        return Err(failure("storage_changed"));
    }
    Ok(())
}
