use super::*;
use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rand::{rngs::SysRng, TryRng};
use reqwest::RequestBuilder;
use rsa::{pkcs1::DecodeRsaPublicKey, pkcs8::DecodePublicKey, traits::PublicKeyParts, PublicKey};
use std::collections::{HashSet, VecDeque};
use tokio::sync::OnceCell;

pub struct Ugreen {
    client: Client,
    base: String,
    username: String,
    password: String,
    client_id: String,
    session: OnceCell<Session>,
    catalogs: Mutex<HashMap<String, Vec<ServerMedia>>>,
    episodes: Mutex<HashMap<String, Vec<ServerMedia>>>,
}

struct Session {
    key: PublicKey,
    token: String,
    image_token: String,
    image_token_key: &'static str,
}

impl Ugreen {
    pub fn new(client: Client, base: String, secret: &str) -> Result<Self> {
        let credentials: Value = serde_json::from_str(secret).map_err(|_| authentication())?;
        let username = text(&credentials, "username", 1024)?;
        let password = text(&credentials, "password", 4096)?;
        if username.trim().is_empty() || password.is_empty() {
            return Err(authentication());
        }
        let base = base
            .trim_end_matches('/')
            .trim_end_matches("/ugreen")
            .to_owned();
        endpoint(&base, "ugreen")?;
        Ok(Self {
            client,
            base,
            username,
            password,
            client_id: format!("{}-WEB", uuid::Uuid::new_v4()),
            session: OnceCell::new(),
            catalogs: Mutex::new(HashMap::new()),
            episodes: Mutex::new(HashMap::new()),
        })
    }

    fn headers(&self, request: RequestBuilder) -> RequestBuilder {
        request
            .header("Accept", "application/json, text/plain, */*")
            .header("Client-Id", &self.client_id)
            .header("UG-Client-Id", &self.client_id)
            .header("Client-Version", "76363")
            .header("UG-Agent", "PC/WEB")
            .header("X-Specify-Language", "zh-CN")
    }

    async fn login(&self) -> Result<Session> {
        let response = checked(
            self.headers(
                self.client
                    .post(endpoint(&self.base, "ugreen/v1/verify/check")?),
            )
            .json(&json!({"username": self.username}))
            .send()
            .await?,
        )
        .await?;
        let header = response
            .headers()
            .get("x-rsa-token")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = json(response).await?;
        let data = success(&body).map_err(|_| authentication())?;
        let key = header
            .as_deref()
            .or_else(|| first_string(&body, &["xRsaToken", "x-rsa-token"]))
            .or_else(|| first_string(data, &["xRsaToken", "x-rsa-token"]))
            .and_then(public_key)
            .ok_or_else(authentication)?;
        let password = encrypt_rsa(&key, &self.password)?;
        let response = self.headers(self.client.post(endpoint(&self.base, "ugreen/v1/verify/login")?))
            .json(&json!({"username": self.username, "password": password, "keepalive": true, "otp": true, "is_simple": true}))
            .send().await?;
        let body = json(checked(response).await?).await?;
        let data = success(&body).map_err(|_| authentication())?;
        let token = first_string(data, &["token", "token_id", "tokenId"])
            .filter(|value| value.len() <= 8192)
            .ok_or_else(authentication)?
            .to_owned();
        let key = first_string(data, &["public_key", "publicKey"])
            .and_then(public_key)
            .unwrap_or(key);
        let image_token = first_string(data, &["static_token", "staticToken"])
            .filter(|value| value.len() <= 8192)
            .unwrap_or(&token)
            .to_owned();
        let image_token_key = if data["is_ugk"].as_bool() == Some(true) {
            "ugk"
        } else {
            "token"
        };
        Ok(Session {
            key,
            token,
            image_token,
            image_token_key,
        })
    }

    async fn request(&self, route: &str, params: &[(&str, &str)]) -> Result<Value> {
        let session = self.session.get_or_try_init(|| self.login()).await?;
        let mut query = String::new();
        for (key, value) in params {
            if !query.is_empty() {
                query.push('&');
            }
            let encode =
                |value| percent_encoding::utf8_percent_encode(value, QUERY_ESCAPE).to_string();
            query.push_str(&encode(key));
            query.push('=');
            query.push_str(&encode(value));
        }
        let aes_key = uuid::Uuid::new_v4().simple().to_string();
        let cipher = Aes256Gcm::new_from_slice(aes_key.as_bytes()).map_err(|_| invalid())?;
        let mut nonce = [0; 12];
        SysRng.try_fill_bytes(&mut nonce).map_err(|_| invalid())?;
        let encrypted = cipher
            .encrypt((&nonce).into(), query.as_bytes())
            .map_err(|_| invalid())?;
        let query = STANDARD.encode([nonce.as_slice(), &encrypted].concat());
        let url = endpoint(&self.base, &format!("ugreen/{route}"))?;
        let response = self
            .headers(self.client.get(url))
            .header(
                "X-Ugreen-Security-Key",
                hex::encode(Md5::digest(session.token.as_bytes())),
            )
            .header(
                "X-Ugreen-Security-Code",
                encrypt_rsa(&session.key, &aes_key)?,
            )
            .header("X-Ugreen-Token", encrypt_rsa(&session.key, &session.token)?)
            .query(&[("encrypt_query", query)])
            .send()
            .await?;
        let mut body = json(checked(response).await?).await?;
        if let Some(encoded) = body["encrypt_resp_body"]
            .as_str()
            .filter(|value| !value.is_empty())
        {
            let raw = STANDARD.decode(encoded).map_err(|_| invalid())?;
            let (nonce, encrypted) = raw.split_at_checked(12).ok_or_else(invalid)?;
            let nonce: [u8; 12] = nonce.try_into().map_err(|_| invalid())?;
            let plain = cipher
                .decrypt((&nonce).into(), encrypted)
                .map_err(|_| invalid())?;
            body = serde_json::from_slice(&plain).map_err(|_| invalid())?;
        }
        if route != "v1/video/recently_played/info" || number(&body["code"]) != Some(1303) {
            success(&body)?;
        }
        Ok(body["data"].take())
    }

    async fn folders(&self, folder: Option<&str>, page: u32) -> Result<Value> {
        let page = page.to_string();
        let mut params = vec![
            ("page", page.as_str()),
            ("page_size", "100"),
            ("sort_type", "1"),
            ("order_type", "1"),
        ];
        if let Some(folder) = folder {
            params.push(("path", folder));
        }
        self.request("v1/video/poster_wall/media_lib/get_folder", &params)
            .await
    }

    async fn catalog(&self, library: &ServerLibrary) -> Result<Vec<ServerMedia>> {
        let mut pending: VecDeque<_> = library.locations.iter().cloned().collect();
        let mut visited = HashSet::new();
        let mut items = Vec::new();
        let mut ids = HashSet::new();
        let mut bytes = 0usize;
        if pending.is_empty() {
            return Err(invalid());
        }
        while let Some(folder) = pending.pop_front() {
            if !visited.insert(folder.clone()) {
                continue;
            }
            if visited.len() > 20_000 {
                return Err(invalid());
            }
            for page in 1..=1000 {
                let body = self.folders(Some(&folder), page).await?;
                let directories = rows(&body, "folder_arr", 100)?;
                let videos = rows(&body, "video_arr", 100)?;
                for row in directories {
                    if let Some(child) = path(&row["path"]).filter(|child| {
                        crate::media_server::refresh::path_in_library(
                            child,
                            std::slice::from_ref(&folder),
                        )
                    }) {
                        pending.push_back(child);
                    }
                }
                for row in videos {
                    let kind = match number(&row["type"]) {
                        Some(1) => "movie",
                        Some(2) => "tv",
                        _ => continue,
                    };
                    let item = media_item(row, library, kind)?;
                    if ids.insert(item.id.clone()) {
                        bytes += serde_json::to_vec(&item)?.len();
                        items.push(item);
                    }
                    if items.len() > MAX_ITEMS as usize || bytes > 128 * 1024 * 1024 {
                        return Err(invalid());
                    }
                }
                if last_page(&body, directories.len() + videos.len()) {
                    break;
                }
                if page == 1000 {
                    return Err(invalid());
                }
            }
        }
        Ok(items)
    }

    async fn count(&self, classification: &str) -> Result<u32> {
        let body = self
            .request(
                "v1/video/all",
                &[
                    ("page", "1"),
                    ("pageSize", "1"),
                    ("classification", classification),
                    ("sort_type", "2"),
                    ("order_type", "2"),
                    ("release_date_begin", "-9999999999"),
                    ("release_date_end", "-9999999999"),
                    ("identify_status", "0"),
                    ("watch_status", "-1"),
                    ("ug_style_id", "0"),
                    ("ug_country_id", "0"),
                    ("clarity", "-1"),
                ],
            )
            .await?;
        number(&body["total_num"]).ok_or_else(invalid)
    }

    async fn episode_catalog(&self, catalog: &[ServerMedia]) -> Result<Vec<ServerMedia>> {
        let mut episodes = Vec::new();
        for show in catalog.iter().filter(|item| item.kind == "tv") {
            let body = self
                .request(
                    "v2/video/details/getTV",
                    &[("ug_video_info_id", &show.id), ("folder_path", "ALL")],
                )
                .await?;
            let seasons: HashMap<_, _> = rows(&body, "season_info", 1024)?
                .iter()
                .filter_map(|row| scalar(&row["category_id"]).zip(number(&row["season_num"])))
                .collect();
            let mut seen = HashSet::new();
            for row in rows(&body, "tv_info", MAX_ITEMS as usize)? {
                let Some(episode) = number(&row["episode"]) else {
                    continue;
                };
                let season = scalar(&row["category_id"])
                    .and_then(|id| seasons.get(&id).copied())
                    .unwrap_or(1);
                if !seen.insert((season, episode)) {
                    continue;
                }
                let mut item = show.clone();
                item.id = format!("episode-{}-{season}-{episode}", show.id);
                if !valid_id(&item.id) {
                    return Err(invalid());
                }
                item.kind = "episode".into();
                item.series_id = Some(show.id.clone());
                item.series_title = show.title.clone();
                item.title = first_string(row, &["name", "tv_name"])
                    .unwrap_or(&show.title)
                    .to_owned();
                item.season = Some(season);
                item.episodes = vec![episode];
                item.paths = path(&row["path"]).into_iter().collect();
                item.recognition = recognized(&item.title, &item.paths, 0);
                episodes.push(item);
                if episodes.len() > MAX_ITEMS as usize {
                    return Err(invalid());
                }
            }
        }
        Ok(episodes)
    }

    async fn playback(
        &self,
        libraries: &[String],
        route: &str,
        limit: u32,
    ) -> Result<Vec<ServerPlaybackItem>> {
        let body = self
            .request(
                route,
                &[
                    ("page", "1"),
                    ("page_size", &limit.to_string()),
                    ("language", "zh-CN"),
                    ("create_time_order", "false"),
                ],
            )
            .await?;
        let mut items = Vec::new();
        for wrapper in rows(&body, "video_arr", 100)? {
            let row = wrapper
                .get("video_info")
                .filter(|value| value.is_object())
                .unwrap_or(wrapper);
            if !libraries.is_empty()
                && scalar(&row["media_lib_set_id"]).is_none_or(|id| !libraries.contains(&id))
            {
                continue;
            }
            let Some(id) = scalar(&row["ug_video_info_id"]) else {
                continue;
            };
            items.push(ServerPlaybackItem {
                id,
                title: text(row, "name", 2048)?,
                series_title: None,
                season: None,
                episode: None,
                percent: super::playback::percent(
                    wrapper["play_status"]["progress"]
                        .as_f64()
                        .map(|value| value * 100.0),
                ),
                url: format!("{}/", self.base),
            });
        }
        items.truncate(limit as usize);
        Ok(items)
    }
}

const QUERY_ESCAPE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

fn authentication() -> AppError {
    AppError::new(
        "authentication",
        "UGOS sign-in failed. Check the account credentials.",
    )
}

fn first_string<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|key| value[*key].as_str())
        .find(|value| !value.trim().is_empty())
}

fn public_key(value: &str) -> Option<PublicKey> {
    let value = value.trim().trim_matches('"').replace("\\n", "\n");
    if value.len() > 16_384 {
        return None;
    }
    let pem = if value.contains("BEGIN") {
        value
    } else {
        let raw = STANDARD.decode(value).ok()?;
        if let Ok(key) =
            PublicKey::from_public_key_der(&raw).or_else(|_| PublicKey::from_pkcs1_der(&raw))
        {
            return (128..=512).contains(&key.size()).then_some(key);
        }
        String::from_utf8(raw).ok()?.replace("\\n", "\n")
    };
    let key = PublicKey::from_public_key_pem(&pem)
        .or_else(|_| PublicKey::from_pkcs1_pem(&pem))
        .ok()?;
    (128..=512).contains(&key.size()).then_some(key)
}

fn encrypt_rsa(key: &PublicKey, value: &str) -> Result<String> {
    let mut encrypted = Vec::new();
    for chunk in value.as_bytes().chunks(key.size() - 11) {
        encrypted.extend(
            key.pkcs1v15_encrypt_with_rng(&mut SysRng, chunk)
                .map_err(|_| invalid())?,
        );
    }
    Ok(STANDARD.encode(encrypted))
}

fn success(body: &Value) -> Result<&Value> {
    if number(&body["code"]) == Some(200) {
        Ok(&body["data"])
    } else {
        Err(invalid())
    }
}

fn scalar(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|id| id.to_string()))
        .filter(|id| valid_id(id))
}

fn rows<'a>(body: &'a Value, key: &str, max: usize) -> Result<&'a [Value]> {
    match body.get(key) {
        None | Some(Value::Null) if body.is_object() => Ok(&[]),
        Some(Value::Array(items)) if items.len() <= max => Ok(items),
        _ => Err(invalid()),
    }
}

fn last_page(body: &Value, count: usize) -> bool {
    body["is_last_page"].as_bool().unwrap_or(count < 100)
}

fn media_item(row: &Value, library: &ServerLibrary, kind: &str) -> Result<ServerMedia> {
    let id = scalar(&row["ug_video_info_id"]).ok_or_else(invalid)?;
    let title = text(row, "name", 2048)?;
    let paths: Vec<_> = path(&row["path"]).into_iter().collect();
    let recognition = recognized(&title, &paths, 0);
    Ok(ServerMedia {
        id,
        library_id: library.id.clone(),
        kind: kind.into(),
        title,
        year: number(&row["year"])
            .map(|year| year.to_string())
            .unwrap_or_default(),
        overview: text(row, "overview", 8192)?,
        tmdb_id: number(&row["tmdb_id"]).filter(|id| *id != 0),
        episode_tmdb_id: None,
        imdb_id: None,
        series_id: None,
        series_title: String::new(),
        season: None,
        episodes: vec![],
        paths,
        recognition,
        music: None,
    })
}

#[async_trait]
impl MediaServerProvider for Ugreen {
    async fn test(&self) -> Result<()> {
        self.request("v1/user/current/user", &[]).await.map(|_| ())
    }

    async fn libraries(&self) -> Result<Vec<ServerLibrary>> {
        let body = self.request("v1/video/homepage/media_list", &[]).await?;
        let mut paths: HashMap<String, Vec<String>> = HashMap::new();
        for page in 1..=200 {
            let body = self.folders(None, page).await?;
            let entries = rows(&body, "folder_arr", 100)?;
            for entry in entries {
                if let Some((id, path)) =
                    scalar(&entry["media_lib_set_id"]).zip(path(&entry["path"]))
                {
                    let locations = paths.entry(id).or_default();
                    if !locations.contains(&path) {
                        locations.push(path);
                    }
                }
            }
            if last_page(&body, entries.len()) {
                break;
            }
        }
        rows(&body, "media_lib_info_list", 256)?
            .iter()
            .map(|row| {
                let id = scalar(&row["media_lib_set_id"]).ok_or_else(invalid)?;
                let locations = paths.remove(&id).unwrap_or_default();
                Ok(ServerLibrary {
                    id,
                    name: text(row, "media_name", 2048)?,
                    kind: "mixed".into(),
                    locations,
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
        let mut catalogs = self.catalogs.lock().await;
        if !catalogs.contains_key(&library.id) {
            catalogs.insert(library.id.clone(), self.catalog(library).await?);
        }
        let catalog = &catalogs[&library.id];
        if !episodes {
            return catalog_page(catalog, offset);
        }
        let mut episode_catalogs = self.episodes.lock().await;
        if !episode_catalogs.contains_key(&library.id) {
            episode_catalogs.insert(library.id.clone(), self.episode_catalog(catalog).await?);
        }
        let page = catalog_page(&episode_catalogs[&library.id], offset)?;
        if offset + page.items.len() as u32 == page.total {
            episode_catalogs.remove(&library.id);
            catalogs.remove(&library.id);
        }
        Ok(page)
    }

    async fn refresh_library(&self, library_id: &str) -> Result<()> {
        if !valid_id(library_id) {
            return Err(invalid());
        }
        self.request(
            "v1/video/media_lib/scan",
            &[
                ("op_type", "2"),
                ("media_lib_set_id", library_id),
                ("media_lib_scan_type", "2"),
            ],
        )
        .await?;
        self.catalogs.lock().await.remove(library_id);
        self.episodes.lock().await.remove(library_id);
        Ok(())
    }

    async fn refresh(&self) -> Result<()> {
        let mut first_error = None;
        for library in self.libraries().await? {
            if let Err(error) = self.refresh_library(&library.id).await {
                first_error.get_or_insert(error);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    async fn play_url(&self, _item_id: &str) -> Result<String> {
        Ok(format!("{}/", self.base))
    }

    async fn artwork(&self, item_id: &str) -> Result<Option<Vec<u8>>> {
        if !valid_id(item_id) {
            return Err(invalid());
        }
        let body = self
            .request(
                "v1/video/recently_played/info",
                &[("ug_video_info_id", item_id), ("version_control", "true")],
            )
            .await?;
        let row = &body["video_info"];
        let source = ["poster_path", "backdrop_path"]
            .iter()
            .filter_map(|key| row[*key].as_str())
            .filter(|value| value.len() <= 4096)
            .find(|value| {
                url::Url::parse(value).is_ok_and(|url| {
                    matches!(url.scheme(), "https" | "http")
                        && url.host_str() == Some("scraper.ugnas.com")
                        && url.port().is_none()
                        && url.username().is_empty()
                        && url.password().is_none()
                })
            });
        let Some(source) = source else {
            return Ok(None);
        };
        let session = self.session.get_or_try_init(|| self.login()).await?;
        let response = self
            .client
            .get(endpoint(&self.base, "ugreen/v2/video/getImaStream")?)
            .query(&[
                ("app_name", "web"),
                ("name", source),
                ("size", "1"),
                (session.image_token_key, &session.image_token),
            ])
            .send()
            .await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        crate::metadata::bounded_bytes(checked(response).await?, 4 * 1024 * 1024)
            .await
            .map(Some)
    }

    async fn media_counts(&self, _: &[String]) -> Result<ServerMediaCounts> {
        let (movies, shows, music) =
            tokio::try_join!(self.count("-102"), self.count("-103"), self.count("-104"))?;
        Ok(ServerMediaCounts {
            movies,
            shows,
            episodes: None,
            music,
        })
    }

    async fn continue_watching(&self, libraries: &[String]) -> Result<Vec<ServerPlaybackItem>> {
        self.playback(libraries, "v1/video/recently_played/get", 12)
            .await
    }

    async fn recently_added(
        &self,
        libraries: &[String],
        limit: u32,
    ) -> Result<Vec<ServerPlaybackItem>> {
        self.playback(
            libraries,
            "v1/video/recently_update/get",
            limit.clamp(1, 100),
        )
        .await
    }
}

fn catalog_page(catalog: &[ServerMedia], offset: u32) -> Result<ProviderPage> {
    let total = catalog.len() as u32;
    if offset > total {
        return Err(invalid());
    }
    let items = catalog
        .iter()
        .skip(offset as usize)
        .take(PAGE_SIZE as usize)
        .cloned()
        .collect();
    Ok(ProviderPage { items, total })
}
