//! Provider wire formats stay behind the shared media-server interface.
mod emby_account;
mod music;
pub mod playback;
mod trimemedia;
mod ugreen;
mod vyo;
use crate::{
    models::*,
    providers::{checked, endpoint, get, MediaServerProvider},
    recognize, AppError, Result,
};
use async_trait::async_trait;
pub use emby_account::{EmbyAccount, EmbyAccountKind};
use md5::{Digest, Md5};
use reqwest::{Client, Response};
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::Mutex;
pub use trimemedia::TrimeMedia;
pub use ugreen::Ugreen;
pub use vyo::Vyo;

pub struct Jellyfin {
    pub client: Client,
    pub base: String,
    pub key: String,
}
pub struct Plex {
    pub client: Client,
    pub base: String,
    pub key: String,
}
/// Kodi's JSON-RPC media-library adapter. The credential is supplied as
/// `username:password` by the settings form and is never persisted here.
pub struct Kodi {
    pub client: Client,
    pub base: String,
    pub username: String,
    pub password: String,
}

/// Navidrome's Subsonic-compatible API is modeled as a music-only server.
/// Album and song snapshots are cached for one synchronization so paging does
/// not refetch or reorder the remote catalog between pages.
pub struct Navidrome {
    pub client: Client,
    pub base: String,
    pub username: String,
    pub password: String,
    pub(crate) catalog: Arc<Mutex<HashMap<String, NavidromeCatalog>>>,
}

#[derive(Clone)]
pub(crate) struct NavidromeCatalog {
    albums: Vec<ServerMedia>,
    tracks: Vec<ServerMedia>,
}

pub const PAGE_SIZE: u32 = 200;
pub const MAX_ITEMS: u32 = 100_000;
pub struct ProviderPage {
    pub items: Vec<ServerMedia>,
    pub total: u32,
}
pub(crate) fn invalid() -> AppError {
    AppError::new("server_response", "The media server returned an invalid, changing or oversized library response. Synchronize again.")
}
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
fn web_item_url(base: &str, item_id: &str) -> Result<String> {
    if !valid_id(item_id) {
        return Err(invalid());
    }
    Ok(format!(
        "{}#!/details?id={item_id}",
        endpoint(base, "web/index.html")?
    ))
}
fn id(value: &Value, key: &str) -> Result<String> {
    let value = text(value, key, 128)?;
    if !valid_id(&value) {
        return Err(invalid());
    }
    Ok(value)
}
fn scalar_id(value: &Value) -> Result<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|id| id.to_string()))
        .filter(|id| valid_id(id))
        .ok_or_else(invalid)
}
fn text(value: &Value, key: &str, limit: usize) -> Result<String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) if s.len() <= limit => Ok(s.to_owned()),
        _ => Err(invalid()),
    }
}
fn number(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .and_then(|v| v.try_into().ok())
        .or_else(|| value.as_str()?.parse().ok())
}
fn optional_id(value: &Value, key: &str) -> Result<Option<String>> {
    if value.get(key).is_none_or(Value::is_null) {
        return Ok(None);
    }
    Ok(Some(id(value, key)?))
}
fn path(value: &Value) -> Option<String> {
    let value = value.as_str()?;
    // Do not persist token-bearing stream URLs or credentials embedded in URI paths.
    (!value.is_empty() && value.len() <= 4096 && !value.contains("://") && !value.contains('\0'))
        .then(|| value.to_owned())
}
fn array<'a>(value: &'a Value, key: &str, limit: usize) -> Result<&'a [Value]> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(rows)) if rows.len() <= limit => Ok(rows),
        _ => Err(invalid()),
    }
}
fn selectable_media_folders(folders: &[Value]) -> Result<Vec<ServerLibrary>> {
    let mut libraries = Vec::new();
    for folder in folders {
        let Ok(id) = scalar_id(&folder["Id"]) else {
            continue;
        };
        let mut locations = array(folder, "SubFolders", 64)?
            .iter()
            .filter_map(|row| path(&row["Path"]))
            .collect::<Vec<_>>();
        locations.extend(path(&folder["Path"]));
        if !locations.is_empty() {
            libraries.push(ServerLibrary {
                id,
                name: text(folder, "Name", 2048)?,
                kind: "mixed".into(),
                locations,
            });
        }
    }
    Ok(libraries)
}
async fn json(mut response: Response) -> Result<Value> {
    const LIMIT: usize = 6 * 1024 * 1024;
    if response
        .content_length()
        .is_some_and(|size| size > LIMIT as u64)
    {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > LIMIT {
            return Err(invalid());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}

fn plex_thumbnail(path: &str) -> Option<&str> {
    let (item, thumb) = path.strip_prefix("/library/metadata/")?.split_once('/')?;
    if !valid_id(item) || !(thumb == "thumb" || thumb.strip_prefix("thumb/").is_some_and(valid_id))
    {
        return None;
    }
    Some(path)
}

async fn image_bytes(
    client: &Client,
    url: &str,
    header: &str,
    token: &str,
    query: &[(&str, &str)],
) -> Result<Option<Vec<u8>>> {
    const LIMIT: usize = 8 * 1024 * 1024;
    let response = client
        .get(url)
        .header(header, token)
        .query(query)
        .send()
        .await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let mut response = checked(response).await?;
    let invalid = || {
        AppError::new(
            "artwork_invalid",
            "The media server returned oversized artwork.",
        )
    };
    if response
        .content_length()
        .is_some_and(|size| size > LIMIT as u64)
    {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > LIMIT {
            return Err(invalid());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Some(bytes))
}
fn tmdb_jellyfin(value: &Value) -> Result<Option<u32>> {
    let mut ids = std::collections::HashSet::new();
    if let Some(providers) = value.get("ProviderIds").and_then(Value::as_object) {
        for (key, value) in providers {
            if key.eq_ignore_ascii_case("tmdb") {
                if let Some(id) = number(value).filter(|id| *id > 0) {
                    ids.insert(id);
                }
            }
        }
    }
    if ids.len() > 1 {
        return Err(invalid());
    }
    Ok(ids.into_iter().next())
}
fn tmdb_plex(value: &Value) -> Result<Option<u32>> {
    let mut ids = std::collections::HashSet::new();
    for guid in array(value, "Guid", 32)?
        .iter()
        .filter_map(|value| value["id"].as_str())
        .chain(value["guid"].as_str())
    {
        for prefix in ["tmdb://", "com.plexapp.agents.themoviedb://"] {
            if let Some(value) = guid.strip_prefix(prefix) {
                if let Ok(id) = value.split('?').next().unwrap_or_default().parse::<u32>() {
                    if id > 0 {
                        ids.insert(id);
                    }
                }
            }
        }
    }
    if ids.len() > 1 {
        return Err(invalid());
    }
    Ok(ids.into_iter().next())
}

fn imdb_title_id(value: &Value, plex: bool) -> Result<Option<String>> {
    let ids = if plex {
        array(value, "Guid", 32)?
            .iter()
            .filter_map(|value| value["id"].as_str())
            .chain(value["guid"].as_str())
            .filter_map(|guid| {
                guid.strip_prefix("imdb://")
                    .or_else(|| guid.strip_prefix("com.plexapp.agents.imdb://"))
            })
            .map(|id| id.split('?').next().unwrap_or_default())
            .collect::<Vec<_>>()
    } else {
        value["ProviderIds"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| key.eq_ignore_ascii_case("imdb"))
            .filter_map(|(_, value)| value.as_str())
            .collect()
    };
    let mut valid = ids
        .into_iter()
        .filter(|id| crate::search::valid_imdb_id(id));
    let first = valid.next();
    if valid.any(|id| Some(id) != first) {
        return Err(invalid());
    }
    Ok(first.map(str::to_owned))
}
fn resolution(value: &Value) -> u32 {
    let width = number(&value["Width"])
        .or_else(|| number(&value["width"]))
        .unwrap_or(0);
    let height = number(&value["Height"])
        .or_else(|| number(&value["height"]))
        .unwrap_or(0);
    match (width, height) {
        (w, h) if w >= 7000 || h >= 4000 => 4320,
        (w, h) if w >= 3500 || h >= 1900 => 2160,
        (w, h) if w >= 1800 || h >= 1000 => 1080,
        (w, h) if w >= 1200 || h >= 700 => 720,
        (_, h) if h >= 550 => 576,
        (_, h) if h > 0 => 480,
        _ => match value["videoResolution"].as_str().unwrap_or_default() {
            "4k" => 2160,
            "1080" => 1080,
            "720" => 720,
            "576" => 576,
            "480" | "sd" => 480,
            _ => 0,
        },
    }
}
fn recognized(title: &str, paths: &[String], actual_resolution: u32) -> ReleaseRecognition {
    let mut recognized = paths
        .iter()
        .map(|path| recognize::recognize(path.rsplit(['/', '\\']).next().unwrap_or(path)))
        .max_by_key(recognize::quality_score)
        .unwrap_or_else(|| recognize::recognize(title));
    if actual_resolution > 0 {
        recognized.resolution = actual_resolution;
    }
    recognized
}
fn base_item(value: &Value, library: &ServerLibrary, plex: bool) -> Result<ServerMedia> {
    if library.kind == "music" {
        return music::item(value, library, plex);
    }
    video_item(value, &library.id, plex)
}

fn video_item(value: &Value, library_id: &str, plex: bool) -> Result<ServerMedia> {
    let kind = if plex {
        match value["type"].as_str() {
            Some("movie") => "movie",
            Some("show") => "tv",
            Some("episode") => "episode",
            _ => return Err(invalid()),
        }
    } else {
        match value["Type"].as_str() {
            Some("Movie") => "movie",
            Some("Series") => "tv",
            Some("Episode") => "episode",
            _ => return Err(invalid()),
        }
    };
    let title = text(value, if plex { "title" } else { "Name" }, 2000)?;
    if title.trim().is_empty() {
        return Err(invalid());
    }
    let mut paths = Vec::new();
    let mut quality = ReleaseRecognition::default();
    if plex {
        for media in array(value, "Media", 64)? {
            let version_paths = array(media, "Part", 64)?
                .iter()
                .filter_map(|p| path(&p["file"]))
                .collect::<Vec<_>>();
            if version_paths.is_empty() {
                continue;
            }
            let candidate = recognized(&title, &version_paths, resolution(media));
            if recognize::quality_score(&candidate) > recognize::quality_score(&quality) {
                quality = candidate;
            }
            paths.extend(version_paths);
        }
    } else {
        let primary_path = path(&value["Path"]);
        let primary_resolution = array(value, "MediaStreams", 128)?
            .iter()
            .filter(|stream| stream["Type"].as_str() == Some("Video"))
            .map(resolution)
            .max()
            .unwrap_or(0);
        for media in array(value, "MediaSources", 64)? {
            let Some(version_path) = path(&media["Path"]) else {
                continue;
            };
            let res = array(media, "MediaStreams", 128)?
                .iter()
                .filter(|stream| stream["Type"].as_str() == Some("Video"))
                .map(resolution)
                .max()
                .unwrap_or(0);
            let res = if res == 0 && primary_path.as_ref() == Some(&version_path) {
                primary_resolution
            } else {
                res
            };
            let candidate = recognized(&title, std::slice::from_ref(&version_path), res);
            if recognize::quality_score(&candidate) > recognize::quality_score(&quality) {
                quality = candidate;
            }
            paths.push(version_path);
        }
        if let Some(primary_path) = primary_path.filter(|path| !paths.contains(path)) {
            let candidate = recognized(
                &title,
                std::slice::from_ref(&primary_path),
                primary_resolution,
            );
            if recognize::quality_score(&candidate) > recognize::quality_score(&quality) {
                quality = candidate;
            }
            paths.push(primary_path);
        }
    }
    paths.sort();
    paths.dedup();
    if value["IsVirtualItem"].as_bool() == Some(true)
        || value["LocationType"].as_str() == Some("Virtual")
    {
        paths.clear();
    }
    let season = number(
        &value[if plex {
            "parentIndex"
        } else {
            "ParentIndexNumber"
        }],
    )
    .filter(|v| *v <= 99);
    let first =
        number(&value[if plex { "index" } else { "IndexNumber" }]).filter(|v| *v > 0 && *v <= 999);
    let end = if plex {
        first
    } else {
        number(&value["IndexNumberEnd"]).or(first)
    };
    let episodes = if kind == "episode" {
        match (first, end) {
            (Some(first), Some(last)) if last >= first && last <= 999 && last - first < 500 => {
                (first..=last).collect()
            }
            _ => vec![],
        }
    } else {
        vec![]
    };
    quality.season = season;
    quality.episodes = episodes.clone();
    let tmdb_id = if plex {
        tmdb_plex(value)?
    } else {
        tmdb_jellyfin(value)?
    };
    Ok(ServerMedia {
        id: id(value, if plex { "ratingKey" } else { "Id" })?,
        library_id: library_id.into(),
        kind: kind.into(),
        title,
        year: number(&value[if plex { "year" } else { "ProductionYear" }])
            .map(|y| y.to_string())
            .unwrap_or_default(),
        overview: text(value, if plex { "summary" } else { "Overview" }, 100_000)?,
        tmdb_id: tmdb_id.filter(|_| kind != "episode"),
        episode_tmdb_id: tmdb_id.filter(|_| kind == "episode"),
        imdb_id: if kind != "episode" {
            imdb_title_id(value, plex)?
        } else {
            None
        },
        series_id: if kind == "episode" {
            optional_id(
                value,
                if plex {
                    "grandparentRatingKey"
                } else {
                    "SeriesId"
                },
            )?
        } else {
            None
        },
        series_title: text(
            value,
            if plex {
                "grandparentTitle"
            } else {
                "SeriesName"
            },
            2000,
        )?,
        season,
        episodes,
        paths,
        recognition: quality,
        music: None,
    })
}
fn page(
    container: &Value,
    library: &ServerLibrary,
    offset: u32,
    plex: bool,
    episodes: bool,
) -> Result<ProviderPage> {
    let total = number(
        &container[if plex {
            "totalSize"
        } else {
            "TotalRecordCount"
        }],
    )
    .ok_or_else(invalid)?;
    let rows = array(
        container,
        if plex { "Metadata" } else { "Items" },
        PAGE_SIZE as usize,
    )?;
    if total > MAX_ITEMS
        || offset > total
        || offset + rows.len() as u32 > total
        || (offset < total && rows.is_empty())
        || (plex && number(&container["offset"]).is_some_and(|actual| actual != offset))
    {
        return Err(invalid());
    }
    let items = rows
        .iter()
        .map(|v| base_item(v, library, plex))
        .collect::<Result<Vec<_>>>()?;
    if items.iter().any(|item| {
        if library.kind == "music" {
            item.kind != if episodes { "track" } else { "album" }
        } else {
            (item.kind == "episode") != episodes
                || (library.kind == "movie" && item.kind != "movie")
        }
    }) {
        return Err(invalid());
    }
    Ok(ProviderPage { items, total })
}

fn kodi_year(value: &Value) -> String {
    number(&value["year"])
        .map(|year| year.to_string())
        .or_else(|| {
            value["premiered"]
                .as_str()
                .and_then(|date| date.get(..4))
                .filter(|year| year.chars().all(|c| c.is_ascii_digit()))
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

fn kodi_resolution(value: &Value) -> u32 {
    value["streamdetails"]["video"]
        .as_array()
        .and_then(|videos| videos.iter().map(resolution).max())
        .unwrap_or(0)
}

fn kodi_ids(value: &Value) -> Result<Option<u32>> {
    let ids = value["uniqueid"]
        .get("tmdb")
        .and_then(number)
        .filter(|id| *id > 0);
    Ok(ids)
}

fn kodi_id(value: &Value, key: &str) -> Result<String> {
    let id = number(&value[key])
        .map(|id| id.to_string())
        .or_else(|| value[key].as_str().map(str::to_owned))
        .filter(|id| valid_id(id));
    id.ok_or_else(invalid)
}

fn kodi_item(value: &Value, library: &ServerLibrary, episodes: bool) -> Result<ServerMedia> {
    let kind = if episodes {
        "episode"
    } else if library.kind == "movie" {
        "movie"
    } else {
        "tv"
    };
    let title = text(value, "title", 2000)?;
    if title.trim().is_empty() {
        return Err(invalid());
    }
    let id_key = if episodes {
        "episodeid"
    } else if kind == "movie" {
        "movieid"
    } else {
        "tvshowid"
    };
    let id = kodi_id(value, id_key)?;
    let paths = path(&value["file"]).into_iter().collect::<Vec<_>>();
    let recognition = recognized(&title, &paths, kodi_resolution(value));
    let season = number(&value["season"]).filter(|season| *season <= 99);
    let episode = number(&value["episode"]).filter(|episode| *episode > 0 && *episode <= 999);
    Ok(ServerMedia {
        id,
        library_id: library.id.clone(),
        kind: kind.into(),
        title,
        year: kodi_year(value),
        overview: text(value, "plot", 100_000)?,
        tmdb_id: if kind == "episode" {
            None
        } else {
            kodi_ids(value)?
        },
        episode_tmdb_id: if episodes { kodi_ids(value)? } else { None },
        imdb_id: if kind != "episode" {
            value["uniqueid"]["imdb"]
                .as_str()
                .filter(|id| crate::search::valid_imdb_id(id))
                .map(str::to_owned)
        } else {
            None
        },
        series_id: if episodes {
            let series = kodi_id(value, "tvshowid")?;
            Some(series)
        } else {
            None
        },
        series_title: text(value, "tvshowtitle", 2000)?,
        season,
        episodes: episode.into_iter().collect(),
        paths,
        recognition,
        music: None,
    })
}

fn kodi_page(
    value: &Value,
    library: &ServerLibrary,
    offset: u32,
    episodes: bool,
) -> Result<ProviderPage> {
    let limits = value["limits"].as_object().ok_or_else(invalid)?;
    let total = limits.get("total").and_then(number).ok_or_else(invalid)?;
    let key = if episodes {
        "episodes"
    } else if library.kind == "movie" {
        "movies"
    } else {
        "tvshows"
    };
    let rows = array(value, key, PAGE_SIZE as usize)?;
    if total > MAX_ITEMS
        || offset > total
        || offset + rows.len() as u32 > total
        || (offset < total && rows.is_empty())
    {
        return Err(invalid());
    }
    let items = rows
        .iter()
        .map(|row| kodi_item(row, library, episodes))
        .collect::<Result<Vec<_>>>()?;
    Ok(ProviderPage { items, total })
}

const NAVIDROME_PAGE_SIZE: u32 = 200;
const NAVIDROME_MAX_ALBUMS: usize = 10_000;

fn navidrome_id(value: &Value, key: &str) -> Result<String> {
    let id = number(&value[key])
        .map(|value| value.to_string())
        .or_else(|| value[key].as_str().map(str::to_owned))
        .filter(|value| valid_id(value));
    id.ok_or_else(invalid)
}

fn navidrome_rows<'a>(value: &'a Value, key: &str, limit: usize) -> Result<&'a [Value]> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(rows)) if rows.len() <= limit => Ok(rows),
        _ => Err(invalid()),
    }
}

fn navidrome_uuid(value: &Value, key: &str) -> Option<String> {
    let value = value[key].as_str()?;
    let parsed = uuid::Uuid::parse_str(value).ok()?;
    (parsed != uuid::Uuid::nil() && value.len() == 36).then(|| parsed.hyphenated().to_string())
}

fn navidrome_names(value: &Value, keys: &[&str]) -> Vec<String> {
    let mut result = Vec::new();
    for key in keys {
        if let Some(name) = value[key].as_str() {
            let name = name.trim();
            if !name.is_empty()
                && name.len() <= 2000
                && !name.chars().any(char::is_control)
                && !result.iter().any(|known| known == name)
            {
                result.push(name.to_owned());
            }
        }
    }
    result
}

fn navidrome_audio(value: &Value) -> Vec<ServerAudioProperties> {
    let codec = value["suffix"]
        .as_str()
        .or_else(|| value["contentType"].as_str())
        .unwrap_or_default()
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    let sample_rate_hz = number(&value["samplingRate"]);
    let bitrate_bps = number(&value["bitRate"]).map(|value| value.saturating_mul(1000));
    let channels = number(&value["channelCount"]);
    if codec.is_empty() && sample_rate_hz.is_none() && bitrate_bps.is_none() && channels.is_none() {
        Vec::new()
    } else {
        vec![ServerAudioProperties {
            codec,
            sample_rate_hz,
            bit_depth: number(&value["bitDepth"]),
            bitrate_bps,
            channels,
        }]
    }
}

fn navidrome_album(value: &Value, library: &ServerLibrary) -> Result<ServerMedia> {
    let id = navidrome_id(value, "id")?;
    let title = text(value, "name", 2000)?;
    if title.trim().is_empty() {
        return Err(invalid());
    }
    let artists = navidrome_names(value, &["artist", "albumArtist"]);
    let album_artists = navidrome_names(value, &["albumArtist", "artist"]);
    let music = ServerMusicMetadata {
        album_id: Some(id.clone()),
        album_title: title.clone(),
        artists,
        album_artists,
        track_count: number(&value["songCount"]).filter(|count| *count <= MAX_ITEMS),
        disc: None,
        position: None,
        release_id: navidrome_uuid(value, "mbzAlbumId"),
        release_group_id: navidrome_uuid(value, "mbzReleaseGroupId"),
        recording_id: None,
        release_track_id: None,
        audio: Vec::new(),
    };
    Ok(ServerMedia {
        id,
        library_id: library.id.clone(),
        kind: "album".into(),
        title,
        year: number(&value["year"])
            .map(|year| year.to_string())
            .unwrap_or_default(),
        overview: text(value, "description", 100_000)?,
        tmdb_id: None,
        episode_tmdb_id: None,
        imdb_id: None,
        series_id: None,
        series_title: String::new(),
        season: None,
        episodes: Vec::new(),
        paths: Vec::new(),
        recognition: ReleaseRecognition::default(),
        music: Some(music),
    })
}

fn navidrome_track(value: &Value, library: &ServerLibrary) -> Result<ServerMedia> {
    let id = navidrome_id(value, "id")?;
    let title = text(value, "title", 2000)?;
    if title.trim().is_empty() {
        return Err(invalid());
    }
    let album_id = value
        .get("albumId")
        .or_else(|| value.get("parent"))
        .and_then(|value| {
            number(value)
                .map(|value| value.to_string())
                .or_else(|| value.as_str().map(str::to_owned))
        })
        .filter(|value| valid_id(value));
    let artists = navidrome_names(value, &["artist"]);
    let album_artists = navidrome_names(value, &["albumArtist", "artist"]);
    let mut paths = Vec::new();
    if let Some(path) = path(&value["path"]) {
        paths.push(path);
    }
    let music = ServerMusicMetadata {
        album_id,
        album_title: text(value, "album", 2000)?,
        artists,
        album_artists,
        track_count: None,
        disc: number(&value["discNumber"]),
        position: number(&value["track"]),
        release_id: navidrome_uuid(value, "mbzAlbumId"),
        release_group_id: navidrome_uuid(value, "mbzReleaseGroupId"),
        recording_id: navidrome_uuid(value, "mbzRecordingId"),
        release_track_id: navidrome_uuid(value, "mbzTrackId"),
        audio: navidrome_audio(value),
    };
    Ok(ServerMedia {
        id,
        library_id: library.id.clone(),
        kind: "track".into(),
        title,
        year: number(&value["year"])
            .map(|year| year.to_string())
            .unwrap_or_default(),
        overview: text(value, "comment", 100_000)?,
        tmdb_id: None,
        episode_tmdb_id: None,
        imdb_id: None,
        series_id: None,
        series_title: String::new(),
        season: None,
        episodes: Vec::new(),
        paths,
        recognition: ReleaseRecognition::default(),
        music: Some(music),
    })
}

impl Navidrome {
    pub(crate) fn rest_base(base: &str) -> Result<String> {
        let base = base.trim_end_matches('/');
        if base.ends_with("/rest") {
            endpoint(base, "")
        } else {
            endpoint(base, "rest")
        }
    }

    async fn call(&self, method: &str, params: &[(&str, String)]) -> Result<Value> {
        let salt = uuid::Uuid::new_v4().simple().to_string();
        let token = hex::encode(Md5::digest(format!("{}{}", self.password, salt)));
        let mut request = self.client.get(endpoint(&self.base, method)?).query(&[
            ("u", self.username.as_str()),
            ("s", salt.as_str()),
            ("t", token.as_str()),
            ("v", "1.16.1"),
            ("c", "moviepilot"),
            ("f", "json"),
        ]);
        if !params.is_empty() {
            request = request.query(params);
        }
        let value = json(checked(request.send().await?).await?).await?;
        let response = value.get("subsonic-response").ok_or_else(invalid)?;
        if response["status"].as_str() != Some("ok") {
            let code = response["error"]["code"].as_u64().unwrap_or_default();
            if matches!(code, 40..=42) {
                return Err(AppError::new(
                    "authentication",
                    "Navidrome rejected the credentials. Check the username and password.",
                ));
            }
            return Err(invalid());
        }
        Ok(response.clone())
    }

    fn dashboard_item(&self, row: &Value, title_field: &str) -> Result<ServerPlaybackItem> {
        let title = text(row, title_field, 2000)?;
        if title.trim().is_empty() {
            return Err(invalid());
        }
        let base = self.base.trim_end_matches('/').trim_end_matches("/rest");
        Ok(ServerPlaybackItem {
            id: navidrome_id(row, "id")?,
            title,
            series_title: None,
            season: None,
            episode: None,
            percent: None,
            url: endpoint(base, "")?,
        })
    }

    async fn catalog(&self, library: &ServerLibrary) -> Result<NavidromeCatalog> {
        if let Some(catalog) = self.catalog.lock().await.get(&library.id).cloned() {
            return Ok(catalog);
        }
        let mut raw_albums = Vec::new();
        let mut offset = 0u32;
        loop {
            let response = self
                .call(
                    "getAlbumList2.view",
                    &[
                        ("type", "alphabetical".into()),
                        ("size", NAVIDROME_PAGE_SIZE.to_string()),
                        ("offset", offset.to_string()),
                        ("musicFolderId", library.id.clone()),
                    ],
                )
                .await?;
            let rows = navidrome_rows(
                &response["albumList2"],
                "album",
                NAVIDROME_PAGE_SIZE as usize,
            )?;
            if rows.is_empty() {
                break;
            }
            raw_albums.extend(rows.iter().cloned());
            if raw_albums.len() > NAVIDROME_MAX_ALBUMS {
                return Err(AppError::new(
                    "server_limit",
                    "Navidrome library exceeds the supported album limit.",
                ));
            }
            offset = offset.saturating_add(rows.len() as u32);
            if rows.len() < NAVIDROME_PAGE_SIZE as usize {
                break;
            }
        }
        let mut albums = Vec::with_capacity(raw_albums.len());
        let mut tracks = Vec::new();
        for raw in raw_albums {
            let response = self
                .call("getAlbum.view", &[("id", navidrome_id(&raw, "id")?)])
                .await?;
            let album = &response["album"];
            albums.push(navidrome_album(album, library)?);
            for song in navidrome_rows(album, "song", NAVIDROME_PAGE_SIZE as usize)? {
                tracks.push(navidrome_track(song, library)?);
                if tracks.len() > MAX_ITEMS as usize {
                    return Err(AppError::new(
                        "server_limit",
                        "Navidrome library exceeds the supported track limit.",
                    ));
                }
            }
        }
        let catalog = NavidromeCatalog { albums, tracks };
        self.catalog
            .lock()
            .await
            .insert(library.id.clone(), catalog.clone());
        Ok(catalog)
    }
}

#[async_trait]
impl MediaServerProvider for Navidrome {
    async fn media_counts(&self, _libraries: &[String]) -> Result<ServerMediaCounts> {
        let mut music = 0;
        loop {
            let response = self
                .call(
                    "getAlbumList2.view",
                    &[
                        ("type", "alphabeticalByName".into()),
                        ("size", NAVIDROME_PAGE_SIZE.to_string()),
                        ("offset", music.to_string()),
                    ],
                )
                .await?;
            let rows = navidrome_rows(
                &response["albumList2"],
                "album",
                NAVIDROME_PAGE_SIZE as usize,
            )?;
            music += rows.len() as u32;
            if music as usize > NAVIDROME_MAX_ALBUMS {
                return Err(AppError::new(
                    "server_limit",
                    "Navidrome library exceeds the supported album limit.",
                ));
            }
            if rows.len() < NAVIDROME_PAGE_SIZE as usize {
                break;
            }
        }
        Ok(ServerMediaCounts {
            music,
            ..Default::default()
        })
    }

    async fn continue_watching(&self, _libraries: &[String]) -> Result<Vec<ServerPlaybackItem>> {
        let response = self.call("getNowPlaying.view", &[]).await?;
        let rows = navidrome_rows(&response["nowPlaying"], "entry", 100)?;
        rows.iter()
            .map(|row| self.dashboard_item(row, "title"))
            .collect()
    }

    async fn recently_added(
        &self,
        libraries: &[String],
        limit: u32,
    ) -> Result<Vec<ServerPlaybackItem>> {
        let mut params = vec![("type", "newest".into()), ("size", limit.to_string())];
        if libraries.is_empty() {
            let response = self.call("getAlbumList2.view", &params).await?;
            return navidrome_rows(&response["albumList2"], "album", limit as usize)?
                .iter()
                .map(|row| self.dashboard_item(row, "name"))
                .collect();
        }
        let mut albums = Vec::new();
        for library in libraries {
            params.push(("musicFolderId", library.clone()));
            let response = self.call("getAlbumList2.view", &params).await?;
            albums.extend(
                navidrome_rows(&response["albumList2"], "album", limit as usize)?
                    .iter()
                    .cloned(),
            );
            params.pop();
        }
        albums.sort_by(|left, right| right["created"].as_str().cmp(&left["created"].as_str()));
        albums
            .iter()
            .map(|row| self.dashboard_item(row, "name"))
            .collect()
    }
    async fn test(&self) -> Result<()> {
        self.call("ping.view", &[]).await.map(|_| ())
    }

    async fn libraries(&self) -> Result<Vec<ServerLibrary>> {
        let response = self.call("getMusicFolders.view", &[]).await?;
        let rows = navidrome_rows(&response["musicFolders"], "musicFolder", 256)?;
        rows.iter()
            .map(|row| {
                Ok(ServerLibrary {
                    id: navidrome_id(row, "id")?,
                    name: text(row, "name", 2000)?,
                    kind: "music".into(),
                    locations: Vec::new(),
                })
            })
            .collect()
    }

    async fn page(
        &self,
        library: &ServerLibrary,
        offset: u32,
        episodes: bool,
    ) -> Result<ProviderPage> {
        if library.kind != "music" {
            return Err(invalid());
        }
        let catalog = self.catalog(library).await?;
        let rows = if episodes {
            &catalog.tracks
        } else {
            &catalog.albums
        };
        let total = rows.len() as u32;
        if offset > total || offset + NAVIDROME_PAGE_SIZE.min(total.saturating_sub(offset)) > total
        {
            return Err(invalid());
        }
        let items = rows
            .iter()
            .skip(offset as usize)
            .take(NAVIDROME_PAGE_SIZE as usize)
            .cloned()
            .collect();
        Ok(ProviderPage { items, total })
    }

    async fn refresh(&self) -> Result<()> {
        self.call("startScan.view", &[]).await.map(|_| ())
    }
}

impl Kodi {
    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let mut request = self
            .client
            .post(endpoint(&self.base, "jsonrpc")?)
            .json(&json!({"jsonrpc":"2.0","id":"moviepilot","method":method,"params":params}));
        if !self.username.is_empty() {
            request = request.basic_auth(&self.username, Some(&self.password));
        }
        let value = json(checked(request.send().await?).await?).await?;
        if value["error"].is_object() || value["result"].is_null() {
            return Err(invalid());
        }
        Ok(value["result"].clone())
    }

    async fn video_sources(&self) -> Result<Vec<String>> {
        let value = self
            .call("VideoLibrary.GetSources", json!({"media":"video"}))
            .await?;
        Ok(array(&value, "sources", 256)?
            .iter()
            .filter_map(|source| path(&source["file"]))
            .collect())
    }

    async fn scan(&self, directory: Option<&str>) -> Result<()> {
        let mut params = json!({"showdialogs":false});
        if let Some(directory) = directory {
            params["directory"] = json!(directory);
        }
        let result = self.call("VideoLibrary.Scan", params).await?;
        if result.as_str() != Some("OK") {
            return Err(invalid());
        }
        Ok(())
    }
}

#[async_trait]
impl MediaServerProvider for Kodi {
    async fn test(&self) -> Result<()> {
        let result = self.call("JSONRPC.Ping", json!({})).await?;
        if result.as_str() != Some("pong") {
            return Err(invalid());
        }
        Ok(())
    }

    async fn libraries(&self) -> Result<Vec<ServerLibrary>> {
        let locations = self.video_sources().await?;
        Ok(vec![
            ServerLibrary {
                id: "movies".into(),
                name: "Movies".into(),
                kind: "movie".into(),
                locations: locations.clone(),
            },
            ServerLibrary {
                id: "tv".into(),
                name: "TV shows".into(),
                kind: "tv".into(),
                locations,
            },
        ])
    }

    async fn libraries_for_refresh(&self) -> Result<Vec<ServerLibrary>> {
        // Kodi exposes one source list for both movies and TV shows.
        Ok(vec![ServerLibrary {
            id: "video".into(),
            name: "Videos".into(),
            kind: "mixed".into(),
            locations: self.video_sources().await?,
        }])
    }

    async fn page(
        &self,
        library: &ServerLibrary,
        offset: u32,
        episodes: bool,
    ) -> Result<ProviderPage> {
        if !matches!(library.id.as_str(), "movies" | "tv") || (episodes && library.kind != "tv") {
            return Err(invalid());
        }
        let method = if episodes {
            "VideoLibrary.GetEpisodes"
        } else if library.kind == "movie" {
            "VideoLibrary.GetMovies"
        } else {
            "VideoLibrary.GetTVShows"
        };
        let properties = [
            "title",
            "year",
            "premiered",
            "plot",
            "file",
            "uniqueid",
            "streamdetails",
            "tvshowid",
            "tvshowtitle",
            "season",
            "episode",
        ];
        let result = self
            .call(
                method,
                json!({
                    "limits": {"start": offset, "end": offset + PAGE_SIZE},
                    "properties": properties,
                    "sort": {"method":"title", "order":"ascending"}
                }),
            )
            .await?;
        kodi_page(&result, library, offset, episodes)
    }

    async fn refresh(&self) -> Result<()> {
        self.scan(None).await
    }

    async fn refresh_library_directory(&self, _library_id: &str, directory: &str) -> Result<()> {
        crate::downloads::directory::validate(Some(directory))?;
        self.scan(Some(directory)).await
    }
}

#[async_trait]
impl MediaServerProvider for Jellyfin {
    async fn media_counts(&self, libraries: &[String]) -> Result<ServerMediaCounts> {
        self.dashboard_counts(libraries).await
    }
    async fn recently_added(
        &self,
        libraries: &[String],
        _: u32,
    ) -> Result<Vec<ServerPlaybackItem>> {
        self.user_video(libraries, true, None).await
    }
    async fn continue_watching(&self, libraries: &[String]) -> Result<Vec<ServerPlaybackItem>> {
        self.user_video(libraries, false, None).await
    }
    async fn dashboard_for_user(
        &self,
        libraries: &[String],
        username: &str,
        latest: bool,
    ) -> Result<Vec<ServerPlaybackItem>> {
        self.user_video(libraries, latest, Some(username)).await
    }
    async fn artwork(&self, item_id: &str) -> Result<Option<Vec<u8>>> {
        if !valid_id(item_id) {
            return Err(invalid());
        }
        let url = endpoint(&self.base, &format!("Items/{item_id}/Images/Primary"))?;
        image_bytes(
            &self.client,
            &url,
            "X-Emby-Token",
            &self.key,
            &[("maxWidth", "720"), ("maxHeight", "720")],
        )
        .await
    }
    async fn test(&self) -> Result<()> {
        checked(
            self.client
                .get(endpoint(&self.base, "System/Info")?)
                .header("X-Emby-Token", &self.key)
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }
    async fn libraries(&self) -> Result<Vec<ServerLibrary>> {
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, "Library/VirtualFolders")?,
                &[("X-Emby-Token", &self.key)],
                &[],
            )
            .await?,
        )
        .await?;
        let rows = value
            .as_array()
            .filter(|rows| rows.len() <= 256)
            .ok_or_else(invalid)?;
        rows.iter()
            .filter(|v| {
                matches!(
                    v["CollectionType"].as_str(),
                    None | Some("")
                        | Some("movies")
                        | Some("tvshows")
                        | Some("mixed")
                        | Some("music")
                        | Some("audio")
                        | Some("musicvideos")
                )
            })
            .map(|v| {
                Ok(ServerLibrary {
                    id: id(v, "ItemId")?,
                    name: text(v, "Name", 2000)?,
                    kind: match v["CollectionType"].as_str() {
                        Some("movies") => "movie",
                        Some("tvshows") => "tv",
                        Some("music" | "audio" | "musicvideos") => "music",
                        _ => "mixed",
                    }
                    .into(),
                    locations: array(v, "Locations", 64)?.iter().filter_map(path).collect(),
                })
            })
            .collect()
    }
    async fn libraries_for_refresh(&self) -> Result<Vec<ServerLibrary>> {
        let libraries = self.libraries().await;
        if libraries.as_ref().is_ok_and(|libraries| {
            libraries.iter().any(|library| {
                library
                    .locations
                    .iter()
                    .any(|location| crate::downloads::directory::validate(Some(location)).is_ok())
            })
        }) {
            return libraries;
        }
        let selectable = async {
            let value = json(
                get(
                    &self.client,
                    &endpoint(&self.base, "Library/SelectableMediaFolders")?,
                    &[("X-Emby-Token", &self.key)],
                    &[],
                )
                .await?,
            )
            .await?;
            let folders = value
                .as_array()
                .filter(|folders| folders.len() <= 256)
                .ok_or_else(invalid)?;
            selectable_media_folders(folders)
        }
        .await;
        match selectable {
            Ok(selectable) if !selectable.is_empty() => Ok(selectable),
            _ => libraries,
        }
    }
    async fn page(
        &self,
        library: &ServerLibrary,
        offset: u32,
        episodes: bool,
    ) -> Result<ProviderPage> {
        let start_index = offset.to_string();
        let limit = PAGE_SIZE.to_string();
        let types = if library.kind == "music" {
            if episodes {
                "Audio"
            } else {
                "MusicAlbum"
            }
        } else if episodes {
            "Episode"
        } else if library.kind == "movie" {
            "Movie"
        } else if library.kind == "tv" {
            "Series"
        } else {
            "Movie,Series"
        };
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, "Items")?,
                &[("X-Emby-Token", &self.key)],
                &[
                    ("ParentId", &library.id),
                    ("IncludeItemTypes", types),
                    ("Recursive", "true"),
                    (
                        "Fields",
                        "ProviderIds,Path,MediaSources,MediaStreams,Overview,Album,AlbumId,AlbumArtist,AlbumArtists,Artists,ArtistItems,ChildCount,ParentId",
                    ),
                    ("CollapseBoxSetItems", "false"),
                    ("IsMissing", "false"),
                    ("SortBy", "SortName"),
                    ("SortOrder", "Ascending"),
                    ("StartIndex", &start_index),
                    ("Limit", &limit),
                ],
            )
            .await?,
        )
        .await?;
        page(&value, library, offset, false, episodes)
    }
    async fn refresh(&self) -> Result<()> {
        checked(
            self.client
                .post(endpoint(&self.base, "Library/Refresh")?)
                .header("X-Emby-Token", &self.key)
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }
    async fn items_for_refresh(
        &self,
        library: Option<&ServerLibrary>,
        media: &Media,
    ) -> Result<Vec<ServerMedia>> {
        let Some(library) = library else {
            return Ok(Vec::new());
        };
        let item_type = if media.kind == "tv" {
            "Series"
        } else {
            "Movie"
        };
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, "Items")?,
                &[("X-Emby-Token", &self.key)],
                &[
                    ("ParentId", &library.id),
                    ("IncludeItemTypes", item_type),
                    ("Fields", "ProviderIds,Path,ProductionYear,MediaSources"),
                    ("Recursive", "true"),
                    ("SearchTerm", &media.title),
                    ("StartIndex", "0"),
                    ("Limit", "10"),
                    ("IncludeSearchTypes", "false"),
                    ("IsMissing", "false"),
                ],
            )
            .await?,
        )
        .await?;
        let rows = array(&value, "Items", 10)?;
        if number(&value["TotalRecordCount"]) != Some(rows.len() as u32) {
            return Ok(Vec::new());
        }
        rows.iter()
            .filter(|row| row["Type"] == item_type)
            .map(|row| base_item(row, library, false))
            .collect()
    }
    async fn refresh_library(&self, library_id: &str) -> Result<()> {
        if !valid_id(library_id) {
            return Err(invalid());
        }
        checked(
            self.client
                .post(endpoint(
                    &self.base,
                    &format!("Items/{library_id}/Refresh"),
                )?)
                .query(&[("Recursive", "true")])
                .header("X-Emby-Token", &self.key)
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }
    async fn play_url(&self, item_id: &str) -> Result<String> {
        web_item_url(&self.base, item_id)
    }
}
#[async_trait]
impl MediaServerProvider for Plex {
    async fn media_counts(&self, libraries: &[String]) -> Result<ServerMediaCounts> {
        self.dashboard_counts(libraries).await
    }
    async fn recently_added(
        &self,
        libraries: &[String],
        limit: u32,
    ) -> Result<Vec<ServerPlaybackItem>> {
        self.latest(libraries, limit).await
    }
    async fn continue_watching(&self, libraries: &[String]) -> Result<Vec<ServerPlaybackItem>> {
        self.resume(libraries).await
    }
    async fn artwork(&self, item_id: &str) -> Result<Option<Vec<u8>>> {
        if !valid_id(item_id) {
            return Err(invalid());
        }
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, &format!("library/metadata/{item_id}"))?,
                &[("X-Plex-Token", &self.key), ("Accept", "application/json")],
                &[],
            )
            .await?,
        )
        .await?;
        let rows = array(&value["MediaContainer"], "Metadata", 1)?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        if id(row, "ratingKey")? != item_id {
            return Err(invalid());
        }
        let Some(thumb) = row["thumb"].as_str().and_then(plex_thumbnail) else {
            return Ok(None);
        };
        let url = endpoint(&self.base, thumb)?;
        image_bytes(&self.client, &url, "X-Plex-Token", &self.key, &[]).await
    }
    async fn test(&self) -> Result<()> {
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, "")?,
                &[("X-Plex-Token", &self.key), ("Accept", "application/json")],
                &[],
            )
            .await?,
        )
        .await?;
        if value["MediaContainer"]["machineIdentifier"]
            .as_str()
            .is_none_or(str::is_empty)
        {
            return Err(invalid());
        }
        Ok(())
    }
    async fn libraries(&self) -> Result<Vec<ServerLibrary>> {
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, "library/sections")?,
                &[("X-Plex-Token", &self.key), ("Accept", "application/json")],
                &[],
            )
            .await?,
        )
        .await?;
        if !value["MediaContainer"].is_object() {
            return Err(invalid());
        }
        array(&value["MediaContainer"], "Directory", 256)?
            .iter()
            .filter(|v| {
                matches!(
                    v["type"].as_str(),
                    Some("movie" | "show" | "artist" | "music")
                )
            })
            .map(|v| {
                Ok(ServerLibrary {
                    id: id(v, "key")?,
                    name: text(v, "title", 2000)?,
                    kind: match v["type"].as_str() {
                        Some("movie") => "movie",
                        Some("show") => "tv",
                        _ => "music",
                    }
                    .into(),
                    locations: array(v, "Location", 64)?
                        .iter()
                        .filter_map(|v| path(&v["path"]))
                        .collect(),
                })
            })
            .collect()
    }
    async fn page(
        &self,
        library: &ServerLibrary,
        offset: u32,
        episodes: bool,
    ) -> Result<ProviderPage> {
        if !valid_id(&library.id) {
            return Err(invalid());
        }
        let offset_text = offset.to_string();
        let limit = PAGE_SIZE.to_string();
        let mut query = vec![
            (
                "type",
                if library.kind == "music" {
                    if episodes {
                        "10"
                    } else {
                        "9"
                    }
                } else if episodes {
                    "4"
                } else if library.kind == "movie" {
                    "1"
                } else {
                    "2"
                },
            ),
            ("includeGuids", "1"),
            ("X-Plex-Container-Start", offset_text.as_str()),
            ("X-Plex-Container-Size", limit.as_str()),
            ("sort", "titleSort:asc"),
        ];
        if library.kind == "music" {
            // Ask the server for available Part/Stream projections; an omitted
            // stream remains unknown rather than inferred from the filename.
            query.push(("includeMedia", "1"));
        }
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, &format!("library/sections/{}/all", library.id))?,
                &[("X-Plex-Token", &self.key), ("Accept", "application/json")],
                &query,
            )
            .await?,
        )
        .await?;
        page(&value["MediaContainer"], library, offset, true, episodes)
    }
    async fn refresh(&self) -> Result<()> {
        for library in self.libraries().await? {
            self.refresh_library(&library.id).await?;
        }
        Ok(())
    }
    async fn refresh_library(&self, library_id: &str) -> Result<()> {
        self.refresh_section(library_id, None).await
    }
    async fn refresh_library_directory(&self, library_id: &str, directory: &str) -> Result<()> {
        self.refresh_section(library_id, Some(directory)).await
    }
    async fn play_url(&self, item_id: &str) -> Result<String> {
        if !valid_id(item_id) {
            return Err(invalid());
        }
        self.item_link(&self.machine_id().await?, item_id)
    }
}

impl Plex {
    async fn machine_id(&self) -> Result<String> {
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, "")?,
                &[("X-Plex-Token", &self.key), ("Accept", "application/json")],
                &[],
            )
            .await?,
        )
        .await?;
        let machine = text(&value["MediaContainer"], "machineIdentifier", 128)?;
        if !valid_id(&machine) {
            return Err(invalid());
        }
        Ok(machine)
    }
    fn item_link(&self, machine: &str, item_id: &str) -> Result<String> {
        Ok(format!(
            "{}#!/server/{machine}/details?key=/library/metadata/{item_id}",
            endpoint(&self.base, "web/index.html")?
        ))
    }
    async fn refresh_section(&self, library_id: &str, directory: Option<&str>) -> Result<()> {
        if !valid_id(library_id) {
            return Err(invalid());
        }
        let mut request = self
            .client
            .get(endpoint(
                &self.base,
                &format!("library/sections/{library_id}/refresh"),
            )?)
            .header("X-Plex-Token", &self.key);
        if let Some(directory) = directory {
            request = request.query(&[("path", directory)]);
        }
        checked(request.send().await?).await?;
        Ok(())
    }
}
