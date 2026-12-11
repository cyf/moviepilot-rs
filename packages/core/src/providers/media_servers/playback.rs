use super::{array, id, invalid, json, number, text, web_item_url, Jellyfin, Plex};
use crate::{
    models::{ServerMediaCounts, ServerPlaybackItem},
    providers::{endpoint, get, MediaServerProvider},
    AppError, Result,
};
use serde_json::Value;
use std::collections::HashSet;

pub(crate) fn unsupported() -> AppError {
    AppError::new(
        "server_playback_unsupported",
        "This media server does not provide this dashboard list.",
    )
}

pub(super) fn emby_counts(value: &Value) -> Result<ServerMediaCounts> {
    if !value.is_object() {
        return Err(invalid());
    }
    Ok(ServerMediaCounts {
        movies: number(&value["MovieCount"]).unwrap_or_default(),
        shows: number(&value["SeriesCount"]).unwrap_or_default(),
        episodes: number(&value["EpisodeCount"]),
        music: ["MusicAlbumCount", "AlbumCount", "SongCount"]
            .into_iter()
            .filter_map(|key| number(&value[key]))
            .find(|count| *count != 0)
            .unwrap_or_default(),
    })
}

impl Jellyfin {
    pub(super) async fn dashboard_counts(&self, libraries: &[String]) -> Result<ServerMediaCounts> {
        let user = match self.playback_user(None).await {
            Ok(user) => user,
            Err(_) if libraries.is_empty() => return self.global_dashboard_counts().await,
            Err(error) => return Err(error),
        };
        let mut counts = ServerMediaCounts {
            episodes: Some(0),
            ..Default::default()
        };
        let mut counted = false;
        for library in self.libraries().await? {
            if !libraries.is_empty() && !libraries.contains(&library.id) {
                continue;
            }
            let mut kinds = Vec::new();
            if matches!(library.kind.as_str(), "movie" | "mixed") {
                kinds.push(("Movie", &mut counts.movies));
            }
            if matches!(library.kind.as_str(), "tv" | "mixed") {
                kinds.extend([
                    ("Series", &mut counts.shows),
                    ("Episode", counts.episodes.get_or_insert(0)),
                ]);
            }
            if matches!(library.kind.as_str(), "music" | "mixed") {
                kinds.push(("MusicAlbum", &mut counts.music));
            }
            for (kind, count) in kinds {
                counted = true;
                let value = json(
                    get(
                        &self.client,
                        &endpoint(&self.base, &format!("Users/{user}/Items"))?,
                        &[("X-Emby-Token", &self.key)],
                        &[
                            ("ParentId", &library.id),
                            ("IncludeItemTypes", kind),
                            ("Recursive", "true"),
                            ("CollapseBoxSetItems", "false"),
                            ("IsMissing", "false"),
                            ("Limit", "1"),
                        ],
                    )
                    .await?,
                )
                .await?;
                let total = number(&value["TotalRecordCount"]).ok_or_else(invalid)?;
                *count = count.checked_add(total).ok_or_else(invalid)?;
            }
        }
        if !counted && libraries.is_empty() {
            return self.global_dashboard_counts().await;
        }
        Ok(counts)
    }

    async fn global_dashboard_counts(&self) -> Result<ServerMediaCounts> {
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, "Items/Counts")?,
                &[("X-Emby-Token", &self.key)],
                &[],
            )
            .await?,
        )
        .await?;
        emby_counts(&value)
    }
    async fn playback_user(&self, username: Option<&str>) -> Result<String> {
        let response = get(
            &self.client,
            &endpoint(&self.base, "Users")?,
            &[("X-Emby-Token", &self.key)],
            &[],
        )
        .await?;
        let value = json(response).await?;
        let users = value
            .as_array()
            .filter(|rows| rows.len() <= 512)
            .ok_or_else(invalid)?;
        if let Some(username) = username {
            if let Some(user) = users.iter().find(|user| {
                user["Name"].as_str() == Some(username) && user["Policy"]["IsDisabled"] != true
            }) {
                return playback_id(user, "Id");
            }
        }
        let admin = users
            .iter()
            .filter(|row| {
                row["Policy"]["IsAdministrator"] == true && row["Policy"]["IsDisabled"] != true
            })
            .max_by_key(|row| {
                (
                    row["Policy"]["EnableAllFolders"] == true,
                    row["Policy"]["EnabledFolders"]
                        .as_array()
                        .map_or(0, Vec::len),
                )
            })
            .ok_or_else(|| {
                AppError::new(
                    "server_playback_account",
                    "No enabled media server administrator was found.",
                )
            })?;
        playback_id(admin, "Id")
    }

    pub(super) async fn user_video(
        &self,
        libraries: &[String],
        latest: bool,
        username: Option<&str>,
    ) -> Result<Vec<ServerPlaybackItem>> {
        let roots = if libraries.is_empty() {
            Vec::new()
        } else {
            self.libraries()
                .await?
                .into_iter()
                .filter(|library| libraries.contains(&library.id))
                .flat_map(|library| library.locations)
                .collect()
        };
        if !libraries.is_empty() && roots.is_empty() {
            return Ok(Vec::new());
        }
        let user = self.playback_user(username).await?;
        let route = if latest { "Latest" } else { "Resume" };
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, &format!("Users/{user}/Items/{route}"))?,
                &[("X-Emby-Token", &self.key)],
                &[
                    ("Limit", "100"),
                    ("MediaTypes", "Video"),
                    ("Fields", "Path"),
                ],
            )
            .await?,
        )
        .await?;
        let rows = if latest { &value } else { &value["Items"] }
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(invalid)?;
        rows.iter()
            .filter(|row| {
                row["Type"] == "Movie" || row["Type"] == if latest { "Series" } else { "Episode" }
            })
            .filter(|row| {
                roots.is_empty()
                    || row["Path"].as_str().is_some_and(|path| {
                        crate::media_server::refresh::path_in_library(path, &roots)
                    })
            })
            .map(|row| {
                let item_id = playback_id(row, "Id")?;
                let percent = if latest {
                    None
                } else {
                    percent(row["UserData"]["PlayedPercentage"].as_f64())
                };
                item(
                    row,
                    item_id.clone(),
                    percent,
                    web_item_url(&self.base, &item_id)?,
                    false,
                )
            })
            .collect()
    }
}

impl Plex {
    pub(super) async fn dashboard_counts(&self, libraries: &[String]) -> Result<ServerMediaCounts> {
        let mut counts = ServerMediaCounts {
            episodes: Some(0),
            ..Default::default()
        };
        for library in self.libraries().await? {
            if !libraries.is_empty() && !libraries.contains(&library.id) {
                continue;
            }
            let kinds = match library.kind.as_str() {
                "movie" => vec![("1", &mut counts.movies)],
                "tv" => vec![
                    ("2", &mut counts.shows),
                    ("4", counts.episodes.get_or_insert(0)),
                ],
                "music" => vec![("8", &mut counts.music)],
                _ => continue,
            };
            for (kind, count) in kinds {
                let value = json(
                    get(
                        &self.client,
                        &endpoint(&self.base, &format!("library/sections/{}/all", library.id))?,
                        &[("X-Plex-Token", &self.key), ("Accept", "application/json")],
                        &[
                            ("type", kind),
                            ("X-Plex-Container-Start", "0"),
                            ("X-Plex-Container-Size", "1"),
                        ],
                    )
                    .await?,
                )
                .await?;
                let total = number(&value["MediaContainer"]["totalSize"]).ok_or_else(invalid)?;
                *count = count.checked_add(total).ok_or_else(invalid)?;
            }
        }
        Ok(counts)
    }
    async fn video_sections(&self, libraries: &[String]) -> Result<Vec<String>> {
        let sections = self.libraries().await?;
        let mut sections = sections
            .into_iter()
            .filter(|section| {
                matches!(section.kind.as_str(), "movie" | "tv")
                    && (libraries.is_empty() || libraries.contains(&section.id))
            })
            .map(|section| section.id)
            .collect::<Vec<_>>();
        sections.sort_unstable();
        sections.dedup();
        Ok(sections)
    }

    pub(super) async fn latest(
        &self,
        libraries: &[String],
        limit: u32,
    ) -> Result<Vec<ServerPlaybackItem>> {
        let sections = self.video_sections(libraries).await?;
        if sections.is_empty() {
            return Ok(Vec::new());
        }
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, "hubs/promoted")?,
                &[("X-Plex-Token", &self.key), ("Accept", "application/json")],
                &[
                    ("contentDirectoryID", &sections.join(",")),
                    ("count", &limit.to_string()),
                    ("excludeContinueWatching", "1"),
                ],
            )
            .await?,
        )
        .await?;
        let container = &value["MediaContainer"];
        if !container.is_object() {
            return Err(invalid());
        }
        let mut rows = Vec::new();
        for hub in array(container, "Hub", 256)? {
            for row in array(hub, "Metadata", 100)? {
                if matches!(
                    row["type"].as_str(),
                    Some("movie" | "show" | "season" | "episode")
                ) {
                    let section = playback_id(row, "librarySectionID")
                        .or_else(|_| playback_id(hub, "librarySectionID"));
                    if section.is_ok_and(|section| sections.contains(&section)) {
                        rows.push(row);
                    }
                }
            }
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row["addedAt"].as_u64()));
        let mut seen = HashSet::new();
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let machine = self.machine_id().await?;
        let mut result = Vec::new();
        for row in rows {
            let item_id = playback_id(row, "ratingKey")?;
            if seen.insert(item_id.clone()) {
                result.push(item(
                    row,
                    item_id.clone(),
                    None,
                    self.item_link(&machine, &item_id)?,
                    true,
                )?);
                if result.len() == limit as usize {
                    break;
                }
            }
        }
        Ok(result)
    }

    pub(super) async fn resume(&self, libraries: &[String]) -> Result<Vec<ServerPlaybackItem>> {
        let sections = self.video_sections(libraries).await?;
        if sections.is_empty() {
            return Ok(Vec::new());
        }
        let value = json(
            get(
                &self.client,
                &endpoint(&self.base, "hubs/continueWatching/items")?,
                &[("X-Plex-Token", &self.key), ("Accept", "application/json")],
                &[
                    ("contentDirectoryID", &sections.join(",")),
                    ("X-Plex-Container-Start", "0"),
                    ("X-Plex-Container-Size", "100"),
                ],
            )
            .await?,
        )
        .await?;
        let container = &value["MediaContainer"];
        if !container.is_object() {
            return Err(invalid());
        }
        let rows = array(container, "Metadata", 100)?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let machine = self.machine_id().await?;
        rows.iter()
            .filter(|row| matches!(row["type"].as_str(), Some("movie" | "episode")))
            .filter_map(|row| {
                let library = playback_id(row, "librarySectionID").ok()?;
                sections.contains(&library).then_some(row)
            })
            .map(|row| {
                let item_id = playback_id(row, "ratingKey")?;
                let progress = row["viewOffset"]
                    .as_f64()
                    .zip(row["duration"].as_f64())
                    .and_then(|(offset, duration)| {
                        (duration > 0.0).then(|| 100.0 * offset / duration)
                    });
                item(
                    row,
                    item_id.clone(),
                    percent(progress),
                    self.item_link(&machine, &item_id)?,
                    true,
                )
            })
            .collect()
    }
}

pub(super) fn percent(progress: Option<f64>) -> Option<f64> {
    progress.filter(|value| (0.0..=100.0).contains(value))
}

fn playback_id(row: &Value, key: &str) -> Result<String> {
    if let Some(number) = row[key].as_u64() {
        return Ok(number.to_string());
    }
    id(row, key)
}

pub(super) fn item(
    row: &Value,
    id: String,
    percent: Option<f64>,
    url: String,
    plex: bool,
) -> Result<ServerPlaybackItem> {
    let title = text(row, if plex { "title" } else { "Name" }, 2000)?;
    if title.trim().is_empty() {
        return Err(invalid());
    }
    let series = text(
        row,
        if plex {
            "grandparentTitle"
        } else {
            "SeriesName"
        },
        2000,
    )?;
    Ok(ServerPlaybackItem {
        id,
        title,
        series_title: (!series.is_empty()).then_some(series),
        season: number(
            &row[if plex {
                "parentIndex"
            } else {
                "ParentIndexNumber"
            }],
        ),
        episode: number(&row[if plex { "index" } else { "IndexNumber" }]),
        percent,
        url,
    })
}
