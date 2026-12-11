//! Emby, Jellyfin, and Plex webhook normalization.
//! Wire decoding belongs to the callback HTTP boundary.
use super::event::{CallbackServer, MediaServerCallback};
use crate::{AppError, Result};
use serde_json::{Map, Value};

pub(crate) fn invalid() -> AppError {
    AppError::new(
        "callback_payload",
        "The callback payload does not match its configured media server.",
    )
}
fn field(value: &Value, key: &str) -> Result<Option<String>> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if value.len() <= 16_384 && !value.contains('\0') => {
            Ok(Some(value.clone()))
        }
        Some(Value::Number(value)) => Ok(Some(value.to_string())),
        _ => Err(invalid()),
    }
}
pub(crate) fn path(value: &Value, key: &str) -> Result<Option<String>> {
    Ok(field(value, key)?.filter(|path| !path.trim().is_empty()))
}
fn object<'a>(value: &'a Value, key: &str) -> Result<Option<&'a Value>> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) if value.is_object() => Ok(Some(value)),
        _ => Err(invalid()),
    }
}
fn flag(value: &Value, key: &str) -> Result<Option<bool>> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(Value::String(value)) if value.eq_ignore_ascii_case("true") || value == "1" => {
            Ok(Some(true))
        }
        Some(Value::String(value)) if value.eq_ignore_ascii_case("false") || value == "0" => {
            Ok(Some(false))
        }
        _ => Err(invalid()),
    }
}
fn number(value: &Value, key: &str) -> Result<Option<f64>> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(value)) => value
            .as_f64()
            .filter(|v| v.is_finite())
            .map(Some)
            .ok_or_else(invalid),
        Some(Value::String(value)) => value
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(Some)
            .ok_or_else(invalid),
        _ => Err(invalid()),
    }
}
fn progress(value: &Value, position: &str, duration: &str) -> Result<Option<f64>> {
    Ok(number(value, position)?
        .zip(number(value, duration)?)
        .and_then(|(position, duration)| {
            let percentage = position / duration * 100.0;
            (duration > 0.0 && position >= 0.0 && percentage.is_finite()).then_some(percentage)
        }))
}
fn shortened(value: Option<String>) -> Option<String> {
    value.map(|value| {
        if value.chars().count() > 100 {
            format!("{}...", value.chars().take(100).collect::<String>())
        } else {
            value
        }
    })
}
fn title(name: Option<String>, year: Option<String>) -> Option<String> {
    name.map(|name| year.map_or_else(|| name.clone(), |year| format!("{name} ({year})")))
}
fn episode_name(
    series: Option<String>,
    season: Option<&str>,
    episode: Option<&str>,
    name: Option<String>,
) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(series) = series {
        parts.push(series);
    }
    if let Some((season, episode)) = season.zip(episode) {
        parts.push(format!("S{season}E{episode}"));
    }
    if let Some(name) = name {
        parts.push(name);
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Upstream MediaServerIdentityHelper priority and aliases. Episode/season
/// identities are deliberately resolved from the parent series by the engine.
pub(crate) fn provider_identity(value: &Value) -> Result<(Option<String>, Option<String>)> {
    const SOURCES: &[(&str, &[&str])] = &[
        ("themoviedb", &["Tmdb", "TMDB", "tmdb", "tmdb_id"]),
        ("douban", &["Douban", "douban", "douban_id"]),
        ("bangumi", &["Bangumi", "bangumi", "bangumi_id"]),
        ("anilist", &["AniList", "Anilist", "anilist", "anilist_id"]),
        ("imdb", &["Imdb", "IMDb", "imdb", "imdb_id"]),
        ("tvdb", &["Tvdb", "TVDB", "tvdb", "tvdb_id"]),
        (
            "musicbrainz",
            &["MusicBrainz", "musicbrainz", "musicbrainz_id"],
        ),
    ];
    if value.is_null() {
        return Ok((None, None));
    }
    if !value.is_object() {
        return Err(invalid());
    }
    for (source, keys) in SOURCES {
        for key in *keys {
            if let Some(id) = field(value, key)?.filter(|id| !id.trim().is_empty()) {
                let id = id.trim().to_string();
                if id == "0" {
                    return Err(AppError::new(
                        "callback_identity",
                        "A callback metadata identity cannot be zero.",
                    ));
                }
                return Ok((Some((*source).into()), Some(id)));
            }
        }
    }
    Ok((None, None))
}

pub fn parse(server: &CallbackServer, payload: Value) -> Result<MediaServerCallback> {
    if !payload.is_object() {
        return Err(invalid());
    }
    let event_key = match server.kind.as_str() {
        "emby" | "zspace" => "Event",
        "jellyfin" => "NotificationType",
        "plex" => "event",
        _ => return Err(invalid()),
    };
    let event = field(&payload, event_key)?
        .filter(|event| {
            !event.trim().is_empty() && event.len() <= 256 && !event.chars().any(char::is_control)
        })
        .ok_or_else(invalid)?;
    let mut event = MediaServerCallback {
        event,
        channel: server.kind.clone(),
        server_name: (!server.name.is_empty()).then(|| server.name.clone()),
        item_type: None,
        item_name: None,
        item_id: None,
        item_path: None,
        season_id: None,
        episode_id: None,
        media_source: None,
        media_id: None,
        overview: None,
        percentage: None,
        ip: None,
        device_name: None,
        client: None,
        user_name: None,
        image_url: None,
        item_favorite: None,
        save_reason: None,
        item_isvirtual: None,
        media_type: None,
        json_object: payload,
    };
    match server.kind.as_str() {
        "emby" | "zspace" => emby(&mut event)?,
        "jellyfin" => jellyfin(&mut event)?,
        "plex" => plex(&mut event)?,
        _ => unreachable!(),
    }
    event.validate()?;
    Ok(event)
}

fn emby(event: &mut MediaServerCallback) -> Result<()> {
    let value = &event.json_object;
    if let Some(item) = object(value, "Item")? {
        event.media_type = field(item, "Type")?;
        match event.media_type.as_deref() {
            Some("Episode" | "Season" | "Series") => {
                event.item_type = Some("TV".into());
                event.item_id = field(item, "SeriesId")?;
                event.season_id = field(item, "ParentIndexNumber")?;
                event.episode_id = field(item, "IndexNumber")?;
                let season = event.season_id.as_deref().filter(|value| *value != "0");
                let episode = event.episode_id.as_deref().filter(|value| *value != "0");
                let series = field(item, "SeriesName")?;
                event.item_name = if series.is_some() {
                    episode_name(series, season, episode, field(item, "Name")?)
                } else {
                    field(item, "Name")?
                };
            }
            Some("Audio") => {
                event.item_type = Some("AUD".into());
                event.item_name = field(item, "Album")?;
                event.item_id = field(item, "AlbumId")?;
            }
            _ => {
                event.item_type = Some("MOV".into());
                event.item_name = title(field(item, "Name")?, field(item, "ProductionYear")?);
                event.item_id = field(item, "Id")?;
            }
        }
        event.item_path = path(item, "Path")?;
        if event.channel == "zspace"
            || !matches!(event.media_type.as_deref(), Some("Episode" | "Season"))
        {
            (event.media_source, event.media_id) =
                provider_identity(item.get("ProviderIds").unwrap_or(&Value::Null))?;
        }
        event.overview = shortened(field(item, "Overview")?);
        event.percentage = object(value, "TranscodingInfo")?
            .map(|info| number(info, "CompletionPercentage"))
            .transpose()?
            .flatten();
        if event.percentage.is_none_or(|number| number == 0.0) {
            if let Some(info) = object(value, "PlaybackInfo")? {
                let position = number(info, "PositionTicks")?;
                let duration = number(item, "RunTimeTicks")?;
                event.percentage = position
                    .zip(duration)
                    .and_then(|(position, duration)| {
                        let percent = position / duration * 100.0;
                        (position > 0.0 && duration > 0.0 && percent.is_finite()).then_some(percent)
                    })
                    .or(event.percentage);
            }
        }
    }
    if let Some(session) = object(value, "Session")? {
        event.ip = field(session, "RemoteEndPoint")?;
        event.device_name = field(session, "DeviceName")?;
        event.client = field(session, "Client")?;
    }
    if let Some(user) = object(value, "User")? {
        event.user_name = field(user, "Name")?;
    }
    if flag(value, "item_isvirtual")? == Some(true) {
        event.item_isvirtual = Some(true);
        event.item_type = field(value, "item_type")?;
        event.item_name = field(value, "item_name")?;
        event.item_path = path(value, "item_path")?;
        (event.media_source, event.media_id) = provider_identity(
            &serde_json::json!({"tmdb_id":value.get("tmdb_id").unwrap_or(&Value::Null)}),
        )?;
        event.season_id = field(value, "season_id")?;
        event.episode_id = field(value, "episode_id")?;
    }
    Ok(())
}
fn jellyfin(event: &mut MediaServerCallback) -> Result<()> {
    let value = &event.json_object;
    event.item_id = field(value, "ItemId")?;
    let ids: Map<String, Value> = value
        .as_object()
        .ok_or_else(invalid)?
        .iter()
        .filter_map(|(key, value)| {
            key.strip_prefix("Provider_")
                .map(|key| (key.to_owned(), value.clone()))
        })
        .collect();
    (event.media_source, event.media_id) = provider_identity(&Value::Object(ids))?;
    event.overview = field(value, "Overview")?;
    event.item_favorite = flag(value, "Favorite")?;
    event.save_reason = field(value, "SaveReason")?;
    event.device_name = field(value, "DeviceName")?;
    event.user_name = field(value, "NotificationUsername")?;
    event.client = field(value, "ClientName")?;
    event.media_type = field(value, "ItemType")?;
    event.item_path = path(value, "Path")?;
    match event.media_type.as_deref() {
        Some("Episode" | "Season" | "Series") => {
            event.item_type = Some("TV".into());
            event.season_id = field(value, "SeasonNumber")?;
            event.episode_id = field(value, "EpisodeNumber")?;
            event.item_name = episode_name(
                field(value, "SeriesName")?,
                event.season_id.as_deref(),
                event.episode_id.as_deref(),
                field(value, "Name")?,
            );
        }
        Some("Audio") => {
            event.item_type = Some("AUD".into());
            event.item_name = field(value, "Album")?;
            event.overview = field(value, "Name")?;
        }
        _ => {
            event.item_type = Some("MOV".into());
            event.item_name = title(field(value, "Name")?, field(value, "Year")?);
        }
    }
    event.percentage = progress(value, "PlaybackPositionTicks", "RunTimeTicks")?;
    Ok(())
}
fn plex(event: &mut MediaServerCallback) -> Result<()> {
    let value = &event.json_object;
    if let Some(item) = object(value, "Metadata")? {
        event.item_id = field(item, "key")?;
        event.overview = shortened(field(item, "summary")?);
        if field(item, "type")?.as_deref() == Some("episode") {
            event.item_type = Some("TV".into());
            event.season_id = field(item, "parentIndex")?;
            event.episode_id = field(item, "index")?;
            event.item_name = episode_name(
                field(item, "grandparentTitle")?,
                event.season_id.as_deref(),
                event.episode_id.as_deref(),
                field(item, "title")?,
            );
        } else {
            event.item_type = Some(
                if field(item, "type")?.as_deref() == Some("movie") {
                    "MOV"
                } else {
                    "SHOW"
                }
                .into(),
            );
            event.item_name = title(field(item, "title")?, field(item, "year")?);
        }
    }
    if let Some(player) = object(value, "Player")? {
        event.ip = field(player, "publicAddress")?;
        event.client = field(player, "title")?;
        event.device_name = Some(" ".into());
    }
    if let Some(account) = object(value, "Account")? {
        event.user_name = field(account, "title")?;
    }
    Ok(())
}
