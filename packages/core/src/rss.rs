use crate::{models::*, providers, AppError, Result};
use quick_xml::{
    escape::unescape,
    events::{BytesStart, Event},
    name::ResolveResult,
    NsReader, XmlVersion,
};

const MAX_BYTES: usize = 4 * 1024 * 1024;
fn invalid() -> AppError {
    AppError::new(
        "rss_invalid",
        "The feed is not valid RSS/Atom/Torznab XML or exceeds its limits.",
    )
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum FeedKind {
    Rss,
    Atom,
}
pub fn validate_url(value: &str) -> Result<url::Url> {
    let url = url::Url::parse(value)
        .map_err(|_| AppError::new("rss_url", "Enter a valid HTTP(S) feed URL."))?;
    if !["http", "https"].contains(&url.scheme())
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::new(
            "rss_url",
            "Feed URLs must use HTTP(S) without embedded usernames, passwords, or fragments.",
        ));
    }
    Ok(url)
}
pub fn feed_due(feed: &RssFeed, now: chrono::DateTime<chrono::Utc>) -> bool {
    feed.enabled
        && feed
            .last_run
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|last| {
                now.signed_duration_since(last).num_minutes() >= feed.interval_minutes.max(5) as i64
            })
            .unwrap_or(true)
}
pub async fn fetch(
    client: &reqwest::Client,
    url: &str,
    name: &str,
    headers: &[(&str, &str)],
) -> Result<Vec<Release>> {
    validate_url(url)?;
    let mut response = providers::get(client, url, headers, &[]).await?;
    if response
        .content_length()
        .is_some_and(|len| len > MAX_BYTES as u64)
    {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return Err(invalid());
        }
        bytes.extend_from_slice(&chunk);
    }
    parse(&bytes, url, name)
}
#[derive(Default)]
struct Item {
    title: String,
    description: String,
    labels: Vec<String>,
    link: String,
    guid: String,
    enclosure: Option<(String, Option<f64>)>,
    magnet_url: String,
    size: Option<f64>,
    seeders: u32,
    hash: Option<String>,
    attributes: ReleaseAttributes,
    torznab_categories: Vec<Option<u64>>,
}

fn reported_size(value: &str) -> Option<f64> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|size| size.is_finite() && *size > 0.0)
}

fn torrent_content_type(value: &str) -> bool {
    let mime = value.split(';').next().unwrap_or_default().trim();
    mime.eq_ignore_ascii_case("application/x-bittorrent")
        || mime.eq_ignore_ascii_case("application/bittorrent")
        || mime.eq_ignore_ascii_case("application/octet-stream")
}

fn attributes(event: &BytesStart<'_>, reader: &NsReader<&[u8]>, item: &mut Item) -> Result<()> {
    let mut values = std::collections::HashMap::new();
    for attr in event.attributes() {
        let attr = attr.map_err(|_| invalid())?;
        let value = attr
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|_| invalid())?
            .into_owned();
        values.insert(attr.key.into_inner(), value);
    }
    let content_type = values.get("type").map(String::as_str);
    let mut enclosure = |href: &str| {
        if item.enclosure.is_none()
            && !href.trim().is_empty()
            && (href.trim_start().starts_with("magnet:")
                || content_type.is_none_or(torrent_content_type))
        {
            let size = values.get("length").and_then(|value| reported_size(value));
            item.enclosure = Some((href.trim().to_owned(), size));
        }
    };
    match event.local_name().as_ref() {
        "enclosure" => {
            if let Some(url) = values.get("url") {
                enclosure(url);
            }
        }
        "link" => {
            // Atom entries commonly use empty <link href="..." rel="..."/>.
            if let Some(href) = values.get("href") {
                let rel = values.get("rel").map(String::as_str).unwrap_or("alternate");
                if rel == "enclosure" || content_type.is_some_and(torrent_content_type) {
                    enclosure(href);
                } else if item.link.is_empty()
                    && (matches!(rel, "alternate" | "self" | "related")
                        || !values.contains_key("rel"))
                {
                    item.link = href.clone();
                }
            }
        }
        "category" => {
            if let Some(term) = values.get("term") {
                item.labels.push(term.clone());
            }
        }
        "attr" => {
            if values.get("name").is_some_and(|name| name == "category")
                && matches!(reader.resolver().resolve_element(event.name()).0, ResolveResult::Bound(namespace)
                    if namespace.as_ref() == "http://torznab.com/schemas/2015/feed")
            {
                // Only explicitly normalized Torznab attributes establish the
                // hierarchy. Ordinary RSS categories can be tracker-native IDs
                // or localized labels, so they remain display/filter labels.
                item.torznab_categories
                    .push(values.get("value").and_then(|value| {
                        let value = value.trim();
                        (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
                            .then(|| value.parse().ok())
                            .flatten()
                    }));
            }
            if let (Some(name), Some(value)) = (values.get("name"), values.get("value")) {
                match name.as_str() {
                    "seeders" => item.seeders = value.parse().unwrap_or(0),
                    "size" => item.size = reported_size(value).or(item.size),
                    "infohash" => item.hash = Some(value.clone()),
                    "imdb" | "imdbid" if crate::search::valid_imdb_id(value) => {
                        item.attributes.imdb_id = Some(value.clone());
                    }
                    "imdb" if item.attributes.imdb_id.is_none() => {
                        item.attributes.imdb_id = value
                            .parse::<u64>()
                            .ok()
                            .filter(|id| *id > 0)
                            .map(|id| format!("tt{id:07}"))
                            .filter(|id| crate::search::valid_imdb_id(id));
                    }
                    "downloadvolumefactor" => {
                        item.attributes.download_volume_factor =
                            value.parse().ok().and_then(crate::filters::facts::factor)
                    }
                    "uploadvolumefactor" => {
                        item.attributes.upload_volume_factor =
                            value.parse().ok().and_then(crate::filters::facts::factor)
                    }
                    "magneturl" if item.magnet_url.is_empty() => item.magnet_url = value.clone(),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    Ok(())
}
fn entry_tag(kind: FeedKind) -> &'static str {
    match kind {
        FeedKind::Rss => "item",
        FeedKind::Atom => "entry",
    }
}
fn finish_item(item: Item, base: &url::Url, name: &str, releases: &mut Vec<Release>) -> Result<()> {
    let mut item = item;
    item.attributes.media_category =
        crate::filters::facts::torznab_categories(item.torznab_categories);
    let (source, enclosure_size) = item.enclosure.unwrap_or_else(|| {
        let source = if item.magnet_url.is_empty() {
            item.link
        } else {
            item.magnet_url
        };
        (source, None)
    });
    if item.title.is_empty() || source.is_empty() {
        return Ok(());
    }
    let url = base.join(&source).map_err(|_| invalid())?;
    if !["http", "https", "magnet"].contains(&url.scheme())
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Ok(());
    }
    releases.push(Release {
        guid: if item.guid.is_empty() {
            url.to_string()
        } else {
            item.guid
        },
        title: item.title,
        description: crate::filters::description_text(&item.description),
        labels: item.labels,
        indexer: name.into(),
        download_url: url.to_string(),
        size: item.size.or(enclosure_size).unwrap_or_default(),
        seeders: item.seeders,
        protocol: "torrent".into(),
        info_hash: item.hash,
        attributes: item.attributes,
    });
    Ok(())
}
pub fn parse(bytes: &[u8], base: &str, name: &str) -> Result<Vec<Release>> {
    if bytes.len() > MAX_BYTES {
        return Err(invalid());
    }
    let base = validate_url(base)?;
    let mut reader = NsReader::from_reader(bytes);
    let mut item: Option<(u32, Item)> = None;
    let mut field = String::new();
    let mut value = String::new();
    let mut text_run = String::new();
    let mut kind: Option<FeedKind> = None;
    let mut depth = 0u32;
    let mut releases = Vec::new();
    let mut item_count = 0;
    loop {
        let event = reader.read_event().map_err(|_| invalid())?;
        if !text_run.is_empty() && !matches!(&event, Event::Text(_) | Event::GeneralRef(_)) {
            let text = text_run.trim_matches([' ', '\t', '\r', '\n']);
            value.push_str(&unescape(text).map_err(|_| invalid())?);
            text_run.clear();
        }
        match event {
            Event::Start(event) => {
                let tag = event.local_name().into_inner();
                if depth == 0 {
                    kind = match tag {
                        "rss" => Some(FeedKind::Rss),
                        "feed" => Some(FeedKind::Atom),
                        _ => return Err(invalid()),
                    };
                }
                let Some(feed) = kind else {
                    return Err(invalid());
                };
                depth += 1;
                if depth > 64 {
                    return Err(invalid());
                }
                if tag == entry_tag(feed) {
                    if item.is_some() {
                        return Err(invalid());
                    }
                    item_count += 1;
                    if item_count > 1000 {
                        return Err(invalid());
                    }
                    item = Some((depth, Item::default()));
                } else if let Some((_, item)) = item
                    .as_mut()
                    .filter(|(entry_depth, _)| depth == *entry_depth + 1)
                {
                    attributes(&event, &reader, item)?;
                    if [
                        "title",
                        "description",
                        "summary",
                        "content",
                        "category",
                        "link",
                        "guid",
                        "id",
                        "size",
                        "seeders",
                        "pubDate",
                        "published",
                        "updated",
                    ]
                    .contains(&tag)
                    {
                        field = tag.into();
                        value.clear();
                    }
                }
            }
            Event::Empty(event) => {
                if depth == 0 {
                    kind = match event.local_name().as_ref() {
                        "rss" => Some(FeedKind::Rss),
                        "feed" => Some(FeedKind::Atom),
                        _ => return Err(invalid()),
                    };
                }
                if let Some((_, item)) = item
                    .as_mut()
                    .filter(|(entry_depth, _)| depth == *entry_depth)
                {
                    attributes(&event, &reader, item)?;
                }
            }
            Event::Text(text) if !field.is_empty() => text_run.push_str(&text),
            Event::GeneralRef(reference) if !field.is_empty() => {
                text_run.push('&');
                text_run.push_str(&reference);
                text_run.push(';');
            }
            Event::CData(text) if !field.is_empty() => value.push_str(&text),
            Event::End(event) => {
                depth = depth.checked_sub(1).ok_or_else(invalid)?;
                let local = event.local_name();
                let Some(feed) = kind else {
                    return Err(invalid());
                };
                if local.as_ref() == entry_tag(feed) {
                    if let Some((_, item)) = item.take() {
                        finish_item(item, &base, name, &mut releases)?;
                    }
                    field.clear();
                } else if local.as_ref() == field {
                    if let Some((_, item)) = item
                        .as_mut()
                        .filter(|(entry_depth, _)| depth == *entry_depth)
                    {
                        match field.as_str() {
                            "title" => item.title = value.clone(),
                            "description" | "summary" | "content" => {
                                if item.description.is_empty() || field == "description" {
                                    item.description = value.clone();
                                }
                            }
                            "category" => {
                                if !value.trim().is_empty() {
                                    item.labels.push(value.clone());
                                }
                            }
                            "link" => {
                                if item.link.is_empty() && !value.trim().is_empty() {
                                    item.link = value.clone();
                                }
                            }
                            "guid" | "id" => item.guid = value.clone(),
                            "size" => item.size = reported_size(&value).or(item.size),
                            "seeders" => item.seeders = value.parse().unwrap_or(0),
                            "pubDate" | "published" => {
                                item.attributes.published_at =
                                    crate::filters::facts::timestamp(&value);
                            }
                            "updated" if item.attributes.published_at.is_none() => {
                                item.attributes.published_at =
                                    crate::filters::facts::timestamp(&value);
                            }
                            _ => {}
                        }
                    }
                    field.clear();
                    value.clear();
                }
            }
            Event::DocType(_) => return Err(invalid()),
            Event::Eof => break,
            _ => {}
        }
    }
    if kind.is_none() || item.is_some() || depth != 0 {
        return Err(invalid());
    }
    Ok(releases)
}

#[cfg(test)]
#[path = "../tests/unit/rss.rs"]
mod tests;
