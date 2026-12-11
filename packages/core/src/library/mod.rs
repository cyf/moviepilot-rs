//! Non-destructive local library inventory and identification.
pub(crate) mod location;
pub mod matching;
pub mod nfo;
mod organization_history;
pub mod remote;
pub(crate) mod renames;
use crate::{
    models::*,
    service::{id, lock, now, source_signature},
    AppError, Engine, Result,
};
pub(crate) use location::{item_root, root_identity, trusted_root};
use notify::{RecursiveMode, Watcher};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio::sync::mpsc;

pub(crate) struct ScanProgress<'a> {
    pub(crate) library_path: &'a str,
    pub(crate) policy_revision: Option<&'a str>,
    pub(crate) import_nfo: bool,
    pub(crate) next_nfo_path: Option<&'a str>,
    pub(crate) imported: &'a [LibraryItem],
}

fn path_text(path: &Path) -> String {
    let value = path.to_string_lossy().replace('\\', "/");
    let value = if let Some(unc) = value.strip_prefix("//?/UNC/") {
        format!("//{unc}")
    } else {
        value.strip_prefix("//?/").unwrap_or(&value).to_owned()
    };
    value
}
pub(crate) fn path_key(path: &Path) -> String {
    let value = path_text(path);
    if cfg!(windows) {
        value.to_lowercase()
    } else {
        value
    }
}
fn absolute_key(path: &Path) -> String {
    path_key(&fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()))
}
fn inventory_key(path: &Path, root_key: &str) -> String {
    let key = path_key(path);
    if key.starts_with(&format!("{root_key}/")) {
        key
    } else {
        absolute_key(path)
    }
}
pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes junctions and other reparse points, which are not all reported as symlinks.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}
pub(crate) fn supported(path: &Path) -> bool {
    path.extension().and_then(|v| v.to_str()).is_some_and(|v| {
        [
            "mp4", "mkv", "ts", "iso", "rmvb", "avi", "mov", "mpeg", "mpg", "wmv", "3gp", "asf",
            "m4v", "flv", "m2ts", "strm", "tp", "f4v", "webm",
        ]
        .contains(&v.to_ascii_lowercase().as_str())
    })
}
fn check_cancel(cancelled: &AtomicBool) -> Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        Err(AppError::new(
            "cancelled",
            "Library scan cancelled; previous inventory preserved.",
        ))
    } else {
        Ok(())
    }
}
pub(crate) fn library_root(value: &str) -> Result<PathBuf> {
    if value.is_empty() || !Path::new(value).is_absolute() {
        return Err(AppError::new(
            "configuration",
            "Configure an absolute library directory in Settings.",
        ));
    }
    let root = fs::canonicalize(value)?;
    if !root.is_dir() {
        return Err(AppError::new(
            "configuration",
            "Library path must be a directory.",
        ));
    }
    Ok(root)
}
// Inspect each component as well as the final canonical path, so links inside the root are never traversed.
pub(crate) fn checked_file(root: &Path, path: &Path) -> Result<PathBuf> {
    checked_path(root, path, false)
}
pub(crate) fn checked_directory(root: &Path, path: &Path) -> Result<PathBuf> {
    checked_path(root, path, true)
}
fn checked_path(root: &Path, path: &Path, directory: bool) -> Result<PathBuf> {
    let key = path_key(path);
    let root_key = path_key(root);
    if directory && key == root_key && fs::canonicalize(path)? == root {
        return Ok(root.to_path_buf());
    }
    if !key.starts_with(&format!("{root_key}/")) {
        return Err(AppError::new(
            "unsafe_path",
            "File is outside the library directory.",
        ));
    }
    let text = path_text(path);
    let root_text = path_text(root);
    let suffix = text
        .get(root_text.len() + 1..)
        .ok_or_else(|| AppError::new("unsafe_path", "Invalid library path."))?;
    let mut current = root.to_path_buf();
    for part in suffix.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(AppError::new("unsafe_path", "Invalid library path."));
        }
        current.push(part);
        if is_link(&fs::symlink_metadata(&current)?) {
            return Err(AppError::new(
                "unsafe_path",
                "Library links cannot be used for identification.",
            ));
        }
    }
    let canonical = fs::canonicalize(path)?;
    let meta = fs::metadata(&canonical)?;
    if !canonical.starts_with(root)
        || if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        }
    {
        return Err(AppError::new(
            "unsafe_path",
            "File is not a regular file within the library.",
        ));
    }
    Ok(canonical)
}

struct Walker<'a> {
    words: &'a crate::recognize::words::Words,
    root: &'a Path,
    files: Vec<LibraryFile>,
    cancelled: &'a AtomicBool,
    checked_at: String,
    skipped_links: u32,
    visited: u32,
}
impl Walker<'_> {
    fn walk(&mut self, path: &Path, depth: u32) -> Result<()> {
        check_cancel(self.cancelled)?;
        self.visited += 1;
        if depth > 32 || self.visited > 100_000 {
            return Err(AppError::new(
                "library_limit",
                "Library exceeds 100,000 entries or 32 directory levels.",
            ));
        }
        let meta = fs::symlink_metadata(path)?;
        if is_link(&meta) {
            self.skipped_links += 1;
            return Ok(());
        }
        if meta.is_dir() {
            for entry in fs::read_dir(path)? {
                self.walk(&entry?.path(), depth + 1)?;
            }
        } else if meta.is_file() && supported(path) {
            checked_file(self.root, path)?;
            let path_text = path.to_str().ok_or_else(|| {
                AppError::new(
                    "filesystem",
                    "A library filename cannot be represented as Unicode.",
                )
            })?;
            let key = path_key(path);
            self.files.push(LibraryFile {
                id: hex::encode(Sha256::digest(key.as_bytes())),
                path: path_text.into(),
                size: meta.len() as f64,
                recognition: self
                    .words
                    .recognize(crate::organize::recognition_name(path))?,
                availability: LibraryAvailability::Present,
                library_item_id: None,
                checked_at: self.checked_at.clone(),
                signature: source_signature(path)?,
            });
        }
        Ok(())
    }
}

impl Engine {
    /// Keep the durable inventory synchronized with an opted-in library root.
    pub async fn run_library_watcher(self: Arc<Self>) {
        let (events, mut incoming) = mpsc::channel(256);
        let callback = move |event| {
            let _ = events.try_send(event);
        };
        let mut watcher = match notify::recommended_watcher(callback) {
            Ok(watcher) => watcher,
            Err(error) => {
                tracing::warn!(%error, "Library watcher could not start");
                return;
            }
        };
        let mut watched: Option<std::path::PathBuf> = None;
        let mut configuration_tick = tokio::time::interval(std::time::Duration::from_secs(2));
        let fallback_interval = std::time::Duration::from_secs(30);
        let mut reconcile_at = tokio::time::Instant::now() + fallback_interval;
        loop {
            configuration_tick.tick().await;
            let settings = match self.settings() {
                Ok(settings) => settings,
                Err(error) => {
                    tracing::warn!(code=%error.code, "Library watcher settings unavailable");
                    continue;
                }
            };
            let requested = if settings.library_watch_enabled && !settings.library_path.is_empty() {
                Some(std::path::PathBuf::from(settings.library_path))
            } else {
                None
            };
            if requested != watched {
                if let Some(previous) = watched.take() {
                    if let Err(error) = watcher.unwatch(&previous) {
                        tracing::debug!(%error, path=%previous.display(), "Library watcher unwatch deferred");
                    }
                }
                if let Some(path) = requested {
                    match watcher.watch(&path, RecursiveMode::Recursive) {
                        Ok(()) => {
                            tracing::info!(path=%path.display(), "Library watcher enabled");
                            watched = Some(path);
                            if let Err(error) = self.scan_library().await {
                                tracing::warn!(code=%error.code, "Initial automatic library reconciliation deferred");
                            }
                            reconcile_at = tokio::time::Instant::now() + fallback_interval;
                        }
                        Err(error) => {
                            tracing::warn!(%error, path=%path.display(), "Library watcher could not watch library path");
                        }
                    }
                }
            }
            if watched.is_none() {
                continue;
            }
            // Some network filesystems do not emit reliable recursive
            // notifications. Keep a bounded safety reconciliation without
            // turning every idle daemon into a full-library scanner.
            let event = tokio::select! {
                event = incoming.recv() => event,
                _ = configuration_tick.tick() => continue,
                _ = tokio::time::sleep_until(reconcile_at) => {
                    if let Err(error) = self.scan_library().await {
                        if error.code != "busy" {
                            tracing::warn!(code=%error.code, "Periodic library reconciliation deferred");
                        }
                    }
                    reconcile_at = tokio::time::Instant::now() + fallback_interval;
                    continue;
                }
            };
            let Some(event) = event else {
                return;
            };
            if let Err(error) = event {
                tracing::debug!(%error, "Library watcher reported a filesystem event error");
                continue;
            }
            // Coalesce bursts from editors, downloaders, and filesystem moves.
            tokio::time::sleep(std::time::Duration::from_millis(750)).await;
            while incoming.try_recv().is_ok() {}
            if let Err(error) = self.scan_library().await {
                if error.code != "busy" {
                    tracing::warn!(code=%error.code, "Automatic library reconciliation deferred");
                }
            }
            reconcile_at = tokio::time::Instant::now() + fallback_interval;
        }
    }

    pub fn library_inventory(&self) -> Result<LibraryInventory> {
        Ok(LibraryInventory {
            files: self.db.list("library_files")?,
            last_scan: self.db.get("library_scan", "latest")?,
        })
    }
    pub async fn scan_library(self: &Arc<Self>) -> Result<LibraryScanReport> {
        let permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        let settings = self.settings()?;
        let path = settings.library_path;
        let mut job = self.job("library_scan", &path)?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let cancelled = flag.clone();
        let engine = self.clone();
        let job_id = job.id.clone();
        let result = tokio::task::spawn_blocking(move || -> Result<_> {
            let _permit = permit;
            let root = library_root(&path)?;
            let policy = engine.classification_library()?.state.policy;
            if policy.enabled {
                crate::classification::validate(&policy)?;
            }
            let root_key = path_key(&root);
            let checked_at = now();
            let words = engine.recognition_words(&[])?;
            let mut walker = Walker {
                words: &words,
                root: &root,
                files: vec![],
                cancelled: &cancelled,
                checked_at: checked_at.clone(),
                skipped_links: 0,
                visited: 0,
            };
            walker.walk(&root, 0)?;
            let mut items = engine.db.list::<LibraryItem>("library")?;
            let registered = items
                .iter()
                .map(|item| inventory_key(Path::new(&item.path), &root_key))
                .collect::<HashSet<_>>();
            let mut discs = HashMap::<String, (bool, f64, String)>::new();
            for file in &walker.files {
                check_cancel(&cancelled)?;
                let path = Path::new(&file.path);
                if let Some(disc) = crate::organize::bluray_root(path) {
                    let key = path_key(path);
                    let candidate = (registered.contains(&key), file.size, key);
                    let selected = discs
                        .entry(path_key(disc))
                        .or_insert_with(|| candidate.clone());
                    if candidate > *selected {
                        *selected = candidate;
                    }
                }
            }
            let mut files = HashMap::new();
            let mut companion_streams = HashSet::new();
            for file in walker.files {
                check_cancel(&cancelled)?;
                let path = Path::new(&file.path);
                let key = path_key(path);
                let representative =
                    crate::organize::bluray_root(path).and_then(|disc| discs.get(&path_key(disc)));
                // Preserve explicitly identified streams from existing libraries.
                if representative.is_some_and(|(_, _, selected)| selected != &key)
                    && !registered.contains(&key)
                {
                    companion_streams.insert(key);
                } else {
                    files.insert(key, file);
                }
            }
            let revisions: renames::FileRevisions = engine
                .db
                .get("library_scan", "file_revisions")?
                .unwrap_or_default();
            let moved = renames::reconcile(&files, &mut items, &revisions, &root, &cancelled)?;
            // Include missing inventory entries and registered items, without removing history.
            let mut prior_links = HashSet::new();
            for file in engine.db.list::<LibraryFile>("library_files")? {
                let key = inventory_key(Path::new(&file.path), &root_key);
                if let Some(item_id) = &file.library_item_id {
                    prior_links.insert(item_id.clone());
                }
                if key.starts_with(&format!("{root_key}/"))
                    && !files.contains_key(&key)
                    && !companion_streams.contains(&key)
                    && !moved.contains(&key)
                {
                    files.insert(key, absent_file(file, &checked_at));
                }
            }
            items.sort_by_key(|item| {
                (
                    !prior_links.contains(&item.id),
                    !revisions.contains_key(&item.id),
                )
            });
            let mut seen = HashSet::new();
            for item in &mut items {
                check_cancel(&cancelled)?;
                let key = inventory_key(Path::new(&item.path), &root_key);
                if !key.starts_with(&format!("{root_key}/")) {
                    continue;
                }
                if item.location.is_some() && item_root(&engine.settings()?, item).is_err() {
                    item.availability = LibraryAvailability::Unavailable;
                    item.checked_at = Some(checked_at.clone());
                    continue;
                }
                let file = files.entry(key.clone()).or_insert_with(|| {
                    absent_file(
                        LibraryFile {
                            id: hex::encode(Sha256::digest(key.as_bytes())),
                            path: item.path.clone(),
                            size: 0.0,
                            recognition: item.recognition.clone().unwrap_or_default(),
                            availability: LibraryAvailability::Unchecked,
                            library_item_id: None,
                            checked_at: checked_at.clone(),
                            signature: String::new(),
                        },
                        &checked_at,
                    )
                });
                // Only one record can represent coverage for a path, including old duplicate history.
                item.availability = if seen.insert(key)
                    && (file.availability != LibraryAvailability::Present
                        || renames::matches_revision(&revisions, &item.id, Path::new(&file.path)))
                {
                    file.library_item_id = Some(item.id.clone());
                    file.availability
                } else {
                    LibraryAvailability::Unavailable
                };
                item.checked_at = Some(checked_at.clone());
                if policy.enabled && item.availability == LibraryAvailability::Present {
                    if let Err(error) =
                        crate::classification::refresh_library_classification(&policy, item)
                    {
                        tracing::debug!(code=%error.code, item_id=%item.id, "Library classification retained");
                    }
                }
            }
            let mut files: Vec<_> = files.into_values().collect();
            files.sort_by(|a, b| a.path.cmp(&b.path));
            let previous_count = items.len();
            let next_nfo_path = if settings.library_auto_import_nfo {
                let start = engine
                    .db
                    .get::<(PathBuf, String)>("library_scan", "nfo_cursor")?
                    .filter(|(previous_root, _)| *previous_root == root)
                    .map_or(0, |(_, next_path)| {
                        files.partition_point(|file| file.path < next_path)
                    });
                let (matched, next_path) = nfo::match_unidentified(
                    &root,
                    &mut files[start..],
                    &registered,
                    &words,
                    &policy,
                    &cancelled,
                )?;
                items.extend(matched);
                next_path
            } else {
                None
            };
            let report = LibraryScanReport {
                root: root.to_string_lossy().into_owned(),
                present: files
                    .iter()
                    .filter(|v| v.availability == LibraryAvailability::Present)
                    .count() as u32,
                missing: files
                    .iter()
                    .filter(|v| v.availability == LibraryAvailability::Missing)
                    .count() as u32,
                unavailable: files
                    .iter()
                    .filter(|v| v.availability == LibraryAvailability::Unavailable)
                    .count() as u32,
                unidentified: files
                    .iter()
                    .filter(|v| {
                        v.availability == LibraryAvailability::Present
                            && v.library_item_id.is_none()
                    })
                    .count() as u32,
                skipped_links: walker.skipped_links,
                scanned_at: checked_at,
            };
            let revisions = renames::capture(&files, &items, revisions, &root, &cancelled)?;
            let (items, imported) = items.split_at(previous_count);
            if imported
                .iter()
                .any(|item| !revisions.contains_key(&item.id))
            {
                return Err(AppError::new(
                    "source_changed",
                    "A video changed during scanning. Scan again.",
                ));
            }
            check_cancel(&cancelled)?;
            engine.check_recognition_words(&words.snapshot(), &[])?;
            if library_root(&engine.settings()?.library_path)? != root {
                return Err(AppError::new(
                    "source_changed",
                    "Library settings changed during scanning. Scan again.",
                ));
            }
            engine.db.commit_library_scan(
                &files,
                items,
                &report,
                &revisions,
                ScanProgress {
                    library_path: &path,
                    policy_revision: (policy.enabled || settings.library_auto_import_nfo)
                        .then_some(policy.revision.as_str()),
                    import_nfo: settings.library_auto_import_nfo,
                    next_nfo_path: next_nfo_path.as_deref(),
                    imported,
                },
            )?;
            engine.db.put("job_results", &job_id, &report)?;
            engine.emit("library", "Library scan completed");
            Ok((
                report,
                (settings.library_auto_match_movies || settings.library_auto_match_tv)
                    .then_some(files),
            ))
        })
        .await
        .map_err(|_| AppError::new("internal", "Library scan task failed."))
        .and_then(|v| v);
        let result = match result {
            Ok((mut report, Some(files))) => {
                match self
                    .match_scanned_media(&report, files, &mut job, &flag)
                    .await
                {
                    Ok(count) => {
                        report.unidentified -= count;
                        Ok(report)
                    }
                    Err(error) if error.code == "cancelled" => Err(error),
                    Err(error) => {
                        tracing::warn!(code=%error.code, "Automatic library identification deferred");
                        Ok(report)
                    }
                }
            }
            Ok((report, None)) => Ok(report),
            Err(error) => Err(error),
        };
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
    pub async fn identify_library_file(
        &self,
        file_id: &str,
        media_id: u32,
        kind: &str,
        season: Option<u32>,
        mut episodes: Vec<u32>,
    ) -> Result<LibraryItem> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        if (kind == "tv"
            && (season.is_none_or(|s| s > 99)
                || episodes.is_empty()
                || episodes.len() > 500
                || episodes.iter().any(|v| *v == 0 || *v > 999)))
            || (kind == "movie" && (season.is_some() || !episodes.is_empty()))
        {
            return Err(AppError::new(
                "library_episodes",
                "Specify the season and episode numbers present in this file.",
            ));
        }
        let mut file: LibraryFile = self.db.get("library_files", file_id)?.ok_or_else(|| {
            AppError::new("not_found", "Scan the library before identifying a file.")
        })?;
        let root = library_root(&self.settings()?.library_path)?;
        let original = checked_file(&root, Path::new(&file.path))?;
        if file.availability != LibraryAvailability::Present
            || source_signature(&original)? != file.signature
        {
            return Err(AppError::new(
                "source_changed",
                "File changed since scanning. Scan the library again.",
            ));
        }
        let (provider, language) =
            self.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
        let media = provider.details(media_id, kind, &language).await?;
        let policy = self.classification_library()?.state.policy;
        let (media, classification) = self.classify_media(&media, &policy, None).await?;
        self.check_classification_revision(&policy.revision)?;
        let path = checked_file(&root, &original)?;
        if source_signature(&path)? != file.signature {
            return Err(AppError::new(
                "source_changed",
                "File changed while fetching metadata. Scan again.",
            ));
        }
        // Confirm the configured root did not change during the metadata request.
        if library_root(&self.settings()?.library_path)? != root {
            return Err(AppError::new(
                "source_changed",
                "Library settings changed. Scan again.",
            ));
        }
        let mut recognition = file.recognition.clone();
        episodes.sort_unstable();
        episodes.dedup();
        recognition.season = season;
        recognition.episodes = episodes;
        let previous = file
            .library_item_id
            .as_ref()
            .map(|id| self.db.get::<LibraryItem>("library", id))
            .transpose()?
            .flatten();
        let item = LibraryItem {
            location: previous.as_ref().and_then(|v| v.location.clone()),
            classification,
            id: previous.as_ref().map(|v| v.id.clone()).unwrap_or_else(id),
            media,
            path: file.path.clone(),
            added_at: previous.map(|v| v.added_at).unwrap_or_else(now),
            recognition: Some(recognition),
            availability: LibraryAvailability::Present,
            checked_at: Some(now()),
        };
        file.library_item_id = Some(item.id.clone());
        self.db.identify_library_file(&file, &item)?;
        self.emit("library", "Library file identified");
        Ok(item)
    }
    pub(crate) async fn available_library_items(&self, media: &Media) -> Result<Vec<LibraryItem>> {
        let settings = self.settings()?;
        let items: Vec<LibraryItem> = self
            .db
            .list::<LibraryItem>("library")?
            .into_iter()
            .filter(|item| matches_library_identity(&item.media, media))
            .collect();
        if items.is_empty() {
            return Ok(items);
        }
        let revisions: renames::FileRevisions = self
            .db
            .get("library_scan", "file_revisions")?
            .unwrap_or_default();
        // A fresh stat matters even when the user has not run a reconciliation scan yet.
        tokio::task::spawn_blocking(move || {
            items
                .into_iter()
                .filter(|item| {
                    item.availability != LibraryAvailability::Unavailable
                        && item_root(&settings, item)
                            .and_then(|root| checked_file(&root, Path::new(&item.path)))
                            .is_ok_and(|path| {
                                renames::matches_revision(&revisions, &item.id, &path)
                            })
                })
                .collect()
        })
        .await
        .map_err(|_| AppError::new("internal", "Library availability check failed."))
    }
}

fn matches_library_identity(saved: &Media, media: &Media) -> bool {
    if saved.kind != media.kind || !saved.same_episode_order(media) {
        return false;
    }
    if saved.provider == media.provider {
        return saved.id == media.id;
    }
    if media.provider != MetadataProviderKind::Tmdb {
        return false;
    }
    match saved.provider {
        MetadataProviderKind::Imdb => saved.imdb_id.as_deref().is_some_and(|id| {
            media.imdb_id.as_deref() == Some(id)
                && crate::providers::imdb::imdb_number(id).is_ok_and(|number| number == saved.id)
        }),
        MetadataProviderKind::Tvdb => {
            media.kind == "tv" && saved.id > 0 && media.facts.tvdb_id == Some(saved.id)
        }
        _ => false,
    }
}

fn absent_file(mut file: LibraryFile, checked_at: &str) -> LibraryFile {
    file.availability = match fs::symlink_metadata(&file.path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => LibraryAvailability::Missing,
        _ => LibraryAvailability::Unavailable,
    };
    file.checked_at = checked_at.into();
    file
}
