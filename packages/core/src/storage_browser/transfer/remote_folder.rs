use super::*;
use std::collections::HashSet;

pub(super) struct RemoteFolder {
    pub(super) entries: Vec<StorageEntry>,
    pub(super) size: u64,
}

impl RemoteFolder {
    pub(super) fn revision(
        &self,
        request: &StorageTransferRequest,
        identity: &str,
    ) -> Result<String> {
        digest(&("remote_folder", request, identity, &self.entries))
    }
}

impl Engine {
    pub(super) async fn remote_folder_snapshot(
        &self,
        request: &StorageTransferRequest,
        flag: &AtomicBool,
    ) -> Result<Option<RemoteFolder>> {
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
        if page.truncated
            || page.root.id != source.root_id
            || page.root.revision != source.root_revision
        {
            return Err(failure("storage_changed"));
        }
        let root = page
            .entries
            .into_iter()
            .find(|entry| entry.path == source.path && entry.revision == source.revision)
            .ok_or_else(|| failure("storage_changed"))?;
        if !matches!(root.kind, StorageEntryKind::Directory) {
            return Ok(None);
        }
        if !matches!(request.mode, StorageTransferMode::Copy) {
            return Err(AppError::new(
                "storage_transfer_source",
                "Choose Copy for a remote source.",
            ));
        }
        let mut folder = RemoteFolder {
            entries: vec![],
            size: 0,
        };
        let mut directories = vec![(root.path, 0)];
        while let Some((directory, depth)) = directories.pop() {
            check_cancelled(flag)?;
            let page = self
                .storage_remote_list(StorageRemoteListRequest {
                    connection_id: connection_id.into(),
                    path: directory.clone(),
                })
                .await?;
            if page.truncated
                || page.root.id != source.root_id
                || page.root.revision != source.root_revision
            {
                return Err(failure("storage_changed"));
            }
            let mut names = HashSet::new();
            for entry in page.entries {
                filesystem::name(&entry.name)?;
                if entry.path != format!("{directory}/{}", entry.name)
                    || !names.insert(entry.name.to_lowercase())
                {
                    return Err(failure("storage_changed"));
                }
                match entry.kind {
                    StorageEntryKind::Directory if depth < 20 => {
                        directories.push((entry.path.clone(), depth + 1))
                    }
                    StorageEntryKind::File => {
                        folder.size = folder.size.saturating_add(entry.size as u64)
                    }
                    _ => return Err(failure("storage_limit")),
                }
                folder.entries.push(entry);
                if folder.entries.len() > 2000 {
                    return Err(failure("storage_limit"));
                }
            }
        }
        folder
            .entries
            .sort_by(|left, right| left.path.cmp(&right.path));
        Ok(Some(folder))
    }

    pub(super) async fn copy_remote_folder(
        &self,
        review: &StorageTransferReview,
        folder: RemoteFolder,
        flag: &AtomicBool,
    ) -> Result<()> {
        let request = &review.request;
        let (target, identity) = self.transfer_target(&request.target)?;
        if folder.revision(request, &identity)? != review.revision || folder.size != review.size {
            return Err(failure("storage_changed"));
        }
        let staged = tempfile::tempdir_in(target.parent().ok_or_else(|| failure("storage_path"))?)?;
        let payload = staged.path().join("folder");
        tokio::fs::create_dir(&payload).await?;
        let prefix = format!("{}/", request.source.path);
        for entry in folder.entries {
            check_cancelled(flag)?;
            let relative = entry
                .path
                .strip_prefix(&prefix)
                .ok_or_else(|| failure("storage_path"))?;
            let destination = payload.join(filesystem::relative(relative)?);
            if matches!(entry.kind, StorageEntryKind::Directory) {
                tokio::fs::create_dir(&destination).await?;
            } else {
                let mut file_review = review.clone();
                file_review.size = entry.size as u64;
                file_review.request.source.path = entry.path;
                file_review.request.source.revision = entry.revision;
                let mut output = tokio::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&destination)
                    .await?;
                self.read_remote_transfer(&file_review, flag, &mut output)
                    .await?;
                output.sync_all().await?;
            }
        }
        let current = self
            .remote_folder_snapshot(request, flag)
            .await?
            .ok_or_else(|| failure("storage_changed"))?;
        if current.revision(request, &identity)? != review.revision {
            return Err(failure("storage_changed"));
        }
        let _configuration = lock(&self.intake_config_gate)?;
        let _downloaders = lock(&self.downloader_config_gate)?;
        check_cancelled(flag)?;
        if self.transfer_target(&request.target)? != (target.clone(), identity) {
            return Err(failure("storage_changed"));
        }
        filesystem::rename_noreplace(&payload, &target)?;
        self.emit("storage", "Folder transfer completed");
        Ok(())
    }
}
