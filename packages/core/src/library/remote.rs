use crate::{
    db::VideoOrganizationRecord,
    models::{LibraryAvailability, Media, MetadataProviderKind, ReleaseRecognition},
    service::{lock, now},
    storage_browser::{
        is_remote_root, StorageEntry, StorageEntryKind, StorageFileDownloadRequest,
        StorageListRequest, StoragePage, StorageRemoteFileDownloadRequest,
        StorageRemoteListRequest,
    },
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use ts_rs::TS;

pub(crate) const INVENTORIES: &str = "remote_library_inventory";
pub(crate) const WATCHED: &str = "remote_library_watch";
const MAX_FILES: usize = 10_000;
const MATCHES_PER_SCAN: usize = 32;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum RemoteMatch {
    Tmdb(u32, &'static str),
    Imdb(String, Option<u32>, &'static str),
    Title(String, Option<u32>, Option<u32>, &'static str),
    Sidecar(String),
}

#[derive(Clone, Copy)]
enum SidecarUse {
    Inventory,
    Organization,
}

impl RemoteMatch {
    fn from_hints(hints: &super::matching::hints::Hints) -> Option<Self> {
        let recognition = &hints.recognition;
        if recognition.season_conflict == Some(true) {
            return None;
        }
        let kind = if recognition
            .tmdb_tv
            .unwrap_or_else(|| recognition.season.is_some() || !recognition.episodes.is_empty())
        {
            "tv"
        } else {
            "movie"
        };
        if let Some(id) = &hints.imdb {
            return Some(Self::Imdb(id.clone(), hints.tmdb, kind));
        }
        if let Some(id) = hints.tmdb {
            return Some(Self::Tmdb(id, kind));
        }
        let title = crate::recognize::normalized_title(&recognition.title);
        (!title.is_empty()).then_some(Self::Title(
            title,
            recognition.year,
            recognition.season,
            kind,
        ))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct RemoteLibraryFile {
    pub file: StorageFileDownloadRequest,
    pub recognition: ReleaseRecognition,
    pub availability: LibraryAvailability,
    #[serde(default)]
    pub media: Option<Media>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(skip)]
    nfo_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(skip)]
    nfo_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(skip)]
    show_nfo: Option<(String, String)>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(skip)]
    organized: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(skip)]
    manually_identified: bool,
}

impl RemoteLibraryFile {
    fn has_episode_coordinates(&self) -> bool {
        self.recognition.season_conflict != Some(true)
            && self.recognition.season.is_some()
            && !self.recognition.episodes.is_empty()
    }

    pub(crate) fn manual_match(&self) -> Option<&Media> {
        self.media.as_ref().filter(|media| {
            self.manually_identified
                && (media.kind == "movie" || (media.kind == "tv" && self.has_episode_coordinates()))
        })
    }

    pub(crate) fn scrape_media(&self) -> Option<&Media> {
        self.media.as_ref().filter(|media| {
            media.provider == MetadataProviderKind::Tmdb
                && match media.kind.as_str() {
                    "movie" => self.manually_identified || self.organized,
                    "tv" => self.has_episode_coordinates(),
                    _ => false,
                }
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct RemoteLibraryInventory {
    pub root_id: String,
    pub root_revision: String,
    pub scanned_at: String,
    pub files: Vec<RemoteLibraryFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(skip)]
    next_match: Option<String>,
}

impl Engine {
    pub(crate) fn record_organized_remote_video(
        &self,
        file: StorageFileDownloadRequest,
        record: &VideoOrganizationRecord,
    ) -> Result<()> {
        let root_id = file.root_id.clone();
        let root_revision = file.root_revision.clone();
        self.with_current_remote_root(&root_id, &root_revision, || {
            self.db.write(|tx| {
                let mut inventory = tx
                    .get::<RemoteLibraryInventory>(INVENTORIES, &root_id)?
                    .filter(|inventory| inventory.root_revision == root_revision)
                    .unwrap_or_else(|| RemoteLibraryInventory {
                        root_id: root_id.clone(),
                        root_revision: root_revision.clone(),
                        scanned_at: String::new(),
                        files: Vec::new(),
                        next_match: None,
                    });
                let entry = RemoteLibraryFile {
                    file: file.clone(),
                    recognition: record.item.recognition.clone().unwrap_or_default(),
                    availability: LibraryAvailability::Present,
                    media: Some(record.item.media.clone()),
                    nfo_revision: None,
                    nfo_path: None,
                    show_nfo: None,
                    organized: true,
                    manually_identified: false,
                };
                if let Some(previous) = inventory
                    .files
                    .iter_mut()
                    .find(|entry| entry.file.path == file.path)
                {
                    *previous = entry;
                } else {
                    if inventory.files.len() >= MAX_FILES {
                        inventory
                            .files
                            .retain(|entry| entry.availability != LibraryAvailability::Missing);
                    }
                    if inventory.files.len() >= MAX_FILES {
                        return Err(AppError::new(
                            "library_limit",
                            "The remote library exceeds the video inventory limit.",
                        ));
                    }
                    inventory.files.push(entry);
                    inventory
                        .files
                        .sort_by(|a, b| a.file.path.cmp(&b.file.path));
                }
                tx.put(INVENTORIES, &root_id, &inventory)?;
                tx.put("storage_transfer_destinations", &record.item.id, &file)?;
                tx.put("video_organization_history", &record.item.id, record)
            })
        })?;
        self.emit("library", "Video added to remote library");
        Ok(())
    }

    pub fn remote_library_watch_enabled(&self, root_id: &str) -> Result<bool> {
        Ok(self.db.get(WATCHED, root_id)?.unwrap_or(false))
    }

    pub fn set_remote_library_watch(&self, root_id: &str, enabled: bool) -> Result<()> {
        if !enabled {
            return self.db.delete(WATCHED, root_id);
        }
        let root = self
            .storage_remote_roots()?
            .into_iter()
            .find(|root| root.id == root_id)
            .ok_or_else(|| {
                AppError::new(
                    "storage_unavailable",
                    "Choose a configured remote storage root.",
                )
            })?;
        self.with_current_remote_root(root_id, &root.revision, || {
            self.db.put(WATCHED, root_id, &true)
        })
    }

    pub async fn run_remote_library_watcher(self: Arc<Self>) {
        use std::time::{Duration, Instant};

        let mut interval = tokio::time::interval(Duration::from_secs(60));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut attempted = HashMap::new();
        loop {
            interval.tick().await;
            let Ok(roots) = self.storage_remote_roots() else {
                continue;
            };
            attempted.retain(|id, _| roots.iter().any(|root| &root.id == id));
            let due = roots
                .iter()
                .filter(|root| {
                    self.remote_library_watch_enabled(&root.id)
                        .is_ok_and(|enabled| enabled)
                })
                .filter(|root| {
                    attempted
                        .get(&root.id)
                        .is_none_or(|last: &Instant| last.elapsed() >= Duration::from_secs(900))
                })
                .min_by_key(|root| attempted.get(&root.id));
            let Some(root) = due else {
                continue;
            };
            if let Err(error) = self.scan_remote_library(&root.id).await {
                if error.code == "busy" {
                    continue;
                }
                tracing::warn!(code = %error.code, "Remote library reconciliation deferred");
            }
            attempted.insert(root.id.clone(), Instant::now());
        }
    }

    pub(crate) async fn available_remote_library_files(
        &self,
        media: &Media,
    ) -> Result<Vec<RemoteLibraryFile>> {
        let roots = self.storage_remote_roots()?;
        let mut files = Vec::new();
        for inventory in self.db.list::<RemoteLibraryInventory>(INVENTORIES)? {
            if !roots.iter().any(|root| {
                root.id == inventory.root_id && root.revision == inventory.root_revision
            }) {
                continue;
            }
            files.extend(inventory.files.into_iter().filter(|entry| {
                entry.availability == LibraryAvailability::Present
                    && entry
                        .media
                        .as_ref()
                        .is_some_and(|item| super::matches_library_identity(item, media))
            }));
        }
        Ok(self.verify_remote_library_files(files).await)
    }

    pub(crate) fn has_remote_library_identity(
        &self,
        matches: impl Fn(&Media) -> bool,
    ) -> Result<bool> {
        let roots = self.storage_remote_roots()?;
        if roots.is_empty() {
            return Ok(false);
        }
        Ok(self
            .db
            .list::<RemoteLibraryInventory>(INVENTORIES)?
            .iter()
            .filter(|inventory| {
                roots.iter().any(|root| {
                    root.id == inventory.root_id && root.revision == inventory.root_revision
                })
            })
            .flat_map(|inventory| &inventory.files)
            .filter(|entry| entry.availability == LibraryAvailability::Present)
            .filter_map(|entry| entry.media.as_ref())
            .any(matches))
    }

    pub(crate) async fn verify_remote_library_files(
        &self,
        files: Vec<RemoteLibraryFile>,
    ) -> Vec<RemoteLibraryFile> {
        use futures_util::{stream, StreamExt};

        let mut folders = BTreeMap::<(String, String), Vec<RemoteLibraryFile>>::new();
        for entry in files {
            let parent = parent_path(&entry.file.path);
            folders
                .entry((entry.file.root_id.clone(), parent.into()))
                .or_default()
                .push(entry);
        }
        let checks = stream::iter(
            folders
                .into_iter()
                .map(|((root_id, path), files)| async move {
                    let Some((_, id)) = root_id.split_once(':') else {
                        return Vec::new();
                    };
                    let page = self
                        .storage_remote_list(StorageRemoteListRequest {
                            connection_id: id.into(),
                            path: path.clone(),
                        })
                        .await;
                    let Ok(page) = page else {
                        return Vec::new();
                    };
                    if page.root.id != root_id || page.truncated {
                        return Vec::new();
                    }
                    let page_video_count = page
                        .entries
                        .iter()
                        .filter(|entry| {
                            matches!(entry.kind, StorageEntryKind::File)
                                && super::supported(Path::new(&entry.name))
                        })
                        .count();
                    let mut current: BTreeMap<_, _> = page
                        .entries
                        .into_iter()
                        .filter(|entry| matches!(entry.kind, StorageEntryKind::File))
                        .map(|entry| (entry.path, entry.revision))
                        .collect();
                    let show_folders: std::collections::BTreeSet<_> = files
                        .iter()
                        .flat_map(|entry| {
                            entry
                                .show_nfo
                                .iter()
                                .map(|(path, _)| path.as_str())
                                .chain(entry.nfo_path.as_deref())
                        })
                        .map(parent_path)
                        .filter(|parent| *parent != path)
                        .collect();
                    for parent in show_folders {
                        if let Ok(found) = self
                            .storage_remote_list(StorageRemoteListRequest {
                                connection_id: id.into(),
                                path: parent.into(),
                            })
                            .await
                        {
                            if found.root.id == root_id
                                && found.root.revision == page.root.revision
                                && !found.truncated
                            {
                                current.extend(
                                    found
                                        .entries
                                        .into_iter()
                                        .filter(|entry| {
                                            matches!(entry.kind, StorageEntryKind::File)
                                                && is_nfo(Path::new(&entry.path))
                                        })
                                        .map(|entry| (entry.path, entry.revision)),
                                );
                            }
                        }
                    }
                    files
                        .into_iter()
                        .filter(|entry| {
                            entry.file.root_revision == page.root.revision
                                && current.get(&entry.file.path) == Some(&entry.file.revision)
                                && entry.show_nfo.as_ref().is_none_or(|(path, revision)| {
                                    current.get(path) == Some(revision)
                                })
                                && entry.nfo_revision.as_ref().is_none_or(|revision| {
                                    if let Some(path) = &entry.nfo_path {
                                        return current.get(path) == Some(revision)
                                            && (page_video_count == 1
                                                || crate::organize::bluray_root(Path::new(
                                                    &entry.file.path,
                                                )) == Some(Path::new(parent_path(path))));
                                    }
                                    let Some((stem, _)) = entry.file.path.rsplit_once('.') else {
                                        return false;
                                    };
                                    let mut sidecars = current.iter().filter(|(path, _)| {
                                        path.rsplit_once('.').is_some_and(|(base, extension)| {
                                            base == stem && extension.eq_ignore_ascii_case("nfo")
                                        })
                                    });
                                    sidecars
                                        .next()
                                        .is_some_and(|(_, current)| current == revision)
                                        && sidecars.next().is_none()
                                })
                        })
                        .collect()
                }),
        )
        .buffered(4);
        checks
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .flatten()
            .collect()
    }

    pub fn remote_library_inventory(
        &self,
        root_id: &str,
    ) -> Result<Option<RemoteLibraryInventory>> {
        let inventory: Option<RemoteLibraryInventory> = self.db.get(INVENTORIES, root_id)?;
        let roots = self.storage_remote_roots()?;
        Ok(inventory.filter(|inventory| {
            roots
                .iter()
                .any(|root| root.id == root_id && root.revision == inventory.root_revision)
        }))
    }

    pub(crate) fn saved_remote_library_media(
        &self,
        file: &StorageFileDownloadRequest,
    ) -> Result<Option<Media>> {
        Ok(self
            .saved_remote_library_file(file)?
            .and_then(|entry| entry.media))
    }

    pub(crate) fn saved_remote_library_file(
        &self,
        file: &StorageFileDownloadRequest,
    ) -> Result<Option<RemoteLibraryFile>> {
        Ok(self
            .remote_library_inventory(&file.root_id)?
            .filter(|inventory| inventory.root_revision == file.root_revision)
            .and_then(|inventory| {
                inventory.files.into_iter().find(|entry| {
                    entry.availability == LibraryAvailability::Present
                        && entry.file.path == file.path
                        && entry.file.revision == file.revision
                })
            }))
    }

    pub(crate) fn saved_remote_library_files(
        &self,
        files: &[StorageFileDownloadRequest],
    ) -> Result<Vec<RemoteLibraryFile>> {
        let mut selected = BTreeMap::<_, std::collections::HashSet<_>>::new();
        for file in files.iter().filter(|file| is_remote_root(&file.root_id)) {
            selected.entry(file.root_id.as_str()).or_default().insert((
                file.root_revision.as_str(),
                file.path.as_str(),
                file.revision.as_str(),
            ));
        }
        let mut saved = Vec::new();
        for (root, selected_files) in selected {
            if let Some(inventory) = self.remote_library_inventory(root)? {
                saved.extend(inventory.files.into_iter().filter(|entry| {
                    entry.availability == LibraryAvailability::Present
                        && selected_files.contains(&(
                            entry.file.root_revision.as_str(),
                            entry.file.path.as_str(),
                            entry.file.revision.as_str(),
                        ))
                }));
            }
        }
        Ok(saved)
    }

    pub async fn scan_remote_library(
        self: &Arc<Self>,
        root_id: &str,
    ) -> Result<RemoteLibraryInventory> {
        if !is_remote_root(root_id) {
            return Err(AppError::new(
                "storage_unavailable",
                "Choose a configured remote storage root.",
            ));
        }
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        let before = self.remote_library_inventory(root_id)?;
        let job = self.job("library_scan", root_id)?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let result = self.read_remote_library(root_id, before, &flag).await;
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        if result.is_ok() {
            self.emit("library", "Remote library scan completed");
        }
        result
    }

    async fn read_remote_library(
        self: &Arc<Self>,
        root_id: &str,
        previous: Option<RemoteLibraryInventory>,
        flag: &AtomicBool,
    ) -> Result<RemoteLibraryInventory> {
        let request = StorageListRequest {
            root_id: root_id.into(),
            path: String::new(),
            show_hidden: false,
        };
        let (revision, files) = self
            .scan_storage_files_with_sizes(
                &request,
                MAX_FILES * 2,
                |path| super::supported(path) || is_nfo(path),
                flag,
            )
            .await?;
        let (sidecars, videos): (Vec<_>, Vec<_>) = files
            .into_iter()
            .partition(|(file, _)| is_nfo(Path::new(&file.path)));
        if videos.len() > MAX_FILES {
            return Err(AppError::new(
                "storage_limit",
                "The remote library exceeds 10,000 videos.",
            ));
        }
        let mut sidecars_by_stem = HashMap::new();
        for (file, _) in sidecars {
            if let Some((stem, _)) = file.path.rsplit_once('.') {
                sidecars_by_stem
                    .entry(stem.to_owned())
                    .and_modify(|value| *value = None)
                    .or_insert_with(|| Some(file));
            }
        }
        let mut video_counts = HashMap::new();
        for (file, _) in &videos {
            *video_counts
                .entry(parent_path(&file.path).to_owned())
                .or_insert(0usize) += 1;
        }
        let sidecar_for = |path: &str| {
            let (stem, _) = path.rsplit_once('.')?;
            if let Some(sidecar) = sidecars_by_stem.get(stem) {
                return sidecar.as_ref();
            }
            if let Some(disc) = crate::organize::bluray_root(Path::new(path)) {
                let lookup = |name| {
                    let stem = disc.join(name).to_str()?.replace('\\', "/");
                    sidecars_by_stem.get(&stem)?.as_ref()
                };
                let movie = lookup("movie").or_else(|| {
                    let name = disc.file_name()?.to_str()?;
                    if name == "episode" {
                        return None;
                    }
                    lookup(name)
                });
                return match (movie, lookup("episode")) {
                    (Some(sidecar), None) | (None, Some(sidecar)) => Some(sidecar),
                    _ => None,
                };
            }
            let parent = parent_path(path);
            if video_counts.get(parent) == Some(&1) {
                let stem = if parent.is_empty() {
                    "movie".to_owned()
                } else {
                    format!("{parent}/movie")
                };
                return sidecars_by_stem.get(&stem)?.as_ref();
            }
            None
        };
        let show_sidecar_for = |path: &Path| {
            path.parent()
                .into_iter()
                .flat_map(Path::ancestors)
                .find_map(|directory| {
                    let stem = directory.join("tvshow").to_str()?.replace('\\', "/");
                    sidecars_by_stem.get(&stem)?.as_ref()
                })
        };
        let show_sidecar_for_episode = |path: &Path, recognition: &ReleaseRecognition| {
            let season = recognition.season?;
            if recognition.episodes.is_empty() {
                return None;
            }
            let directory = crate::organize::bluray_root(path)
                .unwrap_or(path)
                .parent()?;
            let series = directory
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| crate::recognize::season_folder_number(name) == Some(season))
                .and_then(|_| directory.parent());
            show_sidecar_for(path).filter(|show| {
                let parent = Path::new(&show.path).parent();
                parent == Some(directory) || (series.is_some() && parent == series)
            })
        };
        let words = self.recognition_words(&[])?;
        let mut inventory = BTreeMap::new();
        let previous = previous.filter(|previous| previous.root_revision == revision);
        let cursor = previous
            .as_ref()
            .and_then(|previous| previous.next_match.clone());
        let mut previous: BTreeMap<_, _> = previous
            .into_iter()
            .flat_map(|previous| previous.files)
            .map(|entry| (entry.file.path.clone(), entry))
            .collect();
        let mut discs = HashMap::new();
        for (index, (file, size)) in videos.iter().enumerate() {
            let Some(disc) = crate::organize::bluray_root(Path::new(&file.path)) else {
                continue;
            };
            let identified = previous
                .get(&file.path)
                .is_some_and(|entry| entry.media.is_some() && entry.file.revision == file.revision);
            let candidate = (identified, *size, index);
            let selected = discs.entry(disc).or_insert(candidate);
            if candidate > *selected {
                *selected = candidate;
            }
        }
        let mut candidates = BTreeMap::new();
        for (index, (file, _)) in videos.iter().enumerate() {
            let path = Path::new(&file.path);
            if crate::organize::bluray_root(path)
                .and_then(|disc| discs.get(disc))
                .is_some_and(|(_, _, selected)| *selected != index)
                && !previous.get(&file.path).is_some_and(|entry| {
                    entry.media.is_some() && entry.file.revision == file.revision
                })
            {
                previous.remove(&file.path);
                continue;
            }
            let hints = match super::matching::hints::infer(Path::new(""), path, &words) {
                Ok(hints) => Some(hints),
                Err(error) if error.code == "library_match_identity" => None,
                Err(error) => return Err(error),
            };
            let sidecar = sidecar_for(&file.path);
            let show_sidecar = show_sidecar_for(path);
            let saved = previous
                .remove(&file.path)
                .filter(|entry| entry.file.revision == file.revision)
                .filter(|entry| {
                    entry.nfo_revision.as_ref().is_none_or(|revision| {
                        sidecar.is_some_and(|sidecar| {
                            &sidecar.revision == revision
                                && entry
                                    .nfo_path
                                    .as_ref()
                                    .is_none_or(|path| &sidecar.path == path)
                        })
                    })
                });
            let saved = saved.filter(|entry| {
                entry.show_nfo.as_ref().is_none_or(|(path, revision)| {
                    show_sidecar.is_some_and(|sidecar| {
                        &sidecar.path == path && &sidecar.revision == revision
                    })
                })
            });
            let saved = saved.filter(|entry| {
                entry.show_nfo.is_none() || entry.nfo_revision.is_some() || sidecar.is_none()
            });
            let media = saved.as_ref().and_then(|entry| entry.media.clone());
            if let Some(identity) = hints
                .as_ref()
                .filter(|_| media.is_none())
                .filter(|hints| hints.recognition.season_conflict != Some(true))
                .and_then(|hints| {
                    if sidecar.is_some()
                        || show_sidecar_for_episode(path, &hints.recognition).is_some()
                    {
                        Some(RemoteMatch::Sidecar(file.path.clone()))
                    } else {
                        RemoteMatch::from_hints(hints)
                    }
                })
            {
                candidates.insert(file.path.clone(), identity);
            }
            let nfo_revision = saved.as_ref().and_then(|entry| entry.nfo_revision.clone());
            let nfo_path = saved.as_ref().and_then(|entry| entry.nfo_path.clone());
            let show_nfo = saved.as_ref().and_then(|entry| entry.show_nfo.clone());
            let organized = saved.as_ref().is_some_and(|saved| saved.organized);
            let manually_identified = saved
                .as_ref()
                .is_some_and(|saved| saved.manually_identified);
            let recognition = if let Some(saved) = saved.filter(|_| {
                organized || manually_identified || nfo_revision.is_some() || show_nfo.is_some()
            }) {
                saved.recognition
            } else if let Some(hints) = hints {
                hints.recognition
            } else {
                let mut recognition = words.recognize(
                    path.file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or_default(),
                )?;
                recognition.season_conflict = Some(true);
                recognition
            };
            inventory.insert(
                file.path.clone(),
                RemoteLibraryFile {
                    file: file.clone(),
                    recognition,
                    availability: LibraryAvailability::Present,
                    media,
                    nfo_revision,
                    nfo_path,
                    show_nfo,
                    organized,
                    manually_identified,
                },
            );
        }
        let mut next_match = cursor;
        if !candidates.is_empty() {
            let start = next_match.as_deref().unwrap_or_default();
            let selected = candidates
                .iter()
                .filter(|(path, _)| path.as_str() > start)
                .chain(candidates.iter().filter(|(path, _)| path.as_str() <= start))
                .take(MATCHES_PER_SCAN)
                .collect::<Vec<_>>();
            if let Some((path, _)) = selected.last() {
                next_match = Some((*path).clone());
            }
            let mut details = BTreeMap::<_, Vec<_>>::new();
            for (path, identity) in selected {
                details.entry(identity).or_default().push(path);
            }
            for (identity, paths) in details {
                if let RemoteMatch::Sidecar(path) = identity {
                    if let Some(entry) = inventory.get_mut(path) {
                        let path = Path::new(&entry.file.path);
                        let Ok(hints) = super::matching::hints::infer(Path::new(""), path, &words)
                        else {
                            continue;
                        };
                        let sidecar = sidecar_for(&entry.file.path);
                        let (video_stem, _) = entry.file.path.rsplit_once('.').unwrap_or_default();
                        let generic_stem = sidecar
                            .and_then(|file| file.path.rsplit_once('.'))
                            .map(|(stem, _)| stem)
                            .filter(|stem| *stem != video_stem);
                        let needs_movie =
                            generic_stem.is_some_and(|stem| match stem.rsplit('/').next() {
                                Some("movie") => true,
                                Some("episode") => false,
                                _ => crate::organize::bluray_root(path).is_some(),
                            });
                        let show_sidecar = match sidecar {
                            Some(sidecar) => show_sidecar_for(path)
                                .filter(|file| !needs_movie && file.path != sidecar.path),
                            None => show_sidecar_for_episode(path, &entry.recognition),
                        };
                        let mut recognition = entry.recognition.clone();
                        let matched = crate::postprocess::preview_cancellable(
                            flag,
                            self.match_storage_sidecar(
                                sidecar,
                                show_sidecar,
                                &mut recognition,
                                flag,
                                SidecarUse::Inventory,
                            ),
                        )
                        .await;
                        let allow_title_match = hints.tmdb.is_none()
                            && hints.imdb.is_none()
                            && !matches!(&matched, Ok(None));
                        let matched = matched.ok().flatten().filter(|(media, _)| {
                            generic_stem.is_none() || (media.kind == "movie") == needs_movie
                        });
                        if let Some((media, show_nfo)) = matched {
                            if self
                                .check_remote_sidecar_identity(
                                    &media,
                                    (hints.tmdb, hints.imdb.as_deref()),
                                    &recognition,
                                    flag,
                                )
                                .await
                                .is_err()
                            {
                                continue;
                            }
                            entry.recognition = recognition;
                            entry.media = Some(media);
                            entry.nfo_revision = sidecar.map(|file| file.revision.clone());
                            entry.nfo_path = sidecar
                                .filter(|_| generic_stem.is_some())
                                .map(|file| file.path.clone());
                            entry.show_nfo = show_nfo;
                        } else if allow_title_match {
                            if let Some(identity) = RemoteMatch::from_hints(&hints) {
                                if let Ok(Some(media)) = self
                                    .match_remote_media(&identity, &hints.recognition, flag)
                                    .await
                                {
                                    entry.media = Some(media);
                                }
                            }
                        }
                    }
                    continue;
                }
                let recognition = &inventory[paths[0]].recognition;
                let matched = crate::postprocess::preview_cancellable(
                    flag,
                    self.match_remote_media(identity, recognition, flag),
                )
                .await;
                if let Ok(Some(media)) = matched {
                    for path in paths {
                        if let Some(entry) = inventory.get_mut(path) {
                            entry.media = Some(media.clone());
                        }
                    }
                }
            }
        }
        for (path, mut entry) in previous
            .into_iter()
            .take(MAX_FILES.saturating_sub(inventory.len()))
        {
            entry.availability = LibraryAvailability::Missing;
            inventory.insert(path, entry);
        }
        if flag.load(Ordering::Relaxed) {
            return Err(AppError::new("cancelled", "Library scan cancelled."));
        }
        let inventory = RemoteLibraryInventory {
            root_id: root_id.into(),
            root_revision: revision,
            scanned_at: now(),
            files: inventory.into_values().collect(),
            next_match,
        };
        self.with_current_remote_root(root_id, &inventory.root_revision, || {
            self.db.put(INVENTORIES, root_id, &inventory)
        })?;
        Ok(inventory)
    }

    async fn match_storage_sidecar(
        self: &Arc<Self>,
        sidecar: Option<&StorageFileDownloadRequest>,
        show: Option<&StorageFileDownloadRequest>,
        recognition: &mut ReleaseRecognition,
        flag: &AtomicBool,
        purpose: SidecarUse,
    ) -> Result<Option<(Media, Option<(String, String)>)>> {
        use super::nfo::SidecarIdentity;

        let bytes = match sidecar {
            Some(sidecar) => Some(self.read_storage_nfo(sidecar).await?),
            None => None,
        };
        let direct = bytes
            .as_deref()
            .map(|bytes| super::nfo::direct_identity(Some(bytes), None, recognition));
        let movie = direct.as_ref().is_some_and(|identity| match identity {
            Ok(SidecarIdentity::Tmdb(media)) => media.kind == "movie",
            Ok(SidecarIdentity::Imdb { kind, .. }) => *kind == "movie",
            Ok(SidecarIdentity::Tvdb { .. }) | Err(_) => false,
        });
        let (identity, show_nfo) = if let Some(show) = show.filter(|_| !movie) {
            let show_bytes = self.read_storage_nfo(show).await?;
            let identity =
                super::nfo::direct_identity(bytes.as_deref(), Some(&show_bytes), recognition)?;
            (identity, Some((show.path.clone(), show.revision.clone())))
        } else if let Some(direct) = direct {
            (direct?, None)
        } else {
            return Ok(None);
        };
        match identity {
            SidecarIdentity::Tmdb(media) => Ok(Some((*media, show_nfo))),
            SidecarIdentity::Imdb {
                id,
                kind,
                tmdb,
                episode_group,
                offline,
            } => {
                let remote = self
                    .match_remote_media(&RemoteMatch::Imdb(id, tmdb, kind), recognition, flag)
                    .await;
                let matched = remote.ok().flatten().or_else(|| {
                    offline
                        .filter(|_| matches!(purpose, SidecarUse::Inventory))
                        .map(|media| *media)
                });
                Ok(matched.map(|mut media| {
                    media.episode_group = episode_group;
                    (media, show_nfo)
                }))
            }
            SidecarIdentity::Tvdb {
                id,
                tmdb,
                episode_group,
                offline,
            } => {
                let remote: Result<Option<Media>> = async {
                    let language = self.settings()?.language;
                    let matches = self.tmdb()?.find_show_by_tvdb(id, &language).await?;
                    let mut matches = matches.into_iter();
                    Ok(matches.next().filter(|media| {
                        matches.next().is_none() && tmdb.is_none_or(|id| media.id == id)
                    }))
                }
                .await;
                let matched = match (remote, offline, purpose) {
                    (Ok(Some(media)), _, _) => Some(media),
                    (_, Some(media), SidecarUse::Inventory) => Some(*media),
                    (result, _, _) => result?,
                };
                Ok(matched.map(|mut media| {
                    media.episode_group = episode_group;
                    (media, show_nfo)
                }))
            }
        }
    }

    pub(crate) async fn match_storage_video_sidecars(
        self: &Arc<Self>,
        file: &StorageFileDownloadRequest,
        folder: &StoragePage,
        recognition: &mut ReleaseRecognition,
        path_ids: (Option<u32>, Option<&str>),
        flag: &AtomicBool,
    ) -> Result<Option<Media>> {
        let disc = folder.path == file.path;
        let path = Path::new(&file.path);
        let stem = if disc {
            Some("episode")
        } else {
            path.file_stem().and_then(|stem| stem.to_str())
        };
        let exact = folder_sidecar(folder, stem)?;
        let tv = recognition.season.is_some() || !recognition.episodes.is_empty();
        let videos = folder.entries.iter().filter(|entry| {
            matches!(entry.kind, StorageEntryKind::File) && super::supported(Path::new(&entry.name))
        });
        let generic = if disc {
            match folder_sidecar(folder, Some("movie"))? {
                Some(movie) => Some(movie),
                None => folder_sidecar(
                    folder,
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .filter(|name| *name != "episode"),
                )?,
            }
        } else if exact.is_none() && !tv && videos.count() == 1 {
            folder_sidecar(folder, Some("movie"))?
        } else {
            None
        };
        if disc && exact.is_some() && generic.is_some() {
            return Err(remote_sidecar_identity_error());
        }
        let request = |sidecar: &StorageEntry| StorageFileDownloadRequest {
            path: sidecar.path.clone(),
            revision: sidecar.revision.clone(),
            ..file.clone()
        };

        let mut show = None;
        if exact.is_some() || (tv && !recognition.episodes.is_empty()) {
            let directory = parent_path(&file.path);
            let series = directory.rsplit_once('/').filter(|(_, season)| {
                crate::recognize::season_folder_number(season)
                    .is_some_and(|number| recognition.season.is_none_or(|season| season == number))
            });
            if let Some((series, _)) = series {
                let page = self
                    .list_workflow_storage(
                        StorageListRequest {
                            root_id: file.root_id.clone(),
                            path: series.into(),
                            show_hidden: true,
                        },
                        flag,
                    )
                    .await?;
                if page.truncated
                    || page.root.id != file.root_id
                    || page.root.revision != file.root_revision
                {
                    return Err(AppError::new(
                        "storage_changed",
                        "The series folder changed. Scan again.",
                    ));
                }
                show = folder_sidecar(&page, Some("tvshow"))?.map(request);
            }
            if show.is_none() {
                show = folder_sidecar(folder, Some("tvshow"))?
                    .filter(|entry| exact.is_none_or(|exact| exact.path != entry.path))
                    .map(request);
            }
        }
        let sidecar = exact.or(generic).map(request);
        let mut identified = recognition.clone();
        let matched = crate::postprocess::preview_cancellable(
            flag,
            self.match_storage_sidecar(
                sidecar.as_ref(),
                show.as_ref(),
                &mut identified,
                flag,
                SidecarUse::Organization,
            ),
        )
        .await?;
        let media = matched.map(|(media, _)| media).filter(|media| {
            if generic.is_some() {
                media.kind == "movie"
            } else {
                !disc || media.kind == "tv"
            }
        });
        if let Some(media) = &media {
            self.check_remote_sidecar_identity(media, path_ids, &identified, flag)
                .await?;
            *recognition = identified;
        } else if (disc || path_ids.0.is_some() || path_ids.1.is_some())
            && (sidecar.is_some() || show.is_some())
        {
            return Err(remote_sidecar_identity_error());
        }
        Ok(media)
    }

    async fn check_remote_sidecar_identity(
        &self,
        media: &Media,
        (tmdb, imdb): (Option<u32>, Option<&str>),
        recognition: &ReleaseRecognition,
        flag: &AtomicBool,
    ) -> Result<()> {
        if tmdb.is_some_and(|id| media.provider != MetadataProviderKind::Tmdb || id != media.id)
            || recognition
                .tmdb_tv
                .is_some_and(|tv| tv != (media.kind == "tv"))
        {
            return Err(remote_sidecar_identity_error());
        }
        if let Some(imdb) = imdb {
            let matches = if let Some(id) = &media.imdb_id {
                id == imdb
            } else {
                let kind = if media.kind == "tv" { "tv" } else { "movie" };
                let lookup = RemoteMatch::Imdb(imdb.into(), Some(media.id), kind);
                crate::postprocess::preview_cancellable(
                    flag,
                    self.match_remote_media(&lookup, recognition, flag),
                )
                .await?
                .is_some_and(|found| found.id == media.id)
            };
            if !matches {
                return Err(remote_sidecar_identity_error());
            }
        }
        Ok(())
    }

    async fn read_storage_nfo(
        self: &Arc<Self>,
        sidecar: &StorageFileDownloadRequest,
    ) -> Result<Vec<u8>> {
        const MAX_NFO_BYTES: u64 = 1024 * 1024;
        if !is_remote_root(&sidecar.root_id) {
            let engine = self.clone();
            let source = sidecar.clone();
            return tokio::task::spawn_blocking(move || {
                engine
                    .read_storage_file(&source, MAX_NFO_BYTES)
                    .map(|(_, bytes, _)| bytes)
            })
            .await
            .map_err(|_| AppError::new("internal", "The NFO read stopped."))?;
        }
        let (_, connection_id) = sidecar.root_id.split_once(':').ok_or_else(|| {
            AppError::new(
                "storage_unavailable",
                "Choose a configured remote storage root.",
            )
        })?;
        let (_, bytes, _) = self
            .read_storage_remote_file(
                StorageRemoteFileDownloadRequest {
                    connection_id: connection_id.to_owned(),
                    path: sidecar.path.clone(),
                    revision: sidecar.revision.clone(),
                },
                Some(&sidecar.root_revision),
                MAX_NFO_BYTES,
            )
            .await?;
        Ok(bytes)
    }

    async fn match_remote_media(
        &self,
        identity: &RemoteMatch,
        recognition: &ReleaseRecognition,
        flag: &AtomicBool,
    ) -> Result<Option<Media>> {
        match identity {
            RemoteMatch::Tmdb(id, kind) => {
                let (provider, language) =
                    self.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
                let media = provider.details(*id, kind, &language).await?;
                Ok((media.id == *id
                    && media.kind == *kind
                    && media.provider == MetadataProviderKind::Tmdb)
                    .then_some(media))
            }
            RemoteMatch::Imdb(id, tmdb, kind) => {
                let (provider, language) =
                    self.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
                let mut matches = provider.find_by_imdb(id, kind, &language).await?;
                matches.retain(|media| {
                    media.id > 0
                        && media.kind == *kind
                        && media.provider == MetadataProviderKind::Tmdb
                });
                Ok(
                    (matches.len() == 1 && tmdb.is_none_or(|id| matches[0].id == id))
                        .then(|| matches.remove(0)),
                )
            }
            RemoteMatch::Title(..) => self.match_release_media_on(recognition, None, flag).await,
            RemoteMatch::Sidecar(_) => Ok(None),
        }
    }

    pub async fn identify_remote_library_file(
        self: &Arc<Self>,
        file: &StorageFileDownloadRequest,
        media: Option<Media>,
    ) -> Result<RemoteLibraryFile> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        let changed = || {
            AppError::new(
                "storage_changed",
                "Scan the library again before identifying this file.",
            )
        };
        let mut inventory = self
            .remote_library_inventory(&file.root_id)?
            .filter(|inventory| inventory.root_revision == file.root_revision)
            .ok_or_else(changed)?;
        let entry = inventory
            .files
            .iter_mut()
            .find(|entry| {
                entry.file.path == file.path
                    && entry.file.revision == file.revision
                    && entry.availability == LibraryAvailability::Present
            })
            .ok_or_else(changed)?;
        let existing_match = match (entry.media.as_ref(), media.as_ref()) {
            (Some(saved), Some(selected))
                if saved.id == selected.id
                    && saved.kind == selected.kind
                    && saved.provider == selected.provider
                    && (selected.episode_group.is_none() || saved.same_episode_order(selected)) =>
            {
                let mut selected = selected.clone();
                selected.episode_group.clone_from(&saved.episode_group);
                selected
                    .episode_order_revision
                    .clone_from(&saved.episode_order_revision);
                Some(selected)
            }
            (Some(saved), Some(selected))
                if selected.provider == MetadataProviderKind::Tmdb
                    && selected.id > 0
                    && saved.kind == selected.kind
                    && saved.same_episode_order(selected)
                    && matches!(
                        saved.provider,
                        MetadataProviderKind::Imdb | MetadataProviderKind::Tvdb
                    )
                    && (entry.nfo_revision.is_some() || entry.show_nfo.is_some()) =>
            {
                let (provider, language) =
                    self.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
                let current = provider
                    .details(selected.id, &selected.kind, &language)
                    .await?;
                if current.id != selected.id
                    || current.kind != selected.kind
                    || current.provider != MetadataProviderKind::Tmdb
                {
                    return Err(AppError::new(
                        "metadata_identity",
                        "The metadata does not match the selected title.",
                    ));
                }
                super::matches_library_identity(saved, &current).then_some(current)
            }
            _ => None,
        };
        if let Some(media) = existing_match {
            if self
                .verify_remote_library_files(vec![entry.clone()])
                .await
                .is_empty()
            {
                return Err(changed());
            }
            entry.media = Some(media);
            entry.manually_identified = true;
        } else {
            let words = self.recognition_words(&[])?;
            let path = Path::new(&file.path);
            let hints = if media.as_ref().is_some_and(|media| media.kind == "tv") {
                super::matching::hints::infer_selected_tv(Path::new(""), path, &words)
            } else {
                super::matching::hints::infer(Path::new(""), path, &words)
            };
            let manually_identified = media.is_some();
            let (media, mut recognition) = match media {
                Some(media) => {
                    let recognition = match hints {
                        Ok(hints) => hints.recognition,
                        Err(error) if error.code == "library_match_identity" => {
                            let mut recognition =
                                words.recognize(crate::organize::recognition_name(path))?;
                            recognition.season_conflict = Some(true);
                            recognition.season = None;
                            recognition.episodes.clear();
                            recognition
                        }
                        Err(error) => return Err(error),
                    };
                    (media, recognition)
                }
                None => {
                    let hints = hints?;
                    let missing = || {
                        AppError::new(
                            "media_not_found",
                            "Choose a movie or TV identity for this file.",
                        )
                    };
                    let identity = RemoteMatch::from_hints(&hints).ok_or_else(missing)?;
                    let media = self
                        .match_remote_media(&identity, &hints.recognition, &AtomicBool::new(false))
                        .await?
                        .ok_or_else(missing)?;
                    (media, hints.recognition)
                }
            };
            if media.id == 0 || !matches!(media.kind.as_str(), "movie" | "tv") {
                return Err(AppError::new(
                    "metadata_identity",
                    "Choose a valid movie or TV identity.",
                ));
            }
            crate::episode_groups::validate_selection(media.episode_group.as_deref())?;
            let page = self
                .list_workflow_storage(
                    StorageListRequest {
                        root_id: file.root_id.clone(),
                        path: parent_path(&file.path).into(),
                        show_hidden: true,
                    },
                    &AtomicBool::new(false),
                )
                .await?;
            if page.truncated
                || page.root.id != file.root_id
                || page.root.revision != file.root_revision
                || !page.entries.iter().any(|entry| {
                    matches!(entry.kind, StorageEntryKind::File)
                        && entry.path == file.path
                        && entry.revision == file.revision
                })
            {
                return Err(changed());
            }
            if manually_identified {
                recognition.tmdb_ids = None;
                recognition.imdb_id = None;
                recognition.tmdb_tv = None;
                if media.kind == "movie" {
                    recognition.season = None;
                    recognition.season_conflict = None;
                    recognition.episodes.clear();
                }
            }
            entry.recognition = recognition;
            entry.media = Some(media);
            entry.manually_identified = manually_identified;
            entry.nfo_revision = None;
            entry.nfo_path = None;
            entry.show_nfo = None;
        }
        let result = entry.clone();
        self.with_current_remote_root(&file.root_id, &file.root_revision, || {
            self.db.put(INVENTORIES, &file.root_id, &inventory)
        })?;
        self.emit("library", "Remote library file identified");
        Ok(result)
    }
}

fn is_nfo(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("nfo"))
}

fn remote_sidecar_identity_error() -> AppError {
    AppError::new(
        "nfo_identity",
        "The file path and NFO do not identify the same title.",
    )
}

fn folder_sidecar<'a>(
    folder: &'a StoragePage,
    stem: Option<&str>,
) -> Result<Option<&'a StorageEntry>> {
    let Some(stem) = stem else {
        return Ok(None);
    };
    let mut matches = folder.entries.iter().filter(|entry| {
        let path = Path::new(&entry.name);
        matches!(entry.kind, StorageEntryKind::File)
            && is_nfo(path)
            && path.file_stem().is_some_and(|name| name == stem)
    });
    let found = matches.next();
    if matches.next().is_some() {
        return Err(AppError::new(
            "nfo_identity",
            "Multiple NFO files match this name.",
        ));
    }
    Ok(found)
}

fn parent_path(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}
