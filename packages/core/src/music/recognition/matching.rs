//! Pure ordinary-file album matching. Catalog fetching and durable publication
//! belong to the caller; manual-review diagnostics are not automatic gates.
use crate::{
    music::{
        audio::{AudioEvidenceSource, AudioReadStatus, AudioTagKey, AudioWarningCode},
        library::{blocks_automatic_music, MusicLibraryFile},
        metadata::MusicContributorRole,
        MusicAlbumDetails, MusicTrack,
    },
    AppError, Result,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use unicode_casefold::UnicodeCaseFold;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

#[derive(Clone)]
pub(super) struct BatchHints {
    pub release_id: Option<String>,
    pub group_id: Option<String>,
    pub album: Option<String>,
    pub artist: Option<String>,
    pub titles: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) struct RankedEdition {
    pub edition_index: usize,
    pub score: f64,
    /// Catalog indices in the input file order.
    pub tracks: Vec<usize>,
}

pub(super) struct BatchMatch {
    pub winner: Option<RankedEdition>,
    pub ambiguous: bool,
    pub candidates: Vec<RankedEdition>,
}

fn conflict() -> AppError {
    AppError::new("music_batch_conflict", "The selected music files contain conflicting or insufficient album evidence. Select one album and review its tags.")
}

fn key(text: &str) -> String {
    let text: String = text
        .nfkd()
        .case_fold()
        .filter(|c| c.is_alphanumeric() && !is_combining_mark(*c))
        .collect();
    zhconv::zhconv(&text, zhconv::Variant::ZhHans)
}

fn title_key(text: &str) -> String {
    let normalized = key(text);
    if normalized.is_empty() {
        text.nfkc()
            .case_fold()
            .filter(|c| !c.is_whitespace())
            .collect()
    } else {
        normalized
    }
}

fn tags(file: &MusicLibraryFile, field: AudioTagKey) -> Vec<String> {
    let mut seen = BTreeSet::new();
    file.evidence
        .tags
        .iter()
        .filter(|tag| {
            tag.key == field
                && matches!(
                    tag.source,
                    AudioEvidenceSource::Tag | AudioEvidenceSource::Cue
                )
        })
        .flat_map(|tag| &tag.values)
        .map(|value| {
            // Native PERFORMER tags preserve credits as "Name (instrument)".
            // This syntax belongs to this field, never to general artist names.
            if field == AudioTagKey::Performers && value.ends_with(')') {
                if let Some((name, role)) = value.rsplit_once(" (") {
                    if !name.is_empty()
                        && role.len() > 1
                        && !role[..role.len() - 1].contains(['(', ')'])
                    {
                        return name.to_owned();
                    }
                }
            }
            value.clone()
        })
        .filter(|value| seen.insert(title_key(value)))
        .collect()
}

fn performer_role(value: &str) -> (&str, &str) {
    if value.ends_with(')') {
        if let Some((name, role)) = value.rsplit_once(" (") {
            if !name.is_empty() && role.len() > 1 && !role[..role.len() - 1].contains(['(', ')']) {
                return (&role[..role.len() - 1], name);
            }
        }
    }
    ("performer", value)
}

fn usable(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    !lower.is_empty()
        && ![
            "unknown",
            "unknown artist",
            "unknown album",
            "untitled",
            "未知",
            "未知艺术家",
            "未知专辑",
        ]
        .contains(&lower.as_str())
        && !lower.contains('\u{fffd}')
        && !lower.contains("http://")
        && !lower.contains("https://")
        && !lower.contains("www.")
}

fn title(file: &MusicLibraryFile) -> Option<String> {
    let values = tags(file, AudioTagKey::Title);
    if values.len() != 1 || !usable(&values[0]) {
        return None;
    }
    let value = &values[0];
    let lower = value.to_lowercase();
    let placeholder = ["track", "audio", "音轨", "曲目"].iter().any(|prefix| {
        lower.strip_prefix(prefix).is_some_and(|suffix| {
            suffix
                .chars()
                .all(|c| c.is_ascii_digit() || c.is_whitespace() || "._-".contains(c))
        })
    });
    if placeholder
        || (value.len() > 1
            && value.starts_with('0')
            && value.chars().all(|c| c.is_ascii_digit())
            && file.evidence.identity.recording_ids.is_empty())
    {
        None
    } else {
        Some(value.clone())
    }
}

fn common(values: impl Iterator<Item = String>) -> Result<Option<String>> {
    let mut unique = BTreeMap::new();
    for value in values.filter(|value| usable(value)) {
        unique.entry(title_key(&value)).or_insert(value);
    }
    if unique.len() > 1 {
        Err(conflict())
    } else {
        Ok(unique.into_values().next())
    }
}

pub(super) fn hints(files: &[MusicLibraryFile]) -> Result<BatchHints> {
    collect_hints(files, false)
}

pub(super) fn hints_for_target(files: &[MusicLibraryFile]) -> Result<BatchHints> {
    collect_hints(files, true)
}

fn collect_hints(files: &[MusicLibraryFile], explicit_target: bool) -> Result<BatchHints> {
    if files.is_empty()
        || files.iter().any(|file| {
            !matches!(
                file.evidence.status,
                AudioReadStatus::Read | AudioReadStatus::Partial
            ) || file.evidence.properties.is_none()
                || file.evidence.warnings.iter().any(|warning| {
                    blocks_automatic_music(&file.evidence, warning.code)
                        || warning.code == AudioWarningCode::TagLimit
                })
                || tags(file, AudioTagKey::Title).len() > 1
                || tags(file, AudioTagKey::Version).len() > 1
        })
    {
        return Err(conflict());
    }
    let release_id = common(
        files
            .iter()
            .flat_map(|file| file.evidence.identity.release_ids.clone()),
    )?;
    let group_id = common(
        files
            .iter()
            .flat_map(|file| file.evidence.identity.release_group_ids.clone()),
    )?;
    if files.len() < 2
        && release_id.is_none()
        && group_id.is_none()
        && (!explicit_target
            || files.iter().any(|file| {
                title(file).is_none()
                    || tags(file, AudioTagKey::Album).is_empty()
                    || tags(file, AudioTagKey::Artists).is_empty()
                    || duration(file).is_none()
            }))
    {
        return Err(conflict());
    }
    // Multiple album-artist credits within a file form one credit, whereas
    // different album credits across the selected scope indicate mixed albums.
    let album = common(files.iter().flat_map(|file| tags(file, AudioTagKey::Album)))?;
    let artist = common(files.iter().filter_map(|file| {
        let artists = tags(file, AudioTagKey::AlbumArtists);
        (!artists.is_empty()).then(|| artists.join(" / "))
    }))?;
    let artist = artist.or_else(|| {
        let mut votes: BTreeMap<String, (usize, String)> = BTreeMap::new();
        for file in files {
            if let Some(artist) = tags(file, AudioTagKey::Artists)
                .into_iter()
                .find(|v| usable(v))
            {
                let vote = votes.entry(key(&artist)).or_insert((0, artist));
                vote.0 += 1;
            }
        }
        let threshold = 2.max(files.len() / 2);
        let mut winners = votes
            .into_values()
            .filter(|(count, _)| *count >= threshold)
            .collect::<Vec<_>>();
        winners.sort_by_key(|candidate| std::cmp::Reverse(candidate.0));
        if winners.len() == 1
            || winners
                .first()
                .zip(winners.get(1))
                .is_some_and(|(a, b)| a.0 > b.0)
        {
            winners.into_iter().next().map(|(_, name)| name)
        } else {
            None
        }
    });
    let mut seen = BTreeSet::new();
    let titles = files
        .iter()
        .filter_map(title)
        .filter(|name| seen.insert(title_key(name)))
        .take(3)
        .collect();
    Ok(BatchHints {
        release_id,
        group_id,
        album,
        artist,
        titles,
    })
}

fn collective(name: &str) -> bool {
    [
        "Various Artists",
        "Various",
        "VA",
        "群星",
        "众艺人",
        "眾藝人",
    ]
    .iter()
    .any(|other| key(other) == key(name))
}

fn artist_matches(observed: &str, candidates: &[String]) -> bool {
    candidates.iter().any(|candidate| {
        key(candidate) == key(observed) || (collective(candidate) && collective(observed))
    }) || (candidates.len() > 1 && key(observed) == key(&candidates.join(" / ")))
}

fn track_artists(track: &MusicTrack) -> Vec<String> {
    let mut artists = track
        .artist_names
        .clone()
        .unwrap_or_else(|| vec![track.artist_name.clone()]);
    if artists.iter().any(|artist| !collective(artist)) {
        artists.retain(|artist| !collective(artist));
    }
    artists
}

fn roles_match(file: &MusicLibraryFile, track: &MusicTrack) -> bool {
    for (tag, role) in [
        (AudioTagKey::Composers, MusicContributorRole::Composer),
        (AudioTagKey::Conductors, MusicContributorRole::Conductor),
        (AudioTagKey::Performers, MusicContributorRole::Performer),
    ] {
        let observed = tags(file, tag);
        let actual = track
            .metadata
            .as_ref()
            .map(|m| {
                m.contributors
                    .iter()
                    .filter(|c| c.role == role)
                    .map(|c| c.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !observed.is_empty()
            && !actual.is_empty()
            && !observed.iter().any(|name| artist_matches(name, &actual))
        {
            return false;
        }
    }
    // A source missing an instrument role is unknown. An explicit same-role
    // credit naming a different musician is a conflict, even if this musician
    // appears elsewhere in the performance under another instrument.
    for value in file
        .evidence
        .tags
        .iter()
        .filter(|tag| tag.key == AudioTagKey::Performers && tag.source == AudioEvidenceSource::Tag)
        .flat_map(|tag| &tag.values)
    {
        let (role, name) = performer_role(value);
        let actual = track
            .metadata
            .as_ref()
            .map(|m| {
                m.contributors
                    .iter()
                    .filter(|c| {
                        c.role == MusicContributorRole::Performer
                            && (role == "performer" && c.attributes.is_empty()
                                || c.attributes
                                    .iter()
                                    .any(|attribute| key(attribute) == key(role))
                                || key(&c.attributes.join(", ")) == key(role))
                    })
                    .map(|c| c.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !actual.is_empty() && !artist_matches(name, &actual) {
            return false;
        }
    }
    let observed = tags(file, AudioTagKey::Conductors)
        .into_iter()
        .chain(tags(file, AudioTagKey::Performers))
        .collect::<Vec<_>>();
    let actual = track
        .metadata
        .as_ref()
        .map(|m| {
            m.contributors
                .iter()
                .filter(|c| c.role != MusicContributorRole::Composer)
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut performances = track_artists(track);
    performances.extend(actual);
    if !observed
        .iter()
        .all(|name| artist_matches(name, &performances))
    {
        return false;
    }
    true
}

fn duration(file: &MusicLibraryFile) -> Option<f64> {
    file.evidence
        .properties
        .as_ref()?
        .duration_ms
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|ms| ms / 1000.0)
}

fn isrc(text: &str) -> Option<String> {
    let mut value: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(char::to_uppercase)
        .collect();
    if !crate::music::metadata::valid_isrc(&value) && value.starts_with("ISRC") {
        value = value[4..].trim_start_matches(':').to_owned();
    }
    crate::music::metadata::valid_isrc(&value).then_some(value)
}

fn versions(text: &str) -> BTreeSet<&'static str> {
    let lower: String = text.nfkc().case_fold().collect();
    let words = lower
        .split(|c: char| !c.is_alphanumeric())
        .collect::<Vec<_>>();
    [
        (
            "live",
            &["live"][..],
            &["现场", "現場", "演唱会", "演唱會"][..],
        ),
        ("remix", &["remix", "remixed"], &["混音"]),
        (
            "instrumental",
            &["instrumental", "karaoke"],
            &["伴奏", "纯音乐", "純音樂"],
        ),
        (
            "acoustic",
            &["acoustic", "unplugged"],
            &["不插电", "不插電"],
        ),
        ("demo", &["demo"], &[]),
        (
            "rerecorded",
            &["rerecorded", "rerecording"],
            &[
                "taylor's version",
                "taylor’s version",
                "re-record",
                "重录",
                "重錄",
            ],
        ),
    ]
    .into_iter()
    .filter(|(_, tokens, phrases)| {
        tokens.iter().any(|token| words.contains(token))
            || phrases.iter().any(|phrase| lower.contains(phrase))
    })
    .map(|(name, _, _)| name)
    .collect()
}

fn base_title(text: &str) -> String {
    // Strip only recognized version annotations; unknown subtitles remain part
    // of the work identity. Exact alignment keeps the full version text.
    let mut value = text.to_owned();
    for (open, close) in [('(', ')'), ('[', ']'), ('（', '）'), ('【', '】')] {
        if value.ends_with(close) {
            if let Some((prefix, suffix)) = value.rsplit_once(open) {
                if !versions(suffix).is_empty() {
                    value = prefix.trim().to_owned();
                }
            }
        }
    }
    value
}

fn version_matches(observed: &str, candidate: &str) -> bool {
    static YEARS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?:19|20)[0-9]{2}").unwrap());
    let years = |value: &str| {
        YEARS
            .find_iter(value)
            .map(|m| m.as_str().to_owned())
            .collect::<BTreeSet<_>>()
    };
    let local = years(observed);
    let remote = years(candidate);
    static DATES: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"((?:19|20)[0-9]{2})(?:[-./]|年)\s*([0-9]{1,2})(?:[-./]|月)\s*([0-9]{1,2})日?",
        )
        .unwrap()
    });
    let dates = |value: &str| {
        DATES
            .captures_iter(value)
            .filter_map(|c| {
                chrono::NaiveDate::from_ymd_opt(
                    c[1].parse().ok()?,
                    c[2].parse().ok()?,
                    c[3].parse().ok()?,
                )
            })
            .collect::<BTreeSet<_>>()
    };
    let local_dates = dates(observed);
    let remote_dates = dates(candidate);
    versions(observed) == versions(candidate)
        && !(local.len() == 1 && remote.len() == 1 && local != remote)
        && !(local_dates.len() == 1 && remote_dates.len() == 1 && local_dates != remote_dates)
}

fn album_key(text: &str) -> String {
    static EDITION: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)[\[(（【][^\])）】]*(?:deluxe|expanded|special|limited|anniversary|remaster(?:ed)?|豪华版|典藏版|纪念版|重制版|周年版)[^\])）】]*[\])）】]").unwrap()
    });
    static DISC: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)[\s._-]*(?:cd|disc|disk)\s*[0-9]+$").unwrap());
    title_key(&DISC.replace(&EDITION.replace_all(text, ""), ""))
}

fn pair(file: &MusicLibraryFile, edition: &MusicAlbumDetails, track: &MusicTrack) -> u32 {
    let Some(release) = edition.selected_release.as_ref() else {
        return 0;
    };
    let ids = &file.evidence.identity;
    if ids.release_ids.iter().any(|id| id != &release.id)
        || ids
            .release_group_ids
            .iter()
            .any(|id| id != &edition.album.id)
        || ids.release_track_ids.iter().any(|id| id != &track.id)
        || track
            .recording_id
            .as_ref()
            .is_some_and(|id| ids.recording_ids.iter().any(|local| local != id))
        || !roles_match(file, track)
    {
        return 0;
    }
    let artists = track_artists(track);
    let observed = tags(file, AudioTagKey::Artists)
        .into_iter()
        .filter(|name| usable(name))
        .collect::<Vec<_>>();
    let performers = track
        .metadata
        .as_ref()
        .map(|m| {
            m.contributors
                .iter()
                .filter(|c| c.role != MusicContributorRole::Composer)
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let local_composers = tags(file, AudioTagKey::Composers);
    let remote_composers = track
        .metadata
        .as_ref()
        .map(|m| {
            m.contributors
                .iter()
                .filter(|c| c.role == MusicContributorRole::Composer)
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let local_performers = tags(file, AudioTagKey::Conductors)
        .into_iter()
        .chain(tags(file, AudioTagKey::Performers))
        .collect::<Vec<_>>();
    let composer_credit = !observed.is_empty()
        && observed.iter().all(|name| {
            artist_matches(name, &local_composers) || artist_matches(name, &remote_composers)
        });
    // Explicit identity can explain a composer-as-artist credit convention.
    // A separate composer/performer tag cannot explain an unrelated singer
    // credit, even when the edition or recording identity itself is known.
    let known_credit_identity = composer_credit
        && (!local_composers.is_empty() || !local_performers.is_empty())
        && (ids.release_ids.contains(&release.id)
            || track
                .recording_id
                .as_ref()
                .is_some_and(|id| ids.recording_ids.contains(id)));
    let direct_artist_match = observed
        .iter()
        .any(|name| artist_matches(name, &artists) || artist_matches(name, &performers));
    let classical_match = composer_credit
        && !local_performers.is_empty()
        && local_composers
            .iter()
            .any(|name| artist_matches(name, &remote_composers))
        && local_performers
            .iter()
            .any(|name| artist_matches(name, &artists) || artist_matches(name, &performers));
    if !observed.is_empty()
        && !artists.is_empty()
        && !(known_credit_identity
            || classical_match
            || (direct_artist_match
                && (!composer_credit
                    || !local_performers.is_empty()
                    || performers.is_empty()
                    || observed
                        .iter()
                        .any(|name| artist_matches(name, &performers)))))
    {
        return 0;
    }
    let local_isrcs = tags(file, AudioTagKey::Isrc)
        .iter()
        .filter_map(|v| isrc(v))
        .collect::<BTreeSet<_>>();
    let remote_isrcs = track
        .metadata
        .as_ref()
        .map(|m| {
            m.isrcs
                .iter()
                .filter_map(|v| isrc(v))
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    if !local_isrcs.is_empty() && !remote_isrcs.is_empty() && local_isrcs.is_disjoint(&remote_isrcs)
    {
        return 0;
    }
    let identity = ids.release_track_ids.iter().any(|id| id == &track.id)
        || track
            .recording_id
            .as_ref()
            .is_some_and(|id| ids.recording_ids.contains(id))
        || !local_isrcs.is_disjoint(&remote_isrcs);
    let mut close = false;
    if let Some((local, remote)) =
        duration(file).zip(track.length_seconds.filter(|v| *v > 0).map(f64::from))
    {
        let delta = (local - remote).abs();
        let longest = local.max(remote);
        if delta > 10f64.max(longest * 0.08) {
            return 0;
        }
        close = delta <= 3f64.max(8f64.min(longest * 0.025));
    }
    let local_title = title(file);
    let explicit_version = tags(file, AudioTagKey::Version);
    let title_match = local_title.as_ref().is_some_and(|name| {
        let declared_version = format!("{} {}", name, explicit_version.join(" "));
        if !explicit_version.is_empty() && !version_matches(&declared_version, &track.title) {
            return false;
        }
        title_key(name) == title_key(&track.title)
            || (!explicit_version.is_empty()
                && title_key(&base_title(name)) == title_key(&base_title(&track.title))
                && version_matches(
                    &format!("{} {}", name, explicit_version.join(" ")),
                    &track.title,
                ))
    });
    if !identity && !title_match && local_title.is_some() {
        return 0;
    }
    // No track can be identified from its numeric slot alone.
    if !identity && !title_match && !close {
        return 0;
    }
    let position = file.evidence.track.numbers.len() == 1
        && file.evidence.track.numbers[0] == track.position
        && (file.evidence.disc.numbers.is_empty()
            || (file.evidence.disc.numbers.len() == 1
                && file.evidence.disc.numbers[0] == track.disc_number));
    u32::from(identity) * 1000
        + u32::from(title_match) * 60
        + u32::from(position) * 30
        + u32::from(close) * 20
}

fn unique_best(values: impl Iterator<Item = (usize, u32)>) -> Option<usize> {
    let mut best = None;
    let mut score = 0;
    let mut tied = false;
    for (index, value) in values {
        if value > score {
            best = Some(index);
            score = value;
            tied = false;
        } else if value > 0 && value == score {
            tied = true;
        }
    }
    if tied {
        None
    } else {
        best
    }
}

fn alignment(files: &[MusicLibraryFile], edition: &MusicAlbumDetails) -> Option<Vec<usize>> {
    let scores = files
        .iter()
        .map(|file| {
            edition
                .tracks
                .iter()
                .map(|track| pair(file, edition, track))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let mut mapping = vec![None; files.len()];
    let mut used = BTreeSet::new();
    loop {
        let mut accepted = Vec::new();
        for local in 0..files.len() {
            if mapping[local].is_some() {
                continue;
            }
            let choice = unique_best(
                scores[local]
                    .iter()
                    .enumerate()
                    .filter(|(remote, _)| !used.contains(remote))
                    .map(|(remote, score)| (remote, *score)),
            );
            if let Some(remote) = choice {
                if unique_best(
                    (0..files.len())
                        .filter(|index| mapping[*index].is_none())
                        .map(|index| (index, scores[index][remote])),
                ) == Some(local)
                {
                    accepted.push((local, remote));
                }
            }
        }
        if accepted.is_empty() {
            break;
        }
        for (local, remote) in accepted {
            mapping[local] = Some(remote);
            used.insert(remote);
        }
    }
    mapping.into_iter().collect()
}

// Ratcliff/Obershelp matching blocks.
fn similarity(left: &str, right: &str) -> f64 {
    fn matching(a: &[char], b: &[char], popular: &BTreeSet<char>) -> usize {
        let mut best = (0, 0, 0);
        let mut previous = vec![0; b.len() + 1];
        for (i, x) in a.iter().enumerate() {
            let mut current = vec![0; b.len() + 1];
            for (j, y) in b.iter().enumerate() {
                if x == y && !popular.contains(y) {
                    current[j + 1] = previous[j] + 1;
                    if current[j + 1] > best.2 {
                        best = (
                            i + 1 - current[j + 1],
                            j + 1 - current[j + 1],
                            current[j + 1],
                        );
                    }
                }
            }
            previous = current;
        }
        let (mut i, mut j, mut n) = best;
        // SequenceMatcher's automatic popular-character heuristic excludes
        // anchors, then extends genuine blocks through those characters.
        while i > 0 && j > 0 && a[i - 1] == b[j - 1] {
            i -= 1;
            j -= 1;
            n += 1;
        }
        while i + n < a.len() && j + n < b.len() && a[i + n] == b[j + n] {
            n += 1;
        }
        if n == 0 {
            0
        } else {
            n + matching(&a[..i], &b[..j], popular) + matching(&a[i + n..], &b[j + n..], popular)
        }
    }
    let a = key(left).chars().collect::<Vec<_>>();
    let b = key(right).chars().collect::<Vec<_>>();
    let mut counts = BTreeMap::new();
    for c in &b {
        *counts.entry(*c).or_insert(0usize) += 1;
    }
    let popular = counts
        .into_iter()
        .filter(|(_, count)| b.len() >= 200 && *count > b.len() / 100 + 1)
        .map(|(c, _)| c)
        .collect();
    if a.is_empty() || b.is_empty() {
        0.0
    } else {
        2.0 * matching(&a, &b, &popular) as f64 / (a.len() + b.len()) as f64
    }
}

fn content(edition: &MusicAlbumDetails) -> (String, Vec<(u32, u32, String)>) {
    let mut tracks = edition
        .tracks
        .iter()
        .map(|track| {
            (
                track.disc_number,
                track.position,
                track
                    .recording_id
                    .clone()
                    .unwrap_or_else(|| track.id.clone()),
            )
        })
        .collect::<Vec<_>>();
    tracks.sort();
    (edition.album.id.clone(), tracks)
}

pub(super) fn evaluate(
    files: &[MusicLibraryFile],
    hints: &BatchHints,
    editions: &[MusicAlbumDetails],
) -> BatchMatch {
    let mut candidates = Vec::new();
    for (edition_index, edition) in editions.iter().enumerate() {
        let Some(release) = edition.selected_release.as_ref() else {
            continue;
        };
        let mut ids = BTreeSet::new();
        let mut positions = BTreeSet::new();
        let catalog_valid = edition.tracks.iter().all(|track| {
            !track.id.is_empty()
                && track.disc_number > 0
                && track.position > 0
                && ids.insert(&track.id)
                && positions.insert((track.disc_number, track.position))
        });
        if !edition.tracks_complete
            || !catalog_valid
            || edition.tracks.is_empty()
            || files.is_empty()
            || edition.release_id.as_ref() != Some(&release.id)
            || hints
                .release_id
                .as_ref()
                .is_some_and(|id| id != &release.id)
            || hints
                .group_id
                .as_ref()
                .is_some_and(|id| id != &edition.album.id)
        {
            continue;
        }
        let title_sim = hints
            .album
            .as_ref()
            .map(|album| similarity(album, &release.title))
            .unwrap_or(0.0);
        if hints.album.as_ref().is_some_and(|album| {
            (!versions(album).is_empty() || !versions(&release.title).is_empty())
                && !version_matches(album, &release.title)
        }) {
            continue;
        }
        if hints.album.as_ref().is_some_and(|album| {
            let normalized = album_key(album);
            title_sim < 0.7 && (normalized.is_empty() || normalized != album_key(&release.title))
        }) {
            continue;
        }
        let artists = release
            .artist_names
            .clone()
            .unwrap_or_else(|| release.artist_name.clone().into_iter().collect());
        let Some(tracks) = alignment(files, edition) else {
            continue;
        };
        let artist_match = hints.artist.as_ref().is_some_and(|artist| {
            artist_matches(artist, &artists)
                || files.iter().zip(&tracks).any(|(file, index)| {
                    let local_composers = tags(file, AudioTagKey::Composers);
                    let local_performers = tags(file, AudioTagKey::Conductors)
                        .into_iter()
                        .chain(tags(file, AudioTagKey::Performers))
                        .collect::<Vec<_>>();
                    let track = &edition.tracks[*index];
                    let remote_composers = track
                        .metadata
                        .as_ref()
                        .map(|m| {
                            m.contributors
                                .iter()
                                .filter(|c| c.role == MusicContributorRole::Composer)
                                .map(|c| c.name.clone())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    let remote_performers = track
                        .metadata
                        .as_ref()
                        .map(|m| {
                            m.contributors
                                .iter()
                                .filter(|c| c.role != MusicContributorRole::Composer)
                                .map(|c| c.name.clone())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    !local_composers.is_empty()
                        && !local_performers.is_empty()
                        && artist_matches(artist, &local_composers)
                        && artist_matches(artist, &remote_composers)
                        && local_performers
                            .iter()
                            .any(|name| artist_matches(name, &remote_performers))
                })
        });
        if hints.artist.is_some() && !artist_match {
            continue;
        }
        let comparable = files
            .iter()
            .zip(&tracks)
            .filter_map(|(file, index)| {
                duration(file).zip(
                    edition.tracks[*index]
                        .length_seconds
                        .filter(|v| *v > 0)
                        .map(f64::from),
                )
            })
            .collect::<Vec<_>>();
        if hints.release_id.is_none()
            && ((files.iter().all(|file| title(file).is_none()) && comparable.is_empty())
                || (hints.album.is_none() && files.len() < 2))
        {
            continue;
        }
        let unique_year = |field| {
            let years = files
                .iter()
                .flat_map(|file| tags(file, field))
                .filter(|date| crate::music::metadata::valid_date(date))
                .map(|date| date[..4].to_owned())
                .collect::<BTreeSet<_>>();
            (years.len() == 1)
                .then(|| years.into_iter().next())
                .flatten()
        };
        let original_year = unique_year(AudioTagKey::OriginalDate);
        let year = original_year
            .clone()
            .or_else(|| unique_year(AudioTagKey::Date));
        let year_match = year.as_ref().is_some_and(|year| {
            edition
                .album
                .release_date
                .as_ref()
                .is_some_and(|date| date.starts_with(year))
                || (original_year.is_none()
                    && release
                        .date
                        .as_ref()
                        .is_some_and(|date| date.starts_with(year)))
        });
        let durations = comparable
            .iter()
            .map(|(a, b)| 1.0 - (a - b).abs() / a.max(*b))
            .sum::<f64>()
            / files.len() as f64;
        let score = (40.0
            + 25.0 * title_sim
            + 15.0 * f64::from(u8::from(artist_match))
            + (if year.is_some() { 10.0 } else { 15.0 }) * durations
            + if year_match { 5.0 } else { 0.0 }
            + if files.len() == edition.tracks.len() {
                5.0
            } else {
                0.0
            }
            + if hints.release_id.is_some() {
                40.0
            } else {
                0.0
            })
        .min(100.0);
        candidates.push(RankedEdition {
            edition_index,
            score,
            tracks,
        });
    }
    candidates.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.edition_index.cmp(&b.edition_index))
    });
    let mut ambiguous = false;
    let winner = candidates
        .first()
        .filter(|best| best.score >= 60.0)
        .and_then(|best| {
            ambiguous = candidates.iter().skip(1).any(|other| {
                best.score - other.score <= 5.0
                    && content(&editions[best.edition_index])
                        != content(&editions[other.edition_index])
            });
            (!ambiguous).then(|| best.clone())
        });
    BatchMatch {
        winner,
        ambiguous,
        candidates,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/music/recognition/matching.rs"]
mod tests;
