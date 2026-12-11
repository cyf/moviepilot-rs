use super::{failure, MusicTagChange, MusicTagPolicy};
use crate::{music::recognition::MusicFileBinding, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Expected {
    pub fields: BTreeMap<String, Vec<String>>,
    pub performers: Vec<(String, String)>,
}

pub(super) fn expected(binding: &MusicFileBinding) -> Result<Expected> {
    let candidate = &binding.candidate;
    expected_track(&candidate.track, &candidate.release, &candidate.album.id)
}

pub(super) fn expected_track(
    track: &crate::music::MusicTrack,
    release: &crate::music::MusicRelease,
    album_id: &str,
) -> Result<Expected> {
    let mut fields: BTreeMap<String, Vec<String>> = BTreeMap::new();
    fields.insert("title".into(), vec![track.title.clone()]);
    fields.insert(
        "artists".into(),
        track
            .artist_names
            .clone()
            .unwrap_or_else(|| vec![track.artist_name.clone()]),
    );
    fields.insert("album".into(), vec![release.title.clone()]);
    if let Some(artists) = &release.artist_names {
        fields.insert("album_artists".into(), artists.clone());
    } else if let Some(artist) = &release.artist_name {
        fields.insert("album_artists".into(), vec![artist.clone()]);
    }
    if let Some(date) = &release.date {
        fields.insert("date".into(), vec![date.clone()]);
    }
    if track.position > 0 {
        fields.insert("track_number".into(), vec![track.position.to_string()]);
    }
    if track.disc_number > 0 {
        fields.insert("disc_number".into(), vec![track.disc_number.to_string()]);
    }
    if let Some(total) = release.disc_count {
        fields.insert("disc_total".into(), vec![total.to_string()]);
    }
    fields.insert("musicbrainz_release_id".into(), vec![release.id.clone()]);
    fields.insert(
        "musicbrainz_release_group_id".into(),
        vec![album_id.to_owned()],
    );
    fields.insert(
        "musicbrainz_release_track_id".into(),
        vec![track.id.clone()],
    );
    if let Some(recording) = &track.recording_id {
        fields.insert("musicbrainz_recording_id".into(), vec![recording.clone()]);
    }
    let mut performers = Vec::new();
    if let Some(metadata) = &track.metadata {
        if let Some(total) = metadata.total_tracks {
            fields.insert("track_total".into(), vec![total.to_string()]);
        }
        if let Some(date) = &metadata.original_date {
            fields.insert("original_date".into(), vec![date.clone()]);
        }
        if !metadata.isrcs.is_empty() {
            fields.insert("isrcs".into(), metadata.isrcs.clone());
        }
        for contributor in &metadata.contributors {
            use crate::music::MusicContributorRole;
            let field = match contributor.role {
                MusicContributorRole::Composer => "composers",
                MusicContributorRole::Conductor => "conductors",
                MusicContributorRole::Orchestra => "orchestras",
                MusicContributorRole::Performer => "performers",
            };
            let display = if contributor.attributes.is_empty() {
                contributor.name.clone()
            } else {
                format!(
                    "{} ({})",
                    contributor.name,
                    contributor.attributes.join(", ")
                )
            };
            fields.entry(field.into()).or_default().push(display);
            if field == "performers" {
                performers.push((
                    if contributor.attributes.is_empty() {
                        "performer".into()
                    } else {
                        contributor.attributes.join(", ")
                    },
                    contributor.name.clone(),
                ));
            }
        }
    }
    validate(fields, performers)
}

pub(super) fn validate(
    mut fields: BTreeMap<String, Vec<String>>,
    performers: Vec<(String, String)>,
) -> Result<Expected> {
    for values in fields.values_mut() {
        values.retain(|value| !value.trim().is_empty());
        if values.len() > 128
            || values
                .iter()
                .any(|v| v.len() > 2048 || v.chars().any(char::is_control))
        {
            return Err(failure("music_tagging_metadata"));
        }
        let mut seen = std::collections::HashSet::new();
        values.retain(|value| seen.insert(value.clone()));
    }
    fields.retain(|_, values| !values.is_empty());
    for (field, values) in &fields {
        if field.starts_with("musicbrainz_")
            && values.iter().any(|v| uuid::Uuid::parse_str(v).is_err())
        {
            return Err(failure("music_tagging_metadata"));
        }
        if matches!(field.as_str(), "date" | "original_date")
            && values
                .iter()
                .any(|v| !crate::music::metadata::valid_date(v))
        {
            return Err(failure("music_tagging_metadata"));
        }
        if field == "isrcs"
            && values
                .iter()
                .any(|v| !crate::music::metadata::valid_isrc(v))
        {
            return Err(failure("music_tagging_metadata"));
        }
        if matches!(
            field.as_str(),
            "track_number" | "track_total" | "disc_number" | "disc_total"
        ) && values
            .iter()
            .any(|v| v.parse::<u32>().map_or(true, |n| !(1..=65535).contains(&n)))
        {
            return Err(failure("music_tagging_metadata"));
        }
    }
    for (number, total) in [
        ("track_number", "track_total"),
        ("disc_number", "disc_total"),
    ] {
        if let (Some(number), Some(total)) = (fields.get(number), fields.get(total)) {
            if number[0].parse::<u32>().unwrap_or(0) > total[0].parse::<u32>().unwrap_or(0) {
                return Err(failure("music_tagging_metadata"));
            }
        }
    }
    Ok(Expected { fields, performers })
}

pub(super) fn changes(
    current: &BTreeMap<String, Vec<String>>,
    expected: &Expected,
    policy: MusicTagPolicy,
) -> Vec<MusicTagChange> {
    if policy == MusicTagPolicy::Skip {
        return Vec::new();
    }
    expected
        .fields
        .iter()
        .filter_map(|(field, after)| {
            let before = current.get(field).cloned().unwrap_or_default();
            if policy == MusicTagPolicy::MissingOnly && before.iter().any(|v| !v.trim().is_empty())
            {
                return None;
            }
            let mut left = before.clone();
            let mut right = after.clone();
            left.sort();
            right.sort();
            if left == right {
                return None;
            }
            if matches!(field.as_str(), "date" | "original_date")
                && before.len() == 1
                && after.len() == 1
                && after[0].len() == 4
                && before[0].starts_with(&format!("{}-", after[0]))
            {
                return None;
            }
            Some(MusicTagChange {
                field: field.clone(),
                before,
                after: after.clone(),
            })
        })
        .collect()
}

pub(super) fn aliases(field: &str) -> &'static [&'static str] {
    match field {
        "title" => &["TITLE"],
        "artists" => &["ARTIST"],
        "album" => &["ALBUM"],
        "album_artists" => &["ALBUMARTIST", "ALBUM ARTIST"],
        "date" => &["DATE", "YEAR"],
        "original_date" => &["ORIGINALDATE", "ORIGINALYEAR"],
        "track_number" => &["TRACKNUMBER"],
        "track_total" => &["TRACKTOTAL", "TOTALTRACKS"],
        "disc_number" => &["DISCNUMBER"],
        "disc_total" => &["DISCTOTAL", "TOTALDISCS"],
        "isrcs" => &["ISRC"],
        "musicbrainz_recording_id" => &["MUSICBRAINZ_TRACKID"],
        "musicbrainz_release_id" => &["MUSICBRAINZ_ALBUMID"],
        "musicbrainz_release_group_id" => &["MUSICBRAINZ_RELEASEGROUPID"],
        "musicbrainz_release_track_id" => &["MUSICBRAINZ_RELEASETRACKID"],
        "composers" => &["COMPOSER"],
        "conductors" => &["CONDUCTOR"],
        "orchestras" => &["ORCHESTRA", "ENSEMBLE"],
        "performers" => &["PERFORMER"],
        _ => &[],
    }
}

pub(super) const FIELDS: &[&str] = &[
    "title",
    "artists",
    "album",
    "album_artists",
    "date",
    "original_date",
    "track_number",
    "track_total",
    "disc_number",
    "disc_total",
    "isrcs",
    "musicbrainz_recording_id",
    "musicbrainz_release_id",
    "musicbrainz_release_group_id",
    "musicbrainz_release_track_id",
    "composers",
    "conductors",
    "orchestras",
    "performers",
];
