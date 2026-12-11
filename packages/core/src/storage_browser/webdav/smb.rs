use super::{
    decoded_segments, error, join_remote, listing::Entry, StorageConnectionConfig,
    StorageConnectionCredentials, StorageEntry, StorageEntryKind, MAX_ENTRIES,
};
use crate::{
    service::id,
    storage_browser::{digest, failure, transfer::check_cancelled},
    AppError, Result,
};
use smb2::{ClientConfig, ErrorKind, ListOptions, SmbClient, Tree};
use std::{collections::HashSet, sync::atomic::AtomicBool, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use url::{Host, Url};

pub(super) struct Target {
    address: String,
    share: String,
}

pub(super) fn target(value: &str) -> Result<Target> {
    let invalid = || {
        error(
            "storage_connection_validation",
            "Enter an SMB share URL such as smb://nas/media.",
        )
    };
    let url = Url::parse(value).map_err(|_| invalid())?;
    if url.scheme() != "smb"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    let host = match url.host().ok_or_else(invalid)? {
        Host::Ipv6(address) => format!("[{address}]"),
        Host::Domain(name)
            if name.bytes().all(|value| {
                value.is_ascii_alphanumeric() || matches!(value, b'.' | b'-' | b'_')
            }) =>
        {
            name.to_owned()
        }
        Host::Ipv4(address) => address.to_string(),
        Host::Domain(_) => return Err(invalid()),
    };
    let segments = decoded_segments(&url)?;
    let [share] = segments.as_slice() else {
        return Err(invalid());
    };
    if url.port() == Some(0) || share.eq_ignore_ascii_case("IPC$") {
        return Err(invalid());
    }
    Ok(Target {
        address: format!("{host}:{}", url.port().unwrap_or(445)),
        share: share.clone(),
    })
}

fn service_error(cause: smb2::Error) -> AppError {
    match cause.kind() {
        ErrorKind::AlreadyExists => failure("storage_exists"),
        ErrorKind::AuthRequired => {
            error("authentication", "The SMB server requires a valid account.")
        }
        _ => error(
            "storage_remote",
            "The SMB request failed. Check the share and account permissions.",
        ),
    }
}

pub(super) struct Session<'a> {
    config: &'a StorageConnectionConfig,
    client: SmbClient,
    tree: Tree,
}

impl<'a> Session<'a> {
    pub(super) async fn open(
        config: &'a StorageConnectionConfig,
        credentials: Option<&StorageConnectionCredentials>,
    ) -> Result<Self> {
        let target = target(&config.url)?;
        let login = credentials.map_or("", |value| value.username.as_str());
        let (domain, username) = login.split_once('\\').unwrap_or(("", login));
        let mut client = SmbClient::connect(ClientConfig {
            addr: target.address,
            username: username.into(),
            domain: domain.into(),
            password: credentials.map_or(String::new(), |value| value.password.clone()),
            response_timeout: Some(Duration::from_secs(15)),
            dfs_enabled: false,
            ..ClientConfig::default()
        })
        .await
        .map_err(service_error)?;
        let tree = client
            .connect_share(&target.share)
            .await
            .map_err(service_error)?;
        Ok(Self {
            config,
            client,
            tree,
        })
    }

    fn path(&self, path: &str) -> String {
        if path.is_empty() {
            self.config.base_path.clone()
        } else {
            join_remote(&self.config.base_path, path)
        }
    }

    pub(super) async fn usage(&mut self) -> Result<(u64, u64)> {
        let info = self
            .client
            .fs_info(&mut self.tree)
            .await
            .map_err(service_error)?;
        Ok((info.total_bytes, info.free_bytes))
    }

    async fn raw_list(&mut self, path: &str) -> Result<Vec<smb2::DirectoryEntry>> {
        let mut reader = self
            .client
            .open_directory_reader_with(
                &mut self.tree,
                path,
                ListOptions::new().index_numbers(true),
            )
            .await
            .map_err(service_error)?;
        let mut entries = Vec::new();
        while let Some(batch) = reader.next_batch().await.map_err(service_error)? {
            if entries.len() + batch.len() > MAX_ENTRIES {
                return Err(failure("storage_limit"));
            }
            entries.extend(
                batch
                    .into_iter()
                    .filter(|entry| !matches!(entry.name.as_str(), "." | "..")),
            );
        }
        reader.close().await.map_err(service_error)?;
        Ok(entries)
    }

    async fn check_path(&mut self, path: &str, directory: bool) -> Result<()> {
        let mut parent = String::new();
        if path.is_empty() {
            return Ok(());
        }
        let mut segments = path.split('/').peekable();
        while let Some(part) = segments.next() {
            let found = self
                .raw_list(&parent)
                .await?
                .into_iter()
                .find(|entry| entry.name == part)
                .ok_or_else(|| {
                    error("storage_remote_missing", "The SMB entry no longer exists.")
                })?;
            if found.reparse_tag.is_some()
                || found.is_directory != (directory || segments.peek().is_some())
            {
                return Err(failure("storage_link"));
            }
            parent = join_remote(&parent, part);
        }
        Ok(())
    }

    pub(super) async fn list(&mut self, path: &str) -> Result<Vec<Entry>> {
        let full = self.path(path);
        self.check_path(&full, true).await?;
        let mut names = HashSet::new();
        let mut entries = Vec::new();
        for item in self.raw_list(&full).await? {
            super::validate_segment(&item.name)?;
            if !names.insert(item.name.clone()) {
                return Err(failure("storage_changed"));
            }
            let path = join_remote(path, &item.name);
            let kind = if item.reparse_tag.is_some() {
                StorageEntryKind::Symlink
            } else if item.is_directory {
                StorageEntryKind::Directory
            } else {
                StorageEntryKind::File
            };
            let length = matches!(kind, StorageEntryKind::File).then_some(item.size);
            let revision = digest(&(
                &self.config.revision,
                &path,
                kind,
                length,
                item.created.0,
                item.modified.0,
                item.changed.0,
                item.index_number,
            ))?;
            let modified_at = item
                .modified
                .to_system_time()
                .map(|value| chrono::DateTime::<chrono::Utc>::from(value).to_rfc3339());
            entries.push(Entry {
                public: StorageEntry {
                    path,
                    hidden: item.name.starts_with('.'),
                    name: item.name,
                    kind,
                    size: length.unwrap_or_default() as f64,
                    modified_at,
                    revision,
                },
                etag: None,
                length,
            });
        }
        entries.sort_by_key(|entry| {
            (
                !matches!(entry.public.kind, StorageEntryKind::Directory),
                entry.public.name.to_lowercase(),
                entry.public.name.clone(),
            )
        });
        Ok(entries)
    }

    pub(super) async fn download(
        &mut self,
        path: &str,
        limit: u64,
        limit_error: AppError,
        output: &mut (impl AsyncWrite + Unpin),
    ) -> Result<u64> {
        let path = self.path(path);
        self.check_path(&path, false).await?;
        let reader = self
            .client
            .open_file_reader(&self.tree, &path)
            .await
            .map_err(service_error)?;
        let size = reader.size();
        if size > limit {
            return Err(limit_error);
        }
        let mut offset = 0;
        while offset < size {
            let chunk = reader
                .read_at(offset, (size - offset).min(1024 * 1024))
                .await
                .map_err(service_error)?;
            if chunk.is_empty() || chunk.len() as u64 > size - offset {
                return Err(failure("storage_changed"));
            }
            output.write_all(&chunk).await?;
            offset += chunk.len() as u64;
        }
        reader.close().await.map_err(service_error)?;
        Ok(offset)
    }

    pub(super) async fn mkdir(&mut self, path: &str) -> Result<()> {
        let path = self.path(path);
        self.check_path(path.rsplit_once('/').map_or("", |(parent, _)| parent), true)
            .await?;
        self.client
            .create_directory(&self.tree, &path)
            .await
            .map_err(service_error)
    }

    pub(super) async fn upload(
        &mut self,
        destination: &str,
        mut source: impl AsyncRead + Unpin,
        size: u64,
        flag: &AtomicBool,
    ) -> Result<()> {
        let parent = destination
            .rsplit_once('/')
            .map_or("", |(parent, _)| parent);
        self.check_path(&self.path(parent), true).await?;
        let staging = join_remote(parent, &format!(".moviepilot-{}.part", id()));
        let full_staging = self.path(&staging);
        check_cancelled(flag)?;
        let mut writer = self
            .client
            .create_file_writer_exclusive(&self.tree, &full_staging)
            .await
            .map_err(service_error)?;
        let written = async {
            let mut buffer = vec![0; 1024 * 1024];
            let mut total = 0;
            loop {
                check_cancelled(flag)?;
                let count = source.read(&mut buffer).await?;
                if count == 0 {
                    break;
                }
                total += count as u64;
                if total > size {
                    return Err(failure("storage_changed"));
                }
                writer
                    .write_chunk(&buffer[..count])
                    .await
                    .map_err(service_error)?;
            }
            if total != size {
                return Err(failure("storage_changed"));
            }
            Ok(())
        }
        .await;
        let result = match written {
            Err(cause) => {
                let _ = writer.abort().await;
                Err(cause)
            }
            Ok(()) => {
                async {
                    if writer.finish().await.map_err(service_error)? != size {
                        return Err(failure("storage_changed"));
                    }
                    check_cancelled(flag)?;
                    self.rename(&staging, destination, false).await
                }
                .await
            }
        };
        if result.is_err() {
            let _ = self.remove(&staging, false).await;
        }
        result
    }

    pub(super) async fn copy_file(
        &mut self,
        source: &str,
        revision: &str,
        destination: &str,
        size: u64,
        flag: &AtomicBool,
    ) -> Result<bool> {
        let (source_parent, _) = source.rsplit_once('/').unwrap_or(("", source));
        let (destination_parent, _) = destination.rsplit_once('/').unwrap_or(("", destination));
        self.check_path(&self.path(source), false).await?;
        self.check_path(&self.path(destination_parent), true)
            .await?;
        check_cancelled(flag)?;
        let staging = join_remote(destination_parent, &format!(".moviepilot-{}.part", id()));
        let full_staging = self.path(&staging);
        let writer = self
            .client
            .create_file_writer_exclusive(&self.tree, &full_staging)
            .await
            .map_err(service_error)?;
        let result = async {
            writer.finish().await.map_err(service_error)?;
            match self
                .client
                .server_side_copy_file(&self.tree, &self.path(source), &full_staging)
                .await
            {
                Err(error) if error.kind() == ErrorKind::Unsupported => return Ok(false),
                Err(error) => return Err(service_error(error)),
                Ok(copied) if copied != size => return Err(failure("storage_changed")),
                Ok(_) => {}
            }
            let sources = self.list(source_parent).await?;
            if !sources
                .iter()
                .any(|entry| entry.public.path == source && entry.public.revision == revision)
            {
                return Err(failure("storage_changed"));
            }
            check_cancelled(flag)?;
            self.rename(&staging, destination, false).await?;
            Ok(true)
        }
        .await;
        if !matches!(result, Ok(true)) {
            let _ = self.remove(&staging, false).await;
        }
        result
    }

    pub(super) async fn rename(
        &mut self,
        path: &str,
        destination: &str,
        directory: bool,
    ) -> Result<()> {
        let path = self.path(path);
        let destination = self.path(destination);
        self.check_path(&path, directory).await?;
        self.check_path(
            destination
                .rsplit_once('/')
                .map_or("", |(parent, _)| parent),
            true,
        )
        .await?;
        self.client
            .rename(&self.tree, &path, &destination)
            .await
            .map_err(service_error)
    }

    pub(super) async fn remove(&mut self, path: &str, directory: bool) -> Result<()> {
        let path = self.path(path);
        self.check_path(&path, directory).await?;
        if directory {
            self.client
                .delete_directory(&self.tree, &path)
                .await
                .map_err(service_error)
        } else {
            self.client
                .delete_file(&self.tree, &path)
                .await
                .map_err(service_error)
        }
    }
}
