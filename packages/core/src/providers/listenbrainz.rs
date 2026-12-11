//! Credential-free ListenBrainz sitewide charts and fresh-release discovery.
use crate::{
    music::{MusicAlbum, MusicArtist, MusicExploreEntity, MusicExploreItem, MusicExplorePage},
    providers::{checked, endpoint},
    AppError, Result,
};
use reqwest::Client;
use serde_json::Value;

pub const DEFAULT_LISTENBRAINZ_URL: &str = "https://api.listenbrainz.org/1";
const COVER_BASE: &str = "https://coverartarchive.org";

pub struct ListenBrainz {
    pub client: Client,
    pub base: String,
}

impl ListenBrainz {
    pub async fn chart(
        &self,
        range_name: &str,
        entity: MusicExploreEntity,
        page: u32,
        count: u32,
    ) -> Result<Vec<MusicExploreItem>> {
        let count = count.clamp(1, 100);
        let offset = page.saturating_sub(1).saturating_mul(count);
        let (path, field) = match entity {
            MusicExploreEntity::Album => ("release-groups", "release_groups"),
            MusicExploreEntity::Recording => ("recordings", "recordings"),
        };
        let range = if CHART_RANGES.contains(&range_name) {
            range_name
        } else {
            "this_month"
        };
        let body = self
            .json(
                &format!("stats/sitewide/{path}"),
                &[
                    ("range", range.to_string()),
                    ("offset", offset.to_string()),
                    ("count", count.to_string()),
                ],
            )
            .await?;
        let rows = body
            .pointer(&format!("/payload/{field}"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut items = Vec::new();
        for row in rows {
            if let Some(item) = match entity {
                MusicExploreEntity::Album => album_item(&row),
                MusicExploreEntity::Recording => recording_item(&row),
            } {
                items.push(item);
            }
        }
        Ok(items)
    }

    pub async fn fresh_releases(
        &self,
        days: u32,
        sort: &str,
        past: bool,
        future: bool,
    ) -> Result<Vec<MusicExploreItem>> {
        let days = days.clamp(1, 90);
        let sort = if FRESH_SORTS.contains(&sort) {
            sort
        } else {
            "release_date"
        };
        let body = self
            .json(
                "explore/fresh-releases/",
                &[
                    ("days", days.to_string()),
                    ("sort", sort.to_string()),
                    ("past", past.to_string()),
                    ("future", future.to_string()),
                ],
            )
            .await?;
        let rows = body
            .pointer("/payload/releases")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(rows.iter().filter_map(fresh_item).collect())
    }

    async fn json(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        let url = endpoint(&self.base, path)?;
        let response = self
            .client
            .get(url)
            .query(query)
            .header("Accept", "application/json")
            .send()
            .await?;
        if response.status().as_u16() == 204 {
            return Ok(Value::Object(Default::default()));
        }
        let response = checked(response).await?;
        response.json().await.map_err(|error| {
            AppError::new(
                "music_response",
                format!("ListenBrainz returned an unexpected body: {error}"),
            )
        })
    }
}

const CHART_RANGES: &[&str] = &[
    "this_week",
    "this_month",
    "this_year",
    "week",
    "month",
    "quarter",
    "half_yearly",
    "year",
    "all_time",
];
const FRESH_SORTS: &[&str] = &["release_date", "artist_credit_name", "release_name"];

fn recording_item(row: &Value) -> Option<MusicExploreItem> {
    let id = text(row, "recording_mbid")?;
    let title = text(row, "track_name")?;
    let artist_name = text(row, "artist_name").unwrap_or_default();
    let release_mbid = text(row, "caa_release_mbid").or_else(|| text(row, "release_mbid"));
    Some(MusicExploreItem {
        id,
        entity: MusicExploreEntity::Recording,
        title,
        artist_name: artist_name.clone(),
        artist_id: first_artist_id(row),
        album: text(row, "release_name"),
        cover: release_cover(release_mbid.as_deref()),
        listen_count: number(row, "listen_count"),
        release_date: None,
    })
}

fn album_item(row: &Value) -> Option<MusicExploreItem> {
    let id = text(row, "release_group_mbid")?;
    let title = text(row, "release_group_name")?;
    let artist_name = text(row, "artist_name").unwrap_or_default();
    let cover = release_cover(text(row, "caa_release_mbid").as_deref())
        .or_else(|| release_group_cover(&id));
    Some(MusicExploreItem {
        id: id.clone(),
        entity: MusicExploreEntity::Album,
        title: title.clone(),
        artist_name,
        artist_id: first_artist_id(row),
        album: Some(title),
        cover,
        listen_count: number(row, "listen_count"),
        release_date: None,
    })
}

fn fresh_item(row: &Value) -> Option<MusicExploreItem> {
    let id = text(row, "release_group_mbid")?;
    let title = text(row, "release_name")?;
    let artist_name = text(row, "artist_credit_name").unwrap_or_default();
    let cover = release_cover(text(row, "caa_release_mbid").as_deref())
        .or_else(|| release_group_cover(&id));
    Some(MusicExploreItem {
        id: id.clone(),
        entity: MusicExploreEntity::Album,
        title: title.clone(),
        artist_name,
        artist_id: first_artist_id(row),
        album: Some(title),
        cover,
        listen_count: number(row, "listen_count"),
        release_date: text(row, "release_date"),
    })
}

fn text(row: &Value, key: &str) -> Option<String> {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn number(row: &Value, key: &str) -> Option<u32> {
    row.get(key).and_then(|value| {
        value
            .as_u64()
            .or_else(|| value.as_i64().map(|n| n.max(0) as u64))
            .or_else(|| value.as_f64().map(|n| n.max(0.0) as u64))
            .and_then(|n| u32::try_from(n).ok())
    })
}

fn first_artist_id(row: &Value) -> Option<String> {
    row.get("artist_mbids")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first())
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn release_cover(release_mbid: Option<&str>) -> Option<String> {
    release_mbid.map(|id| format!("{COVER_BASE}/release/{id}/front-500"))
}

fn release_group_cover(id: &str) -> Option<String> {
    Some(format!("{COVER_BASE}/release-group/{id}/front-500"))
}

pub(crate) fn filter_items(
    mut items: Vec<MusicExploreItem>,
    sort_by: &str,
    min_listen_count: u32,
    with_cover: bool,
    count: u32,
) -> Vec<MusicExploreItem> {
    items.retain(|item| {
        item.listen_count.unwrap_or(0) >= min_listen_count && (!with_cover || item.cover.is_some())
    });
    let ascending = sort_by == "listen_count.asc";
    items.sort_by(|a, b| {
        let left = a.listen_count.unwrap_or(0);
        let right = b.listen_count.unwrap_or(0);
        if ascending {
            left.cmp(&right)
        } else {
            right.cmp(&left)
        }
    });
    items.truncate(count.max(1) as usize);
    items
}

pub(crate) fn page_from_items(
    items: Vec<MusicExploreItem>,
    page: u32,
    pages: u32,
) -> MusicExplorePage {
    let mut albums = Vec::new();
    let mut artists = Vec::new();
    let mut recordings = Vec::new();
    let mut seen_artists = std::collections::HashSet::new();
    for item in &items {
        if let Some(artist_id) = &item.artist_id {
            if seen_artists.insert(artist_id.clone()) {
                artists.push(MusicArtist {
                    id: artist_id.clone(),
                    name: item.artist_name.clone(),
                    sort_name: item.artist_name.clone(),
                    country: None,
                    disambiguation: None,
                    image: None,
                    source: None,
                });
            }
        }
        match item.entity {
            MusicExploreEntity::Album => albums.push(MusicAlbum {
                id: item.id.clone(),
                title: item.title.clone(),
                artist_id: item.artist_id.clone(),
                artist_name: item.artist_name.clone(),
                release_date: item.release_date.clone(),
                release_type: None,
                track_count: None,
                cover: item.cover.clone(),
                source: None,
            }),
            MusicExploreEntity::Recording => recordings.push(item.clone()),
        }
    }
    MusicExplorePage {
        artists,
        albums,
        recordings,
        items,
        page,
        pages,
        total: None,
    }
}
