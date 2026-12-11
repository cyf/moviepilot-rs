use super::*;
use crate::storage_browser::StorageCreateDirectoryRequest;
use std::collections::HashSet;

pub(in crate::storage_browser) struct FolderUpload {
    pub(in crate::storage_browser) revision: String,
    entries: Vec<FolderItem>,
    pub(in crate::storage_browser) size: u64,
}

struct FolderItem {
    relative: String,
    source: StorageFileDownloadRequest,
    size: u64,
    directory: bool,
}

impl Engine {
    pub(in crate::storage_browser) async fn folder_upload_source(
        &self,
        request: &StorageTransferRequest,
        flag: &AtomicBool,
    ) -> Result<Option<FolderUpload>> {
        let source = &request.source;
        let mut folder = if is_remote_root(&source.root_id) {
            let Some(folder) = self.remote_folder_snapshot(request, flag).await? else {
                return Ok(None);
            };
            let prefix = format!("{}/", source.path);
            FolderUpload {
                revision: folder.revision(request, &request.target.root_revision)?,
                size: folder.size,
                entries: folder
                    .entries
                    .into_iter()
                    .map(|entry| {
                        let relative = entry
                            .path
                            .strip_prefix(&prefix)
                            .ok_or_else(|| failure("storage_path"))?
                            .to_owned();
                        Ok(FolderItem {
                            relative,
                            source: StorageFileDownloadRequest {
                                path: entry.path,
                                revision: entry.revision,
                                ..source.clone()
                            },
                            size: entry.size as u64,
                            directory: matches!(entry.kind, StorageEntryKind::Directory),
                        })
                    })
                    .collect::<Result<_>>()?,
            }
        } else {
            let Some((_, snapshot)) = self.directory_transfer_snapshot(request, None, flag)? else {
                return Ok(None);
            };
            let entries = snapshot
                .entries
                .into_iter()
                .filter(|entry| !entry.relative.as_os_str().is_empty())
                .map(|entry| {
                    let relative = entry
                        .relative
                        .iter()
                        .map(|part| {
                            let part = part.to_str().ok_or_else(|| failure("storage_path"))?;
                            filesystem::name(part)?;
                            Ok(part)
                        })
                        .collect::<Result<Vec<_>>>()?
                        .join("/");
                    Ok(FolderItem {
                        source: StorageFileDownloadRequest {
                            path: format!("{}/{relative}", source.path),
                            revision: entry.signature,
                            ..source.clone()
                        },
                        relative,
                        size: entry.size,
                        directory: entry.directory,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            let size = entries.iter().filter(|entry| !entry.directory).try_fold(
                0_u64,
                |total, entry| {
                    total
                        .checked_add(entry.size)
                        .ok_or_else(|| failure("storage_limit"))
                },
            )?;
            FolderUpload {
                revision: digest(&(request, &snapshot.revision, size))?,
                entries,
                size,
            }
        };
        if folder.entries.len() > 2000 {
            return Err(failure("storage_limit"));
        }
        let mut paths = HashSet::new();
        for entry in &folder.entries {
            for part in entry.relative.split('/') {
                filesystem::name(part)?;
            }
            if !paths.insert(entry.relative.to_lowercase()) {
                return Err(failure("storage_exists"));
            }
        }
        folder
            .entries
            .sort_unstable_by(|a, b| a.relative.cmp(&b.relative));
        Ok(Some(folder))
    }

    pub(super) async fn preview_folder_upload(
        &self,
        request: StorageTransferRequest,
        folder: &FolderUpload,
    ) -> Result<StorageTransferReview> {
        let target = &request.target;
        self.verify_remote_upload_target(target).await?;
        let destination = remote_child(&target.directory, &target.name).to_lowercase();
        let source = request.source.path.to_lowercase();
        if request.source.root_id == target.root_id
            && (destination == source
                || destination
                    .strip_prefix(&source)
                    .is_some_and(|suffix| suffix.starts_with('/')))
        {
            return Err(AppError::new(
                "storage_transfer_target",
                "Choose a destination outside the source folder.",
            ));
        }
        Ok(StorageTransferReview {
            request,
            revision: folder.revision.clone(),
            size: folder.size,
            organization_parent: None,
        })
    }

    pub(super) async fn upload_folder(
        self: &Arc<Self>,
        review: &StorageTransferReview,
        folder: FolderUpload,
        flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        check_cancelled(flag)?;
        if review.revision != folder.revision || review.size != folder.size {
            return Err(failure("storage_changed"));
        }
        let target = &review.request.target;
        self.verify_remote_upload_target(target).await?;
        self.create_storage_remote_directory_locked(StorageCreateDirectoryRequest {
            root_id: target.root_id.clone(),
            root_revision: target.root_revision.clone(),
            path: target.directory.clone(),
            name: target.name.clone(),
        })
        .await?;
        let base = remote_child(&target.directory, &target.name);
        let remote = is_remote_root(&review.request.source.root_id);
        for entry in folder.entries {
            check_cancelled(flag)?;
            let (parent, name) = entry
                .relative
                .rsplit_once('/')
                .unwrap_or(("", &entry.relative));
            let directory = remote_child(&base, parent);
            if entry.directory {
                self.create_storage_remote_directory_locked(StorageCreateDirectoryRequest {
                    root_id: target.root_id.clone(),
                    root_revision: target.root_revision.clone(),
                    path: directory,
                    name: name.to_owned(),
                })
                .await?;
            } else {
                let request = StorageTransferRequest {
                    mode: StorageTransferMode::Copy,
                    source: entry.source,
                    target: StorageTransferTarget {
                        directory,
                        name: name.to_owned(),
                        ..target.clone()
                    },
                };
                let file = self.preview_remote_upload(request).await?;
                if file.size != entry.size {
                    return Err(failure("storage_changed"));
                }
                let payload = if remote {
                    UploadSource::File(self.stage_remote_transfer(&file, flag).await?)
                } else {
                    let engine = self.clone();
                    let request = file.request.clone();
                    let size = file.size;
                    let flag = flag.clone();
                    let staged = tokio::task::spawn_blocking(move || {
                        engine.stage_storage_upload(&request, size, &flag)
                    })
                    .await
                    .map_err(|_| AppError::new("internal", "The transfer worker stopped."))??;
                    UploadSource::File(staged)
                };
                self.perform_remote_upload(&file, payload, flag).await?;
            }
        }
        self.emit("storage", "Folder transfer completed");
        Ok(())
    }
}

fn remote_child(parent: &str, name: &str) -> String {
    parent
        .split('/')
        .chain(name.split('/'))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}
