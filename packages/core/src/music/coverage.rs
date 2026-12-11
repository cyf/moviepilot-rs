//! Current local coverage derives only from verified organization publications.
//! Download acceptance, inventory rows and filenames cannot establish coverage.
use super::{acquisition, organization, tagging};
use crate::{service::now, Engine, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, Ordering},
};
use ts_rs::TS;

const DESTINATION_LIMIT: usize = 1000;

fn destinations(
    engine: &Engine,
    release_id: &str,
) -> Result<Vec<organization::MusicOrganizationDestination>> {
    let mut items: Vec<organization::MusicOrganizationDestination> = engine
        .db
        .list("music_organization_destinations")?
        .into_iter()
        .filter(|destination: &organization::MusicOrganizationDestination| {
            destination.release_id == release_id
                && destination.kind == organization::MusicOrganizationKind::Audio
        })
        .collect();
    items.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.id.cmp(&b.id)));
    items.truncate(DESTINATION_LIMIT + 1);
    Ok(items)
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicCoverageDestination {
    pub destination_id: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicTrackCoverage {
    pub track_id: String,
    pub disc_number: u32,
    pub position: u32,
    pub title: String,
    pub present: bool,
    pub destinations: Vec<MusicCoverageDestination>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicAlbumCoverage {
    pub target_id: String,
    pub album_id: String,
    pub release_id: String,
    pub checked_at: String,
    /// None means the complete edition total is unknown, even if some catalog
    /// tracks are listed below. It is never inferred from local file counts.
    pub expected_tracks: Option<u32>,
    pub present_tracks: u32,
    /// Number of listed catalog tracks missing verified local evidence. When
    /// catalog_complete is false, the actual number missing can be greater.
    pub missing_tracks: u32,
    pub catalog_complete: bool,
    pub complete: bool,
    pub tracks: Vec<MusicTrackCoverage>,
    pub warnings: Vec<String>,
}

fn endpoint_key(value: &str) -> Option<String> {
    url::Url::parse(value)
        .ok()
        .map(|url| url.as_str().trim_end_matches('/').to_owned())
}

impl Engine {
    pub fn music_album_coverage(&self, target_id: &str) -> Result<MusicAlbumCoverage> {
        self.music_album_coverage_inner(target_id, &AtomicBool::new(false), false)
    }

    pub(crate) fn music_album_coverage_cancelled(
        &self,
        target_id: &str,
        flag: &AtomicBool,
    ) -> Result<MusicAlbumCoverage> {
        self.music_album_coverage_inner(target_id, flag, true)
    }

    fn music_album_coverage_inner(
        &self,
        target_id: &str,
        flag: &AtomicBool,
        include_copies: bool,
    ) -> Result<MusicAlbumCoverage> {
        let cancelled = || {
            if flag.load(Ordering::Relaxed) {
                Err(crate::AppError::new(
                    "cancelled",
                    "Album coverage verification was cancelled.",
                ))
            } else {
                Ok(())
            }
        };
        cancelled()?;
        // The loader validates the persisted catalog identity and rejects an
        // endpoint switch. No network query mutates the reviewed track snapshot.
        let target = acquisition::load_target(self, target_id)?;
        let endpoint = acquisition::target_endpoint(self, target_id)?;
        let endpoint = endpoint_key(&endpoint);
        let expected_tracks = target.release.track_count.filter(|count| *count > 0);
        let mut warnings = BTreeSet::new();
        if expected_tracks.is_none() {
            warnings.insert("catalog_total_unknown".to_owned());
        }
        if !target.tracks_complete {
            warnings.insert("catalog_incomplete".to_owned());
        }

        let mut ids = BTreeSet::new();
        let mut positions = BTreeSet::new();
        let mut catalog_valid = !target.tracks.is_empty();
        let mut tracks = Vec::new();
        let mut indices = BTreeMap::new();
        for track in &target.tracks {
            let valid = track.disc_number > 0
                && track.position > 0
                && ids.insert(track.id.clone())
                && positions.insert((track.disc_number, track.position));
            catalog_valid &= valid;
            if !valid {
                continue;
            }
            indices.insert(
                (track.id.clone(), track.disc_number, track.position),
                tracks.len(),
            );
            tracks.push(MusicTrackCoverage {
                track_id: track.id.clone(),
                disc_number: track.disc_number,
                position: track.position,
                title: track.title.clone(),
                present: false,
                destinations: Vec::new(),
            });
        }
        // Catalog positions must describe contiguous physical tracks within
        // each disc. A missing catalog row cannot be masked by enough receipts.
        let mut discs: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for &(disc, position) in &positions {
            discs.entry(disc).or_default().push(position);
        }
        for (index, (&disc, positions)) in discs.iter().enumerate() {
            catalog_valid &= disc == index as u32 + 1
                && positions
                    .iter()
                    .enumerate()
                    .all(|(index, position)| *position == index as u32 + 1);
        }
        if let Some(discs_expected) = target.release.disc_count {
            catalog_valid &= discs_expected > 0 && discs.len() == discs_expected as usize;
        }
        if !catalog_valid {
            warnings.insert("catalog_invalid".to_owned());
        }
        let catalog_complete = target.tracks_complete
            && catalog_valid
            && expected_tracks.is_some_and(|expected| expected as usize == tracks.len());
        if !catalog_complete {
            warnings.insert("catalog_incomplete".to_owned());
        }

        // Bound memory and receipt verification even for a library containing
        // many duplicate publications. One current proof per track suffices.
        let records = destinations(self, &target.release.id)?;
        let destination_limit = records.len() > DESTINATION_LIMIT;
        if destination_limit {
            warnings.insert("destination_limit".to_owned());
        }
        for record in records.into_iter().take(DESTINATION_LIMIT) {
            cancelled()?;
            let trusted = match organization::trusted_destination(self, &record.id) {
                Ok(trusted) => trusted,
                Err(_) => {
                    warnings.insert("destination_unverified".to_owned());
                    continue;
                }
            };
            let identity = &trusted.source.binding.candidate;
            if identity.album.id != target.album.id
                || identity.release.id != target.release.id
                || endpoint.is_none()
                || endpoint_key(&trusted.source.endpoint) != endpoint
            {
                continue;
            }
            let Some(&index) = indices.get(&(
                identity.track.id.clone(),
                identity.track.disc_number,
                identity.track.position,
            )) else {
                continue;
            };
            // Subscription upgrades compare every verified copy. The manual
            // coverage view needs only one proof per distinct track.
            if tracks[index].present && !include_copies {
                continue;
            }
            if let Err(error) = tagging::verify_current_destination(self, &trusted, flag) {
                if error.code == "cancelled" {
                    return Err(error);
                }
                warnings.insert("destination_unverified".to_owned());
                continue;
            }
            tracks[index].destinations.push(MusicCoverageDestination {
                destination_id: record.id,
                path: record.path,
            });
            tracks[index].present = true;
        }
        for track in &mut tracks {
            track.destinations.sort_by(|left, right| {
                left.path
                    .cmp(&right.path)
                    .then_with(|| left.destination_id.cmp(&right.destination_id))
            });
        }
        tracks.sort_by(|left, right| {
            (left.disc_number, left.position, &left.track_id).cmp(&(
                right.disc_number,
                right.position,
                &right.track_id,
            ))
        });
        let present_tracks = tracks.iter().filter(|track| track.present).count() as u32;
        let missing_tracks = tracks.len() as u32 - present_tracks;
        cancelled()?;
        Ok(MusicAlbumCoverage {
            target_id: target.id,
            album_id: target.album.id,
            release_id: target.release.id,
            checked_at: now(),
            expected_tracks,
            present_tracks,
            missing_tracks,
            catalog_complete,
            complete: catalog_complete && missing_tracks == 0 && !destination_limit,
            tracks,
            warnings: warnings.into_iter().collect(),
        })
    }
}
