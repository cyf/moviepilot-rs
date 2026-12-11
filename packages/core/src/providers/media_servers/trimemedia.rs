use super::*;
use reqwest::Method;
use serde::Deserialize;
use sha2::Sha256;
use std::collections::{HashSet, VecDeque};

const CLIENT_KEY: &str = "16CCEB3D-AB42-077D-36A1-F355324E4237";
const SIGNING_PREFIX: &str = "NDzZTVxnRKP8Z0jXg1VAMonaG8akvh";
const MAX_REQUESTS: usize = 4096;
const LIMIT: u32 = 100;

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
    access_code: Option<String>,
}

pub struct TrimeMedia {
    client: Client,
    base: String,
    credentials: Credentials,
    session: Mutex<Option<Session>>,
    catalogs: Mutex<HashMap<String, Catalog>>,
}

#[derive(Clone)]
struct Session {
    base: String,
    token: String,
}

struct Catalog {
    titles: Vec<ServerMedia>,
    episodes: Option<Vec<ServerMedia>>,
    requests: usize,
    bytes: usize,
}

impl TrimeMedia {
    pub fn new(base: String, credentials: &str) -> Result<Self> {
        let credentials: Credentials =
            serde_json::from_str(credentials).map_err(|_| credentials_error())?;
        if credentials.username.trim().is_empty() || credentials.password.is_empty() {
            return Err(credentials_error());
        }
        Ok(Self {
            client: crate::providers::client()?,
            base: base.trim_end_matches('/').into(),
            credentials,
            session: Mutex::new(None),
            catalogs: Mutex::new(HashMap::new()),
        })
    }

    async fn request(
        &self,
        base: &str,
        route: &str,
        method: Method,
        body: Option<Value>,
        token: Option<&str>,
    ) -> Result<Value> {
        let url = endpoint(base, route)?;
        let body = body
            .map(|value| serde_json::to_string(&value))
            .transpose()?;
        let nonce = 100_000 + (uuid::Uuid::new_v4().as_u128() % 900_000);
        let timestamp = chrono::Utc::now().timestamp_millis();
        let digest = hex::encode(Md5::digest(body.as_deref().unwrap_or_default().as_bytes()));
        let signature = hex::encode(Md5::digest(format!(
            "{SIGNING_PREFIX}_/v/{route}_{nonce}_{timestamp}_{digest}_{CLIENT_KEY}"
        )));
        let mut request = self
            .client
            .request(method, url)
            .header("Accept", "application/json")
            .header("Referer", base)
            .header(
                "authx",
                format!("nonce={nonce}&timestamp={timestamp}&sign={signature}"),
            );
        if let Some(token) = token {
            request = request.header("Authorization", token);
        }
        if let Some(body) = body {
            request = request
                .header("Content-Type", "application/json")
                .body(body);
        }
        let response = request.send().await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND
            || response.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED
        {
            return Err(AppError::new(
                "server_route",
                "TrimeMedia does not expose the requested endpoint.",
            ));
        }
        let body = json(checked(response).await?).await?;
        if number(&body["code"]) != Some(0) {
            return Err(if token.is_none() && route.contains("login") {
                AppError::new(
                    "authentication",
                    "TrimeMedia rejected the credentials. Check Settings.",
                )
            } else {
                AppError::new(
                    "server_response",
                    "TrimeMedia rejected the media library request.",
                )
            });
        }
        Ok(body.get("data").cloned().unwrap_or_default())
    }

    async fn session(&self) -> Result<Session> {
        let mut current = self.session.lock().await;
        if let Some(session) = current.as_ref() {
            return Ok(session.clone());
        }
        if let Some(code) = self
            .credentials
            .access_code
            .as_deref()
            .filter(|code| !code.is_empty())
        {
            let root = self.base.strip_suffix("/v").unwrap_or(&self.base);
            let mut url = reqwest::Url::parse(root).map_err(|_| credentials_error())?;
            url.path_segments_mut()
                .map_err(|_| credentials_error())?
                .pop_if_empty()
                .push("c")
                .push(code);
            let response = self
                .client
                .get(url)
                .send()
                .await
                .map_err(|_| credentials_error())?;
            if !response.status().is_success() && !response.status().is_redirection() {
                return Err(credentials_error());
            }
        }
        let mut base = if self.base.ends_with("/v") {
            self.base.clone()
        } else {
            format!("{}/v", self.base)
        };
        match self
            .request(&base, "api/v1/sys/version", Method::GET, None, None)
            .await
        {
            Ok(_) => (),
            Err(error) if error.code == "server_route" && base != self.base => {
                base.clone_from(&self.base);
                self.request(&base, "api/v1/sys/version", Method::GET, None, None)
                    .await?;
            }
            Err(error) => return Err(error),
        }
        let login = json!({"username": self.credentials.username, "password": hex::encode(Sha256::digest(self.credentials.password.as_bytes())), "app_name": "trimemedia-web"});
        let result = match self.request(&base, "api/v2/user/loginByPassword", Method::POST, Some(login), None).await {
            Err(error) if error.code == "server_route" => self.request(&base, "api/v1/login", Method::POST, Some(json!({"username": self.credentials.username, "password": self.credentials.password, "app_name": "trimemedia-web"})), None).await?,
            result => result?,
        };
        let token = text(&result, "token", 8192)?;
        if token.is_empty() || token.chars().any(char::is_control) {
            return Err(credentials_error());
        }
        let session = Session { base, token };
        *current = Some(session.clone());
        Ok(session)
    }

    async fn call(&self, route: &str, method: Method, body: Option<Value>) -> Result<Value> {
        let session = self.session().await?;
        self.request(
            &session.base,
            &format!("api/v1/{route}"),
            method,
            body,
            Some(&session.token),
        )
        .await
    }

    async fn is_admin(&self) -> Result<bool> {
        let user = self.call("user/info", Method::GET, None).await?;
        if !user.is_object() {
            return Err(invalid());
        }
        Ok(number(&user["is_admin"]) == Some(1) || user["is_admin"].as_bool() == Some(true))
    }

    async fn scan(&self, route: &str, body: Option<Value>) -> Result<()> {
        if !self.is_admin().await? {
            return Err(AppError::new(
                "server_refresh_unsupported",
                "TrimeMedia requires an administrator account to scan libraries.",
            ));
        }
        // Some versions report duplicate tasks unless task status is read before scanning.
        let _ = self.call("task/running", Method::GET, None).await;
        let data = self.call(route, Method::POST, body).await?;
        if data == Value::Bool(true) || number(&data).is_some_and(|value| value > 0) {
            Ok(())
        } else {
            Err(invalid())
        }
    }

    async fn dashboard_items(
        &self,
        libraries: &[String],
        latest: bool,
    ) -> Result<Vec<ServerPlaybackItem>> {
        let (body, rows) =
            if latest {
                let body = self.call("item/list", Method::POST, Some(json!({
                "tags":{"type":["Movie","TV"]}, "exclude_grouped_video":1,
                "sort_type":"DESC", "sort_column":"create_time", "page":1, "page_size":100
            }))).await?;
                (body, "list")
            } else {
                (self.call("play/list", Method::GET, None).await?, "")
            };
        let items = if body.is_null() {
            return Ok(Vec::new());
        } else if latest {
            array(&body, rows, 100)?
        } else {
            body.as_array()
                .filter(|rows| rows.len() <= 100)
                .ok_or_else(invalid)?
        };
        let base = self.session().await?.base;
        items
            .iter()
            .filter(|row| {
                libraries.is_empty()
                    || row["ancestor_guid"]
                        .as_str()
                        .is_some_and(|id| libraries.iter().any(|library| library == id))
            })
            .map(|row| {
                let id = id(row, "guid")?;
                let series = text(row, "tv_title", 2000)?;
                let progress = if latest {
                    None
                } else {
                    row["ts"].as_f64().zip(row["duration"].as_f64()).and_then(
                        |(position, duration)| {
                            (duration > 0.0).then(|| position / duration * 100.0)
                        },
                    )
                };
                Ok(ServerPlaybackItem {
                    url: item_link(&base, &id, row)?,
                    id,
                    title: text(row, "title", 2000)?,
                    series_title: (!series.is_empty()).then_some(series),
                    season: number(&row["season_number"]),
                    episode: number(&row["episode_number"]),
                    percent: super::playback::percent(progress),
                })
            })
            .collect()
    }

    async fn load_titles(&self, library: &ServerLibrary) -> Result<Catalog> {
        let mut catalog = Catalog {
            titles: vec![],
            episodes: None,
            requests: 0,
            bytes: 0,
        };
        let mut directories = VecDeque::from([library.id.clone()]);
        let mut seen = HashSet::from([library.id.clone()]);
        while let Some(parent) = directories.pop_front() {
            let mut offset = 0;
            let mut previous_total = None;
            loop {
                catalog.reserve_request()?;
                let response = self.call("item/list", Method::POST, Some(json!({
                    "ancestor_guid": parent, "tags": {"type":["Movie","TV","Directory"]},
                    "exclude_grouped_video": 1, "sort_type":"DESC", "sort_column":"create_time",
                    "page": offset / LIMIT + 1, "page_size": LIMIT,
                }))).await?;
                if response.is_null() {
                    if offset == 0 {
                        break;
                    } else {
                        return Err(invalid());
                    }
                }
                let total = number(&response["total"])
                    .or_else(|| number(&response["total_count"]))
                    .filter(|total| *total <= MAX_ITEMS)
                    .ok_or_else(invalid)?;
                let rows = array(&response, "list", LIMIT as usize)?;
                if previous_total
                    .replace(total)
                    .is_some_and(|value| value != total)
                    || offset > total
                    || rows.len() as u32 != (total - offset).min(LIMIT)
                {
                    return Err(invalid());
                }
                for row in rows {
                    let item_id = id(row, "guid")?;
                    if seen.len() > MAX_ITEMS as usize || !seen.insert(item_id.clone()) {
                        return Err(invalid());
                    }
                    if row["type"].as_str() == Some("Directory") {
                        directories.push_back(item_id);
                        continue;
                    }
                    let item = media(row, library)?;
                    if item.kind == "episode" {
                        return Err(invalid());
                    }
                    catalog.reserve_item(&item)?;
                    catalog.titles.push(item);
                }
                offset += rows.len() as u32;
                if offset == total {
                    break;
                }
            }
        }
        Ok(catalog)
    }

    async fn load_episodes(
        &self,
        library: &ServerLibrary,
        catalog: &mut Catalog,
    ) -> Result<Vec<ServerMedia>> {
        let shows: Vec<_> = catalog
            .titles
            .iter()
            .filter(|item| item.kind == "tv")
            .map(|item| (item.id.clone(), item.title.clone()))
            .collect();
        let mut episodes = Vec::new();
        for (show_id, title) in shows {
            catalog.reserve_request()?;
            let data = self
                .call(&format!("season/list/{show_id}"), Method::GET, None)
                .await?;
            for season in list(&data, 256)? {
                let season_id = id(season, "guid")?;
                let season_number = number(&season["season_number"])
                    .filter(|number| *number <= 99)
                    .ok_or_else(invalid)?;
                catalog.reserve_request()?;
                let data = self
                    .call(&format!("episode/list/{season_id}"), Method::GET, None)
                    .await?;
                for row in list(&data, 1000)? {
                    let mut item = media(row, library)?;
                    if item.kind != "episode" {
                        return Err(invalid());
                    }
                    let episode = number(&row["episode_number"])
                        .filter(|number| (1..=999).contains(number))
                        .ok_or_else(invalid)?;
                    item.series_id = Some(show_id.clone());
                    item.series_title = title.clone();
                    item.season = Some(season_number);
                    item.episodes = vec![episode];
                    item.recognition.season = item.season;
                    item.recognition.episodes = item.episodes.clone();
                    if episodes.len() + catalog.titles.len() >= MAX_ITEMS as usize {
                        return Err(invalid());
                    }
                    catalog.reserve_item(&item)?;
                    episodes.push(item);
                }
            }
        }
        Ok(episodes)
    }
}

impl Catalog {
    fn reserve_request(&mut self) -> Result<()> {
        self.requests += 1;
        if self.requests > MAX_REQUESTS {
            return Err(AppError::new(
                "server_limit",
                "TrimeMedia library exceeds the synchronization request limit.",
            ));
        }
        Ok(())
    }

    fn reserve_item(&mut self, item: &ServerMedia) -> Result<()> {
        self.bytes += serde_json::to_vec(item)?.len();
        if self.bytes > 128 * 1024 * 1024 {
            return Err(invalid());
        }
        Ok(())
    }
}

fn credentials_error() -> AppError {
    AppError::new("authentication", "Enter TrimeMedia credentials with a username and password and check the access code if configured.")
}

fn list(value: &Value, limit: usize) -> Result<&[Value]> {
    if value.is_null() {
        return Ok(&[]);
    }
    value
        .as_array()
        .filter(|rows| rows.len() <= limit)
        .map(Vec::as_slice)
        .ok_or_else(invalid)
}

fn media(row: &Value, library: &ServerLibrary) -> Result<ServerMedia> {
    let (kind, year_field) = match row["type"].as_str() {
        Some("Movie") => ("movie", "release_date"),
        Some("TV") => ("tv", "air_date"),
        Some("Episode") => ("episode", "air_date"),
        _ => return Err(invalid()),
    };
    let title = text(row, "title", 2048)?;
    let year = row[year_field]
        .as_str()
        .and_then(|date| date.get(..4))
        .filter(|year| year.bytes().all(|byte| byte.is_ascii_digit()))
        .unwrap_or_default()
        .to_owned();
    let tmdb_id = row["trim_id"]
        .as_str()
        .and_then(|value| match kind {
            "movie" => value.strip_prefix("tm"),
            "tv" => value.strip_prefix("tt"),
            _ => None,
        })
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|number| *number > 0);
    Ok(ServerMedia {
        id: id(row, "guid")?,
        library_id: library.id.clone(),
        kind: kind.into(),
        recognition: recognized(&title, &[], 0),
        title,
        year,
        overview: text(row, "overview", 100_000)?,
        tmdb_id,
        episode_tmdb_id: None,
        imdb_id: None,
        series_id: None,
        series_title: String::new(),
        season: None,
        episodes: vec![],
        paths: vec![],
        music: None,
    })
}

#[async_trait]
impl MediaServerProvider for TrimeMedia {
    async fn media_counts(&self, _libraries: &[String]) -> Result<ServerMediaCounts> {
        let body = self.call("mediadb/sum", Method::GET, None).await?;
        if !body.is_object() {
            return Err(invalid());
        }
        Ok(ServerMediaCounts {
            movies: number(&body["movie"]).unwrap_or_default(),
            shows: number(&body["tv"]).unwrap_or_default(),
            episodes: None,
            music: number(&body["music"])
                .filter(|count| *count != 0)
                .or_else(|| number(&body["audio"]))
                .unwrap_or_default(),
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
        let admin = self.is_admin().await?;
        let data = self
            .call(
                if admin { "mdb/list" } else { "mediadb/list" },
                Method::GET,
                None,
            )
            .await?;
        let mut libraries = Vec::new();
        for row in list(&data, 256)? {
            let kind = match row["category"].as_str() {
                Some("Movie") => "movie",
                Some("TV") => "tv",
                Some("Mix") => "mixed",
                _ => continue,
            };
            libraries.push(ServerLibrary {
                id: id(row, "guid")?,
                name: text(row, if admin { "name" } else { "title" }, 2048)?,
                kind: kind.into(),
                locations: array(row, "dir_list", 64)?
                    .iter()
                    .filter_map(path)
                    .collect(),
            });
        }
        Ok(libraries)
    }

    async fn page(
        &self,
        library: &ServerLibrary,
        offset: u32,
        episodes: bool,
    ) -> Result<ProviderPage> {
        let mut catalogs = self.catalogs.lock().await;
        if !episodes && offset == 0 {
            catalogs.insert(library.id.clone(), self.load_titles(library).await?);
        }
        let catalog = catalogs.get_mut(&library.id).ok_or_else(invalid)?;
        if episodes && offset == 0 {
            catalog.episodes = Some(self.load_episodes(library, catalog).await?);
        }
        let rows = if episodes {
            catalog.episodes.as_ref().ok_or_else(invalid)?
        } else {
            &catalog.titles
        };
        let total = rows.len() as u32;
        if offset > total {
            return Err(invalid());
        }
        let end = total.min(offset + LIMIT);
        let items = rows[offset as usize..end as usize].to_vec();
        if end == total && (episodes || library.kind == "movie") {
            catalogs.remove(&library.id);
        }
        Ok(ProviderPage { items, total })
    }

    async fn refresh(&self) -> Result<()> {
        self.scan("mdb/scanall", None).await
    }

    async fn refresh_library(&self, library_id: &str) -> Result<()> {
        if !valid_id(library_id) {
            return Err(invalid());
        }
        self.scan(&format!("mdb/scan/{library_id}"), Some(json!({})))
            .await
    }

    async fn play_url(&self, item_id: &str) -> Result<String> {
        if !valid_id(item_id) {
            return Err(invalid());
        }
        let item = self
            .call(&format!("item/{item_id}"), Method::GET, None)
            .await?;
        if id(&item, "guid")? != item_id {
            return Err(invalid());
        }
        item_link(&self.session().await?.base, item_id, &item)
    }
}

fn item_link(base: &str, item_id: &str, item: &Value) -> Result<String> {
    let route = match item["type"].as_str() {
        Some("Episode") => "tv/episode",
        Some("Season") => "tv/season",
        Some("Movie") => "movie",
        Some("TV") => "tv",
        _ => "other",
    };
    endpoint(base, &format!("{route}/{item_id}"))
}
