use super::*;

fn normalized(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn values(file: &MusicLibraryFile, key: AudioTagKey) -> Vec<String> {
    let mut result = Vec::new();
    for value in file
        .evidence
        .tags
        .iter()
        .filter(|tag| tag.key == key)
        .flat_map(|tag| &tag.values)
    {
        if !result.contains(value) {
            result.push(value.clone());
        }
    }
    result
}

fn diagnostic(
    field: MusicRecognitionField,
    observed: Vec<String>,
    candidate: Vec<String>,
) -> MusicRecognitionDiagnostic {
    let status = if observed.is_empty() || candidate.is_empty() {
        MusicRecognitionStatus::Unknown
    } else if observed.iter().all(|value| {
        candidate
            .iter()
            .any(|other| normalized(value) == normalized(other))
    }) {
        MusicRecognitionStatus::Match
    } else {
        MusicRecognitionStatus::Conflict
    };
    MusicRecognitionDiagnostic {
        field,
        status,
        observed,
        candidate,
    }
}

fn version(title: &str) -> Vec<String> {
    let markers = [
        "live",
        "remix",
        "remixed",
        "remaster",
        "remastered",
        "demo",
        "acoustic",
        "instrumental",
        "mono",
        "stereo",
        "edit",
        "version",
        "mix",
    ];
    for (opening, closing) in [('(', ')'), ('[', ']')] {
        if title.ends_with(closing) {
            if let Some((_, suffix)) = title.rsplit_once(opening) {
                let suffix = suffix.trim_end_matches(closing).trim();
                if normalized(suffix)
                    .split(|character: char| !character.is_alphanumeric())
                    .any(|word| markers.contains(&word))
                {
                    return vec![suffix.to_string()];
                }
            }
        }
    }
    Vec::new()
}

fn duration_conflict(observed_ms: f64, catalog_ms: f64) -> bool {
    (observed_ms - catalog_ms).abs() > (catalog_ms * 0.08).max(10_000.0)
}

pub(super) fn compare(
    file: &MusicLibraryFile,
    selected: &MusicRecognitionCandidate,
    complete: bool,
) -> Vec<MusicRecognitionDiagnostic> {
    use MusicRecognitionField as F;
    let track = &selected.track;
    let mut result = vec![
        diagnostic(
            F::RecordingId,
            values(file, AudioTagKey::RecordingId),
            track.recording_id.iter().cloned().collect(),
        ),
        diagnostic(
            F::ReleaseTrackId,
            values(file, AudioTagKey::ReleaseTrackId),
            vec![track.id.clone()],
        ),
        diagnostic(
            F::ReleaseId,
            values(file, AudioTagKey::ReleaseId),
            vec![selected.release.id.clone()],
        ),
        diagnostic(
            F::ReleaseGroupId,
            values(file, AudioTagKey::ReleaseGroupId),
            vec![selected.album.id.clone()],
        ),
        diagnostic(
            F::Title,
            values(file, AudioTagKey::Title),
            vec![track.title.clone()],
        ),
        diagnostic(
            F::Album,
            values(file, AudioTagKey::Album),
            vec![selected.release.title.clone()],
        ),
        diagnostic(
            F::Track,
            file.evidence
                .track
                .numbers
                .iter()
                .map(ToString::to_string)
                .collect(),
            vec![track.position.to_string()],
        ),
        diagnostic(
            F::Disc,
            file.evidence
                .disc
                .numbers
                .iter()
                .map(ToString::to_string)
                .collect(),
            vec![track.disc_number.to_string()],
        ),
    ];
    let artists = values(file, AudioTagKey::Artists);
    let mut artist = diagnostic(
        F::Artist,
        artists.clone(),
        track.artist_names.clone().unwrap_or_else(|| {
            (!track.artist_name.is_empty())
                .then(|| track.artist_name.clone())
                .into_iter()
                .collect()
        }),
    );
    let observed_artists: HashSet<_> = artists.iter().map(|name| normalized(name)).collect();
    let candidate_artists: HashSet<_> = artist
        .candidate
        .iter()
        .map(|name| normalized(name))
        .collect();
    if !artists.is_empty()
        && (observed_artists == candidate_artists
            || (artists.len() == 1 && normalized(&artists[0]) == normalized(&track.artist_name)))
    {
        artist.status = MusicRecognitionStatus::Match;
    } else if !artists.is_empty() && !artist.candidate.is_empty() {
        artist.status = MusicRecognitionStatus::Conflict;
    }
    result.push(artist);
    let titles = values(file, AudioTagKey::Title);
    let mut observed_version = values(file, AudioTagKey::Version);
    for title in &titles {
        for value in version(title) {
            if !observed_version
                .iter()
                .any(|existing| normalized(existing) == normalized(&value))
            {
                observed_version.push(value);
            }
        }
    }
    let candidate_version = version(&track.title);
    let mut version_diagnostic = diagnostic(
        F::Version,
        observed_version.clone(),
        candidate_version.clone(),
    );
    if !observed_version.is_empty() && candidate_version.is_empty() {
        version_diagnostic.candidate = vec![track.title.clone()];
        version_diagnostic.status = MusicRecognitionStatus::Conflict;
    } else if observed_version.is_empty() && !candidate_version.is_empty() && !titles.is_empty() {
        version_diagnostic.observed = titles;
        version_diagnostic.status = MusicRecognitionStatus::Conflict;
    }
    result.push(version_diagnostic);
    let measured = file
        .evidence
        .properties
        .as_ref()
        .and_then(|properties| properties.duration_ms)
        .filter(|value| value.is_finite() && *value >= 0.0);
    let catalog = track
        .length_seconds
        .map(|seconds| f64::from(seconds) * 1000.0);
    let mut duration = diagnostic(
        F::Duration,
        measured
            .map(|value| format!("{value} ms"))
            .into_iter()
            .collect(),
        catalog
            .map(|value| format!("{value} ms"))
            .into_iter()
            .collect(),
    );
    if let (Some(observed), Some(candidate)) = (measured, catalog) {
        duration.status = if duration_conflict(observed, candidate) {
            MusicRecognitionStatus::Conflict
        } else {
            MusicRecognitionStatus::Match
        };
    }
    result.push(duration);
    let readable = matches!(
        file.evidence.status,
        AudioReadStatus::Read | AudioReadStatus::Partial
    ) && file.evidence.properties.is_some()
        && !file
            .evidence
            .warnings
            .iter()
            .any(|warning| blocks_automatic_music(&file.evidence, warning.code));
    result.push(MusicRecognitionDiagnostic {
        field: F::Stream,
        status: if readable {
            MusicRecognitionStatus::Match
        } else {
            MusicRecognitionStatus::Conflict
        },
        observed: vec![format!("{:?}", file.evidence.status).to_lowercase()],
        candidate: vec!["readable_audio".into()],
    });
    result.push(MusicRecognitionDiagnostic {
        field: F::Tracklist,
        status: if complete {
            MusicRecognitionStatus::Match
        } else {
            MusicRecognitionStatus::Conflict
        },
        observed: Vec::new(),
        candidate: vec![if complete { "complete" } else { "incomplete" }.into()],
    });
    result
}

pub(super) fn compare_cue(
    file: &MusicLibraryFile,
    cue: &AudioCueTrack,
    performer: Option<&str>,
    selected: &MusicRecognitionCandidate,
    complete: bool,
) -> Vec<MusicRecognitionDiagnostic> {
    use MusicRecognitionField as F;
    let track = &selected.track;
    let artist = performer
        .map(|value| vec![value.to_owned()])
        .unwrap_or_default();
    let mut result = vec![
        diagnostic(F::Title, vec![cue.title.clone()], vec![track.title.clone()]),
        diagnostic(
            F::Artist,
            artist,
            track
                .artist_names
                .clone()
                .unwrap_or_else(|| vec![track.artist_name.clone()]),
        ),
        diagnostic(
            F::Track,
            vec![cue.number.to_string()],
            vec![track.position.to_string()],
        ),
    ];
    let cue_isrc = cue
        .isrc
        .as_ref()
        .map(|value| vec![value.clone()])
        .unwrap_or_default();
    let catalog_isrc = track
        .metadata
        .as_ref()
        .map(|metadata| metadata.isrcs.clone())
        .unwrap_or_default();
    if !cue_isrc.is_empty() && !catalog_isrc.is_empty() {
        result.push(diagnostic(F::Isrc, cue_isrc, catalog_isrc));
    }
    let observed = cue
        .duration_frames
        .map(|frames| f64::from(frames) / 75.0 * 1000.0);
    let catalog = track
        .length_seconds
        .map(|seconds| f64::from(seconds) * 1000.0);
    let mut duration = diagnostic(
        F::Duration,
        observed
            .map(|value| format!("{value} ms"))
            .into_iter()
            .collect(),
        catalog
            .map(|value| format!("{value} ms"))
            .into_iter()
            .collect(),
    );
    if let (Some(observed), Some(candidate)) = (observed, catalog) {
        duration.status = if duration_conflict(observed, candidate) {
            MusicRecognitionStatus::Conflict
        } else {
            MusicRecognitionStatus::Match
        };
    }
    result.push(duration);
    let readable = file.evidence.properties.is_some();
    result.push(MusicRecognitionDiagnostic {
        field: F::Stream,
        status: if readable {
            MusicRecognitionStatus::Match
        } else {
            MusicRecognitionStatus::Conflict
        },
        observed: vec![format!("{:?}", file.evidence.status).to_lowercase()],
        candidate: vec!["readable_audio".into()],
    });
    result.push(MusicRecognitionDiagnostic {
        field: F::Tracklist,
        status: if complete {
            MusicRecognitionStatus::Match
        } else {
            MusicRecognitionStatus::Conflict
        },
        observed: Vec::new(),
        candidate: vec![if complete { "complete" } else { "incomplete" }.into()],
    });
    result
}

pub(super) fn can_confirm(diagnostics: &[MusicRecognitionDiagnostic]) -> bool {
    !diagnostics.iter().any(|item| {
        matches!(
            item.field,
            MusicRecognitionField::Duration | MusicRecognitionField::Stream
        ) && item.status == MusicRecognitionStatus::Conflict
    })
}

pub(super) fn correction_required(diagnostics: &[MusicRecognitionDiagnostic]) -> bool {
    diagnostics.iter().any(|item| {
        item.status == MusicRecognitionStatus::Conflict
            && !matches!(
                item.field,
                MusicRecognitionField::Tracklist
                    | MusicRecognitionField::Stream
                    | MusicRecognitionField::Duration
            )
    })
}

pub(super) fn identity_conflict(diagnostics: &[MusicRecognitionDiagnostic]) -> bool {
    diagnostics.iter().any(|item| {
        matches!(
            item.field,
            MusicRecognitionField::RecordingId
                | MusicRecognitionField::ReleaseTrackId
                | MusicRecognitionField::ReleaseId
                | MusicRecognitionField::ReleaseGroupId
        ) && item.status == MusicRecognitionStatus::Conflict
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/music/recognition/diagnostics.rs"]
mod tests;
