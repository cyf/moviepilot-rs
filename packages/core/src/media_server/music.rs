//! Provider-reported album presence, independent of verified local receipts.
use super::{
    connections::{document_id, item_collection, LEGACY},
    recent, Monitor, ServerConnection, Snapshot,
};
use crate::{
    db::{read_document, Database, WriteTxn},
    models::*,
    music::acquisition,
    service::{lock, now},
    Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use ts_rs::TS;
use unicode_casefold::UnicodeCaseFold;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicServerEdition {
    Exact,
    Different,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicServerAlbumMatch {
    pub library_id: String,
    pub item_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub reported_tracks: Option<u32>,
    pub expected_tracks: u32,
    pub reported_present: bool,
    pub edition: MusicServerEdition,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicServerSourcePresence {
    pub server_id: String,
    pub name: String,
    pub kind: String,
    pub current: bool,
    pub synced_at: Option<String>,
    pub error_code: Option<String>,
    /// Opaque evidence generation, including the accepted connection and sync.
    pub revision: Option<String>,
    pub albums: Vec<MusicServerAlbumMatch>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicServerPresence {
    pub target_id: String,
    pub checked_at: String,
    pub sources: Vec<MusicServerSourcePresence>,
    pub reported_present: bool,
    pub exact_edition_present: bool,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicServerAlbumStatusRequest {
    pub target_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicServerAlbumStatusPage {
    pub checked_at: String,
    pub items: Vec<MusicServerPresence>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicServerRecordingMatch {
    pub library_id: String,
    pub item_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub recording_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicServerRecordingSourcePresence {
    pub server_id: String,
    pub name: String,
    pub kind: String,
    pub current: bool,
    pub synced_at: Option<String>,
    pub error_code: Option<String>,
    /// Opaque evidence generation, including the accepted connection and sync.
    pub revision: Option<String>,
    pub tracks: Vec<MusicServerRecordingMatch>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicServerRecordingPresence {
    pub target_id: String,
    pub checked_at: String,
    pub sources: Vec<MusicServerRecordingSourcePresence>,
    pub reported_present: bool,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicServerRecordingStatusRequest {
    pub target_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicServerRecordingStatusPage {
    pub checked_at: String,
    pub items: Vec<MusicServerRecordingPresence>,
}

fn name(value: &str) -> String {
    value.case_fold().filter(|c| c.is_alphanumeric()).collect()
}

fn album_match(
    target: &acquisition::MusicAcquisitionTarget,
    item: &ServerMedia,
) -> Option<MusicServerAlbumMatch> {
    if item.kind != "album" {
        return None;
    }
    let music = item.music.as_ref()?;
    let title = if music.album_title.is_empty() {
        &item.title
    } else {
        &music.album_title
    };
    let group = music.release_group_id.as_deref();
    if group.is_some_and(|id| id != target.album.id) {
        return None;
    }
    let release = music.release_id.as_deref();
    let exact = release == Some(target.release.id.as_str());
    let identified = group.is_some() || exact;
    if !identified {
        let actual = name(title);
        if actual.is_empty()
            || ![&target.album.title, &target.release.title]
                .iter()
                .any(|value| name(value) == actual)
        {
            return None;
        }
    }
    let expected_artists = target
        .release
        .artist_names
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(String::as_str)
        .chain(
            target
                .release
                .artist_name
                .as_deref()
                .filter(|s| !s.is_empty()),
        )
        .chain(
            (target
                .release
                .artist_name
                .as_deref()
                .is_none_or(str::is_empty))
            .then_some(target.album.artist_name.as_str()),
        )
        .map(name)
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    let mut artists = music.album_artists.clone();
    for artist in &music.artists {
        if !artists.contains(artist) {
            artists.push(artist.clone());
        }
    }
    let artist_matches = identified
        || expected_artists.is_empty()
        || artists
            .iter()
            .any(|artist| expected_artists.contains(&name(artist)));
    let expected_tracks = target
        .release
        .track_count
        .or_else(|| target.tracks_complete.then_some(target.tracks.len() as u32))
        .unwrap_or(0);
    let reported_present = artist_matches
        && expected_tracks > 0
        && music
            .track_count
            .is_some_and(|count| count >= expected_tracks);
    let edition = if exact {
        MusicServerEdition::Exact
    } else if release.is_some() {
        MusicServerEdition::Different
    } else {
        MusicServerEdition::Unknown
    };
    Some(MusicServerAlbumMatch {
        library_id: item.library_id.clone(),
        item_id: item.id.clone(),
        title: title.clone(),
        artists,
        reported_tracks: music.track_count,
        expected_tracks,
        reported_present,
        edition,
    })
}

fn recording_match(
    target: &crate::music::recording_acquisition::MusicRecordingAcquisitionTarget,
    item: &ServerMedia,
) -> Option<MusicServerRecordingMatch> {
    if item.kind != "track" || item.paths.is_empty() {
        return None;
    }
    let music = item.music.as_ref()?;
    let has_recording_id = music.recording_id.is_some();
    if has_recording_id && music.recording_id.as_deref() != Some(target.recording.id.as_str()) {
        return None;
    }
    let mut artists = music.artists.clone();
    for artist in &music.album_artists {
        if !artists.contains(artist) {
            artists.push(artist.clone());
        }
    }
    if !has_recording_id {
        let expected_artist = name(&target.recording.artist_name);
        if name(&item.title) != name(&target.recording.title)
            || (!expected_artist.is_empty()
                && !artists.iter().any(|artist| name(artist) == expected_artist))
        {
            return None;
        }
    }
    Some(MusicServerRecordingMatch {
        library_id: item.library_id.clone(),
        item_id: item.id.clone(),
        title: item.title.clone(),
        artists,
        recording_id: music.recording_id.clone(),
    })
}

fn finish_album_presence(
    target_id: String,
    sources: Vec<MusicServerSourcePresence>,
) -> MusicServerPresence {
    let current = sources.iter().all(|source| source.current);
    let reported_present = sources
        .iter()
        .filter(|source| source.current)
        .any(|source| source.albums.iter().any(|album| album.reported_present));
    let exact_edition_present = sources
        .iter()
        .filter(|source| source.current)
        .any(|source| {
            source
                .albums
                .iter()
                .any(|album| album.reported_present && album.edition == MusicServerEdition::Exact)
        });
    MusicServerPresence {
        target_id,
        checked_at: now(),
        sources,
        reported_present,
        exact_edition_present,
        current,
    }
}

fn finish_recording_presence(
    target_id: String,
    sources: Vec<MusicServerRecordingSourcePresence>,
) -> MusicServerRecordingPresence {
    let current = sources.iter().all(|source| source.current);
    let reported_present = sources
        .iter()
        .filter(|source| source.current)
        .any(|source| !source.tracks.is_empty());
    MusicServerRecordingPresence {
        target_id,
        checked_at: now(),
        sources,
        reported_present,
        current,
    }
}

struct Publication {
    has_snapshot: bool,
    synced_at: Option<String>,
    revision: Option<String>,
    current: bool,
    error_code: Option<String>,
}

/// Both progress reads and the final archive transaction use this same proof.
/// A failed or interrupted latest sync cannot authorize an older cached album.
fn publication_parts(
    snapshot: Option<Snapshot>,
    monitor: Option<Monitor>,
    job: Option<Job>,
    server: &ServerConnection,
) -> Result<Publication> {
    let monitor = monitor.filter(|monitor| monitor.key == server.key);
    let error_code = monitor.as_ref().and_then(|monitor| {
        monitor.error_code.clone().or_else(|| {
            job.as_ref().and_then(|job| match job.state.as_str() {
                "interrupted" => Some("server_sync_interrupted".into()),
                "failed" => Some("server_sync_failed".into()),
                "cancelled" => Some("cancelled".into()),
                _ => None,
            })
        })
    });
    let freshness = if server.id == LEGACY {
        60
    } else {
        i64::from(server.interval).saturating_mul(2).max(60)
    };
    let synced_at = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.status.synced_at.clone());
    let current = error_code.is_none()
        && snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.key == server.key)
        && synced_at
            .as_deref()
            .is_some_and(|date| recent(date, freshness));
    let revision = snapshot
        .as_ref()
        .map(|snapshot| -> Result<String> {
            Ok(hex::encode(Sha256::digest(serde_json::to_vec(&(
                &server.key,
                &snapshot.key,
                &synced_at,
                &monitor.as_ref().map(|monitor| {
                    (
                        &monitor.key,
                        &monitor.attempted_at,
                        &monitor.error_code,
                        &monitor.job_id,
                    )
                }),
                &job.as_ref().map(|job| &job.state),
            ))?)))
        })
        .transpose()?;
    Ok(Publication {
        has_snapshot: snapshot.is_some(),
        synced_at,
        revision,
        current,
        error_code,
    })
}

fn publication(database: &Database, server: &ServerConnection) -> Result<Publication> {
    let snapshot: Option<Snapshot> = read_document(
        database,
        "server_library",
        &document_id(&server.id, "snapshot"),
    )?;
    let monitor: Option<Monitor> = read_document(
        database,
        "server_library",
        &document_id(&server.id, "monitor"),
    )?;
    let job = monitor
        .as_ref()
        .map(|monitor| read_document::<Job>(database, "jobs", &monitor.job_id))
        .transpose()?
        .flatten();
    publication_parts(snapshot, monitor, job, server)
}

fn publication_tx(tx: &WriteTxn, server: &ServerConnection) -> Result<Publication> {
    let snapshot: Option<Snapshot> =
        tx.get("server_library", &document_id(&server.id, "snapshot"))?;
    let monitor: Option<Monitor> = tx.get("server_library", &document_id(&server.id, "monitor"))?;
    let job = monitor
        .as_ref()
        .map(|monitor| tx.get::<Job>("jobs", &monitor.job_id))
        .transpose()?
        .flatten();
    publication_parts(snapshot, monitor, job, server)
}

/// Caller holds server_config_gate and server_sync_gate. Accept a transaction
/// instead of re-locking the engine DB while the archive is being committed.
pub(crate) fn presence_is_current(
    tx: &WriteTxn,
    servers: &[ServerConnection],
    presence: &MusicServerPresence,
) -> Result<bool> {
    if !presence.current || servers.len() != presence.sources.len() {
        return Ok(false);
    }
    for server in servers {
        let Some(source) = presence
            .sources
            .iter()
            .find(|source| source.server_id == server.id)
        else {
            return Ok(false);
        };
        let latest = publication_tx(tx, server)?;
        if !source.current
            || !latest.current
            || source.revision != latest.revision
            || source.synced_at != latest.synced_at
        {
            return Ok(false);
        }
    }
    Ok(true)
}

impl Engine {
    /// Caller holds server_config_gate; each context retains its accepted
    /// credential/configuration key and freshness interval until final checking.
    pub(crate) fn music_server_presence_connections(&self) -> Result<Vec<ServerConnection>> {
        self.server_targets(true)?
            .into_iter()
            .map(|server_id| self.media_server_connection_on(Some(&server_id)))
            .collect()
    }

    /// Reads complete saved inventories only; no provider requests or local file claims.
    pub fn music_server_presence(&self, target_id: &str) -> Result<MusicServerPresence> {
        self.music_server_presence_batch(&[target_id.to_owned()])?
            .items
            .into_iter()
            .next()
            .ok_or_else(|| {
                crate::AppError::new(
                    "music_acquisition_missing",
                    "Open the album again before checking its server availability.",
                )
            })
    }

    pub(crate) fn music_server_release_group_status(
        &self,
        group_ids: &std::collections::HashSet<String>,
    ) -> Result<HashMap<String, u32>> {
        let _configuration = lock(&self.server_config_gate)?;
        let mut present = HashMap::<String, u32>::new();
        for server_id in self.server_targets(true)? {
            let Ok(connection) = self.media_server_connection_on(Some(&server_id)) else {
                continue;
            };
            if !publication(&self.db, &connection)?.current {
                continue;
            }
            let mut tracks = HashMap::<_, std::collections::HashSet<_>>::new();
            for item in self.db.list::<ServerMedia>(&item_collection(&server_id))? {
                if !matches!(item.kind.as_str(), "album" | "track") {
                    continue;
                }
                let Some(music) = item.music else { continue };
                let Some(group) = music
                    .release_group_id
                    .as_deref()
                    .map(str::to_ascii_lowercase)
                    .filter(|id| group_ids.contains(id))
                else {
                    continue;
                };
                if item.kind == "album" {
                    let count = present.entry(group).or_default();
                    *count = (*count).max(music.track_count.unwrap_or(1));
                } else {
                    let edition = music.album_id.or(music.release_id).unwrap_or_default();
                    let track = music
                        .release_track_id
                        .or_else(|| {
                            music
                                .position
                                .filter(|position| *position > 0)
                                .map(|position| format!("{}:{position}", music.disc.unwrap_or(1)))
                        })
                        .unwrap_or(item.id);
                    tracks
                        .entry((group, item.library_id, edition))
                        .or_default()
                        .insert(track);
                }
            }
            for ((group, _, _), tracks) in tracks {
                let count = present.entry(group).or_default();
                *count = (*count).max(tracks.len() as u32);
            }
        }
        Ok(present)
    }

    /// Reuse one pass over each saved inventory for up to 500 reviewed album
    /// targets. Server-reported metadata is not treated as verified local coverage.
    pub fn music_server_presence_batch(
        &self,
        target_ids: &[String],
    ) -> Result<MusicServerAlbumStatusPage> {
        if !(1..=500).contains(&target_ids.len()) {
            return Err(crate::AppError::new(
                "validation",
                "Check between 1 and 500 saved album targets.",
            ));
        }
        let mut unique = std::collections::HashSet::with_capacity(target_ids.len());
        if target_ids
            .iter()
            .any(|target_id| target_id.is_empty() || !unique.insert(target_id))
        {
            return Err(crate::AppError::new(
                "validation",
                "Album targets must be nonempty and unique.",
            ));
        }
        let targets = target_ids
            .iter()
            .map(|target_id| acquisition::load_target(self, target_id))
            .collect::<Result<Vec<_>>>()?;
        let _configuration = lock(&self.server_config_gate)?;
        let mut by_title = HashMap::<String, Vec<usize>>::new();
        let mut by_group = HashMap::<&str, Vec<usize>>::new();
        let mut by_release = HashMap::<&str, Vec<usize>>::new();
        for (index, target) in targets.iter().enumerate() {
            by_group.entry(&target.album.id).or_default().push(index);
            by_release
                .entry(&target.release.id)
                .or_default()
                .push(index);
            for title in [&target.album.title, &target.release.title] {
                let key = name(title);
                if !key.is_empty() {
                    let indices = by_title.entry(key).or_default();
                    if !indices.contains(&index) {
                        indices.push(index);
                    }
                }
            }
        }
        let checked_at = now();
        let mut items = targets
            .iter()
            .map(|target| MusicServerPresence {
                target_id: target.id.clone(),
                checked_at: checked_at.clone(),
                sources: Vec::new(),
                reported_present: false,
                exact_edition_present: false,
                current: false,
            })
            .collect::<Vec<_>>();
        for server_id in self.server_targets(true)? {
            let (kind, _, _) = self.server_sync_options(&server_id)?;
            let mut source = MusicServerSourcePresence {
                server_id: server_id.clone(),
                name: String::new(),
                kind,
                current: false,
                synced_at: None,
                error_code: None,
                revision: None,
                albums: Vec::new(),
            };
            let connection = match self.media_server_connection_on(Some(&server_id)) {
                Ok(connection) => connection,
                Err(error) => {
                    source.error_code = Some(error.code);
                    for item in &mut items {
                        item.sources.push(source.clone());
                    }
                    continue;
                }
            };
            source.name = connection.name.clone();
            let published = publication(&self.db, &connection)?;
            source.synced_at = published.synced_at;
            source.revision = published.revision;
            source.current = published.current;
            source.error_code = published.error_code;
            let mut albums = vec![Vec::new(); targets.len()];
            let mut limited = vec![false; targets.len()];
            if published.has_snapshot {
                // A cached result remains visible after a connection change, but
                // never participates in a current availability decision.
                let mut items = self
                    .db
                    .list::<ServerMedia>(&item_collection(&server_id))?
                    .into_iter()
                    .filter(|item| item.kind == "album")
                    .collect::<Vec<_>>();
                items.sort_by(|left, right| {
                    format!("{}:{}", left.library_id, left.id)
                        .cmp(&format!("{}:{}", right.library_id, right.id))
                });
                for item in items {
                    let Some(music) = item.music.as_ref() else {
                        continue;
                    };
                    let mut fallback = Vec::new();
                    let indices = if let Some(group) = music.release_group_id.as_deref() {
                        by_group.get(group).map(Vec::as_slice).unwrap_or_default()
                    } else {
                        let title = if music.album_title.is_empty() {
                            &item.title
                        } else {
                            &music.album_title
                        };
                        fallback.extend(by_title.get(&name(title)).into_iter().flatten().copied());
                        if let Some(indices) = music
                            .release_id
                            .as_deref()
                            .and_then(|id| by_release.get(id))
                        {
                            fallback.extend(indices);
                            fallback.sort_unstable();
                            fallback.dedup();
                        }
                        &fallback
                    };
                    for &index in indices {
                        if limited[index] {
                            continue;
                        }
                        if let Some(album) = album_match(&targets[index], &item) {
                            if albums[index].len() >= 1000 {
                                limited[index] = true;
                            } else {
                                albums[index].push(album);
                            }
                        }
                    }
                }
            }
            for (index, item) in items.iter_mut().enumerate() {
                let mut target_source = source.clone();
                target_source.albums = std::mem::take(&mut albums[index]);
                if limited[index] {
                    target_source.current = false;
                    target_source.error_code = Some("server_limit".into());
                } else if !target_source.current && target_source.error_code.is_none() {
                    target_source.error_code = Some("server_inventory_stale".into());
                }
                item.sources.push(target_source);
            }
        }
        Ok(MusicServerAlbumStatusPage {
            checked_at,
            items: items
                .into_iter()
                .map(|item| finish_album_presence(item.target_id, item.sources))
                .collect(),
        })
    }

    /// Match a saved recording identity against complete, revision-matched
    /// server inventories. Virtual tracks and missing paths never count as
    /// present, and provider-reported metadata never proves local audio quality.
    pub fn music_server_recording_presence(
        &self,
        target_id: &str,
    ) -> Result<MusicServerRecordingPresence> {
        self.music_server_recording_status(&[target_id.to_owned()])?
            .items
            .into_iter()
            .next()
            .ok_or_else(|| {
                crate::AppError::new(
                    "music_recording_acquisition_missing",
                    "Open the recording again before checking its server availability.",
                )
            })
    }

    /// Check up to 500 saved recording targets while reading each current
    /// server inventory once. Batch identity is retained even when title and
    /// artist evidence are the only match available.
    pub fn music_server_recording_status(
        &self,
        target_ids: &[String],
    ) -> Result<MusicServerRecordingStatusPage> {
        if !(1..=500).contains(&target_ids.len()) {
            return Err(crate::AppError::new(
                "validation",
                "Check between 1 and 500 saved recording targets.",
            ));
        }
        let mut unique = std::collections::HashSet::with_capacity(target_ids.len());
        if target_ids
            .iter()
            .any(|target_id| target_id.is_empty() || !unique.insert(target_id))
        {
            return Err(crate::AppError::new(
                "validation",
                "Recording targets must be nonempty and unique.",
            ));
        }
        let targets = target_ids
            .iter()
            .map(|target_id| crate::music::recording_acquisition::load_target(self, target_id))
            .collect::<Result<Vec<_>>>()?;
        let _configuration = lock(&self.server_config_gate)?;
        let mut by_title = HashMap::<String, Vec<usize>>::new();
        let mut by_recording_id = HashMap::<&str, Vec<usize>>::new();
        for (index, target) in targets.iter().enumerate() {
            by_recording_id
                .entry(&target.recording.id)
                .or_default()
                .push(index);
            let key = name(&target.recording.title);
            if !key.is_empty() {
                by_title.entry(key).or_default().push(index);
            }
        }
        let checked_at = now();
        let mut items = targets
            .iter()
            .map(|target| MusicServerRecordingPresence {
                target_id: target.id.clone(),
                checked_at: checked_at.clone(),
                sources: Vec::new(),
                reported_present: false,
                current: false,
            })
            .collect::<Vec<_>>();
        for server_id in self.server_targets(true)? {
            let (kind, _, _) = self.server_sync_options(&server_id)?;
            let mut source = MusicServerRecordingSourcePresence {
                server_id: server_id.clone(),
                name: String::new(),
                kind,
                current: false,
                synced_at: None,
                error_code: None,
                revision: None,
                tracks: Vec::new(),
            };
            let connection = match self.media_server_connection_on(Some(&server_id)) {
                Ok(connection) => connection,
                Err(error) => {
                    source.error_code = Some(error.code);
                    for item in &mut items {
                        item.sources.push(source.clone());
                    }
                    continue;
                }
            };
            source.name = connection.name.clone();
            let published = publication(&self.db, &connection)?;
            source.synced_at = published.synced_at;
            source.revision = published.revision;
            source.current = published.current;
            source.error_code = published.error_code;
            let mut tracks = vec![Vec::new(); targets.len()];
            let mut limited = vec![false; targets.len()];
            if published.has_snapshot {
                let mut items = self
                    .db
                    .list::<ServerMedia>(&item_collection(&server_id))?
                    .into_iter()
                    .filter(|item| item.kind == "track")
                    .collect::<Vec<_>>();
                items.sort_by(|left, right| {
                    format!("{}:{}", left.library_id, left.id)
                        .cmp(&format!("{}:{}", right.library_id, right.id))
                });
                for item in items {
                    let indices = match item
                        .music
                        .as_ref()
                        .and_then(|music| music.recording_id.as_deref())
                    {
                        Some(id) => by_recording_id.get(id),
                        None => by_title.get(&name(&item.title)),
                    };
                    let Some(indices) = indices else {
                        continue;
                    };
                    for index in indices {
                        if limited[*index] {
                            continue;
                        }
                        if let Some(track) = recording_match(&targets[*index], &item) {
                            if tracks[*index].len() >= 1000 {
                                limited[*index] = true;
                            } else {
                                tracks[*index].push(track);
                            }
                        }
                    }
                }
            }
            for (index, item) in items.iter_mut().enumerate() {
                let mut target_source = source.clone();
                target_source.tracks = std::mem::take(&mut tracks[index]);
                if limited[index] {
                    target_source.current = false;
                    target_source.error_code = Some("server_limit".into());
                } else if !target_source.current && target_source.error_code.is_none() {
                    target_source.error_code = Some("server_inventory_stale".into());
                }
                item.sources.push(target_source);
            }
        }
        Ok(MusicServerRecordingStatusPage {
            checked_at,
            items: items
                .into_iter()
                .map(|item| finish_recording_presence(item.target_id, item.sources))
                .collect(),
        })
    }
}

#[cfg(test)]
#[path = "../../tests/unit/media_server/music.rs"]
mod tests;
