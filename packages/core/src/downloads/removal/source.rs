use crate::{
    downloads::{connections::Connection, files::TorrentContentFile},
    models::{Download, PathMapping},
    providers::DownloadProvider,
    storage_browser::filesystem,
    Engine, Result,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct ReviewedSource {
    root: PathBuf,
    relative: PathBuf,
    revision: String,
}

fn unsafe_source() -> crate::AppError {
    super::failure("download_removal_source_changed")
}

impl ReviewedSource {
    pub(super) fn path(&self) -> String {
        self.root.join(&self.relative).display().to_string()
    }

    pub(super) fn exclusive(
        &self,
        connection: &Connection,
        snapshot: &[Download],
        hash: &str,
    ) -> bool {
        let target = self.root.join(&self.relative);
        !snapshot
            .iter()
            .filter(|other| !other.hash.eq_ignore_ascii_case(hash))
            .any(|other| {
                mapped(&other.content_path, &connection.settings.path_mappings).is_some_and(
                    |(root, relative)| {
                        let path = root.join(relative);
                        paths_overlap(&target, &path)
                            || path
                                .canonicalize()
                                .is_ok_and(|path| paths_overlap(&target, &path))
                    },
                )
            })
    }

    pub(super) fn remove(
        &self,
        engine: &Engine,
        connection: &Connection,
        download: &Download,
    ) -> Result<()> {
        if !mapped(&download.content_path, &connection.settings.path_mappings)
            .is_some_and(|(root, relative)| root == self.root && relative == self.relative)
        {
            return Err(unsafe_source());
        }
        let snapshot = self.snapshot(engine)?;
        if snapshot.revision != self.revision {
            return Err(unsafe_source());
        }
        filesystem::remove_reviewed(
            &self.root,
            &self.relative,
            &snapshot,
            &AtomicBool::new(false),
            |_| Ok(()),
        )
    }

    fn snapshot(&self, engine: &Engine) -> Result<filesystem::Snapshot> {
        let target = engine.storage_mutable(&self.root, &self.relative)?;
        if paths_overlap(&target, &engine.root.canonicalize()?) {
            return Err(unsafe_source());
        }
        let library = engine.settings()?.library_path;
        if !library.is_empty()
            && std::fs::canonicalize(library).is_ok_and(|path| paths_overlap(&target, &path))
        {
            return Err(unsafe_source());
        }
        filesystem::tree(&self.root, &self.relative, &AtomicBool::new(false))
    }
}

fn paths_overlap(first: &Path, second: &Path) -> bool {
    use crate::storage_browser::contains;
    contains(first, second) || contains(second, first)
}

fn relative(value: &str) -> Option<PathBuf> {
    if value.is_empty()
        || value.split('/').any(|part| {
            part.is_empty()
                || matches!(part, "." | "..")
                || part.ends_with([' ', '.'])
                || part.contains([':', '\\'])
                || part.chars().any(char::is_control)
        })
    {
        return None;
    }
    Some(value.split('/').collect())
}

fn mapped(path: &str, mappings: &[PathMapping]) -> Option<(PathBuf, PathBuf)> {
    let path = path.replace('\\', "/");
    let (mapping, suffix) = mappings
        .iter()
        .filter_map(|mapping| {
            let prefix = mapping.remote.replace('\\', "/");
            let prefix = prefix.trim_end_matches('/');
            let suffix = path.strip_prefix(prefix)?.strip_prefix('/')?;
            Some((mapping, suffix, prefix.len()))
        })
        .max_by_key(|(_, _, length)| *length)
        .map(|(mapping, suffix, _)| (mapping, suffix))?;
    Some((
        Path::new(&mapping.local).canonicalize().ok()?,
        relative(suffix)?,
    ))
}

pub(super) async fn review(
    engine: &Engine,
    connection: &Connection,
    provider: &dyn DownloadProvider,
    download: &Download,
    snapshot: &[Download],
) -> Result<ReviewedSource> {
    let mappings = &connection.settings.path_mappings;
    let (root, relative) = mapped(&download.content_path, mappings).ok_or_else(unsafe_source)?;
    let target = root.join(&relative);
    let mut source = ReviewedSource {
        root,
        relative,
        revision: String::new(),
    };
    if !source.exclusive(connection, snapshot, &download.hash) {
        return Err(unsafe_source());
    }
    let files = provider.content_files(&download.hash).await?;
    let disk = source.snapshot(engine)?;
    if !matches_manifest(&disk, &target, &files) {
        return Err(unsafe_source());
    }
    source.revision = disk.revision;
    Ok(source)
}

fn matches_manifest(
    disk: &filesystem::Snapshot,
    target: &Path,
    files: &[TorrentContentFile],
) -> bool {
    if files.is_empty() || files.len() > 10_000 || disk.files == 0 {
        return false;
    }
    if disk.directories == 0 {
        return files.len() == 1
            && relative(&files[0].name).is_some_and(|path| {
                path.as_os_str() == target.file_name().unwrap_or_default()
                    && disk.entries[0].size == files[0].size
            });
    }
    let mut manifest = HashMap::new();
    for file in files {
        let Some(path) = relative(&file.name) else {
            return false;
        };
        if manifest.insert(path, file.size).is_some() {
            return false;
        }
    }
    let mut directories = HashSet::new();
    for entry in &disk.entries {
        if !entry.directory {
            if manifest.get(&entry.relative) != Some(&entry.size) {
                return false;
            }
            directories.extend(entry.relative.ancestors().skip(1));
        }
    }
    disk.entries
        .iter()
        .filter(|entry| entry.directory)
        .all(|entry| directories.contains(entry.relative.as_path()))
}
