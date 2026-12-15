use super::{
    error, join_remote, listing::Entry, validate_segment, StorageConnectionConfig, StorageEntry,
    StorageEntryKind, MAX_ENTRIES, MAX_RESPONSE_BYTES,
};
use crate::{
    storage_browser::{digest, failure},
    AppError, Result,
};
use serde::Deserialize;
use std::{
    collections::HashSet, ffi::OsStr, path::Path, process::Stdio, sync::atomic::AtomicBool,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWrite},
    process::Command,
    time::timeout,
};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Item {
    name: String,
    size: i64,
    mod_time: String,
    is_dir: bool,
    #[serde(rename = "ID")]
    id: Option<String>,
}

pub(super) fn valid_remote(name: &str) -> bool {
    name.len() >= 2
        && name.len() <= 100
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name.bytes().all(|value| {
            value.is_ascii_alphanumeric() || matches!(value, b'_' | b'-' | b'.' | b' ')
        })
        && !name.ends_with(' ')
}

pub(super) struct Remote<'a>(pub(super) &'a StorageConnectionConfig);

impl Remote<'_> {
    fn command(&self) -> Command {
        let mut command = Command::new("rclone");
        command
            .env_remove(crate::vault::VAULT_KEY_ENV)
            .env_remove("MOVIEPILOT_VAULT_KEY_FILE")
            .env_remove("CREDENTIALS_DIRECTORY")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        command
    }

    fn path(&self, path: &str) -> String {
        let base = &self.0.base_path;
        let relative = if path.is_empty() {
            base.clone()
        } else {
            join_remote(base, path)
        };
        format!("{}:{relative}", self.0.url)
    }

    async fn run(
        &self,
        operation: &str,
        flags: &[&str],
        paths: &[&str],
        limit: u64,
        limit_error: AppError,
    ) -> Result<Vec<u8>> {
        let mut command = self.command();
        command
            .arg(operation)
            .args(flags)
            .arg("--")
            .args(paths.iter().map(|path| self.path(path)))
            .stdout(Stdio::piped());
        let mut child = command.spawn().map_err(spawn_error)?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| error("storage_remote", "rclone output is unavailable."))?;
        timeout(Duration::from_secs(60), async {
            let mut bytes = Vec::new();
            stdout
                .take(limit + 1)
                .read_to_end(&mut bytes)
                .await
                .map_err(|_| error("storage_remote", "rclone output could not be read."))?;
            if bytes.len() as u64 > limit {
                return Err(limit_error);
            }
            let status = child
                .wait()
                .await
                .map_err(|_| error("storage_remote", "rclone did not finish."))?;
            if !status.success() {
                return Err(error(
                    "storage_remote",
                    "rclone rejected the request. Check the remote and its permissions.",
                ));
            }
            Ok(bytes)
        })
        .await
        .map_err(|_| error("storage_remote", "The rclone request timed out."))?
    }

    pub(super) async fn list(&self, path: &str) -> Result<Vec<Entry>> {
        let bytes = self
            .run(
                "lsjson",
                &[],
                &[path],
                MAX_RESPONSE_BYTES as u64,
                failure("storage_limit"),
            )
            .await?;
        let items: Vec<Item> = serde_json::from_slice(&bytes).map_err(|_| {
            error(
                "storage_remote",
                "rclone returned an invalid directory listing.",
            )
        })?;
        if items.len() > MAX_ENTRIES {
            return Err(failure("storage_limit"));
        }
        let mut names = HashSet::new();
        let mut entries = Vec::with_capacity(items.len());
        for item in items {
            validate_segment(&item.name)?;
            if !names.insert(item.name.clone()) {
                return Err(failure("storage_changed"));
            }
            let path = join_remote(path, &item.name);
            let length = (!item.is_dir)
                .then(|| u64::try_from(item.size).ok())
                .flatten();
            let revision = digest(&(
                &self.0.revision,
                &path,
                item.is_dir,
                length,
                &item.mod_time,
                &item.id,
            ))?;
            let modified_at = chrono::DateTime::parse_from_rfc3339(&item.mod_time)
                .ok()
                .map(|value| value.with_timezone(&chrono::Utc).to_rfc3339());
            entries.push(Entry {
                public: StorageEntry {
                    path,
                    hidden: item.name.starts_with('.'),
                    name: item.name,
                    kind: if item.is_dir {
                        StorageEntryKind::Directory
                    } else {
                        StorageEntryKind::File
                    },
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

    pub(super) async fn usage(&self) -> Result<(u64, u64)> {
        #[derive(Deserialize)]
        struct About {
            total: Option<u64>,
            free: Option<u64>,
        }
        let bytes = self
            .run(
                "about",
                &["--json"],
                &[""],
                16 * 1024,
                failure("storage_limit"),
            )
            .await?;
        let about: About = serde_json::from_slice(&bytes).map_err(|_| {
            error(
                "storage_remote",
                "rclone returned invalid capacity information.",
            )
        })?;
        Ok((
            about.total.unwrap_or_default(),
            about.free.unwrap_or_default(),
        ))
    }

    pub(super) async fn download(
        &self,
        path: &str,
        limit: u64,
        limit_error: AppError,
        output: &mut (impl AsyncWrite + Unpin),
    ) -> Result<u64> {
        let mut child = self
            .command()
            .args(["cat", "--"])
            .arg(self.path(path))
            .stdout(Stdio::piped())
            .spawn()
            .map_err(spawn_error)?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| error("storage_remote", "rclone output is unavailable."))?;
        timeout(Duration::from_secs(15 * 60), async {
            let written =
                tokio::io::copy(&mut stdout.take(limit.saturating_add(1)), output).await?;
            if written > limit {
                return Err(limit_error);
            }
            if !child.wait().await?.success() {
                return Err(error(
                    "storage_remote",
                    "rclone rejected the request. Check the remote and its permissions.",
                ));
            }
            Ok(written)
        })
        .await
        .map_err(|_| error("storage_remote", "The rclone request timed out."))?
    }

    pub(super) async fn mutate(
        &self,
        operation: &str,
        flags: &[&str],
        paths: &[&str],
    ) -> Result<()> {
        self.run(operation, flags, paths, 65536, failure("storage_limit"))
            .await?;
        Ok(())
    }

    pub(super) async fn upload(&self, source: &Path, path: &str, flag: &AtomicBool) -> Result<()> {
        self.copy_to(source.as_os_str(), path, flag).await
    }

    pub(super) async fn copy(&self, source: &str, path: &str, flag: &AtomicBool) -> Result<()> {
        let source = self.path(source);
        self.copy_to(OsStr::new(&source), path, flag).await
    }

    async fn copy_to(&self, source: &OsStr, path: &str, flag: &AtomicBool) -> Result<()> {
        use crate::storage_browser::transfer::check_cancelled;
        check_cancelled(flag)?;
        let mut child = self
            .command()
            .args(["copyto", "--immutable", "--retries", "1", "--"])
            .arg(source)
            .arg(self.path(path))
            .stdout(Stdio::null())
            .spawn()
            .map_err(spawn_error)?;
        let timer = tokio::time::sleep(Duration::from_secs(15 * 60));
        tokio::pin!(timer);
        loop {
            tokio::select! {
                status = child.wait() => {
                    if status.is_ok_and(|status| status.success()) {
                        return Ok(());
                    }
                    break;
                }
                () = &mut timer => break,
                () = tokio::time::sleep(Duration::from_millis(200)) => {
                    if check_cancelled(flag).is_err() {
                        let _ = child.kill().await;
                        return Err(error("cancelled", "Upload cancelled. Refresh the destination folder to check whether the file was saved."));
                    }
                }
            }
        }
        let _ = child.kill().await;
        Err(error(
            "storage_remote",
            "Refresh the destination folder to check whether the rclone upload completed.",
        ))
    }
}

fn spawn_error(cause: std::io::Error) -> AppError {
    if cause.kind() == std::io::ErrorKind::NotFound {
        error(
            "storage_rclone_missing",
            "Install rclone and make it available on the daemon's PATH.",
        )
    } else {
        error("storage_remote", "rclone could not start.")
    }
}
