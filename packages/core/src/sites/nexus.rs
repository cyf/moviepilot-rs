use super::{invalid, validate_url};
use crate::{
    models::{Release, SiteConfig},
    providers::SiteSearchPage,
    AppError, Result,
};
use scraper::{ElementRef, Html, Selector};
use std::collections::HashSet;
fn select(value: &str) -> Selector {
    Selector::parse(value).expect("static tracker selector")
}
fn text(element: ElementRef<'_>) -> String {
    element
        .text()
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn cells(row: ElementRef<'_>) -> Vec<ElementRef<'_>> {
    row.children()
        .filter_map(ElementRef::wrap)
        .filter(|node| ["td", "th"].contains(&node.value().name()))
        .collect()
}
fn size(value: &str) -> Result<f64> {
    let text = value
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',')
        .collect::<String>()
        .to_ascii_uppercase();
    let units = [
        ("TIB", 1024f64.powi(4)),
        ("GIB", 1024f64.powi(3)),
        ("MIB", 1024f64.powi(2)),
        ("KIB", 1024f64),
        ("TB", 1024f64.powi(4)),
        ("GB", 1024f64.powi(3)),
        ("MB", 1024f64.powi(2)),
        ("KB", 1024f64),
        ("B", 1.),
    ];
    for (unit, factor) in units {
        if let Some(number) = text.strip_suffix(unit) {
            let bytes = number.parse::<f64>().map_err(|_| invalid())? * factor;
            if bytes.is_finite() && bytes >= 0. && bytes <= u64::MAX as f64 {
                return Ok(bytes);
            }
            return Err(invalid());
        }
    }
    Err(invalid())
}
fn url(base: &url::Url, href: &str) -> Result<url::Url> {
    let resolved = base.join(href).map_err(|_| invalid())?;
    if resolved.origin() != base.origin()
        || !resolved.username().is_empty()
        || resolved.password().is_some()
        || resolved.fragment().is_some()
        || href.len() > 16384
    {
        return Err(invalid());
    }
    Ok(resolved)
}
fn looks_like_datetime(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 10
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit)
}
fn class_tokens(row: ElementRef<'_>) -> HashSet<String> {
    let mut tokens = HashSet::new();
    for element in row.select(&select("*[class]")) {
        for token in element
            .value()
            .attr("class")
            .unwrap_or_default()
            .split_whitespace()
        {
            tokens.insert(token.to_ascii_lowercase());
        }
    }
    for image in row.select(&select("img")) {
        for attr in ["alt", "title", "src", "class"] {
            for token in image
                .value()
                .attr(attr)
                .unwrap_or_default()
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .filter(|token| !token.is_empty())
            {
                tokens.insert(token.to_ascii_lowercase());
            }
        }
    }
    tokens
}
fn download_volume_factor(tokens: &HashSet<String>) -> Option<f64> {
    // Specific free/discount markers first. Bare twoup is upload-only and keeps
    // normal download credit; unmarked rows leave the factor unknown.
    if tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "free" | "twoupfree" | "pro_free" | "pro_free2up" | "profree" | "profree2up"
        )
    }) {
        return Some(0.);
    }
    if tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "thirtypercent"
                | "twoupthirtypercent"
                | "pro_30pctdown"
                | "pro_30pctdown2up"
                | "pro30pctdown"
                | "pro30pctdown2up"
        )
    }) {
        return Some(0.3);
    }
    if tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "halfdown"
                | "twouphalfdown"
                | "pro_50pctdown"
                | "pro_50pctdown2up"
                | "pro50pctdown"
                | "pro50pctdown2up"
        )
    }) {
        return Some(0.5);
    }
    if tokens.contains("twoup") || tokens.contains("pro_2up") || tokens.contains("pro2up") {
        return Some(1.);
    }
    None
}
fn row_timestamps(row: ElementRef<'_>) -> (Option<String>, Option<String>, bool) {
    let mut published_at = None;
    let mut promotion_expires_at = None;
    let mut unknown_expiry = false;
    for element in row.select(&select("*[title]")) {
        let title = element.value().attr("title").unwrap_or_default().trim();
        if title.is_empty() || title.len() > 64 || !looks_like_datetime(title) {
            continue;
        }
        match crate::filters::facts::timestamp(title) {
            Some(instant) => {
                let promotional = element
                    .value()
                    .attr("class")
                    .map(|value| value.to_ascii_lowercase())
                    .is_some_and(|value| {
                        value.split_whitespace().any(|token| {
                            matches!(
                                token,
                                "free"
                                    | "twoupfree"
                                    | "halfdown"
                                    | "twouphalfdown"
                                    | "thirtypercent"
                                    | "twoupthirtypercent"
                                    | "pro_free"
                                    | "pro_free2up"
                                    | "pro_50pctdown"
                                    | "pro_50pctdown2up"
                                    | "pro_30pctdown"
                                    | "pro_30pctdown2up"
                            )
                        })
                    })
                    || element
                        .select(&select(
                            ".free, .twoupfree, .halfdown, .twouphalfdown, .thirtypercent, .twoupthirtypercent, img.pro_free, img.pro_free2up, img.pro_50pctdown, img.pro_50pctdown2up, img.pro_30pctdown, img.pro_30pctdown2up",
                        ))
                        .next()
                        .is_some();
                if promotional {
                    if promotion_expires_at.is_none() {
                        promotion_expires_at = Some(instant);
                    }
                } else if published_at.is_none() {
                    published_at = Some(instant);
                }
            }
            None => {
                // Timezone-free or otherwise unparseable titles stay unknown; an
                // explicit free/discount expiry that cannot be normalized clears
                // the download factor, matching M-Team's unknown-expiry guard.
                let promotional = element
                    .value()
                    .attr("class")
                    .map(|value| value.to_ascii_lowercase())
                    .is_some_and(|value| {
                        value.split_whitespace().any(|token| {
                            token.contains("free")
                                || token.contains("half")
                                || token.contains("thirty")
                                || token.contains("pctdown")
                        })
                    });
                if promotional {
                    unknown_expiry = true;
                }
            }
        }
    }
    (published_at, promotion_expires_at, unknown_expiry)
}
pub(super) fn row_imdb_id(row: ElementRef<'_>) -> Option<String> {
    let anchors = select("a[href]");
    let mut imdb_links = row
        .select(&anchors)
        .filter_map(|anchor| crate::search::imdb_title_id(anchor.value().attr("href")?))
        .filter(|id| id[2..].bytes().any(|digit| digit != b'0'));
    imdb_links
        .next()
        .filter(|id| imdb_links.all(|other| other == *id))
}

fn release_attributes(row: ElementRef<'_>) -> crate::models::ReleaseAttributes {
    let tokens = class_tokens(row);
    let (published_at, promotion_expires_at, unknown_expiry) = row_timestamps(row);
    let download_volume_factor = if unknown_expiry {
        None
    } else {
        download_volume_factor(&tokens)
    };
    crate::models::ReleaseAttributes {
        imdb_id: row_imdb_id(row),
        published_at,
        promotion_expires_at,
        download_volume_factor,
        upload_volume_factor: (!unknown_expiry
            && tokens.iter().any(|token| {
                token.starts_with("twoup")
                    || ((token.starts_with("pro_") || token.starts_with("pro"))
                        && token.ends_with("2up"))
            }))
        .then_some(2.0),
        ..Default::default()
    }
}
fn normalize_label(value: &str) -> Option<String> {
    let label = value
        .replace(['[', ']'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if label.is_empty()
        || label.len() > 32
        || label.chars().any(char::is_control)
        || looks_like_datetime(&label)
        || matches!(
            label.to_ascii_lowercase().as_str(),
            "download"
                | "downloads"
                | "seeders"
                | "leechers"
                | "size"
                | "name"
                | "added"
                | "unbookmarked"
                | "bookmarked"
                | "收藏"
                | "下载"
                | "下载本种"
                | "名稱"
                | "名称"
                | "大小"
                | "做种"
                | "做種"
        )
        || (label.chars().any(|c| c.is_ascii_digit())
            && [
                "天", "时", "分鐘", "分钟", "秒", "hour", "min", "day", "gib", "mib", "tib", "kb",
                "mb", "gb", "tb",
            ]
            .iter()
            .any(|unit| label.to_ascii_lowercase().contains(unit)))
    {
        return None;
    }
    Some(label)
}
fn push_label(labels: &mut Vec<String>, label: String) {
    if !labels.iter().any(|existing| existing == &label) && labels.len() < 32 {
        labels.push(label);
    }
}
fn row_labels(row: ElementRef<'_>) -> Vec<String> {
    let mut labels = Vec::new();
    for cell in cells(row).into_iter().take(2) {
        for image in cell.select(&select("img[alt], img[title]")) {
            if let Some(label) = image
                .value()
                .attr("alt")
                .or_else(|| image.value().attr("title"))
                .and_then(normalize_label)
            {
                push_label(&mut labels, label);
            }
        }
        for span in cell.select(&select("span[title]")) {
            if let Some(label) = span.value().attr("title").and_then(normalize_label) {
                push_label(&mut labels, label);
            }
        }
        for badge in cell.select(&select("span, font")) {
            if let Some(label) = normalize_label(&text(badge)) {
                push_label(&mut labels, label);
            }
        }
    }
    labels
}
fn row_description(row: ElementRef<'_>, title: &str) -> String {
    for font in row.select(&select("font.torrent")) {
        let value = text(font);
        if !value.is_empty() && value != title {
            return crate::filters::description_text(&value);
        }
    }
    String::new()
}
pub(super) fn document(html: &str) -> Result<Html> {
    if html.bytes().filter(|b| *b == b'<').count() > 200000 {
        return Err(AppError::new(
            "site_limit",
            "The tracker page contains too many elements.",
        ));
    }
    let document = Html::parse_document(html);
    if document
        .select(&select(
            "#cf-challenge-running, #challenge-form, script[src*='challenge-platform']",
        ))
        .next()
        .is_some()
    {
        return Err(AppError::new(
            "site_challenge",
            "The site requires a browser verification. Update its browser session credentials.",
        ));
    }
    if document
        .select(&select("input[type='password'], form[action*='takelogin']"))
        .next()
        .is_some()
    {
        return Err(AppError::new(
            "authentication",
            "The tracker session expired. Update the site cookie.",
        ));
    }
    Ok(document)
}
pub(super) fn parse(html: &str, config: &SiteConfig, page: u32) -> Result<SiteSearchPage> {
    let document = document(html)?;
    let base = validate_url(&format!("{}/", config.url.trim_end_matches('/')))?;
    let table = document
        .select(&select("table.torrents"))
        .next()
        .ok_or_else(invalid)?;
    let rows = table
        .select(&select("tr"))
        .filter(|row| {
            row.ancestors()
                .filter_map(ElementRef::wrap)
                .find(|node| node.value().name() == "table")
                .is_some_and(|node| node.id() == table.id())
        })
        .collect::<Vec<_>>();
    if rows.len() > 501 {
        return Err(AppError::new(
            "site_limit",
            "The site returned too many torrent rows.",
        ));
    }
    let header = rows
        .iter()
        .find(|row| row.select(&select(".colhead,th")).next().is_some())
        .copied()
        .ok_or_else(invalid)?;
    let headers = cells(header);
    let labels = headers
        .iter()
        .map(|cell| {
            format!(
                "{} {}",
                text(*cell),
                cell.select(&select("img"))
                    .map(|image| format!(
                        "{} {} {}",
                        image.value().attr("alt").unwrap_or_default(),
                        image.value().attr("title").unwrap_or_default(),
                        image.value().attr("src").unwrap_or_default()
                    ))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
            .to_lowercase()
        })
        .collect::<Vec<_>>();
    let size_column = labels
        .iter()
        .position(|v| v.contains("size") || v.contains("大小"))
        .ok_or_else(invalid)?;
    let seed_column = labels
        .iter()
        .position(|v| {
            v.contains("seeders")
                || v.contains("seeders.gif")
                || v.contains("做种")
                || v.contains("做種")
        })
        .ok_or_else(invalid)?;
    let mut releases = Vec::new();
    let mut ids = HashSet::new();
    for row in rows {
        if row.id() == header.id() {
            continue;
        }
        let mut details = None;
        let mut download = None;
        for anchor in row.select(&select("a[href]")) {
            let href = anchor.value().attr("href").unwrap_or_default();
            if href.contains("details.php?") {
                let link = url(&base, href)?;
                if !link.path().ends_with("details.php") {
                    continue;
                }
                let torrent_id = link
                    .query_pairs()
                    .find_map(|(key, value)| (key == "id").then(|| value.into_owned()))
                    .filter(|value| !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
                    .ok_or_else(invalid)?;
                let title = anchor
                    .value()
                    .attr("title")
                    .map(str::to_owned)
                    .filter(|v| !v.trim().is_empty())
                    .unwrap_or_else(|| text(anchor));
                let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
                if !title.trim().is_empty()
                    && details
                        .as_ref()
                        .is_none_or(|(_, old): &(String, String)| old.len() < title.len())
                {
                    details = Some((torrent_id, title));
                }
            } else if href.contains("download.php?") {
                let link = url(&base, href)?;
                if link.path().ends_with("download.php") {
                    download = Some(link);
                }
            }
        }
        let Some((torrent_id, title)) = details else {
            continue;
        };
        if title.len() > 4096
            || title.chars().any(char::is_control)
            || !ids.insert(torrent_id.clone())
        {
            return Err(invalid());
        }
        let columns = cells(row);
        let size = size(&text(*columns.get(size_column).ok_or_else(invalid)?))?;
        let count = text(*columns.get(seed_column).ok_or_else(invalid)?).replace([',', ' '], "");
        let seeders = if count == "-" {
            0
        } else {
            count.parse::<u32>().map_err(|_| invalid())?
        };
        let download = download.unwrap_or(
            base.join(&format!("download.php?id={torrent_id}"))
                .map_err(|_| invalid())?,
        );
        if download
            .query_pairs()
            .find(|(key, _)| key == "id")
            .is_some_and(|(_, value)| value != torrent_id)
        {
            return Err(invalid());
        }
        let description = row_description(row, &title);
        let labels = row_labels(row);
        releases.push(Release {
            attributes: release_attributes(row),
            guid: format!("site:{}:{torrent_id}", config.id),
            title,
            description,
            labels,
            indexer: config.name.clone(),
            download_url: download.into(),
            size,
            seeders,
            protocol: "torrent".into(),
            info_hash: None,
        });
    }
    let has_more = document
        .select(&select("a[href]"))
        .filter_map(|anchor| {
            base.join("torrents.php")
                .ok()?
                .join(anchor.value().attr("href")?)
                .ok()
        })
        .filter(|link| link.origin() == base.origin() && link.path().ends_with("torrents.php"))
        .any(|link| {
            link.query_pairs().any(|(key, value)| {
                key == "page" && value.parse::<u32>().is_ok_and(|next| next > page)
            })
        });
    Ok(SiteSearchPage {
        releases,
        has_more,
        truncated: false,
    })
}
