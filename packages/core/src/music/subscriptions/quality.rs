//! Measured album quality from current, verified organization artifacts.
//! Immutable source stream properties remain valid after a verified tag rewrite:
//! the writer preserves audio payload, and the original download may be gone.
use crate::{
    music::{
        acquisition::{self, MusicAudioPolicy, MusicAudioQuality, MusicResourceAudioFacts},
        audio::{AudioCodec, AudioContainer, AudioEvidenceSource, AudioProperties, AudioQuality},
        coverage::MusicAlbumCoverage,
        organization, tagging,
    },
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicSubscriptionQuality {
    pub measured_tracks: u32,
    pub unknown_tracks: u32,
    pub lowest_score: Option<u32>,
    /// Highest measured score across all verified copies, including copies in
    /// formats the current policy excludes, for conservative upgrade guards.
    pub highest_score: Option<u32>,
    /// Every distinct covered track has a current measured proof meeting policy.
    /// Catalog completeness is separately established by album coverage.
    pub policy_satisfied: bool,
}

fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(AppError::new(
            "cancelled",
            "Music quality verification was cancelled.",
        ))
    } else {
        Ok(())
    }
}

/// Convert reader measurements directly, without interpreting listing text.
/// Missing optional facts remain unknown and policy evaluation fails closed
/// whenever the corresponding minimum is configured.
pub(crate) fn measured_facts(properties: &AudioProperties) -> MusicResourceAudioFacts {
    if properties.source != AudioEvidenceSource::Stream {
        return MusicResourceAudioFacts::default();
    }
    let mut facts = MusicResourceAudioFacts {
        codecs: vec![match (properties.container, properties.codec) {
            (_, AudioCodec::Flac) => "flac",
            (_, AudioCodec::Mp3) => "mp3",
            (_, AudioCodec::Aac) => "aac",
            (_, AudioCodec::Alac) => "alac",
            (AudioContainer::Wav, AudioCodec::Pcm) => "wav",
            (AudioContainer::Aiff, AudioCodec::Pcm) => "aiff",
            (_, AudioCodec::Pcm) => "pcm",
            (_, AudioCodec::Vorbis) => "ogg",
            (_, AudioCodec::Opus) => "opus",
            (_, AudioCodec::Ape) => "ape",
            (_, AudioCodec::Dsd) => "dsd",
        }
        .into()],
        lossless: properties.lossless,
        sample_rate_hz: properties.sample_rate.filter(|value| *value > 0),
        bit_depth: properties
            .bit_depth
            .filter(|value| *value > 0)
            .map(u32::from),
        bitrate_bps: properties.bitrate_bps.filter(|value| *value > 0),
        quality: properties.quality.map(|quality| match quality {
            AudioQuality::Hires => MusicAudioQuality::Hires,
            AudioQuality::Lossless => MusicAudioQuality::Lossless,
            AudioQuality::Lossy => MusicAudioQuality::Lossy,
        }),
        ..Default::default()
    };
    facts.quality_score = acquisition::quality_score(&facts);
    facts
}

pub(crate) fn evaluate(
    engine: &Engine,
    coverage: &MusicAlbumCoverage,
    policy: &MusicAudioPolicy,
    flag: &AtomicBool,
) -> Result<MusicSubscriptionQuality> {
    cancelled(flag)?;
    acquisition::policy::validate(policy)?;
    let target = acquisition::load_target(engine, &coverage.target_id)?;
    if target.album.id != coverage.album_id || target.release.id != coverage.release_id {
        return Err(AppError::new(
            "music_acquisition_changed",
            "The covered album identity changed before quality verification.",
        ));
    }
    let endpoint_key = |value: &str| {
        url::Url::parse(value)
            .ok()
            .map(|url| url.as_str().trim_end_matches('/').to_string())
    };
    let endpoint = endpoint_key(&acquisition::target_endpoint(engine, &coverage.target_id)?);
    // Group duplicate rows as well as duplicate publications: a release-track
    // contributes once, and any trustworthy publication can provide its proof.
    let mut tracks = BTreeMap::new();
    for track in &coverage.tracks {
        tracks
            .entry(&track.track_id)
            .or_insert_with(Vec::new)
            .push(track);
    }
    let mut result = MusicSubscriptionQuality {
        measured_tracks: 0,
        unknown_tracks: 0,
        lowest_score: None,
        highest_score: None,
        policy_satisfied: !tracks.is_empty(),
    };
    for rows in tracks.values() {
        cancelled(flag)?;
        let mut best: Option<(bool, u32)> = None;
        let mut highest = 0;
        for track in rows.iter().filter(|track| track.present) {
            for destination in &track.destinations {
                cancelled(flag)?;
                let trusted =
                    match organization::trusted_destination(engine, &destination.destination_id) {
                        Ok(trusted) => trusted,
                        Err(_) => continue,
                    };
                let selected = &trusted.source.binding.candidate;
                if trusted.record.path != destination.path
                    || endpoint.is_none()
                    || endpoint_key(&trusted.source.endpoint) != endpoint
                    || selected.album.id != coverage.album_id
                    || selected.release.id != coverage.release_id
                    || selected.track.id != track.track_id
                    || selected.track.disc_number != track.disc_number
                    || selected.track.position != track.position
                {
                    continue;
                }
                if let Err(error) = tagging::verify_current_destination(engine, &trusted, flag) {
                    cancelled(flag)?;
                    if error.code == "cancelled" {
                        return Err(error);
                    }
                    continue;
                }
                cancelled(flag)?;
                let Some(properties) = &trusted.source.file.evidence.properties else {
                    continue;
                };
                let facts = measured_facts(properties);
                if facts.quality.is_none() || facts.quality_score == 0 {
                    continue;
                }
                let accepted = acquisition::policy::evaluate(policy, &facts).accepted;
                highest = highest.max(facts.quality_score);
                // A policy-compliant copy is preferred to a higher-scoring copy
                // in a disallowed format. No copies are counted more than once.
                let proof = (accepted, facts.quality_score);
                if best.is_none_or(|current| proof > current) {
                    best = Some(proof);
                }
            }
        }
        if let Some((accepted, score)) = best {
            result.measured_tracks += 1;
            result.lowest_score = Some(
                result
                    .lowest_score
                    .map_or(score, |current| current.min(score)),
            );
            result.highest_score = Some(
                result
                    .highest_score
                    .map_or(highest, |current| current.max(highest)),
            );
            result.policy_satisfied &= accepted;
        } else {
            result.unknown_tracks += 1;
            result.policy_satisfied = false;
        }
    }
    cancelled(flag)?;
    Ok(result)
}

#[cfg(test)]
#[path = "../../../tests/unit/music/subscriptions/quality.rs"]
mod tests;
