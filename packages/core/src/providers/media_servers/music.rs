//! Server-reported music metadata. These claims do not prove local stream bytes,
//! track receipt ownership or an exact edition when the provider omits its IDs.
use super::{array, id, invalid, optional_id, path, text};
use crate::{models::*, Result};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

fn bounded_number(value: &Value, maximum: u32) -> Result<Option<u32>> {
    if value.is_null() {
        return Ok(None);
    }
    let parsed = super::number(value).ok_or_else(invalid)?;
    if parsed > maximum {
        return Err(invalid());
    }
    Ok(Some(parsed))
}

fn positive(value: &Value, maximum: u32) -> Result<Option<u32>> {
    Ok(bounded_number(value, maximum)?.filter(|value| *value > 0))
}

fn album_count(value: &Value) -> Result<Option<u32>> {
    let mut count = None;
    for key in [
        "ChildCount",
        "child_count",
        "SongCount",
        "songCount",
        "song_count",
        "TrackCount",
        "trackCount",
        "track_count",
        "LeafCount",
        "leafCount",
    ] {
        if let Some(candidate) = bounded_number(&value[key], super::MAX_ITEMS)? {
            if count.is_some_and(|known| known != candidate) {
                // Conflicting projections cannot establish album availability.
                return Err(invalid());
            }
            count = Some(candidate);
        }
    }
    Ok(count)
}

fn names(value: &Value, key: &str) -> Result<Vec<String>> {
    let mut result = Vec::new();
    for entry in array(value, key, 64)? {
        let name = match entry {
            Value::String(name) if name.len() <= 2000 => name.clone(),
            Value::Object(_) => {
                // Jellyfin/Emby versions return strings or NameGuidPair entries
                // for Artists/AlbumArtists. An ID alone cannot supply a name.
                let primary = text(entry, "Name", 2000)?;
                let alternate = text(entry, "name", 2000)?;
                if !primary.trim().is_empty()
                    && !alternate.trim().is_empty()
                    && primary.trim() != alternate.trim()
                {
                    return Err(invalid());
                }
                if primary.trim().is_empty() {
                    alternate
                } else {
                    primary
                }
            }
            Value::Null => continue,
            _ => return Err(invalid()),
        };
        append_name(&mut result, name);
    }
    Ok(result)
}

fn append_name(result: &mut Vec<String>, name: String) {
    let name = name.trim();
    if !name.is_empty() && !result.iter().any(|known| known == name) {
        result.push(name.to_owned());
    }
}

fn mbid(value: &str) -> Result<String> {
    let parsed = uuid::Uuid::parse_str(value).map_err(|_| invalid())?;
    if value.len() != 36
        || parsed.is_nil()
        || parsed.hyphenated().to_string() != value.to_ascii_lowercase()
    {
        return Err(invalid());
    }
    Ok(parsed.hyphenated().to_string())
}

#[derive(Default)]
struct Ids(BTreeMap<&'static str, BTreeSet<String>>);
impl Ids {
    fn add(&mut self, kind: &'static str, value: &str) -> Result<()> {
        if value.is_empty() {
            return Ok(());
        }
        self.0.entry(kind).or_default().insert(mbid(value)?);
        if self.0[kind].len() > 1 {
            return Err(invalid());
        }
        Ok(())
    }

    fn get(&self, kind: &str) -> Option<String> {
        self.0.get(kind).and_then(|values| values.first()).cloned()
    }
}

fn music_ids(value: &Value, plex: bool) -> Result<Ids> {
    let mut ids = Ids::default();
    if let Some(provider_ids) = value.get("ProviderIds").filter(|value| !value.is_null()) {
        let provider_ids = provider_ids
            .as_object()
            .filter(|ids| ids.len() <= 128)
            .ok_or_else(invalid)?;
        for (key, value) in provider_ids {
            let kind = match key.to_ascii_lowercase().as_str() {
                "musicbrainzalbum" | "musicbrainzrelease" => "release",
                "musicbrainzreleasegroup" => "release-group",
                // Jellyfin/Emby MusicBrainzTrack is a recording MBID, not a
                // release-track MBID; never count it as an edition track ID.
                "musicbrainztrack" | "musicbrainzrecording" => "recording",
                "musicbrainzreleasetrack" => "release-track",
                _ => continue,
            };
            if !value.is_null() {
                ids.add(kind, value.as_str().ok_or_else(invalid)?)?;
            }
        }
    }
    if plex {
        let mut guids = array(value, "Guid", 32)?
            .iter()
            .map(|guid| text(guid, "id", 2048))
            .collect::<Result<Vec<_>>>()?;
        let legacy = text(value, "guid", 2048)?;
        if !legacy.is_empty() {
            guids.push(legacy);
        }
        for guid in guids {
            let lower = guid.to_ascii_lowercase();
            // Bare `mbid://UUID` values are ambiguous across Plex music agents.
            // Only an explicit entity path supplies a trustworthy ID meaning.
            for kind in ["release", "release-group", "recording", "release-track"] {
                for prefix in [
                    format!("mbid://{kind}/"),
                    format!("musicbrainz://{kind}/"),
                    format!("https://musicbrainz.org/{kind}/"),
                    format!("http://musicbrainz.org/{kind}/"),
                ] {
                    if lower.starts_with(prefix.as_str()) {
                        let value = guid[prefix.len()..]
                            .split(['?', '#'])
                            .next()
                            .unwrap_or_default();
                        ids.add(kind, value)?;
                    }
                }
            }
        }
    }
    Ok(ids)
}

fn codec(value: &Value, key: &str) -> Result<String> {
    Ok(text(value, key, 64)?.trim().to_ascii_lowercase())
}

fn push_audio(result: &mut Vec<ServerAudioProperties>, facts: ServerAudioProperties) -> Result<()> {
    if facts.codec.is_empty()
        && facts.sample_rate_hz.is_none()
        && facts.bit_depth.is_none()
        && facts.bitrate_bps.is_none()
        && facts.channels.is_none()
    {
        return Ok(());
    }
    if !result.iter().any(|known| {
        known.codec == facts.codec
            && known.sample_rate_hz == facts.sample_rate_hz
            && known.bit_depth == facts.bit_depth
            && known.bitrate_bps == facts.bitrate_bps
            && known.channels == facts.channels
    }) {
        if result.len() >= 64 {
            return Err(invalid());
        }
        result.push(facts);
    }
    Ok(())
}

fn jellyfin_audio(value: &Value, result: &mut Vec<ServerAudioProperties>) -> Result<()> {
    for stream in array(value, "MediaStreams", 128)? {
        if stream["Type"]
            .as_str()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("Audio"))
        {
            push_audio(
                result,
                ServerAudioProperties {
                    codec: codec(stream, "Codec")?,
                    sample_rate_hz: positive(&stream["SampleRate"], 50_000_000)?,
                    bit_depth: positive(&stream["BitDepth"], 64)?,
                    bitrate_bps: positive(&stream["BitRate"], 1_000_000_000)?,
                    channels: positive(&stream["Channels"], 256)?,
                },
            )?;
        }
    }
    Ok(())
}

fn plex_audio(
    value: &Value,
    result: &mut Vec<ServerAudioProperties>,
    paths: &mut Vec<String>,
) -> Result<()> {
    for media in array(value, "Media", 64)? {
        let media_codec = codec(media, "audioCodec")?;
        let channels = positive(&media["audioChannels"], 256)?;
        // Plex expresses audio-only Media/Stream bitrate in kilobits/second.
        let bitrate = positive(&media["bitrate"], 1_000_000)?.map(|rate| rate * 1000);
        let mut streams = false;
        for part in array(media, "Part", 64)? {
            if let Some(file) = path(&part["file"]) {
                paths.push(file);
            }
            for stream in array(part, "Stream", 128)? {
                if super::number(&stream["streamType"]) != Some(2) {
                    continue;
                }
                streams = true;
                let stream_codec = codec(stream, "codec")?;
                push_audio(
                    result,
                    ServerAudioProperties {
                        codec: if stream_codec.is_empty() {
                            media_codec.clone()
                        } else {
                            stream_codec
                        },
                        sample_rate_hz: positive(&stream["samplingRate"], 50_000_000)?,
                        bit_depth: positive(&stream["bitDepth"], 64)?,
                        bitrate_bps: positive(&stream["bitrate"], 1_000_000)?
                            .map(|rate| rate * 1000)
                            .or(bitrate),
                        channels: positive(&stream["channels"], 256)?.or(channels),
                    },
                )?;
            }
        }
        if !streams {
            push_audio(
                result,
                ServerAudioProperties {
                    codec: media_codec,
                    sample_rate_hz: None,
                    bit_depth: None,
                    bitrate_bps: bitrate,
                    channels,
                },
            )?;
        }
    }
    Ok(())
}

pub(super) fn item(value: &Value, library: &ServerLibrary, plex: bool) -> Result<ServerMedia> {
    let kind = match value[if plex { "type" } else { "Type" }].as_str() {
        Some("album") if plex => "album",
        Some("track") if plex => "track",
        Some("MusicAlbum") if !plex => "album",
        Some("Audio") if !plex => "track",
        _ => return Err(invalid()),
    };
    let title = text(value, if plex { "title" } else { "Name" }, 2000)?;
    if title.trim().is_empty() {
        return Err(invalid());
    }
    let mut metadata = ServerMusicMetadata {
        album_id: if kind == "track" {
            if plex {
                optional_id(value, "parentRatingKey")?
            } else {
                optional_id(value, "AlbumId")?.or(optional_id(value, "ParentId")?)
            }
        } else {
            None
        },
        album_title: if kind == "album" {
            title.clone()
        } else {
            text(value, if plex { "parentTitle" } else { "Album" }, 2000)?
        },
        artists: Vec::new(),
        album_artists: Vec::new(),
        track_count: if kind == "album" {
            album_count(value)?
        } else {
            None
        },
        disc: if kind == "track" {
            positive(
                &value[if plex {
                    "parentIndex"
                } else {
                    "ParentIndexNumber"
                }],
                1000,
            )?
        } else {
            None
        },
        position: if kind == "track" {
            positive(
                &value[if plex { "index" } else { "IndexNumber" }],
                super::MAX_ITEMS,
            )?
        } else {
            None
        },
        release_id: None,
        release_group_id: None,
        recording_id: None,
        release_track_id: None,
        audio: Vec::new(),
    };
    let mut paths = Vec::new();
    if plex {
        let artist = text(
            value,
            if kind == "album" {
                "parentTitle"
            } else {
                "grandparentTitle"
            },
            2000,
        )?;
        append_name(&mut metadata.artists, artist.clone());
        append_name(&mut metadata.album_artists, artist);
        for location in array(value, "Location", 64)? {
            if let Some(location) = path(&location["path"]) {
                paths.push(location);
            }
        }
        plex_audio(value, &mut metadata.audio, &mut paths)?;
    } else {
        metadata.artists = names(value, "Artists")?;
        for name in names(value, "ArtistItems")? {
            append_name(&mut metadata.artists, name);
        }
        metadata.album_artists = names(value, "AlbumArtists")?;
        append_name(
            &mut metadata.album_artists,
            text(value, "AlbumArtist", 2000)?,
        );
        if let Some(location) = path(&value["Path"]) {
            paths.push(location);
        }
        jellyfin_audio(value, &mut metadata.audio)?;
        for source in array(value, "MediaSources", 64)? {
            if let Some(location) = path(&source["Path"]) {
                paths.push(location);
            }
            jellyfin_audio(source, &mut metadata.audio)?;
        }
    }
    let ids = music_ids(value, plex)?;
    metadata.release_id = ids.get("release");
    metadata.release_group_id = ids.get("release-group");
    metadata.recording_id = ids.get("recording");
    metadata.release_track_id = ids.get("release-track");
    paths.sort();
    paths.dedup();
    if value["IsVirtualItem"].as_bool() == Some(true)
        || value["LocationType"].as_str() == Some("Virtual")
    {
        paths.clear();
        // A virtual album may still advertise a catalog ChildCount. It does
        // not report an available album for title/artist/count presence rules.
        metadata.track_count = None;
    }
    Ok(ServerMedia {
        id: id(value, if plex { "ratingKey" } else { "Id" })?,
        library_id: library.id.clone(),
        kind: kind.into(),
        title,
        year: bounded_number(&value[if plex { "year" } else { "ProductionYear" }], 9999)?
            .map(|year| year.to_string())
            .unwrap_or_default(),
        overview: text(value, if plex { "summary" } else { "Overview" }, 100_000)?,
        tmdb_id: None,
        episode_tmdb_id: None,
        imdb_id: None,
        series_id: None,
        series_title: String::new(),
        season: None,
        episodes: Vec::new(),
        paths,
        recognition: ReleaseRecognition::default(),
        music: Some(metadata),
    })
}
