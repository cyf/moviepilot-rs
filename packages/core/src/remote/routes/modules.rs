use super::{downloader_type_name, route_api_context, Transport};
use crate::{models::NotificationChannelKind, AppError, Engine, Result};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

type Module = (&'static str, &'static str, &'static str, &'static str);

const METADATA: &[Module] = &[
    ("TheMovieDbModule", "TheMovieDb", "TMDB", "tmdb"),
    ("TheTvDbModule", "TheTvDb", "TVDB", "tvdb"),
    ("ImdbModule", "IMDb", "IMDb", "imdb"),
    ("DoubanModule", "豆瓣", "Douban", "douban"),
    ("BangumiModule", "Bangumi", "Bangumi", "bangumi"),
    ("AniListModule", "AniList", "AniList", "anilist"),
    ("MusicBrainzModule", "MusicBrainz", "MusicBrainz", ""),
    ("TheAudioDbModule", "TheAudioDB", "TheAudioDB", ""),
];
const BUILTIN: &[Module] = &[
    ("ListenBrainzModule", "ListenBrainz", "ListenBrainz", ""),
    ("LrclibModule", "LRCLIB", "Lrclib", ""),
    ("SubtitleModule", "站点字幕", "Subtitle", ""),
    ("FilterModule", "过滤器", "Filter", ""),
    ("FileManagerModule", "文件整理", "FileManager", ""),
];
const DOWNLOADERS: &[Module] = &[
    (
        "QbittorrentModule",
        "Qbittorrent",
        "Qbittorrent",
        "qbittorrent",
    ),
    (
        "TransmissionModule",
        "Transmission",
        "Transmission",
        "transmission",
    ),
    ("RtorrentModule", "Rtorrent", "Rtorrent", "rtorrent"),
];
const SERVERS: &[Module] = &[
    ("EmbyModule", "Emby", "Emby", "emby"),
    ("JellyfinModule", "Jellyfin", "Jellyfin", "jellyfin"),
    ("PlexModule", "Plex", "Plex", "plex"),
    ("VyoModule", "Vyo", "Vyo", "mediavault"),
    ("NavidromeModule", "Navidrome", "Navidrome", "navidrome"),
    ("TrimeMediaModule", "飞牛影视", "TrimeMedia", "trimemedia"),
    ("UgreenModule", "绿联影视", "Ugreen", "ugreen"),
    ("ZSpaceModule", "极影视", "ZSpace", "zspace"),
];
const NOTIFICATIONS: &[(Module, NotificationChannelKind)] = &[
    (
        ("TelegramModule", "Telegram", "Telegram", "telegram"),
        NotificationChannelKind::Telegram,
    ),
    (
        ("SlackModule", "Slack", "Slack", "slack"),
        NotificationChannelKind::Slack,
    ),
    (
        ("DiscordModule", "Discord", "Discord", "discord"),
        NotificationChannelKind::Discord,
    ),
    (
        ("QQBotModule", "QQ", "QQ", "qqbot"),
        NotificationChannelKind::Qq,
    ),
    (
        ("WechatModule", "企业微信", "Wechat", "wechat"),
        NotificationChannelKind::Wechat,
    ),
    (
        (
            "WechatClawBotModule",
            "微信 ClawBot",
            "WechatClawBot",
            "wechatclawbot",
        ),
        NotificationChannelKind::WechatClawBot,
    ),
    (
        ("DingTalkModule", "钉钉", "DingTalk", "dingtalk"),
        NotificationChannelKind::DingTalk,
    ),
    (
        ("FeishuModule", "飞书", "Feishu", "feishu"),
        NotificationChannelKind::Feishu,
    ),
    (
        (
            "SynologyChatModule",
            "Synology Chat",
            "SynologyChat",
            "synologychat",
        ),
        NotificationChannelKind::SynologyChat,
    ),
    (
        ("VoceChatModule", "VoceChat", "VoceChat", "vocechat"),
        NotificationChannelKind::VoceChat,
    ),
    (
        ("WebPushModule", "Web Push", "WebPush", "webpush"),
        NotificationChannelKind::WebPush,
    ),
];

fn module_entry(
    &(id, name, subtype, option): &Module,
    kind: &str,
    available: bool,
    active: bool,
) -> Value {
    json!({
        "id": id, "name": name, "name_i18n": name, "name_key": format!("system.modules.{id}.name"),
        "description_i18n": name, "description_key": format!("system.modules.{id}.description"),
        "type": kind, "subtype": subtype,
        "option_value": matches!(kind, "downloader" | "mediaserver" | "notification").then_some(option),
        "enabled": available, "active": active,
    })
}

fn server_kind(value: &str) -> &str {
    if value == "vyo" {
        "mediavault"
    } else {
        value
    }
}

fn entries(engine: &Engine) -> Result<Vec<Value>> {
    let settings = engine.settings()?;
    let downloads = engine.downloader_connections()?.instances;
    let servers = engine.media_server_connections()?;
    let notifications = engine.notification_channels()?;
    let mut rows: Vec<_> = METADATA
        .iter()
        .map(|module| module_entry(module, "mediarecognize", true, true))
        .collect();
    rows.extend(
        BUILTIN
            .iter()
            .map(|module| module_entry(module, "other", true, true)),
    );
    rows.push(module_entry(
        &("IndexerModule", "站点索引", "Indexer", ""),
        "indexer",
        true,
        true,
    ));
    for module in DOWNLOADERS {
        let option = module.3;
        let configured = downloads
            .iter()
            .filter(|entry| downloader_type_name(entry.config.kind).eq_ignore_ascii_case(option));
        let legacy = !settings.downloader_url().trim().is_empty()
            && downloader_type_name(settings.downloader_kind).eq_ignore_ascii_case(option);
        let active = legacy || configured.clone().any(|entry| entry.config.enabled);
        rows.push(module_entry(
            module,
            "downloader",
            active || configured.count() == 0,
            active,
        ));
    }
    for module in SERVERS {
        let configured = servers
            .iter()
            .filter(|entry| server_kind(&entry.config.kind) == module.3);
        let legacy = !settings.media_server_url.trim().is_empty()
            && server_kind(&settings.media_server_kind) == module.3;
        let active = legacy || configured.clone().any(|entry| entry.config.enabled);
        rows.push(module_entry(
            module,
            "mediaserver",
            active || configured.count() == 0,
            active,
        ));
    }
    for (module, kind) in NOTIFICATIONS {
        let configured = notifications
            .iter()
            .filter(|entry| entry.config.kind == *kind);
        let active = configured.clone().any(|entry| entry.config.enabled);
        rows.push(module_entry(
            module,
            "notification",
            active || configured.count() == 0,
            active,
        ));
    }
    Ok(rows)
}

fn reply(result: Result<Value>) -> Response {
    match result {
        Ok(data) => Json(json!({"success": true, "data": data})),
        Err(error) => Json(json!({"success": false, "message": error.message, "data": null})),
    }
    .into_response()
}

pub(super) async fn catalog(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    reply(crate::db::run_blocking(move || Ok(json!({"modules": entries(&engine)?}))).await)
}

pub(super) async fn list(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    reply(crate::db::run_blocking(move || {
        let modules: Vec<_> = entries(&engine)?.into_iter().filter(|row| row["active"] == true)
            .map(|row| json!({"id": row["id"], "name": row["name"], "name_i18n": row["name_i18n"], "name_key": row["name_key"]}))
            .collect();
        Ok(json!({"modules": modules}))
    }).await)
}

pub(super) async fn check(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    reply(
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            check_module(&engine, &id),
        )
        .await
        .unwrap_or_else(|_| {
            Err(AppError::new(
                "remote_timeout",
                "The connection check timed out.",
            ))
        })
        .map(|()| Value::Null),
    )
}

async fn check_module(engine: &Engine, id: &str) -> Result<()> {
    use crate::music::{
        MusicCatalogSource, MusicExploreEntity, MusicExploreMode, MusicExploreRequest,
    };
    match id {
        "MusicBrainzModule" => {
            engine.music_recordings("test", 1).await?;
            return Ok(());
        }
        "TheAudioDbModule" => {
            engine
                .search_selected_catalog("coldplay", 1, &[MusicCatalogSource::TheAudioDb])
                .await?;
            return Ok(());
        }
        "ListenBrainzModule" => {
            engine
                .music_explore(MusicExploreRequest {
                    mode: MusicExploreMode::Chart,
                    entity: MusicExploreEntity::Recording,
                    range_name: "this_week".into(),
                    count: 1,
                    ..Default::default()
                })
                .await?;
            return Ok(());
        }
        "FilterModule" | "FileManagerModule" | "SubtitleModule" => return Ok(()),
        _ => {}
    }
    let missing = || {
        AppError::new(
            "configuration",
            "Configure and enable an instance of this service.",
        )
    };
    if let Some(module) = METADATA
        .iter()
        .find(|module| module.0 == id && !module.3.is_empty())
    {
        engine.test_connection(module.3).await?;
        return Ok(());
    }
    if let Some(module) = DOWNLOADERS.iter().find(|module| module.0 == id) {
        let downloaders = super::route_downloaders(engine)?;
        let mut found = false;
        for (id, _, kind) in downloaders {
            if downloader_type_name(kind).eq_ignore_ascii_case(module.3) {
                engine.test_downloader_connection(&id).await?;
                found = true;
            }
        }
        return found.then_some(()).ok_or_else(missing);
    }
    if let Some(module) = SERVERS.iter().find(|module| module.0 == id) {
        let settings = engine.settings()?;
        let mut found = false;
        if !settings.media_server_url.trim().is_empty()
            && server_kind(&settings.media_server_kind) == module.3
        {
            engine.test_connection("media_server").await?;
            found = true;
        }
        for server in engine.media_server_connections()? {
            if server.config.enabled && server_kind(&server.config.kind) == module.3 {
                engine
                    .test_media_server_connection(&server.config.id)
                    .await?;
                found = true;
            }
        }
        return found.then_some(()).ok_or_else(missing);
    }
    if let Some((_, kind)) = NOTIFICATIONS.iter().find(|(module, _)| module.0 == id) {
        let channels = engine.notification_channels()?;
        let mut enabled = channels
            .iter()
            .filter(|channel| channel.config.enabled && channel.config.kind == *kind)
            .peekable();
        return (enabled.peek().is_some() && enabled.all(|channel| channel.credential_saved))
            .then_some(())
            .ok_or_else(missing);
    }
    Err(AppError::new(
        "module",
        "This module has no connection check.",
    ))
}
