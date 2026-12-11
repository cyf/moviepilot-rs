//! Douban Music tag pages, the new-release chart, album recommendations, and
//! keyword search. Tag and chart calls read public HTML. Related albums and
//! keyword search use signed JSON from Frodo `/search/subjects?type=music`.
use crate::{
    metadata::bounded_bytes,
    music::{
        MusicAlbum, MusicAlbumDetails, MusicCatalogSource, MusicExploreEntity, MusicExploreItem,
        MusicExplorePage, MusicSearchPage,
    },
    providers::{checked, endpoint},
    AppError, Result,
};
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::NON_ALPHANUMERIC;
use regex::Regex;
use reqwest::Client;
use scraper::{ElementRef, Html, Selector};
use serde_json::Value;
use sha1::Sha1;
use std::collections::HashSet;
use std::sync::OnceLock;

pub const DEFAULT_DOUBAN_MUSIC_URL: &str = "https://music.douban.com";
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const PAGE_SIZE: u32 = 20;
const RELATED_LIMIT: usize = 24;
const DOUBAN_SORTS: &[&str] = &["U", "S", "R", "O"];
/// Public Frodo client key, same value as the movie/TV adapter.
const FRODO_API_KEY: &str = "0dad551ec0f84ed02907ff5c42e8ec70";
const FRODO_API_SECRET: &[u8] = b"bf7dddc7c9cfe6f7";

pub struct DoubanMusic {
    pub client: Client,
    pub base: String,
}

impl DoubanMusic {
    pub async fn tag_page(
        &self,
        tag: &str,
        start: u32,
        count: u32,
        sort: &str,
    ) -> Result<Vec<MusicExploreItem>> {
        let tag = tag.trim();
        if tag.is_empty() || tag.chars().count() > 40 || tag.chars().any(char::is_control) {
            return Err(AppError::new(
                "music_query",
                "Enter a Douban music tag of at most 40 characters.",
            ));
        }
        let sort = if DOUBAN_SORTS.contains(&sort) {
            sort
        } else {
            "U"
        };
        let count = count.clamp(1, 100);
        let first_page = start / PAGE_SIZE;
        let first_offset = start % PAGE_SIZE;
        let required = first_offset + count;
        let mut items = Vec::new();
        let mut page = first_page;
        while (items.len() as u32) < required {
            let html = self
                .html(
                    &format!("tag/{tag}"),
                    &[
                        ("start", (page * PAGE_SIZE).to_string()),
                        ("type", sort.to_string()),
                    ],
                )
                .await?;
            let page_items = parse_tag_page(&html);
            if page_items.is_empty() {
                break;
            }
            let page_len = page_items.len() as u32;
            items.extend(page_items);
            if page_len < PAGE_SIZE {
                break;
            }
            page += 1;
        }
        Ok(items
            .into_iter()
            .skip(first_offset as usize)
            .take(count as usize)
            .collect())
    }

    pub async fn chart(&self) -> Result<Vec<MusicExploreItem>> {
        let html = self.html("chart", &[]).await?;
        Ok(parse_chart_page(&html))
    }

    /// Related albums for one Douban subject.
    ///
    /// `base` must be the Frodo API root (`settings.douban_url`), not the public
    /// music site used by [`Self::tag_page`] and [`Self::chart`].
    pub async fn album_related(&self, subject_id: &str) -> Result<MusicAlbumDetails> {
        let subject_id = subject_id.trim();
        if !is_subject_id(subject_id) {
            return Err(AppError::new(
                "music_id",
                "Select a numeric Douban music subject id.",
            ));
        }
        let payload = self.recommendations_json(subject_id).await?;
        Ok(parse_album_related(&payload, subject_id))
    }

    /// Keyword album search. `base` is the Frodo API root (`settings.douban_url`),
    /// the same origin as [`Self::album_related`]. Subject ids stay numeric.
    pub(crate) async fn keyword_search(&self, keyword: &str, page: u32) -> Result<MusicSearchPage> {
        let page = page.clamp(1, 500);
        let start = page.saturating_sub(1).saturating_mul(PAGE_SIZE);
        let payload = self
            .signed_json(
                "search/subjects",
                &[
                    ("type", "music".to_string()),
                    ("q", keyword.to_string()),
                    ("start", start.to_string()),
                    ("count", PAGE_SIZE.to_string()),
                ],
            )
            .await?;
        if !payload.is_object() || payload_error(&payload) {
            return Err(AppError::new(
                "service_response",
                "Douban Music returned an invalid search response.",
            ));
        }
        let mut albums = Vec::new();
        let mut seen = HashSet::new();
        for item in recommendation_rows(&payload) {
            let Some(mut album) = album_from_item(item, None) else {
                continue;
            };
            if !is_subject_id(&album.id) || !seen.insert(album.id.clone()) {
                continue;
            }
            album.source = Some(MusicCatalogSource::DoubanMusic);
            albums.push(album);
            if albums.len() == PAGE_SIZE as usize {
                break;
            }
        }
        let reported = payload
            .get("total")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok());
        let total = reported.unwrap_or_else(|| start.saturating_add(albums.len() as u32));
        let pages = match reported {
            Some(total) => total.div_ceil(PAGE_SIZE).clamp(1, 500),
            None if albums.len() as u32 >= PAGE_SIZE => page.saturating_add(1).min(500),
            None => page.max(1),
        };
        Ok(MusicSearchPage {
            artists: Vec::new(),
            albums,
            page,
            pages,
            total,
        })
    }

    async fn signed_json(&self, path: &str, extra: &[(&str, String)]) -> Result<Value> {
        let timestamp = chrono::Utc::now().format("%Y%m%d").to_string();
        let url = endpoint(&self.base, path)?;
        let signature = frodo_signature(&url, &timestamp);
        let mut query = Vec::with_capacity(extra.len() + 4);
        for (key, value) in extra {
            query.push((*key, value.as_str()));
        }
        query.extend([
            ("apiKey", FRODO_API_KEY),
            ("os_rom", "android"),
            ("_ts", timestamp.as_str()),
            ("_sig", signature.as_str()),
        ]);
        let response = crate::providers::http::get(&self.client, &url, &[], &query).await?;
        let bytes = bounded_bytes(response, MAX_RESPONSE).await?;
        serde_json::from_slice(&bytes).map_err(|_| {
            AppError::new(
                "service_response",
                "Douban Music returned an invalid search response.",
            )
        })
    }

    async fn recommendations_json(&self, subject_id: &str) -> Result<Value> {
        let path = format!("music/{subject_id}/recommendations");
        let timestamp = chrono::Utc::now().format("%Y%m%d").to_string();
        let url = endpoint(&self.base, &path)?;
        let signature = frodo_signature(&url, &timestamp);
        let count = RELATED_LIMIT.to_string();
        let query = [
            ("start", "0"),
            ("count", count.as_str()),
            ("apiKey", FRODO_API_KEY),
            ("os_rom", "android"),
            ("_ts", timestamp.as_str()),
            ("_sig", signature.as_str()),
        ];
        let response = crate::providers::http::get(&self.client, &url, &[], &query).await?;
        let bytes = bounded_bytes(response, MAX_RESPONSE).await?;
        serde_json::from_slice(&bytes).map_err(|_| {
            AppError::new(
                "service_response",
                "Douban Music returned an invalid recommendations response.",
            )
        })
    }

    async fn html(&self, path: &str, query: &[(&str, String)]) -> Result<String> {
        let url = endpoint(&self.base, path)?;
        let mut request = self
            .client
            .get(url)
            .header("Accept", "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8")
            .header(
                "User-Agent",
                "Mozilla/5.0 (compatible; MoviePilot-Desktop/0.1)",
            );
        if !query.is_empty() {
            request = request.query(query);
        }
        let response = checked(request.send().await?).await?;
        let bytes = bounded_bytes(response, MAX_RESPONSE).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

fn parse_tag_page(html: &str) -> Vec<MusicExploreItem> {
    let document = Html::parse_document(html);
    let Ok(row) = Selector::parse("tr.item[id]") else {
        return Vec::new();
    };
    let Ok(title) = Selector::parse("div.pl2 > a[href*='/subject/']") else {
        return Vec::new();
    };
    let Ok(meta) = Selector::parse("div.pl2 > p.pl") else {
        return Vec::new();
    };
    let Ok(image) = Selector::parse("a.nbg img") else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for element in document.select(&row) {
        let id = element.value().attr("id").unwrap_or("").trim();
        let Some(link) = element.select(&title).next() else {
            continue;
        };
        let title_text = stripped_text(link);
        if id.is_empty() || title_text.is_empty() {
            continue;
        }
        let metadata = element
            .select(&meta)
            .next()
            .map(|node| node.text().collect::<String>())
            .unwrap_or_default();
        let parts = metadata
            .split('/')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>();
        let release_date = parts
            .iter()
            .find(|part| date_pattern().is_match(part))
            .map(|value| (*value).to_string());
        let cover = element
            .select(&image)
            .next()
            .and_then(|node| node.value().attr("src"))
            .map(str::to_string);
        items.push(MusicExploreItem {
            id: id.to_string(),
            entity: MusicExploreEntity::Album,
            title: title_text.clone(),
            artist_name: parts.first().copied().unwrap_or("").to_string(),
            artist_id: None,
            album: Some(title_text),
            cover,
            listen_count: None,
            release_date,
        });
    }
    items
}

fn parse_chart_page(html: &str) -> Vec<MusicExploreItem> {
    let document = Html::parse_document(html);
    let Ok(heading) = Selector::parse("h2") else {
        return Vec::new();
    };
    let Ok(list) = Selector::parse("ul.col3 li") else {
        return Vec::new();
    };
    let Ok(link) = Selector::parse("p.entry a[href*='/subject/']") else {
        return Vec::new();
    };
    let Ok(entry) = Selector::parse("p.entry") else {
        return Vec::new();
    };
    let Some(heading_node) = document
        .select(&heading)
        .find(|node| node.text().collect::<String>().contains("豆瓣新碟榜"))
    else {
        return Vec::new();
    };
    let Some(parent) = heading_node.parent() else {
        return Vec::new();
    };
    let Some(container) = ElementRef::wrap(parent) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for row in container.select(&list) {
        let Some(anchor) = row.select(&link).next() else {
            continue;
        };
        let href = anchor.value().attr("href").unwrap_or("");
        let Some(id) = subject_id(href) else {
            continue;
        };
        let title = stripped_text(anchor);
        if title.is_empty() {
            continue;
        }
        let entry_text = row
            .select(&entry)
            .next()
            .map(|node| node.text().collect::<String>())
            .unwrap_or_default();
        let artist = entry_text
            .split_once('/')
            .map(|(_, rest)| rest.trim().to_string())
            .unwrap_or_default();
        items.push(MusicExploreItem {
            id,
            entity: MusicExploreEntity::Album,
            title: title.clone(),
            artist_name: artist,
            artist_id: None,
            album: Some(title),
            cover: None,
            listen_count: None,
            release_date: None,
        });
    }
    items
}

fn stripped_text(node: ElementRef<'_>) -> String {
    node.text()
        .map(str::trim)
        .find(|value| !value.is_empty())
        .unwrap_or("")
        .to_string()
}

fn subject_id(href: &str) -> Option<String> {
    subject_pattern()
        .captures(href)
        .and_then(|caps| caps.get(1).map(|m| m.as_str().to_string()))
}

fn date_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"^\d{4}(?:-\d{1,2}(?:-\d{1,2})?)?$").expect("date"))
}

fn subject_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"/subject/(\d+)").expect("subject"))
}

/// Douban music subject ids are numeric. MusicBrainz UUIDs are not.
pub(crate) fn is_subject_id(value: &str) -> bool {
    let value = value.trim();
    (1..=16).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn payload_error(value: &Value) -> bool {
    match value.get("error") {
        Some(Value::Null) | None => {}
        Some(Value::String(text)) if text.trim().is_empty() => {}
        Some(_) => return true,
    }
    match value.get("code") {
        None | Some(Value::Null) => false,
        Some(Value::Number(number)) if number.as_i64() == Some(0) || number.as_u64() == Some(0) => {
            false
        }
        Some(Value::String(text)) if text == "0" => false,
        Some(_) => true,
    }
}

fn frodo_signature(url: &str, timestamp: &str) -> String {
    let request_path = url::Url::parse(url)
        .map(|parsed| parsed.path().to_owned())
        .unwrap_or_else(|_| url.to_owned());
    let encoded = percent_encoding::percent_encode(request_path.as_bytes(), NON_ALPHANUMERIC);
    let payload = format!("GET&{encoded}&{timestamp}");
    let mut mac = Hmac::<Sha1>::new_from_slice(FRODO_API_SECRET).expect("fixed HMAC key");
    mac.update(payload.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

fn parse_album_related(value: &Value, subject_id: &str) -> MusicAlbumDetails {
    let mut album = value
        .get("subject")
        .and_then(|subject| album_from_item(subject, None))
        .filter(|album| album.id == subject_id)
        .unwrap_or_else(|| blank_album(subject_id));
    album.source = Some(MusicCatalogSource::DoubanMusic);
    MusicAlbumDetails {
        album,
        release_id: None,
        selected_release: None,
        tracks: Vec::new(),
        tracks_complete: true,
        related: related_albums(value, subject_id),
    }
}

fn blank_album(subject_id: &str) -> MusicAlbum {
    MusicAlbum {
        id: subject_id.to_string(),
        title: String::new(),
        artist_id: None,
        artist_name: String::new(),
        release_date: None,
        release_type: None,
        track_count: None,
        cover: None,
        source: None,
    }
}

fn related_albums(value: &Value, subject_id: &str) -> Vec<MusicAlbum> {
    let mut related: Vec<MusicAlbum> = Vec::new();
    for item in recommendation_rows(value) {
        let Some(mut album) = album_from_item(item, Some(subject_id)) else {
            continue;
        };
        album.source = Some(MusicCatalogSource::DoubanMusic);
        if related.iter().any(|existing| existing.id == album.id) {
            continue;
        }
        related.push(album);
        if related.len() == RELATED_LIMIT {
            break;
        }
    }
    related
}

fn recommendation_rows(value: &Value) -> Vec<&Value> {
    if let Some(rows) = value.as_array() {
        return rows.iter().collect();
    }
    const KEYS: &[&str] = &[
        "subject_collection_items",
        "recommendations",
        "subjects",
        "items",
        "musics",
    ];
    KEYS.iter()
        .find_map(|key| {
            value
                .get(*key)
                .and_then(Value::as_array)
                .filter(|rows| !rows.is_empty())
        })
        .map(|rows| rows.iter().collect())
        .unwrap_or_default()
}

fn album_from_item(item: &Value, skip_id: Option<&str>) -> Option<MusicAlbum> {
    if !item.is_object() {
        return None;
    }
    let target = item_target(item);
    if !is_music(item, target) {
        return None;
    }
    let id = first_id(&[target.get("id"), item.get("target_id"), item.get("id")])?;
    if skip_id.is_some_and(|skip| skip == id) {
        return None;
    }
    let title = first_title(&[target.get("title"), target.get("name")])?;
    Some(MusicAlbum {
        id,
        title,
        artist_id: None,
        artist_name: artist_name(target),
        release_date: release_date(target),
        release_type: None,
        track_count: None,
        cover: cover_url(target),
        source: None,
    })
}

fn item_target(item: &Value) -> &Value {
    item.get("target")
        .filter(|target| target.is_object())
        .or_else(|| item.get("subject").filter(|subject| subject.is_object()))
        .unwrap_or(item)
}

fn is_music(item: &Value, target: &Value) -> bool {
    if let Some(kind) = folded(item, "target_type") {
        if !matches!(kind.as_str(), "music" | "音乐" | "subject") {
            return false;
        }
    }
    if let Some(kind) = folded(target, "type") {
        if !matches!(kind.as_str(), "music" | "音乐") {
            return false;
        }
    }
    let type_name = target
        .get("type_name")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            target
                .get("subtype")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
        });
    if let Some(type_name) = type_name {
        let type_name = type_name.trim();
        if type_name != "音乐" && type_name != "music" {
            return false;
        }
    }
    true
}

fn folded(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(|text| text.trim().to_lowercase())
        .filter(|text| !text.is_empty())
}

fn first_id(values: &[Option<&Value>]) -> Option<String> {
    values.iter().copied().find_map(id_text)
}

fn id_text(value: Option<&Value>) -> Option<String> {
    let text = match value? {
        Value::String(text) => text.trim().to_string(),
        Value::Number(number) if number.is_i64() || number.is_u64() => number.to_string(),
        _ => return None,
    };
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn first_title(values: &[Option<&Value>]) -> Option<String> {
    values.iter().copied().find_map(|value| {
        let text = value?.as_str()?.trim();
        if text.is_empty() || text.chars().any(char::is_control) {
            None
        } else {
            Some(text.to_string())
        }
    })
}

fn artist_name(target: &Value) -> String {
    let names = structured_artists(target);
    if !names.is_empty() {
        return names.join(" / ");
    }
    target
        .get("card_subtitle")
        .and_then(Value::as_str)
        .and_then(subtitle_artist)
        .unwrap_or_default()
}

fn structured_artists(target: &Value) -> Vec<String> {
    let Some(values) = artist_source(target) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    match values {
        Value::String(text) => push_artist(&mut names, text),
        Value::Array(items) => {
            for item in items {
                let text = item
                    .get("name")
                    .and_then(Value::as_str)
                    .or_else(|| item.as_str())
                    .unwrap_or("");
                push_artist(&mut names, text);
            }
        }
        _ => {}
    }
    names
}

fn artist_source(target: &Value) -> Option<&Value> {
    let attrs = target.get("attrs");
    [
        target.get("artists"),
        target.get("artist_names"),
        target.get("author"),
        target.get("singer"),
        attrs.and_then(|attrs| attrs.get("singer")),
    ]
    .into_iter()
    .find(|value| match value {
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        _ => false,
    })?
}

fn push_artist(names: &mut Vec<String>, text: &str) {
    let text = text.trim();
    if text.is_empty() || names.iter().any(|name| name == text) {
        return;
    }
    names.push(text.to_string());
}

fn subtitle_artist(subtitle: &str) -> Option<String> {
    let artist = subtitle_split()
        .splitn(subtitle, 2)
        .next()
        .unwrap_or("")
        .trim();
    if artist.is_empty() || date_pattern().is_match(artist) {
        None
    } else {
        Some(artist.to_string())
    }
}

fn subtitle_split() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"\s+/\s+").expect("subtitle"))
}

fn release_date(target: &Value) -> Option<String> {
    let published = target
        .get("pubdate")
        .or_else(|| target.pointer("/attrs/pubdate"));
    let first = match published {
        Some(Value::Array(items)) => items.first().and_then(Value::as_str),
        Some(Value::String(text)) => Some(text.as_str()),
        _ => None,
    };
    if let Some(text) = first.map(str::trim).filter(|text| !text.is_empty()) {
        return Some(text.to_string());
    }
    match target.get("year") {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.trim().to_string()),
        Some(Value::Number(number)) if number.is_i64() || number.is_u64() => {
            Some(number.to_string())
        }
        _ => None,
    }
}

fn cover_url(target: &Value) -> Option<String> {
    [
        target.pointer("/pic/large"),
        target.pointer("/cover_img/url"),
        target.pointer("/cover/large"),
        target.pointer("/cover/normal"),
        target.pointer("/cover/url"),
        target.get("cover_url"),
        target.get("image"),
    ]
    .into_iter()
    .find_map(|value| {
        value
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    })
}

pub(crate) fn parse_tags(value: &str) -> Vec<String> {
    let tags = value
        .split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    if tags.is_empty() {
        vec!["流行".into()]
    } else {
        tags
    }
}

pub(crate) fn apply_cover_filter(
    items: Vec<MusicExploreItem>,
    with_cover: bool,
) -> Vec<MusicExploreItem> {
    if !with_cover {
        return items;
    }
    items
        .into_iter()
        .filter(|item| item.cover.is_some())
        .collect()
}

pub(crate) fn page_from_items(
    items: Vec<MusicExploreItem>,
    page: u32,
    pages: u32,
    total: Option<u32>,
) -> MusicExplorePage {
    let albums = items
        .iter()
        .map(|item| MusicAlbum {
            id: item.id.clone(),
            title: item.title.clone(),
            artist_id: None,
            artist_name: item.artist_name.clone(),
            release_date: item.release_date.clone(),
            release_type: None,
            track_count: None,
            cover: item.cover.clone(),
            source: Some(MusicCatalogSource::DoubanMusic),
        })
        .collect();
    MusicExplorePage {
        artists: Vec::new(),
        albums,
        recordings: Vec::new(),
        items,
        page,
        pages,
        total,
    }
}

pub(crate) fn intersect_by_id(pages: Vec<Vec<MusicExploreItem>>) -> Vec<MusicExploreItem> {
    let Some(first) = pages.first() else {
        return Vec::new();
    };
    let mut shared = first
        .iter()
        .map(|item| item.id.clone())
        .collect::<HashSet<_>>();
    for page in pages.iter().skip(1) {
        let ids = page
            .iter()
            .map(|item| item.id.clone())
            .collect::<HashSet<_>>();
        shared = shared.intersection(&ids).cloned().collect();
    }
    first
        .iter()
        .filter(|item| shared.contains(&item.id))
        .cloned()
        .collect()
}
