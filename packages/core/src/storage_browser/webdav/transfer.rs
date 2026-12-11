use super::{
    alipan, alist, authorize, checked, connection_id, error, filesystem, join_remote,
    normalize_path, rclone, remote_id, request_propfind, resource_url, smb, strong_etag, u115,
    Method, StatusCode, StorageConnectionConfig, StorageConnectionCredentials, StorageEntryKind,
};
use crate::{Engine, Result};
use std::{sync::atomic::AtomicBool, time::Duration};

use crate::storage_browser::{
    digest, failure,
    transfer::{
        check_cancelled, local_to_remote_move, native_remote_move, server_side_transfer,
        UploadSource,
    },
    StorageCreateDirectoryRequest, StorageFileDownloadRequest, StorageTransferMode,
    StorageTransferRequest, StorageTransferReview, StorageTransferTarget,
};

struct RemoteDestination {
    config: StorageConnectionConfig,
    credentials: Option<StorageConnectionCredentials>,
    directory: String,
    path: String,
}

impl RemoteDestination {
    fn require_vacant(&self, entries: &[super::listing::Entry]) -> Result<()> {
        if entries.iter().any(|entry| {
            entry.public.path == self.path
                || (matches!(
                    self.config.kind.as_str(),
                    "smb" | "rclone" | "alipan" | "u115"
                ) && entry.public.path.to_lowercase() == self.path.to_lowercase())
        }) {
            return Err(failure("storage_exists"));
        }
        Ok(())
    }

    async fn entries(
        &self,
        engine: &Engine,
        directory: &str,
    ) -> Result<Vec<super::listing::Entry>> {
        if self.config.kind == "smb" {
            smb::Session::open(&self.config, self.credentials.as_ref())
                .await?
                .list(directory)
                .await
        } else if self.config.kind == "rclone" {
            rclone::Remote(&self.config).list(directory).await
        } else if self.config.kind == "alipan" {
            alipan::Session::open(engine, &self.config)
                .await?
                .list(directory)
                .await
        } else if self.config.kind == "u115" {
            u115::Session::open(engine, &self.config)
                .await?
                .list(directory)
                .await
        } else if matches!(self.config.kind.as_str(), "alist" | "alistgo") {
            alist::Session::open(engine, &self.config, self.credentials.as_ref())
                .await?
                .fresh_list(directory)
                .await
        } else {
            request_propfind(
                engine,
                &self.config,
                self.credentials.as_ref(),
                directory,
                "1",
            )
            .await
        }
    }

    async fn verify(&self, engine: &Engine) -> Result<()> {
        let entries = self.entries(engine, &self.directory).await?;
        self.require_vacant(&entries)?;
        engine.validate_storage_connection(&self.config)
    }
}

struct WebDavTransfer {
    destination: RemoteDestination,
    source: String,
    etag: String,
    size: u64,
}

impl WebDavTransfer {
    fn revision(&self, request: &StorageTransferRequest) -> Result<String> {
        digest(&(request, self.size, &self.etag))
    }
}

impl Engine {
    pub(in crate::storage_browser) async fn webdav_move_source(
        &self,
        source: &StorageFileDownloadRequest,
    ) -> Result<(
        StorageConnectionConfig,
        Option<StorageConnectionCredentials>,
        String,
    )> {
        let (config, credentials) = self.remote_target(connection_id(&source.root_id)?)?;
        if config.kind != "webdav" || config.revision != source.root_revision {
            return Err(failure("storage_changed"));
        }
        let entry = super::locate_entry(self, &config, credentials.as_ref(), &source.path).await?;
        if entry.public.revision != source.revision
            || !matches!(entry.public.kind, StorageEntryKind::File)
        {
            return Err(failure("storage_changed"));
        }
        let etag = strong_etag(entry.etag.as_deref())
            .ok_or_else(|| {
                error(
                    "storage_transfer_source",
                    "Moving a WebDAV file requires a strong revision from the server.",
                )
            })?
            .to_owned();
        Ok((config, credentials, etag))
    }

    pub(in crate::storage_browser) async fn remove_webdav_move_source(
        &self,
        source: &StorageFileDownloadRequest,
        flag: &AtomicBool,
    ) -> Result<()> {
        let (config, credentials, etag) = self.webdav_move_source(source).await?;
        self.validate_storage_connection(&config)?;
        check_cancelled(flag)?;
        let response = super::send_mutation(
            self,
            Method::DELETE,
            resource_url(&config, &source.path, false)?,
            credentials.as_ref(),
            &[("If-Match", &etag)],
        )
        .await?;
        if !matches!(response.status(), StatusCode::OK | StatusCode::NO_CONTENT) {
            return Err(error(
                "storage_changed",
                "The destination was saved. Check the WebDAV source before removing it.",
            ));
        }
        self.emit("storage", "File move completed");
        Ok(())
    }

    async fn native_move_source(
        &self,
        request: &StorageTransferRequest,
    ) -> Result<(RemoteDestination, String, u64)> {
        let target = self.remote_destination(&request.target)?;
        if !native_remote_move(request) || target.config.revision != request.source.root_revision {
            return Err(failure("storage_changed"));
        }
        let source = normalize_path(&request.source.path)?;
        if source.is_empty() {
            return Err(failure("storage_protected"));
        }
        let parent = source.rsplit_once('/').map_or("", |(parent, _)| parent);
        let entries = target.entries(self, parent).await?;
        let entry = entries
            .iter()
            .find(|entry| {
                entry.public.path == source && entry.public.revision == request.source.revision
            })
            .ok_or_else(|| failure("storage_changed"))?;
        if !matches!(entry.public.kind, StorageEntryKind::File) {
            return Err(error("storage_transfer_source", "Choose a file to move."));
        }
        if target.directory == parent {
            target.require_vacant(&entries)?;
            self.validate_storage_connection(&target.config)?;
        } else {
            target.verify(self).await?;
        }
        Ok((target, source, entry.public.size as u64))
    }

    pub(in crate::storage_browser) async fn preview_native_remote_move(
        &self,
        request: StorageTransferRequest,
    ) -> Result<StorageTransferReview> {
        let (_, _, size) = self.native_move_source(&request).await?;
        Ok(StorageTransferReview {
            revision: digest(&(&request, size))?,
            request,
            size,
            organization_parent: None,
        })
    }

    pub(in crate::storage_browser) async fn perform_native_remote_move(
        &self,
        review: &StorageTransferReview,
        flag: &AtomicBool,
    ) -> Result<()> {
        check_cancelled(flag)?;
        let (target, source, size) = self.native_move_source(&review.request).await?;
        if size != review.size || digest(&(&review.request, size))? != review.revision {
            return Err(failure("storage_changed"));
        }
        self.validate_storage_connection(&target.config)?;
        check_cancelled(flag)?;
        let name = &review.request.target.name;
        let revision = &review.request.source.revision;
        match target.config.kind.as_str() {
            "smb" => {
                let mut session =
                    smb::Session::open(&target.config, target.credentials.as_ref()).await?;
                check_cancelled(flag)?;
                session.rename(&source, &target.path, false).await?;
            }
            "rclone" => {
                rclone::Remote(&target.config)
                    .mutate(
                        "moveto",
                        &["--immutable", "--ignore-existing"],
                        &[&source, &target.path],
                    )
                    .await?;
            }
            "alist" | "alistgo" => {
                alist::Session::open(self, &target.config, target.credentials.as_ref())
                    .await?
                    .move_file(&source, revision, &target.directory, name)
                    .await?;
            }
            "alipan" => {
                alipan::Session::open(self, &target.config)
                    .await?
                    .move_file(self, &source, revision, &target.directory, name)
                    .await?;
            }
            "u115" => {
                u115::Session::open(self, &target.config)
                    .await?
                    .move_file(&source, revision, &target.directory, name)
                    .await?;
            }
            _ => return Err(failure("storage_changed")),
        }
        if matches!(target.config.kind.as_str(), "rclone" | "alist" | "alistgo") {
            let parent = source.rsplit_once('/').map_or("", |(parent, _)| parent);
            let sources = target.entries(self, parent).await?;
            if sources.iter().any(|entry| entry.public.path == source) {
                return Err(failure("storage_changed"));
            }
            let destination = if parent == target.directory {
                sources
            } else {
                target.entries(self, &target.directory).await?
            };
            if !destination.iter().any(|entry| {
                entry.public.path == target.path
                    && matches!(entry.public.kind, StorageEntryKind::File)
                    && entry.public.size == size as f64
            }) {
                return Err(failure("storage_changed"));
            }
        }
        self.validate_storage_connection(&target.config)?;
        self.emit("storage", "File transfer completed");
        Ok(())
    }

    pub(in crate::storage_browser) async fn preview_remote_organization_transfer(
        &self,
        request: StorageTransferRequest,
        reviewed_parent: Option<&str>,
    ) -> Result<StorageTransferReview> {
        if !matches!(request.mode, StorageTransferMode::Copy)
            && !(matches!(request.mode, StorageTransferMode::Move)
                && (server_side_transfer(&request)
                    || native_remote_move(&request)
                    || local_to_remote_move(&request)))
        {
            return Err(failure("storage_changed"));
        }
        let target = self.remote_destination(&request.target)?;
        let parent = self
            .remote_organization_parent(&target, reviewed_parent.unwrap_or(""))
            .await?;
        if parent == target.directory && reviewed_parent.is_none() {
            return self.preview_storage_transfer(request).await;
        }
        let anchor = reviewed_parent.unwrap_or(&parent).to_owned();
        if anchor == target.directory {
            return Err(failure("storage_changed"));
        }
        let folder = if matches!(request.mode, StorageTransferMode::Copy) {
            self.folder_upload_source(&request, &AtomicBool::new(false))
                .await?
        } else {
            None
        };
        let (size, revision) = if let Some(folder) = folder {
            let source = request.source.path.to_lowercase();
            let destination = target.path.to_lowercase();
            if request.source.root_id == request.target.root_id
                && (source == destination
                    || destination
                        .strip_prefix(&source)
                        .is_some_and(|suffix| suffix.starts_with('/')))
            {
                return Err(error(
                    "storage_transfer_target",
                    "Choose a destination outside the source folder.",
                ));
            }
            (
                folder.size,
                digest(&(
                    &request,
                    folder.size,
                    &anchor,
                    "remote_organization",
                    &folder.revision,
                ))?,
            )
        } else {
            let size = self.transfer_source_size(&request).await?;
            (
                size,
                digest(&(&request, size, &anchor, "remote_organization"))?,
            )
        };
        Ok(StorageTransferReview {
            request,
            revision,
            size,
            organization_parent: Some(anchor),
        })
    }

    async fn remote_organization_parent(
        &self,
        target: &RemoteDestination,
        anchor: &str,
    ) -> Result<String> {
        let anchor = normalize_path(anchor)?;
        let suffix = if anchor.is_empty() {
            target.directory.as_str()
        } else if target.directory == anchor {
            ""
        } else {
            target
                .directory
                .strip_prefix(&anchor)
                .and_then(|path| path.strip_prefix('/'))
                .ok_or_else(|| failure("storage_changed"))?
        };
        let mut parent = anchor;
        let mut entries = target.entries(self, &parent).await?;
        for part in suffix.split('/').filter(|part| !part.is_empty()) {
            let path = join_remote(&parent, part);
            let entry = entries.iter().find(|entry| {
                entry.public.path == path
                    || (target.config.kind == "smb"
                        && entry.public.path.to_lowercase() == path.to_lowercase())
            });
            match entry {
                Some(entry) if matches!(entry.public.kind, StorageEntryKind::Directory) => {
                    parent = path;
                    entries = target.entries(self, &parent).await?;
                }
                Some(_) => return Err(failure("storage_exists")),
                None => break,
            }
        }
        if parent == target.directory {
            target.require_vacant(&entries)?;
        }
        self.validate_storage_connection(&target.config)?;
        Ok(parent)
    }

    pub(in crate::storage_browser) async fn prepare_remote_organization_destination(
        &self,
        review: &StorageTransferReview,
        anchor: &str,
        flag: &AtomicBool,
    ) -> Result<StorageTransferReview> {
        check_cancelled(flag)?;
        let target = self.remote_destination(&review.request.target)?;
        let mut parent = self.remote_organization_parent(&target, anchor).await?;
        let suffix = target
            .directory
            .strip_prefix(&parent)
            .ok_or_else(|| failure("storage_changed"))?;
        let root = &review.request.target;
        for part in suffix.split('/').filter(|part| !part.is_empty()) {
            check_cancelled(flag)?;
            self.create_storage_remote_directory_locked(StorageCreateDirectoryRequest {
                root_id: root.root_id.clone(),
                root_revision: root.root_revision.clone(),
                path: parent.clone(),
                name: part.into(),
            })
            .await?;
            parent = join_remote(&parent, part);
        }
        check_cancelled(flag)?;
        let current = self
            .preview_storage_transfer(review.request.clone())
            .await?;
        if current.size != review.size {
            return Err(failure("storage_changed"));
        }
        if matches!(review.request.mode, StorageTransferMode::Copy) {
            let folder = self.folder_upload_source(&review.request, flag).await?;
            if let Some(folder) = folder {
                if current.revision != folder.revision
                    || review.revision
                        != digest(&(
                            &review.request,
                            folder.size,
                            anchor,
                            "remote_organization",
                            &folder.revision,
                        ))?
                {
                    return Err(failure("storage_changed"));
                }
            }
        }
        Ok(current)
    }

    pub(crate) async fn create_remote_sidecar(
        &self,
        target: &StorageTransferTarget,
        bytes: Vec<u8>,
        flag: &AtomicBool,
    ) -> Result<bool> {
        if bytes.len() > 16 * 1024 * 1024 {
            return Err(failure("storage_transfer_target"));
        }
        self.create_remote_file(target, UploadSource::Bytes(bytes), flag)
            .await
    }

    pub(crate) async fn create_remote_file(
        &self,
        target: &StorageTransferTarget,
        payload: UploadSource,
        flag: &AtomicBool,
    ) -> Result<bool> {
        let target = self.remote_destination(target)?;
        let size = match &payload {
            UploadSource::Bytes(bytes) => bytes.len() as u64,
            UploadSource::File(file) => file.as_file().metadata()?.len(),
        };
        match self.write_remote_file(&target, payload, size, flag).await {
            Ok(()) => Ok(true),
            Err(error) if error.code == "storage_exists" => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn remote_destination(&self, target: &StorageTransferTarget) -> Result<RemoteDestination> {
        if ![
            "webdav:", "smb:", "rclone:", "alist:", "alistgo:", "alipan:", "u115:",
        ]
        .iter()
        .any(|prefix| target.root_id.starts_with(prefix))
        {
            return Err(error(
                "storage_transfer_target",
                "Choose a local or supported remote destination.",
            ));
        }
        filesystem::name(&target.name)?;
        let (config, credentials) = self.remote_target(connection_id(&target.root_id)?)?;
        if remote_id(&config) != target.root_id || config.revision != target.root_revision {
            return Err(failure("storage_changed"));
        }
        let directory = normalize_path(&target.directory)?;
        let path = join_remote(&directory, &target.name);
        Ok(RemoteDestination {
            config,
            credentials,
            directory,
            path,
        })
    }

    async fn webdav_transfer(&self, request: &StorageTransferRequest) -> Result<WebDavTransfer> {
        let target = &request.target;
        if request.source.root_id != target.root_id || !target.root_id.starts_with("webdav:") {
            return Err(error(
                "storage_transfer_target",
                "Choose a local destination or a folder on the same WebDAV connection.",
            ));
        }
        let destination = self.remote_destination(target)?;
        if destination.config.revision != request.source.root_revision {
            return Err(failure("storage_changed"));
        }
        let source = normalize_path(&request.source.path)?;
        if source.is_empty() {
            return Err(failure("storage_protected"));
        }
        let source_parent = source.rsplit_once('/').map_or("", |(parent, _)| parent);
        let source_entries = request_propfind(
            self,
            &destination.config,
            destination.credentials.as_ref(),
            source_parent,
            "1",
        )
        .await?;
        let entry = source_entries
            .iter()
            .find(|entry| {
                entry.public.path == source && entry.public.revision == request.source.revision
            })
            .ok_or_else(|| failure("storage_changed"))?;
        if !matches!(entry.public.kind, StorageEntryKind::File) {
            return Err(error(
                "storage_transfer_source",
                "Choose a file to transfer.",
            ));
        }
        let etag = strong_etag(entry.etag.as_deref()).ok_or_else(|| {
            error(
                "storage_transfer_source",
                "This WebDAV server did not provide a strong revision for the source file.",
            )
        })?;
        if destination.directory == source_parent {
            destination.require_vacant(&source_entries)?;
            self.validate_storage_connection(&destination.config)?;
        } else {
            destination.verify(self).await?;
        }
        Ok(WebDavTransfer {
            destination,
            source,
            etag: etag.to_owned(),
            size: entry.public.size as u64,
        })
    }

    pub(in crate::storage_browser) async fn preview_webdav_transfer(
        &self,
        request: StorageTransferRequest,
    ) -> Result<StorageTransferReview> {
        let transfer = self.webdav_transfer(&request).await?;
        Ok(StorageTransferReview {
            revision: transfer.revision(&request)?,
            request,
            size: transfer.size,
            organization_parent: None,
        })
    }

    pub(in crate::storage_browser) async fn perform_webdav_transfer(
        &self,
        review: &StorageTransferReview,
        flag: &AtomicBool,
    ) -> Result<()> {
        check_cancelled(flag)?;
        let transfer = self.webdav_transfer(&review.request).await?;
        if transfer.size != review.size || transfer.revision(&review.request)? != review.revision {
            return Err(failure("storage_changed"));
        }
        let method = match review.request.mode {
            StorageTransferMode::Copy => b"COPY",
            StorageTransferMode::Move => b"MOVE",
            _ => return Err(failure("storage_transfer_source")),
        };
        let target = transfer.destination;
        let source = resource_url(&target.config, &transfer.source, false)?;
        let destination = resource_url(&target.config, &target.path, false)?;
        let request = self
            .http
            .request(
                Method::from_bytes(method).expect("valid WebDAV method"),
                source,
            )
            .header("Destination", destination.as_str())
            .header("Overwrite", "F")
            .header("If-Match", transfer.etag);
        check_cancelled(flag)?;
        let response = authorize(request, target.credentials.as_ref())
            .send()
            .await
            .map_err(|_| {
                error(
                    "storage_remote",
                    "Refresh the storage folders to check whether the transfer completed.",
                )
            })?;
        match response.status() {
            StatusCode::CREATED => {}
            StatusCode::PRECONDITION_FAILED | StatusCode::CONFLICT => {
                return Err(failure("storage_changed"));
            }
            _ => {
                checked(response).await?;
                return Err(error(
                    "storage_remote",
                    "The WebDAV server did not confirm creation of the destination file.",
                ));
            }
        }
        self.validate_storage_connection(&target.config)?;
        self.emit("storage", "File transfer completed");
        Ok(())
    }

    pub(in crate::storage_browser) async fn preview_remote_upload(
        &self,
        request: StorageTransferRequest,
    ) -> Result<StorageTransferReview> {
        if !matches!(request.mode, StorageTransferMode::Copy) && !local_to_remote_move(&request) {
            return Err(error(
                "storage_transfer_source",
                "Choose Copy for this destination.",
            ));
        }
        let size = self.transfer_source_size(&request).await?;
        let target = self.remote_destination(&request.target)?;
        target.verify(self).await?;
        Ok(StorageTransferReview {
            revision: upload_revision(&request, size)?,
            request,
            size,
            organization_parent: None,
        })
    }

    pub(in crate::storage_browser) async fn verify_remote_upload_target(
        &self,
        target: &StorageTransferTarget,
    ) -> Result<()> {
        self.remote_destination(target)?.verify(self).await
    }

    pub(in crate::storage_browser) async fn perform_remote_upload(
        &self,
        review: &StorageTransferReview,
        payload: UploadSource,
        flag: &AtomicBool,
    ) -> Result<()> {
        check_cancelled(flag)?;
        if review.revision != upload_revision(&review.request, review.size)? {
            return Err(failure("storage_changed"));
        }
        let target = self.remote_destination(&review.request.target)?;
        self.write_remote_file(&target, payload, review.size, flag)
            .await?;
        if !local_to_remote_move(&review.request) {
            self.emit("storage", "File transfer completed");
        }
        Ok(())
    }

    pub(in crate::storage_browser) async fn copy_within_remote(
        &self,
        review: &StorageTransferReview,
        flag: &AtomicBool,
    ) -> Result<bool> {
        let request = &review.request;
        if !matches!(request.mode, StorageTransferMode::Copy)
            || request.target.root_id != request.source.root_id
            || !(request.source.root_id.starts_with("smb:")
                || request.source.root_id.starts_with("rclone:")
                || request.source.root_id.starts_with("alist:")
                || request.source.root_id.starts_with("alistgo:")
                || request.source.root_id.starts_with("alipan:")
                || request.source.root_id.starts_with("u115:"))
        {
            return Ok(false);
        }
        let target = self.remote_destination(&request.target)?;
        if target.config.revision != request.source.root_revision {
            return Err(failure("storage_changed"));
        }
        target.verify(self).await?;
        let source = normalize_path(&request.source.path)?;
        let copied = if target.config.kind == "smb" {
            let mut session =
                smb::Session::open(&target.config, target.credentials.as_ref()).await?;
            session
                .copy_file(
                    &source,
                    &request.source.revision,
                    &target.path,
                    review.size,
                    flag,
                )
                .await?
        } else if target.config.kind == "alipan" {
            alipan::Session::open(self, &target.config)
                .await?
                .copy_file(
                    self,
                    &request.source,
                    &target.directory,
                    &request.target.name,
                    review.size,
                    flag,
                )
                .await?;
            true
        } else if target.config.kind == "u115" {
            u115::Session::open(self, &target.config)
                .await?
                .copy_file(
                    &source,
                    &request.source.revision,
                    &target.directory,
                    &request.target.name,
                    review.size,
                    flag,
                )
                .await?;
            true
        } else if matches!(target.config.kind.as_str(), "alist" | "alistgo") {
            alist::Session::open(self, &target.config, target.credentials.as_ref())
                .await?
                .copy_file(
                    &source,
                    &request.source.revision,
                    &target.directory,
                    &request.target.name,
                    review.size,
                    flag,
                )
                .await?;
            true
        } else {
            let remote = rclone::Remote(&target.config);
            let staging = join_remote(
                &target.directory,
                &format!(".moviepilot-{}.part", crate::service::id()),
            );
            let result = async {
                remote.copy(&source, &staging, flag).await?;
                if self.transfer_source_size(request).await? != review.size {
                    return Err(failure("storage_changed"));
                }
                target.verify(self).await?;
                check_cancelled(flag)?;
                remote
                    .mutate(
                        "moveto",
                        &["--immutable", "--ignore-existing", "--retries", "1"],
                        &[&staging, &target.path],
                    )
                    .await?;
                let entries = target.entries(self, &target.directory).await?;
                if entries.iter().any(|entry| entry.public.path == staging)
                    || !entries.iter().any(|entry| {
                        entry.public.path == target.path
                            && matches!(entry.public.kind, StorageEntryKind::File)
                            && entry.length == Some(review.size)
                    })
                {
                    return Err(failure("storage_changed"));
                }
                Ok(())
            }
            .await;
            if result.is_err() {
                let _ = remote
                    .mutate("deletefile", &["--retries", "1"], &[&staging])
                    .await;
            }
            result?;
            true
        };
        self.validate_storage_connection(&target.config)?;
        if copied {
            self.emit("storage", "File transfer completed");
        }
        Ok(copied)
    }

    pub(in crate::storage_browser) async fn verify_remote_move_copy(
        &self,
        review: &StorageTransferReview,
        flag: &AtomicBool,
    ) -> Result<tempfile::NamedTempFile> {
        check_cancelled(flag)?;
        let target = self.remote_destination(&review.request.target)?;
        let entries = target.entries(self, &target.directory).await?;
        let entry = entries
            .into_iter()
            .find(|entry| {
                entry.public.path == target.path
                    && matches!(entry.public.kind, StorageEntryKind::File)
                    && entry.length == Some(review.size)
                    && !entry.public.revision.is_empty()
            })
            .ok_or_else(|| failure("storage_changed"))?;
        let copy = tempfile::NamedTempFile::new_in(&self.root)?;
        let mut output = tokio::fs::File::from_std(copy.reopen()?);
        let (_, size, _) = crate::postprocess::preview_cancellable(
            flag,
            self.stream_storage_remote_file(
                super::StorageRemoteFileDownloadRequest {
                    connection_id: target.config.id.clone(),
                    path: target.path,
                    revision: entry.public.revision,
                },
                Some(&target.config.revision),
                review.size,
                &mut output,
            ),
        )
        .await?;
        drop(output);
        if size != review.size {
            return Err(failure("storage_changed"));
        }
        self.validate_storage_connection(&target.config)?;
        Ok(copy)
    }

    async fn write_remote_file(
        &self,
        target: &RemoteDestination,
        payload: UploadSource,
        size: u64,
        flag: &AtomicBool,
    ) -> Result<()> {
        target.verify(self).await?;
        if target.config.kind == "smb" {
            let mut session =
                smb::Session::open(&target.config, target.credentials.as_ref()).await?;
            match payload {
                UploadSource::File(file) => {
                    session
                        .upload(
                            &target.path,
                            tokio::fs::File::from_std(file.into_file()),
                            size,
                            flag,
                        )
                        .await?
                }
                UploadSource::Bytes(bytes) => {
                    session
                        .upload(&target.path, bytes.as_slice(), size, flag)
                        .await?
                }
            }
        } else if target.config.kind == "rclone" {
            let file = match payload {
                UploadSource::File(file) => file,
                UploadSource::Bytes(bytes) => {
                    let root = self.root.clone();
                    tokio::task::spawn_blocking(move || -> Result<tempfile::NamedTempFile> {
                        use std::io::Write;
                        let mut file = tempfile::NamedTempFile::new_in(root)?;
                        file.write_all(&bytes)?;
                        Ok(file)
                    })
                    .await
                    .map_err(|_| error("internal", "The transfer worker stopped."))??
                }
            };
            let remote = rclone::Remote(&target.config);
            remote.upload(file.path(), &target.path, flag).await?;
            target.confirm_upload(self, size).await?;
        } else if matches!(target.config.kind.as_str(), "alist" | "alistgo") {
            let session =
                alist::Session::open(self, &target.config, target.credentials.as_ref()).await?;
            self.validate_storage_connection(&target.config)?;
            session
                .upload(&target.path, upload_body(payload), size, flag)
                .await?;
            target.confirm_upload(self, size).await?;
        } else if target.config.kind == "alipan" {
            let session = alipan::Session::open(self, &target.config).await?;
            match payload {
                UploadSource::File(file) => {
                    session
                        .upload(
                            self,
                            &target.path,
                            size,
                            tokio::fs::File::from_std(file.into_file()),
                            flag,
                        )
                        .await?
                }
                UploadSource::Bytes(bytes) => {
                    session
                        .upload(self, &target.path, size, bytes.as_slice(), flag)
                        .await?
                }
            }
            target.confirm_upload(self, size).await?;
        } else if target.config.kind == "u115" {
            let session = u115::Session::open(self, &target.config).await?;
            match payload {
                UploadSource::File(file) => {
                    session
                        .upload(
                            &target.path,
                            size,
                            tokio::fs::File::from_std(file.into_file()),
                            flag,
                        )
                        .await?
                }
                UploadSource::Bytes(bytes) => {
                    session
                        .upload(&target.path, size, std::io::Cursor::new(bytes), flag)
                        .await?
                }
            }
            target.confirm_upload(self, size).await?;
        } else {
            self.put_webdav_upload(target, payload, size, flag).await?;
        }
        self.validate_storage_connection(&target.config)?;
        Ok(())
    }

    async fn put_webdav_upload(
        &self,
        target: &RemoteDestination,
        payload: UploadSource,
        size: u64,
        flag: &AtomicBool,
    ) -> Result<()> {
        let request = self
            .http
            .put(resource_url(&target.config, &target.path, false)?)
            .timeout(Duration::from_secs(15 * 60))
            .header(reqwest::header::IF_NONE_MATCH, "*")
            .header(reqwest::header::CONTENT_LENGTH, size)
            .body(upload_body(payload));
        let response = send_upload(authorize(request, target.credentials.as_ref()), flag).await?;
        match response.status() {
            StatusCode::CREATED => {}
            StatusCode::PRECONDITION_FAILED => return Err(failure("storage_exists")),
            StatusCode::CONFLICT => return Err(failure("storage_changed")),
            _ => {
                checked(response).await?;
                return Err(error(
                    "storage_remote",
                    "The WebDAV server did not confirm creation of the destination file.",
                ));
            }
        }
        Ok(())
    }
}

impl RemoteDestination {
    async fn confirm_upload(&self, engine: &Engine, size: u64) -> Result<()> {
        let confirmed = self
            .entries(engine, &self.directory)
            .await?
            .iter()
            .any(|entry| {
                entry.public.path == self.path
                    && matches!(entry.public.kind, StorageEntryKind::File)
                    && entry.length == Some(size)
            });
        if !confirmed {
            return Err(error(
                "storage_remote",
                "Refresh the destination folder to check whether the upload completed.",
            ));
        }
        Ok(())
    }
}

fn upload_body(payload: UploadSource) -> reqwest::Body {
    match payload {
        UploadSource::File(file) => {
            reqwest::Body::from(tokio::fs::File::from_std(file.into_file()))
        }
        UploadSource::Bytes(bytes) => reqwest::Body::from(bytes),
    }
}

pub(super) async fn send_upload(
    request: reqwest::RequestBuilder,
    flag: &AtomicBool,
) -> Result<reqwest::Response> {
    check_cancelled(flag)?;
    let send = request.send();
    tokio::pin!(send);
    loop {
        tokio::select! {
            response = &mut send => return response.map_err(|_| error(
                "storage_remote", "Refresh the destination folder to check whether the upload completed.",
            )),
            () = tokio::time::sleep(Duration::from_millis(200)) => {
                if check_cancelled(flag).is_err() {
                    return Err(error("cancelled", "Upload cancelled. Refresh the destination folder to check whether the file was saved."));
                }
            }
        }
    }
}

fn upload_revision(request: &StorageTransferRequest, size: u64) -> Result<String> {
    digest(&("remote_upload", request, size))
}
