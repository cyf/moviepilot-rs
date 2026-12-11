//! Atomic remote library snapshots, independent of local file organization.
mod artwork;
mod callbacks;
pub mod connections;
pub mod music;
mod playback;
pub(crate) mod refresh;
use crate::{
    db::{run_blocking, write_document},
    models::*,
    providers::media_servers::{invalid, valid_id, MAX_ITEMS},
    providers::MediaServerProvider,
    service::{id, lock, now},
    AppError, Engine, Result,
};
use chrono::{DateTime, Utc};
use connections::{document_id, item_collection, selected, LEGACY};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

pub(crate) type EpisodeCoordinates = BTreeMap<u32, (u32, u32)>;

pub(crate) struct ServerConnection {
    pub provider: Box<dyn MediaServerProvider>,
    key: String,
    kind: String,
    id: String,
    name: String,
    libraries: Vec<String>,
    scan_paths: Vec<PathMapping>,
    sync_enabled: bool,
    interval: u32,
    // Callback enrichment captures credentials privately; these are never
    // serialized into callback receipts or provider-reported event payloads.
    host: String,
    credential: String,
    revision: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Snapshot {
    key: String,
    status: ServerLibraryStatus,
}
#[derive(Clone, Serialize, Deserialize)]
struct Monitor {
    key: String,
    attempted_at: String,
    error_code: Option<String>,
    job_id: String,
}
async fn cancellable<T>(
    cancelled: &AtomicBool,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::pin!(work);
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err(AppError::new(
                "cancelled",
                "Media server synchronization cancelled; previous inventory preserved.",
            ));
        }
        tokio::select! {result=&mut work=>return result,_=tokio::time::sleep(Duration::from_millis(100))=>{}}
    }
}
fn recent(value: &str, minutes: i64) -> bool {
    DateTime::parse_from_rfc3339(value)
        .is_ok_and(|date| date > Utc::now() - chrono::Duration::minutes(minutes))
}
impl Engine {
    pub(crate) fn find_server_inventory_item(
        &self,
        matches: impl Fn(&ServerMedia) -> bool,
    ) -> Result<Option<(String, ServerMedia)>> {
        let targets = self.server_targets(false)?;
        let _config = lock(&self.server_config_gate)?;
        for target in targets {
            let connection = self.media_server_connection_on(Some(&target))?;
            let snapshot = self
                .db
                .get::<Snapshot>("server_library", &document_id(&target, "snapshot"))?;
            if snapshot.is_none_or(|snapshot| snapshot.key != connection.key) {
                continue;
            }
            if let Some(item) = self
                .db
                .list::<ServerMedia>(&item_collection(&target))?
                .into_iter()
                .filter(&matches)
                .min_by(|left, right| left.id.cmp(&right.id))
            {
                return Ok(Some((target, item)));
            }
        }
        Ok(None)
    }

    pub(crate) fn server_inventory_for_media(
        &self,
        media: &Media,
        season: Option<u32>,
        group: Option<&EpisodeCoordinates>,
    ) -> Result<Vec<(String, String, ServerMedia)>> {
        media.require_tmdb()?;
        if media.episode_group.is_some() && group.is_none() {
            return Ok(Vec::new());
        }
        let targets = self.server_targets(false)?;
        let _config = lock(&self.server_config_gate)?;
        let mut matches = Vec::new();
        for target in targets {
            let connection = self.media_server_connection_on(Some(&target))?;
            let snapshot = self
                .db
                .get::<Snapshot>("server_library", &document_id(&target, "snapshot"))?;
            if snapshot.is_none_or(|snapshot| snapshot.key != connection.key) {
                continue;
            }
            matches.extend(
                self.db
                    .list::<ServerMedia>(&item_collection(&target))?
                    .into_iter()
                    .filter_map(|mut item| {
                        if !inventory_identity_matches(&item, media) || !coverage_eligible(&item) {
                            return None;
                        }
                        let matches = match media.kind.as_str() {
                            "movie" => item.kind == "movie",
                            "tv" => {
                                item.kind == "episode"
                                    && apply_episode_order(&mut item, group)
                                    && season.is_none_or(|number| item.season == Some(number))
                            }
                            _ => false,
                        };
                        matches.then(|| (connection.name.clone(), connection.kind.clone(), item))
                    }),
            );
        }
        Ok(matches)
    }
    pub(crate) fn media_server_connection(&self) -> Result<ServerConnection> {
        let _gate = lock(&self.server_config_gate)?;
        self.media_server_connection_on(None)
    }
    pub fn server_library_status(&self) -> Result<ServerLibraryStatus> {
        self.server_library_status_on(None)
    }
    pub fn server_library_status_on(&self, server_id: Option<&str>) -> Result<ServerLibraryStatus> {
        let _config = lock(&self.server_config_gate)?;
        let target = selected(server_id);
        self.validate_server_target(target)?;
        let snapshot = self
            .db
            .get::<Snapshot>("server_library", &document_id(target, "snapshot"))?;
        let monitor = self
            .db
            .get::<Monitor>("server_library", &document_id(target, "monitor"))?;
        let mut status = snapshot
            .as_ref()
            .map(|s| s.status.clone())
            .unwrap_or_default();
        let connection = self.media_server_connection_on(Some(target)).ok();
        status.current = snapshot
            .as_ref()
            .zip(connection.as_ref())
            .is_some_and(|(s, c)| s.key == c.key);
        let (kind, enabled, _) = self.server_sync_options(target)?;
        status.enabled = enabled;
        if status.server_kind.is_empty() {
            status.server_kind = kind;
        }
        if let Some(monitor) =
            monitor.filter(|m| connection.as_ref().is_some_and(|c| c.key == m.key))
        {
            let job = self.db.get::<Job>("jobs", &monitor.job_id)?;
            status.attempted_at = Some(monitor.attempted_at);
            status.error_code = if job.as_ref().is_some_and(|j| j.state == "interrupted") {
                Some("server_sync_interrupted".into())
            } else {
                monitor.error_code
            };
            status.syncing = lock(&self.cancellations)?.contains_key(&monitor.job_id);
            status.job_id = Some(monitor.job_id);
        }
        Ok(status)
    }
    pub fn server_library_items(&self, request: ServerBrowseRequest) -> Result<ServerMediaPage> {
        if !(1..=100_000).contains(&request.page)
            || request.query.chars().count() > 200
            || request
                .library_id
                .as_deref()
                .is_some_and(|id| !valid_id(id))
            || request.series_id.as_deref().is_some_and(|id| !valid_id(id))
            || request.album_id.as_deref().is_some_and(|id| !valid_id(id))
            || (request.series_id.is_some() && request.album_id.is_some())
        {
            return Err(AppError::new(
                "validation",
                "Check the library, series, search text and page.",
            ));
        }
        let target = selected(request.server_id.as_deref());
        self.validate_server_target(target)?;
        let collection = item_collection(target);
        let query = request.query.trim().to_lowercase();
        let mut matched: Vec<(String, ServerMedia)> = self
            .db
            .list::<ServerMedia>(&collection)?
            .into_iter()
            .filter(|item| {
                if request
                    .library_id
                    .as_deref()
                    .is_some_and(|library| item.library_id != library)
                {
                    return false;
                }
                let kind_ok = match (request.series_id.as_deref(), request.album_id.as_deref()) {
                    (None, None) => matches!(item.kind.as_str(), "movie" | "tv" | "album"),
                    (Some(series), None) => {
                        item.kind == "episode" && item.series_id.as_deref() == Some(series)
                    }
                    (None, Some(album)) => {
                        item.kind == "track"
                            && item
                                .music
                                .as_ref()
                                .and_then(|music| music.album_id.as_deref())
                                == Some(album)
                    }
                    (Some(_), Some(_)) => false,
                };
                kind_ok && (query.is_empty() || item.title.to_lowercase().contains(&query))
            })
            .map(|item| {
                let id = format!("{}:{}", item.library_id, item.id);
                (id, item)
            })
            .collect();
        matched.sort_by(|(left_id, left), (right_id, right)| {
            let left_group = left
                .season
                .or_else(|| left.music.as_ref().and_then(|music| music.disc))
                .unwrap_or(0);
            let right_group = right
                .season
                .or_else(|| right.music.as_ref().and_then(|music| music.disc))
                .unwrap_or(0);
            let left_position = left
                .episodes
                .first()
                .copied()
                .or_else(|| left.music.as_ref().and_then(|music| music.position))
                .unwrap_or(0);
            let right_position = right
                .episodes
                .first()
                .copied()
                .or_else(|| right.music.as_ref().and_then(|music| music.position))
                .unwrap_or(0);
            left_group
                .cmp(&right_group)
                .then(left_position.cmp(&right_position))
                .then_with(|| left.title.to_lowercase().cmp(&right.title.to_lowercase()))
                .then_with(|| left_id.cmp(right_id))
        });
        let total = matched.len() as u32;
        let offset = ((request.page - 1) * 50) as usize;
        let items = matched
            .into_iter()
            .skip(offset)
            .take(50)
            .map(|(_, item)| item)
            .collect();
        Ok(ServerMediaPage {
            items,
            page: request.page,
            total,
            pages: total.div_ceil(50),
        })
    }

    pub(crate) async fn check_server_media_availability(
        self: &Arc<Self>,
        request: ServerMediaAvailabilityRequest,
    ) -> Result<(Vec<ServerMediaAvailability>, Option<EpisodeCoordinates>)> {
        validate_availability_request(&request)?;
        let group = self.server_episode_order(&request.media).await?;
        let engine = self.clone();
        run_blocking(move || {
            let snapshots = engine.server_snapshot_availability(request, group.as_ref())?;
            Ok((snapshots, group))
        })
        .await
    }

    async fn server_episode_order(&self, media: &Media) -> Result<Option<EpisodeCoordinates>> {
        if media.episode_group.is_none() {
            return Ok(None);
        }
        let group = self
            .selected_episode_group(media, &self.settings()?.language)
            .await?;
        Ok(Some(
            group
                .seasons
                .into_iter()
                .flat_map(|season| {
                    season.episodes.into_iter().map(move |entry| {
                        (entry.episode.id, (season.season, entry.episode.episode))
                    })
                })
                .collect(),
        ))
    }

    /// Check aired episode availability using the last complete server snapshots.
    pub fn server_media_availability(
        &self,
        request: ServerMediaAvailabilityRequest,
    ) -> Result<Vec<ServerMediaAvailability>> {
        validate_availability_request(&request)?;
        if request.media.episode_group.is_some() {
            return Err(AppError::new(
                "validation",
                "Use the media availability command for alternate episode orders.",
            ));
        }
        self.server_snapshot_availability(request, None)
    }

    fn server_snapshot_availability(
        &self,
        request: ServerMediaAvailabilityRequest,
        group: Option<&EpisodeCoordinates>,
    ) -> Result<Vec<ServerMediaAvailability>> {
        let targets = self.server_targets(false)?;
        let _config = lock(&self.server_config_gate)?;
        let mut result = Vec::with_capacity(targets.len());
        for target in targets {
            let connection = self.media_server_connection_on(Some(&target))?;
            let snapshot = self
                .db
                .get::<Snapshot>("server_library", &document_id(&target, "snapshot"))?;
            let current = snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.key == connection.key);
            let synced_at = snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.status.synced_at.clone());
            let mut exists = false;
            let mut episodes = BTreeMap::<u32, Vec<u32>>::new();
            if current {
                let collection = item_collection(&target);
                for mut item in self.db.list::<ServerMedia>(&collection)? {
                    if !inventory_identity_matches(&item, &request.media) {
                        continue;
                    }
                    match request.media.kind.as_str() {
                        "movie" if item.kind == "movie" => exists = true,
                        "tv" if item.kind == "tv" && request.season.is_none() => exists = true,
                        "tv" if item.kind == "episode" && coverage_eligible(&item) => {
                            if !apply_episode_order(&mut item, group) {
                                continue;
                            }
                            let Some(season) = item.season else {
                                continue;
                            };
                            if request.season.is_some_and(|requested| requested != season) {
                                continue;
                            }
                            episodes.entry(season).or_default().extend(item.episodes);
                            exists = true;
                        }
                        _ => {}
                    }
                }
            }
            result.push(ServerMediaAvailability {
                server_id: target,
                server_name: connection.name,
                server_kind: connection.kind,
                current,
                synced_at,
                exists,
                episodes: episodes
                    .into_iter()
                    .map(|(season, mut episodes)| {
                        episodes.sort_unstable();
                        episodes.dedup();
                        ServerEpisodeCoverage { season, episodes }
                    })
                    .collect(),
            });
        }
        Ok(result)
    }
    pub fn start_server_library_sync(self: &Arc<Self>) -> Result<Job> {
        self.start_server_library_sync_on(None)
    }
    pub fn start_server_library_sync_on(self: &Arc<Self>, server_id: Option<&str>) -> Result<Job> {
        let permit = self.server_sync_permit()?;
        self.spawn_server_library_sync(server_id, permit)
            .map(|(job, _)| job)
    }

    pub(crate) fn start_all_server_library_sync(self: &Arc<Self>) -> Result<()> {
        let targets = self.server_targets(false)?;
        if targets.is_empty() {
            return Ok(());
        }
        let permit = self.server_sync_permit()?;
        let engine = self.clone();
        tokio::spawn(async move {
            for target in targets {
                match engine.spawn_server_library_sync(Some(&target), permit.clone()) {
                    Ok((_, worker)) => match worker.await {
                        Ok(true) => break,
                        Ok(false) => (),
                        Err(error) => {
                            tracing::warn!(%error, "Media server synchronization worker stopped");
                        }
                    },
                    Err(error) => {
                        tracing::warn!(code = %error.code, "Could not start media server sync")
                    }
                }
            }
        });
        Ok(())
    }

    fn server_sync_permit(&self) -> Result<Arc<tokio::sync::OwnedSemaphorePermit>> {
        self.server_sync_gate
            .clone()
            .try_acquire_owned()
            .map(Arc::new)
            .map_err(|_| AppError::new("busy", "Media server synchronization is already running."))
    }

    fn spawn_server_library_sync(
        self: &Arc<Self>,
        server_id: Option<&str>,
        permit: Arc<tokio::sync::OwnedSemaphorePermit>,
    ) -> Result<(Job, tokio::task::JoinHandle<bool>)> {
        let connection = {
            let _gate = lock(&self.server_config_gate)?;
            self.media_server_connection_on(server_id)?
        };
        let job = Job {
            id: id(),
            kind: "server_sync".into(),
            title: if connection.name.is_empty() {
                "Media server library".into()
            } else {
                format!("Media server library: {}", connection.name)
            },
            state: "running".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: now(),
            subscription_search: None,
        };
        let monitor = Monitor {
            key: connection.key.clone(),
            attempted_at: now(),
            error_code: None,
            job_id: job.id.clone(),
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        self.db.write_once(|tx| {
            write_document(tx, "jobs", &job.id, &job)?;
            write_document(
                tx,
                "server_library",
                &document_id(&connection.id, "monitor"),
                &monitor,
            )?;
            Ok(())
        })?;
        lock(&self.cancellations)?.insert(job.id.clone(), cancelled.clone());
        self.emit("server_library", "Media server synchronization started");
        let engine = self.clone();
        let queued = job.clone();
        let worker = tokio::spawn(async move {
            let _permit = permit;
            let result = engine.synchronize_server(&connection, &cancelled).await;
            let result = result.and_then(|(snapshot, items)| {
                let _config = lock(&engine.server_config_gate)?;
                if !engine.media_server_connection_on(Some(&connection.id)).is_ok_and(|c| c.key == connection.key && c.sync_enabled == connection.sync_enabled) {
                    return Err(AppError::new("server_changed", "Media server connection changed during synchronization. Synchronize again."));
                }
                let collection = item_collection(&connection.id);
                engine.db.write_once(|tx| {
                    tx.clear_collection(&collection)?;
                    for item in &items {
                        if cancelled.load(Ordering::Relaxed) {
                            return Err(AppError::new(
                                "cancelled",
                                "Synchronization cancelled before publication.",
                            ));
                        }
                        write_document(
                            tx,
                            &collection,
                            &format!("{}:{}", item.library_id, item.id),
                            item,
                        )?;
                    }
                    if cancelled.load(Ordering::Relaxed) {
                        return Err(AppError::new(
                            "cancelled",
                            "Synchronization cancelled before publication.",
                        ));
                    }
                    write_document(
                        tx,
                        "server_library",
                        &document_id(&connection.id, "snapshot"),
                        &snapshot,
                    )?;
                    Ok(())
                })?;
                Ok(())
            });
            let mut monitor = monitor;
            monitor.error_code = result.as_ref().err().map(|e| e.code.clone());
            if let Err(error) = engine.db.put(
                "server_library",
                &document_id(&connection.id, "monitor"),
                &monitor,
            ) {
                tracing::warn!(code=%error.code,"Could not save media server monitor");
            }
            if let Err(error) = engine.finish(queued, &result) {
                tracing::warn!(code=%error.code,"Could not finish media server sync job");
            }
            if let Ok(mut flags) = lock(&engine.cancellations) {
                flags.remove(&monitor.job_id);
            }
            engine.emit("server_library", "Media server synchronization stopped");
            cancelled.load(Ordering::Relaxed)
        });
        Ok((job, worker))
    }
    async fn synchronize_server(
        &self,
        connection: &ServerConnection,
        cancelled: &AtomicBool,
    ) -> Result<(Snapshot, Vec<ServerMedia>)> {
        let mut libraries = cancellable(cancelled, connection.provider.libraries()).await?;
        let mut library_ids = HashSet::new();
        if libraries.iter().any(|l| !library_ids.insert(l.id.as_str())) {
            return Err(invalid());
        }
        if !connection.libraries.is_empty() {
            if connection
                .libraries
                .iter()
                .any(|id| !library_ids.contains(id.as_str()))
            {
                return Err(connections::error("server_libraries_changed"));
            }
            libraries.retain(|library| connection.libraries.contains(&library.id));
        }
        let mut items = Vec::new();
        let mut metadata_bytes = 0usize;
        let mut identities = HashSet::new();
        for library in &libraries {
            for episodes in [false, true] {
                if episodes && library.kind == "movie" {
                    continue;
                }
                let mut offset = 0;
                let mut expected_total = None;
                loop {
                    let page = cancellable(
                        cancelled,
                        connection.provider.page(library, offset, episodes),
                    )
                    .await?;
                    if expected_total.is_some_and(|total| total != page.total) {
                        return Err(invalid());
                    }
                    expected_total = Some(page.total);
                    let count = page.items.len() as u32;
                    for item in page.items {
                        metadata_bytes += serde_json::to_vec(&item)?.len();
                        if metadata_bytes > 128 * 1024 * 1024 {
                            return Err(AppError::new("server_limit", "Media server library exceeds the synchronization metadata limit of 128 MiB."));
                        }
                        if !identities.insert((item.library_id.clone(), item.id.clone())) {
                            return Err(invalid());
                        }
                        items.push(item);
                    }
                    if items.len() > MAX_ITEMS as usize {
                        return Err(AppError::new("server_limit","Media server library exceeds the supported synchronization limit of 100000 items."));
                    }
                    offset += count;
                    if offset == page.total {
                        break;
                    }
                }
            }
        }
        // Coverage uses the parent show's identifiers for each episode.
        let shows: HashMap<_, _> = items
            .iter()
            .filter(|i| i.kind == "tv")
            .map(|i| {
                (
                    (i.library_id.clone(), i.id.clone()),
                    (i.tmdb_id, i.imdb_id.clone(), i.title.clone()),
                )
            })
            .collect();
        for item in &mut items {
            if item.kind == "episode" {
                let show = item
                    .series_id
                    .as_ref()
                    .and_then(|id| shows.get(&(item.library_id.clone(), id.clone())));
                item.tmdb_id = show.and_then(|(tmdb_id, _, _)| *tmdb_id);
                item.imdb_id = show.and_then(|(_, imdb_id, _)| imdb_id.clone());
                if let Some((_, _, title)) = show {
                    item.series_title = title.clone();
                }
            }
        }
        let status = ServerLibraryStatus {
            server_kind: connection.kind.clone(),
            libraries,
            synced_at: Some(now()),
            movies: items.iter().filter(|i| i.kind == "movie").count() as u32,
            shows: shows.len() as u32,
            episodes: items.iter().filter(|i| i.kind == "episode").count() as u32,
            albums: Some(items.iter().filter(|i| i.kind == "album").count() as u32),
            tracks: Some(items.iter().filter(|i| i.kind == "track").count() as u32),
            matched: items.iter().filter(|i| coverage_eligible(i)).count() as u32,
            ..Default::default()
        };
        Ok((
            Snapshot {
                key: connection.key.clone(),
                status,
            },
            items,
        ))
    }
    pub fn schedule_server_sync(self: &Arc<Self>) -> Result<()> {
        if self.server_sync_gate.available_permits() == 0 {
            return Ok(());
        }
        let mut due = Vec::new();
        for target in self.server_targets(true)? {
            let (_, _, interval) = self.server_sync_options(&target)?;
            let status = self.server_library_status_on(Some(&target))?;
            if status.error_code.as_deref() == Some("server_sync_interrupted")
                || !status
                    .attempted_at
                    .as_deref()
                    .is_some_and(|date| recent(date, interval.into()))
            {
                due.push((status.attempted_at, target));
            }
        }
        // Oldest attempt first: a failing/unconfigured connection cannot starve other servers.
        due.sort();
        for (_, target) in due {
            match self.start_server_library_sync_on(Some(&target)) {
                Ok(_) => break,
                Err(e) if e.code == "busy" => break,
                Err(e) => tracing::warn!(code=%e.code, "Could not start media server sync"),
            }
        }
        Ok(())
    }
    pub(crate) async fn server_acquisitions(
        &self,
        sub: &Subscription,
    ) -> Result<Vec<SubscriptionAcquisition>> {
        let mut items = self.server_acquisition_items(sub)?;
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let group = self.server_episode_order(&sub.media).await?;
        if group.is_some() {
            items = self.server_acquisition_items(sub)?;
        }
        Ok(server_acquisition_records(sub, items, group.as_ref()))
    }

    pub(crate) fn cached_server_acquisitions(
        &self,
        sub: &Subscription,
        coordinates: &EpisodeCoordinates,
    ) -> Result<Vec<SubscriptionAcquisition>> {
        let group = sub.media.episode_group.as_ref().map(|_| coordinates);
        if group.is_some_and(EpisodeCoordinates::is_empty) {
            return Ok(Vec::new());
        }
        let items = self.server_acquisition_items(sub)?;
        Ok(server_acquisition_records(sub, items, group))
    }

    fn server_acquisition_items(
        &self,
        sub: &Subscription,
    ) -> Result<Vec<(String, String, ServerMedia)>> {
        let grouped = sub.media.episode_group.is_some();
        let kind = if sub.media.kind == "tv" {
            "episode"
        } else {
            "movie"
        };
        let _config = lock(&self.server_config_gate)?;
        let mut items = Vec::new();
        for target in self.server_targets(true)? {
            let connection = self.media_server_connection_on(Some(&target))?;
            let snapshot = self
                .db
                .get::<Snapshot>("server_library", &document_id(&target, "snapshot"))?;
            let freshness = if target == LEGACY {
                60
            } else {
                i64::from(connection.interval).saturating_mul(2).max(60)
            };
            let synced_at = snapshot
                .filter(|snapshot| snapshot.key == connection.key)
                .and_then(|snapshot| snapshot.status.synced_at)
                .filter(|date| recent(date, freshness));
            let Some(synced_at) = synced_at else {
                if grouped {
                    continue;
                }
                return Err(AppError::new("server_inventory_stale", "Synchronize each enabled media server before running subscriptions. A recent complete snapshot from every participating connection is required."));
            };
            items.extend(
                self.db
                    .list::<ServerMedia>(&item_collection(&target))?
                    .into_iter()
                    .filter(|item| {
                        item.kind == kind
                            && (!grouped || item.episode_tmdb_id.is_some())
                            && inventory_identity_matches(item, &sub.media)
                            && coverage_eligible(item)
                    })
                    .map(|item| (target.clone(), synced_at.clone(), item)),
            );
        }
        Ok(items)
    }
}

fn server_acquisition_records(
    sub: &Subscription,
    items: Vec<(String, String, ServerMedia)>,
    group: Option<&EpisodeCoordinates>,
) -> Vec<SubscriptionAcquisition> {
    let mut records = Vec::with_capacity(items.len());
    for (target, synced_at, mut item) in items {
        let scope = if item.kind == "movie" {
            AcquisitionScope::Movie
        } else {
            if !apply_episode_order(&mut item, group) {
                continue;
            }
            let Some(season) = item.season else {
                continue;
            };
            AcquisitionScope::Episodes {
                season,
                episodes: item.episodes,
            }
        };
        records.push(SubscriptionAcquisition {
            id: format!("server:{target}:{}:{}", item.library_id, item.id),
            subscription_id: sub.id.clone(),
            media_id: sub.media.id,
            media_kind: sub.media.kind.clone(),
            episode_group: sub.media.episode_group.clone(),
            release_id: String::new(),
            release_title: item.title,
            scope,
            recognition: item.recognition,
            state: AcquisitionState::Submitted,
            error_code: None,
            created_at: synced_at,
            download_task_id: None,
        });
    }
    records
}

fn apply_episode_order(item: &mut ServerMedia, group: Option<&EpisodeCoordinates>) -> bool {
    let Some(group) = group else {
        return true;
    };
    let Some(&(season, episode)) = item.episode_tmdb_id.and_then(|id| group.get(&id)) else {
        return false;
    };
    item.season = Some(season);
    item.episodes = vec![episode];
    true
}
fn validate_availability_request(request: &ServerMediaAvailabilityRequest) -> Result<()> {
    request.media.require_tmdb()?;
    if !matches!(request.media.kind.as_str(), "movie" | "tv")
        || request.media.id == 0
        || request.season.is_some_and(|season| season > 99)
        || (request.media.kind == "movie" && request.media.episode_group.is_some())
    {
        return Err(AppError::new(
            "validation",
            "Media availability requires a valid TMDB movie or television identity and season.",
        ));
    }
    Ok(())
}

fn inventory_identity_matches(item: &ServerMedia, media: &Media) -> bool {
    if let Some(tmdb_id) = item.tmdb_id {
        return tmdb_id == media.id;
    }
    let comparable = match (item.kind.as_str(), media.kind.as_str()) {
        ("tv", "tv") => true,
        ("movie", "movie") | ("episode", "tv") => !item.paths.is_empty(),
        _ => false,
    };
    comparable
        && media.imdb_id.as_deref().is_some_and(|id| {
            crate::search::valid_imdb_id(id) && item.imdb_id.as_deref() == Some(id)
        })
}

fn coverage_eligible(item: &ServerMedia) -> bool {
    (item.tmdb_id.is_some() || item.imdb_id.is_some())
        && !item.paths.is_empty()
        && (item.kind == "movie"
            || (item.kind == "episode" && item.season.is_some() && !item.episodes.is_empty()))
}
