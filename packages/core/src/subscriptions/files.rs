use crate::{
    db::run_blocking,
    downloads::connections::{downloader_type_name, LEGACY},
    media_server::EpisodeCoordinates,
    models::{AcquisitionState, MetadataProviderKind, ReleaseRecognition, Subscription},
    recognize::recognize,
    Engine, Result,
};
use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::Arc,
    time::Duration,
};
use ts_rs::TS;

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct SubscriptionFiles {
    pub episodes: Vec<SubscriptionFileGroup>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct SubscriptionFileGroup {
    pub season: Option<u32>,
    pub episode: u32,
    pub files: SubscriptionEpisodeFiles,
}

#[derive(Debug, Default, Serialize, Deserialize, TS)]
pub struct SubscriptionEpisodeFiles {
    pub title: Option<String>,
    pub description: Option<String>,
    pub backdrop: Option<String>,
    pub download: Vec<SubscriptionDownloadFile>,
    pub library: Vec<SubscriptionLibraryFile>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct SubscriptionDownloadFile {
    pub torrent_title: String,
    pub hash: Option<String>,
    pub downloader: Option<String>,
    pub file_path: String,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(untagged)]
pub enum SubscriptionLibraryFile {
    Storage {
        storage: String,
        file_path: String,
    },
    Server {
        file_path: String,
        server: String,
        server_type: String,
        itemid: String,
    },
}

impl SubscriptionLibraryFile {
    fn path(&self) -> &str {
        match self {
            Self::Storage { file_path, .. } | Self::Server { file_path, .. } => file_path,
        }
    }
}

impl Engine {
    pub(crate) async fn subscription_files(
        self: &Arc<Self>,
        sub: &Subscription,
    ) -> Result<SubscriptionFiles> {
        let movie = sub.media.kind == "movie";
        let mut group: Option<EpisodeCoordinates> = None;
        let mut episodes = BTreeMap::<(Option<u32>, u32), SubscriptionEpisodeFiles>::new();
        if movie {
            episodes.insert(
                (None, 0),
                SubscriptionEpisodeFiles {
                    title: Some(sub.media.title.clone()),
                    description: Some(sub.media.overview.clone()),
                    backdrop: sub.media.backdrop.clone(),
                    ..Default::default()
                },
            );
        } else if let Some(season) = sub.season {
            let language = self.settings()?.language;
            if let Ok(Ok(catalog)) = tokio::time::timeout(
                Duration::from_secs(10),
                self.ordered_season(&sub.media, season, &language),
            )
            .await
            {
                if sub.media.episode_group.is_some() {
                    group = Some(
                        catalog
                            .episodes
                            .iter()
                            .map(|episode| (episode.id, (season, episode.episode)))
                            .collect(),
                    );
                }
                for episode in catalog.episodes {
                    episodes.insert(
                        (Some(season), episode.episode),
                        SubscriptionEpisodeFiles {
                            title: Some(episode.title),
                            description: Some(episode.overview),
                            backdrop: episode.still,
                            ..Default::default()
                        },
                    );
                }
            }
            if episodes.is_empty() {
                if let Some(end) = sub.end_episode {
                    episodes.extend((sub.start_episode..=end.min(999)).map(|episode| {
                        ((Some(season), episode), SubscriptionEpisodeFiles::default())
                    }));
                } else if let Some(metadata) = self.subscription_metadata(sub)? {
                    episodes.extend(metadata.episodes.into_iter().map(|episode| {
                        (
                            (Some(season), episode.episode),
                            SubscriptionEpisodeFiles::default(),
                        )
                    }));
                }
            }
        }
        let engine = self.clone();
        let sub_id = sub.id.clone();
        let media = sub.media.clone();
        let season = sub.season;
        let (servers, mut tasks, clients) = run_blocking(move || {
            let servers = if media.provider == MetadataProviderKind::Tmdb {
                engine.server_inventory_for_media(&media, season, group.as_ref())?
            } else {
                Vec::new()
            };
            let task_ids: HashSet<_> = engine
                .db
                .media_acquisitions(&media.kind, media.id)?
                .into_iter()
                .filter(|record| {
                    record.subscription_id == sub_id && record.state == AcquisitionState::Submitted
                })
                .filter_map(|record| record.download_task_id)
                .collect();
            let tasks: Vec<_> = engine
                .download_history()?
                .tasks
                .into_iter()
                .filter(|task| {
                    task.torrent_hash.is_some()
                        && (task_ids.contains(&task.id)
                            || task.media.as_ref().is_some_and(|item| {
                                item.id == media.id
                                    && item.provider == media.provider
                                    && item.kind == media.kind
                                    && item.same_episode_order(&media)
                            }))
                })
                .collect();
            let clients: HashMap<_, _> = engine
                .downloader_connections()?
                .instances
                .into_iter()
                .map(|item| (item.config.id, item.config.name))
                .collect();
            Ok((servers, tasks, clients))
        })
        .await?;

        for item in self.available_library_items(&sub.media).await? {
            let recognition = item
                .recognition
                .unwrap_or_else(|| recognize(file_name(&item.path)));
            for key in matching_episodes(sub, recognition) {
                episodes
                    .entry(key)
                    .or_default()
                    .library
                    .push(SubscriptionLibraryFile::Storage {
                        storage: "local".into(),
                        file_path: item.path.clone(),
                    });
            }
        }
        for item in self.available_remote_library_files(&sub.media).await? {
            for key in matching_episodes(sub, item.recognition) {
                episodes
                    .entry(key)
                    .or_default()
                    .library
                    .push(SubscriptionLibraryFile::Storage {
                        storage: item.file.root_id.clone(),
                        file_path: item.file.path.clone(),
                    });
            }
        }
        for (server, kind, item) in servers {
            let numbers = if movie { vec![0] } else { item.episodes };
            for number in numbers {
                let season = if movie { None } else { item.season };
                let library = &mut episodes.entry((season, number)).or_default().library;
                for path in &item.paths {
                    if !library.iter().any(|entry| entry.path() == path) {
                        library.push(SubscriptionLibraryFile::Server {
                            file_path: path.clone(),
                            server: server.clone(),
                            server_type: kind.clone(),
                            itemid: item.id.clone(),
                        });
                    }
                }
            }
        }

        tasks.sort_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then(left.id.cmp(&right.id))
        });
        let mut reads = stream::iter(tasks.into_iter().take(32).map(|task| async move {
            let hash = task.torrent_hash.as_deref()?;
            let connection = self.task_downloader(&task).ok()?;
            if let Some(expected) = &task.connection_key {
                if &connection.key().ok()? != expected {
                    return None;
                }
            }
            let selected = task.downloader_id.as_deref().unwrap_or(LEGACY);
            let listing = tokio::time::timeout(
                Duration::from_secs(10),
                self.torrent_content(hash, Some(selected)),
            )
            .await
            .ok()?
            .ok()?;
            Some((task, listing.files, connection.settings.downloader_kind))
        }))
        .buffered(4);
        while let Some(result) = reads.next().await {
            let Some((task, files, kind)) = result else {
                continue;
            };
            let downloader = match task.downloader_id.as_deref() {
                None | Some(LEGACY) => Some(downloader_type_name(kind).into()),
                Some(id) => clients.get(id).cloned(),
            };
            for file in files.into_iter().filter(|file| {
                file.priority > 0
                    && file.progress_percent == Some(100)
                    && crate::library::supported(Path::new(&file.name))
            }) {
                for key in matching_episodes(sub, recognize(file_name(&file.name))) {
                    episodes
                        .entry(key)
                        .or_default()
                        .download
                        .push(SubscriptionDownloadFile {
                            torrent_title: task.release_title.clone(),
                            hash: task.torrent_hash.clone(),
                            downloader: downloader.clone(),
                            file_path: file.name.clone(),
                        });
                }
            }
        }
        Ok(SubscriptionFiles {
            episodes: episodes
                .into_iter()
                .map(|((season, episode), files)| SubscriptionFileGroup {
                    season,
                    episode,
                    files,
                })
                .collect(),
        })
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn matching_episodes(
    sub: &Subscription,
    recognition: ReleaseRecognition,
) -> Vec<(Option<u32>, u32)> {
    if sub.media.kind == "movie" {
        return vec![(None, 0)];
    }
    if recognition.season_conflict == Some(true)
        || recognition
            .season
            .zip(sub.season)
            .is_some_and(|(observed, expected)| observed != expected)
    {
        return Vec::new();
    }
    let season = recognition.season.or(sub.season);
    recognition
        .episodes
        .into_iter()
        .map(|episode| (season, episode))
        .collect()
}
