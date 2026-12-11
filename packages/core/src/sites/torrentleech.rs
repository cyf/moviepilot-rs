//! TorrentLeech's cookie-authenticated JSON listing contract.
use super::{adapter::number, invalid, validate_url};
use crate::{
    models::{Media, Release, ReleaseMediaCategory, ResourceMediaKind, ResourceQuery, SiteConfig},
    providers::SiteSearchPage,
    AppError, Result,
};
use serde_json::Value;
use std::collections::HashSet;

pub(super) fn contains_chinese(keyword: &str) -> bool {
    keyword
        .chars()
        .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

pub(super) fn localized_query(query: &ResourceQuery, media: &Media) -> Option<ResourceQuery> {
    if !contains_chinese(query.keyword()) {
        return None;
    }
    let year = media.year.as_str();
    let year_suffix = if year.len() == 4 && year.bytes().all(|digit| digit.is_ascii_digit()) {
        format!(" {year}")
    } else {
        String::new()
    };
    let include_year = !year_suffix.is_empty() && query.keyword().ends_with(&year_suffix);
    std::iter::once(&media.original_title)
        .chain(&media.aliases)
        .map(|title| title.trim())
        .filter(|title| !contains_chinese(title) && title.chars().any(char::is_alphanumeric))
        .find_map(|title| {
            let keyword = if include_year {
                format!("{title}{year_suffix}")
            } else {
                title.to_owned()
            };
            let query = match query {
                ResourceQuery::Text { .. } => ResourceQuery::Text { query: keyword },
                ResourceQuery::Categorized { kind, .. } => ResourceQuery::Categorized {
                    query: keyword,
                    kind: *kind,
                },
                ResourceQuery::TvSeason { season, media, .. } => ResourceQuery::TvSeason {
                    query: keyword,
                    season: *season,
                    media: media.clone(),
                },
                ResourceQuery::MovieTitle { media, .. } => ResourceQuery::MovieTitle {
                    query: keyword,
                    media: media.clone(),
                },
                ResourceQuery::Imdb { .. } => return None,
            };
            query.validate().ok().map(|_| query)
        })
}

// TorrentLeech category IDs and names from Prowlarr's TorrentLeech definition.
pub(super) const CATEGORY_NAMES: &[(u64, &str)] = &[
    (8, "Movies Cam"),
    (9, "Movies TS/TC"),
    (11, "Movies DVDRip/DVDScreener"),
    (12, "Movies DVD-R"),
    (13, "Movies Bluray"),
    (14, "Movies BlurayRip"),
    (15, "Movies Boxsets"),
    (16, "Music videos"),
    (17, "Games PC"),
    (18, "Games XBOX"),
    (19, "Games XBOX360"),
    (20, "Games PS2"),
    (21, "Games Mac"),
    (22, "Games PSP"),
    (23, "PC ISO"),
    (24, "PC Mac"),
    (25, "PC Mobile"),
    (26, "TV Episodes"),
    (27, "TV Boxsets"),
    (28, "Games Wii"),
    (29, "Documentaries"),
    (30, "Games Nintendo DS"),
    (31, "Audio"),
    (32, "TV Episodes HD"),
    (33, "PC 0-day"),
    (34, "TV Anime"),
    (35, "TV Cartoons"),
    (36, "Movies Foreign"),
    (37, "Movies WEBRip"),
    (38, "Education"),
    (39, "Games PS4"),
    (40, "Games XBOXONE"),
    (42, "Games Mac"),
    (43, "Movies HDRip"),
    (44, "TV Foreign"),
    (45, "Books EBooks"),
    (46, "Books Comics"),
    (47, "Movies 4K"),
    (48, "Games Nintendo Switch"),
    (49, "Games PS5"),
];

pub(super) fn categories(kind: ResourceMediaKind) -> &'static [u64] {
    match kind {
        ResourceMediaKind::Movie => &[8, 9, 11, 12, 13, 14, 15, 29, 36, 37, 43, 47],
        ResourceMediaKind::Tv => &[26, 27, 32, 34, 35, 44],
    }
}
fn tags(row: &Value) -> Vec<String> {
    let mut labels = Vec::new();
    let push = |labels: &mut Vec<String>, value: &str| {
        let label = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if !label.is_empty()
            && label.len() <= 64
            && !label.chars().any(char::is_control)
            && !labels.iter().any(|existing| existing == &label)
            && labels.len() < 32
        {
            labels.push(label);
        }
    };
    match &row["tags"] {
        Value::Array(items) => {
            for item in items {
                if let Some(value) = item.as_str() {
                    push(&mut labels, value);
                }
            }
        }
        Value::String(value) if !value.is_empty() => {
            for part in value.split([',', ';', '|']) {
                push(&mut labels, part);
            }
        }
        _ => {}
    }
    labels
}
fn media_category(row: &Value) -> Option<ReleaseMediaCategory> {
    let category = number(row.get("categoryID").unwrap_or(&Value::Null)).ok()?;
    Some(match category {
        16 | 31 => ReleaseMediaCategory::Music,
        8 | 9 | 11 | 12 | 13 | 14 | 15 | 26 | 27 | 29 | 32 | 34 | 35 | 36 | 37 | 43 | 44 | 47 => {
            ReleaseMediaCategory::Video
        }
        17 | 18 | 19 | 20 | 21 | 22 | 23 | 24 | 25 | 28 | 30 | 33 | 38 | 39 | 40 | 42 | 45 | 46
        | 48 | 49 => ReleaseMediaCategory::Other,
        _ => return None,
    })
}

pub(super) fn parse(
    value: Value,
    config: &SiteConfig,
    query: &str,
    page: u32,
    category_ids: &[u64],
) -> Result<SiteSearchPage> {
    if value
        .get("error")
        .is_some_and(|error| !error.is_null() && error != false && error != 0 && error != "")
    {
        return Err(AppError::new(
            "site_api",
            "The site rejected the search. Check the saved session and account permissions.",
        ));
    }
    let rows = value
        .get("torrentList")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    if rows.len() > 100 {
        return Err(AppError::new(
            "site_limit",
            "The site returned too many releases in one response.",
        ));
    }
    let total = value.get("numFound").map(number).transpose()?;
    let offset = if query.is_empty() {
        u64::from(page) * 100
    } else {
        0
    };
    if total.is_some_and(|total| !rows.is_empty() && total < offset + rows.len() as u64) {
        return Err(invalid());
    }
    let base = validate_url(&format!("{}/", config.url.trim_end_matches('/')))?;
    let mut ids = HashSet::new();
    let mut releases = Vec::new();
    for row in rows {
        if !category_ids.is_empty()
            && !number(&row["categoryID"]).is_ok_and(|id| category_ids.contains(&id))
        {
            continue;
        }
        let id = number(&row["fid"])?;
        if id == 0 || !ids.insert(id) {
            return Err(invalid());
        }
        let title = row["name"]
            .as_str()
            .filter(|title| {
                !title.trim().is_empty()
                    && title.len() <= 4096
                    && !title.chars().any(char::is_control)
            })
            .ok_or_else(invalid)?;
        let filename = row["filename"]
            .as_str()
            .filter(|name| {
                !name.is_empty()
                    && name.len() <= 4096
                    && ![".", ".."].contains(name)
                    && !name
                        .chars()
                        .any(|c| c.is_control() || c == '/' || c == '\\')
            })
            .ok_or_else(invalid)?;
        let mut download = base.clone();
        download
            .path_segments_mut()
            .map_err(|_| invalid())?
            .pop_if_empty()
            .extend(["download", &id.to_string(), filename]);
        releases.push(Release {
            guid: format!("site:{}:{id}", config.id),
            title: title.to_owned(),
            description: String::new(),
            labels: tags(row),
            indexer: config.name.clone(),
            download_url: download.into(),
            size: number(&row["size"])? as f64,
            seeders: u32::try_from(number(&row["seeders"])?).map_err(|_| invalid())?,
            protocol: "torrent".into(),
            info_hash: None,
            attributes: crate::models::ReleaseAttributes {
                imdb_id: crate::search::reported_imdb_id(&row["imdbID"]),
                media_category: media_category(row),
                published_at: crate::filters::facts::source_timestamp(&row["addedTimestamp"]),
                download_volume_factor: crate::filters::facts::source_factor(
                    &row["download_multiplier"],
                ),
                upload_volume_factor: Some(1.0),
                ..Default::default()
            },
        });
    }
    let more = total.map_or(rows.len() == 100, |total| {
        total > offset + rows.len() as u64
    });
    Ok(SiteSearchPage {
        releases,
        has_more: query.is_empty() && more,
        truncated: !query.is_empty() && more,
    })
}
