use super::*;
use std::collections::HashSet;

const LIMIT: u32 = 100;
const PREFIX: &str = "api/v1/media-library";
const MAX_HIERARCHY_REQUESTS: usize = 4096;

pub struct Vyo {
    client: Client,
    base: String,
    key: String,
    episodes: Mutex<HashMap<String, Vec<ServerMedia>>>,
}

impl Vyo {
    pub fn new(client: Client, base: String, key: String) -> Self {
        Self {
            client,
            base,
            key,
            episodes: Mutex::new(HashMap::new()),
        }
    }

    async fn read(&self, route: &str, query: &[(&str, &str)]) -> Result<Value> {
        let url = endpoint(&self.base, &format!("{PREFIX}/{route}"))?;
        let response = get(&self.client, &url, &[("X-API-Key", &self.key)], query).await?;
        payload(json(response).await?)
    }

    async fn dashboard_items(
        &self,
        libraries: &[String],
        latest: bool,
    ) -> Result<Vec<ServerPlaybackItem>> {
        let kinds = if latest {
            "Movie,Series"
        } else {
            "Movie,Episode"
        };
        let mut query = vec![("kinds", kinds), ("page", "1"), ("page_size", "100")];
        if latest {
            query.extend([("sort_by", "added"), ("sort_order", "desc")]);
        } else {
            query.push(("filter_by", "resume"));
        }
        let value = self.read("items", &query).await?;
        let mut items = Vec::new();
        for row in array(&value, "items", 100)? {
            if !libraries.is_empty()
                && !row["library_id"]
                    .as_str()
                    .is_some_and(|id| libraries.iter().any(|library| library == id))
            {
                continue;
            }
            let item_id = id(row, "id")?;
            let title = text(row, "title", 2000)?;
            let series = text(row, "series_name", 2000)?;
            let progress = if latest {
                None
            } else {
                row["user_data"]["position_ticks"]
                    .as_f64()
                    .zip(row["duration_ticks"].as_f64())
                    .and_then(|(position, duration)| {
                        (duration > 0.0).then(|| position / duration * 100.0)
                    })
            };
            items.push(ServerPlaybackItem {
                url: self.play_url(&item_id).await?,
                id: item_id,
                title,
                series_title: (!series.is_empty()).then_some(series),
                season: number(&row["season"]),
                episode: number(&row["episode"]),
                percent: super::playback::percent(progress),
            });
        }
        Ok(items)
    }

    async fn rows(
        &self,
        library: &str,
        parent: Option<&str>,
        kinds: &str,
        offset: u32,
    ) -> Result<(Vec<Value>, u32)> {
        if !valid_id(library)
            || parent.is_some_and(|id| !valid_id(id))
            || !offset.is_multiple_of(LIMIT)
        {
            return Err(invalid());
        }
        let page = (offset / LIMIT + 1).to_string();
        let size = LIMIT.to_string();
        let mut query = vec![
            ("library_id", library),
            ("kinds", kinds),
            ("page", &page),
            ("page_size", &size),
        ];
        if let Some(parent) = parent {
            query.push(("parent_id", parent));
        }
        let response = self.read("items", &query).await?;
        let total = number(&response["total"])
            .filter(|total| *total <= MAX_ITEMS)
            .ok_or_else(invalid)?;
        let rows = response["items"].as_array().ok_or_else(invalid)?;
        if offset > total || rows.len() as u32 != (total - offset).min(LIMIT) {
            return Err(invalid());
        }
        Ok((rows.clone(), total))
    }

    async fn children(
        &self,
        library: &str,
        parent: Option<&str>,
        kinds: &str,
        budget: &mut usize,
    ) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        let mut bytes = 0;
        let mut expected = None;
        let mut ids = HashSet::new();
        loop {
            *budget = budget.checked_sub(1).ok_or_else(|| {
                AppError::new(
                    "server_limit",
                    "Vyo library exceeds the episode synchronization request limit.",
                )
            })?;
            let (page, total) = self.rows(library, parent, kinds, rows.len() as u32).await?;
            if expected
                .replace(total)
                .is_some_and(|previous| previous != total)
            {
                return Err(invalid());
            }
            for row in page {
                bytes += serde_json::to_vec(&row)?.len();
                if bytes > 24 * 1024 * 1024 {
                    return Err(invalid());
                }
                if row["kind"].as_str() != Some(kinds) || !ids.insert(id(&row, "id")?) {
                    return Err(invalid());
                }
                rows.push(row);
            }
            if rows.len() as u32 == total {
                return Ok(rows);
            }
        }
    }

    async fn load_episodes(&self, library: &ServerLibrary) -> Result<Vec<ServerMedia>> {
        let mut budget = MAX_HIERARCHY_REQUESTS;
        let mut episodes = Vec::new();
        let mut bytes = 0;
        for show in self
            .children(&library.id, None, "Series", &mut budget)
            .await?
        {
            let show_id = id(&show, "id")?;
            let show_title = text(&show, "title", 2048)?;
            for season in self
                .children(&library.id, Some(&show_id), "Season", &mut budget)
                .await?
            {
                let season_id = id(&season, "id")?;
                let season_number = number(&season["season"])
                    .filter(|number| *number <= 99)
                    .ok_or_else(invalid)?;
                for row in self
                    .children(&library.id, Some(&season_id), "Episode", &mut budget)
                    .await?
                {
                    if row["is_missing"].as_bool() == Some(true) {
                        continue;
                    }
                    let mut episode = media(&row, library, "episode")?;
                    let episode_number = number(&row["episode"])
                        .filter(|number| (1..=999).contains(number))
                        .ok_or_else(invalid)?;
                    episode.series_id = Some(show_id.clone());
                    episode.series_title = show_title.clone();
                    episode.season = Some(season_number);
                    episode.episodes = vec![episode_number];
                    episode.recognition.season = episode.season;
                    episode.recognition.episodes = episode.episodes.clone();
                    bytes += serde_json::to_vec(&episode)?.len();
                    episodes.push(episode);
                    if episodes.len() > MAX_ITEMS as usize || bytes > 128 * 1024 * 1024 {
                        return Err(invalid());
                    }
                }
            }
        }
        Ok(episodes)
    }
}

fn payload(mut body: Value) -> Result<Value> {
    match body.get("success") {
        None => Ok(body),
        Some(Value::Bool(true)) => Ok(body["data"].take()),
        _ => Err(AppError::new(
            "server_response",
            "Vyo rejected the media library request.",
        )),
    }
}

fn media(row: &Value, library: &ServerLibrary, kind: &str) -> Result<ServerMedia> {
    if let Some(library_id) = row["library_id"].as_str() {
        if library_id != library.id {
            return Err(invalid());
        }
    }
    let title = text(row, "title", 2048)?;
    let mut paths: Vec<_> = array(row, "sources", 64)?
        .iter()
        .filter_map(|source| path(&source["path"]))
        .collect();
    paths.sort();
    paths.dedup();
    Ok(ServerMedia {
        id: id(row, "id")?,
        library_id: library.id.clone(),
        kind: kind.into(),
        imdb_id: None,
        recognition: recognized(&title, &paths, 0),
        title,
        year: number(&row["year"])
            .filter(|year| *year > 0)
            .map(|year| year.to_string())
            .unwrap_or_default(),
        overview: text(row, "overview", 100_000)?,
        tmdb_id: if kind == "episode" {
            None
        } else {
            number(&row["tmdb_id"]).filter(|id| *id > 0)
        },
        episode_tmdb_id: None,
        series_id: None,
        series_title: String::new(),
        season: None,
        episodes: vec![],
        paths,
        music: None,
    })
}

#[async_trait]
impl MediaServerProvider for Vyo {
    async fn media_counts(&self, _libraries: &[String]) -> Result<ServerMediaCounts> {
        let body = self.read("statistics", &[]).await?;
        if !body.is_object() {
            return Err(invalid());
        }
        Ok(ServerMediaCounts {
            movies: number(&body["movie_count"]).unwrap_or_default(),
            shows: number(&body["series_count"]).unwrap_or_default(),
            episodes: Some(number(&body["episode_count"]).unwrap_or_default()),
            music: 0,
        })
    }

    async fn continue_watching(&self, libraries: &[String]) -> Result<Vec<ServerPlaybackItem>> {
        self.dashboard_items(libraries, false).await
    }

    async fn recently_added(
        &self,
        libraries: &[String],
        _: u32,
    ) -> Result<Vec<ServerPlaybackItem>> {
        self.dashboard_items(libraries, true).await
    }
    async fn test(&self) -> Result<()> {
        self.libraries().await.map(|_| ())
    }

    async fn libraries(&self) -> Result<Vec<ServerLibrary>> {
        let body = self.read("libraries", &[]).await?;
        let rows = body["items"]
            .as_array()
            .filter(|rows| rows.len() <= 256)
            .ok_or_else(invalid)?;
        rows.iter()
            .map(|row| {
                let mut locations: Vec<_> = array(row, "root_paths", 64)?
                    .iter()
                    .filter_map(path)
                    .collect();
                if locations.is_empty() {
                    locations.extend(path(&row["root_path"]));
                }
                Ok(ServerLibrary {
                    id: id(row, "id")?,
                    name: text(row, "name", 2048)?,
                    locations,
                    kind: match row["library_type"].as_str() {
                        Some("movies") => "movie",
                        Some("tvshows") => "tv",
                        _ => "mixed",
                    }
                    .into(),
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
        if !episodes {
            let (rows, total) = self.rows(&library.id, None, "Movie,Series", offset).await?;
            let items = rows
                .iter()
                .map(|row| {
                    let kind = match row["kind"].as_str() {
                        Some("Movie") => "movie",
                        Some("Series") => "tv",
                        _ => return Err(invalid()),
                    };
                    media(row, library, kind)
                })
                .collect::<Result<_>>()?;
            return Ok(ProviderPage { items, total });
        }
        let mut cache = self.episodes.lock().await;
        if offset == 0 {
            cache.insert(library.id.clone(), self.load_episodes(library).await?);
        }
        let rows = cache.get(&library.id).ok_or_else(invalid)?;
        let total = rows.len() as u32;
        if offset > total {
            return Err(invalid());
        }
        let end = total.min(offset + LIMIT);
        let items = rows[offset as usize..end as usize].to_vec();
        if end == total {
            cache.remove(&library.id);
        }
        Ok(ProviderPage { items, total })
    }

    async fn refresh(&self) -> Result<()> {
        let libraries = self.libraries().await?;
        if libraries.is_empty() {
            return Err(invalid());
        }
        let mut first_error = None;
        for library in libraries {
            if let Err(error) = self.refresh_library(&library.id).await {
                first_error.get_or_insert(error);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    async fn refresh_library(&self, library_id: &str) -> Result<()> {
        if !valid_id(library_id) {
            return Err(invalid());
        }
        let url = endpoint(
            &self.base,
            &format!("{PREFIX}/libraries/{library_id}/scan-task"),
        )?;
        let response = self
            .client
            .post(url)
            .header("X-API-Key", &self.key)
            .send()
            .await?;
        payload(json(checked(response).await?).await?).map(|_| ())
    }

    async fn play_url(&self, item_id: &str) -> Result<String> {
        if !valid_id(item_id) {
            return Err(invalid());
        }
        endpoint(&self.base, &format!("library/item/{item_id}"))
    }
}
