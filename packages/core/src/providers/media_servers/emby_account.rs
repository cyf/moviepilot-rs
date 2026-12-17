use super::*;
use serde::Deserialize;

const CLIENT_AUTH: &str = concat!(
    r#"MediaBrowser Client="MoviePilot", Device="Desktop", DeviceId="moviepilot-desktop", Version=""#,
    env!("CARGO_PKG_VERSION"),
    "\"",
);

#[derive(Clone, Copy)]
pub enum EmbyAccountKind {
    ZSpace,
    Ugreen,
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

#[derive(Clone)]
struct Session {
    user: String,
    token: String,
    server: Option<String>,
}

pub struct EmbyAccount {
    client: Client,
    base: String,
    api: String,
    credentials: Credentials,
    kind: EmbyAccountKind,
    session: Mutex<Option<Session>>,
}

impl EmbyAccount {
    pub fn new(
        client: Client,
        base: String,
        credentials: &str,
        kind: EmbyAccountKind,
    ) -> Result<Self> {
        let credentials: Credentials =
            serde_json::from_str(credentials).map_err(|_| credentials_error())?;
        if credentials.username.trim().is_empty() || credentials.password.is_empty() {
            return Err(credentials_error());
        }
        let base = base
            .trim_end_matches('/')
            .trim_end_matches("/emby")
            .to_owned();
        let api = endpoint(&base, "emby")?;
        Ok(Self {
            client,
            base,
            api,
            credentials,
            kind,
            session: Mutex::new(None),
        })
    }

    async fn session(&self) -> Result<Session> {
        let mut saved = self.session.lock().await;
        if let Some(session) = saved.as_ref() {
            return Ok(session.clone());
        }
        let response = self
            .client
            .post(endpoint(&self.api, "Users/AuthenticateByName")?)
            .header("X-Emby-Authorization", CLIENT_AUTH)
            .json(&json!({"Username":self.credentials.username,"Pw":self.credentials.password}))
            .send()
            .await?;
        let body = json(checked(response).await?).await?;
        let token = text(&body, "AccessToken", 8192)?;
        if token.trim().is_empty()
            || token.contains(['"', '\\'])
            || token.chars().any(char::is_control)
        {
            return Err(credentials_error());
        }
        let session = Session {
            user: scalar_id(&body["User"]["Id"])
                .or_else(|_| scalar_id(&body["UserId"]))
                .or_else(|_| scalar_id(&body["UserID"]))?,
            token,
            server: scalar_id(&body["ServerId"]).ok(),
        };
        *saved = Some(session.clone());
        Ok(session)
    }

    async fn read(&self, session: &Session, route: &str, query: &[(&str, &str)]) -> Result<Value> {
        let url = endpoint(&self.api, route)?;
        let mut query = query.to_vec();
        let authorization;
        let headers = if matches!(self.kind, EmbyAccountKind::Ugreen) {
            query.push(("api_key", &session.token));
            authorization = format!(r#"{CLIENT_AUTH}, Token="{}""#, session.token);
            [
                ("X-Emby-Authorization", authorization.as_str()),
                ("Accept", "application/json"),
            ]
        } else {
            [
                ("X-Emby-Authorization", CLIENT_AUTH),
                ("X-Emby-Token", session.token.as_str()),
            ]
        };
        let response = get(&self.client, &url, &headers, &query).await?;
        json(response).await
    }

    async fn request_refresh(&self, route: &str, query: &[(&str, &str)]) -> Result<()> {
        if matches!(self.kind, EmbyAccountKind::Ugreen) {
            return Err(AppError::new(
                "server_refresh_unsupported",
                "Start a scan in the Ugreen server interface.",
            ));
        }
        let session = self.session().await?;
        let response = self
            .client
            .post(endpoint(&self.api, route)?)
            .query(query)
            .header("X-Emby-Authorization", CLIENT_AUTH)
            .header("X-Emby-Token", session.token)
            .send()
            .await?;
        if matches!(
            response.status(),
            reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::METHOD_NOT_ALLOWED
        ) {
            return Err(AppError::new(
                "server_refresh_unsupported",
                "This ZSpace server does not support the requested scan.",
            ));
        }
        checked(response).await.map(|_| ())
    }

    async fn dashboard_items(
        &self,
        libraries: &[String],
        latest: bool,
        username: Option<&str>,
    ) -> Result<Vec<ServerPlaybackItem>> {
        let session = self.session().await?;
        let user =
            if let Some(username) = username.filter(|name| *name != self.credentials.username) {
                self.dashboard_user(&session, username).await?
            } else {
                session.user.clone()
            };
        let roots: Vec<_> = if libraries.is_empty() {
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
        let route = if latest { "Items" } else { "Items/Resume" };
        let mut query = vec![("Limit", "100"), ("Fields", "Path")];
        if latest {
            query.extend([
                ("Recursive", "true"),
                ("SortBy", "DateCreated"),
                ("SortOrder", "Descending"),
                ("IncludeItemTypes", "Movie,Series"),
            ]);
        } else {
            query.push(("MediaTypes", "Video"));
        }
        let body = self
            .read(&session, &format!("Users/{user}/{route}"), &query)
            .await?;
        let rows = if latest && body.is_array() {
            body.as_array()
                .filter(|rows| rows.len() <= 100)
                .ok_or_else(invalid)?
                .as_slice()
        } else {
            array(&body, "Items", 100)?
        };
        let mut selected = Vec::new();
        let secondary_kind = if latest { "Series" } else { "Episode" };
        for row in rows {
            let in_library = roots.is_empty()
                || row["Path"]
                    .as_str()
                    .is_none_or(|path| crate::media_server::refresh::path_in_library(path, &roots));
            if in_library && (row["Type"] == "Movie" || row["Type"] == secondary_kind) {
                selected.push(row);
            }
        }
        if selected.is_empty() {
            return Ok(Vec::new());
        }
        let server = match self.kind {
            EmbyAccountKind::ZSpace => Some(scalar_id(
                &self.read(&session, "System/Info", &[]).await?["Id"],
            )?),
            EmbyAccountKind::Ugreen => session.server,
        };
        selected
            .into_iter()
            .map(|row| {
                let item_id = scalar_id(&row["Id"])?;
                let url = self.item_link(&item_id, server.as_deref())?;
                let percent = if latest {
                    None
                } else {
                    super::playback::percent(row["UserData"]["PlayedPercentage"].as_f64())
                };
                super::playback::item(row, item_id, percent, url, false)
            })
            .collect()
    }

    async fn dashboard_user(&self, session: &Session, username: &str) -> Result<String> {
        let Ok(value) = self.read(session, "Users", &[]).await else {
            return Ok(session.user.clone());
        };
        let Some(users) = value.as_array() else {
            return Ok(session.user.clone());
        };
        if users.len() > 512 {
            return Err(invalid());
        }
        users
            .iter()
            .find(|user| {
                user["Name"].as_str() == Some(username) && user["Policy"]["IsDisabled"] != true
            })
            .map_or_else(|| Ok(session.user.clone()), |user| scalar_id(&user["Id"]))
    }

    fn item_link(&self, item_id: &str, server: Option<&str>) -> Result<String> {
        let server_query = server
            .map(|id| format!("&serverId={id}"))
            .unwrap_or_default();
        Ok(format!(
            "{}#!/item?id={item_id}&context=home{server_query}",
            endpoint(&self.base, "web/index.html")?
        ))
    }
}

fn credentials_error() -> AppError {
    AppError::new(
        "authentication",
        "Enter the media server username and password in Settings.",
    )
}

#[async_trait]
impl MediaServerProvider for EmbyAccount {
    async fn media_counts(&self, _libraries: &[String]) -> Result<ServerMediaCounts> {
        let session = self.session().await?;
        let body = self.read(&session, "Items/Counts", &[]).await?;
        super::playback::emby_counts(&body)
    }

    async fn continue_watching(&self, libraries: &[String]) -> Result<Vec<ServerPlaybackItem>> {
        self.dashboard_items(libraries, false, None).await
    }

    async fn recently_added(
        &self,
        libraries: &[String],
        _: u32,
    ) -> Result<Vec<ServerPlaybackItem>> {
        self.dashboard_items(libraries, true, None).await
    }

    async fn dashboard_for_user(
        &self,
        libraries: &[String],
        username: &str,
        latest: bool,
    ) -> Result<Vec<ServerPlaybackItem>> {
        if !matches!(self.kind, EmbyAccountKind::ZSpace) {
            return Err(super::playback::unsupported());
        }
        self.dashboard_items(libraries, latest, Some(username))
            .await
    }
    async fn test(&self) -> Result<()> {
        let session = self.session().await?;
        let route = match self.kind {
            EmbyAccountKind::ZSpace => "System/Info".into(),
            EmbyAccountKind::Ugreen => format!("Users/{}", session.user),
        };
        self.read(&session, &route, &[]).await.map(|_| ())
    }

    async fn libraries(&self) -> Result<Vec<ServerLibrary>> {
        let session = self.session().await?;
        let body = self
            .read(&session, &format!("Users/{}/Views", session.user), &[])
            .await?;
        body["Items"]
            .as_array()
            .filter(|items| items.len() <= 256)
            .ok_or_else(invalid)?
            .iter()
            .map(|row| {
                let kind = match row["CollectionType"].as_str() {
                    Some("movies") => "movie",
                    Some("tvshows") => "tv",
                    Some("music" | "audio" | "musicvideos") => "music",
                    _ => "mixed",
                };
                Ok(ServerLibrary {
                    id: scalar_id(&row["Id"])?,
                    name: text(row, "Name", 2048)?,
                    kind: kind.into(),
                    locations: path(&row["Path"]).into_iter().collect(),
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
        let session = self.session().await?;
        let types = match (library.kind.as_str(), episodes) {
            ("music", true) => "Audio",
            ("music", false) => "MusicAlbum",
            (_, true) => "Episode",
            ("movie", false) => "Movie",
            ("tv", false) => "Series",
            _ => "Movie,Series",
        };
        let route = format!("Users/{}/Items", session.user);
        let mut body = self.read(&session, &route, &[
            ("ParentId", &library.id), ("IncludeItemTypes", types), ("Recursive", "true"),
            ("IsMissing", "false"), ("CollapseBoxSetItems", "false"),
            ("Fields", "ProviderIds,Path,MediaSources,MediaStreams,Overview,Album,AlbumId,AlbumArtist,AlbumArtists,Artists,ArtistItems,ChildCount,ParentId"),
            ("StartIndex", &offset.to_string()), ("Limit", &PAGE_SIZE.to_string()), ("SortBy", "SortName"), ("SortOrder", "Ascending"),
        ]).await?;
        if let Some(rows) = body["Items"]
            .as_array_mut()
            .filter(|rows| rows.len() <= PAGE_SIZE as usize)
        {
            for row in rows {
                for key in ["Id", "ParentId", "SeriesId", "AlbumId"] {
                    if row[key].is_number() {
                        row[key] = Value::String(scalar_id(&row[key])?);
                    }
                }
            }
        }
        page(&body, library, offset, false, episodes)
    }

    async fn refresh(&self) -> Result<()> {
        self.request_refresh("Library/Refresh", &[]).await
    }

    async fn libraries_for_refresh(&self) -> Result<Vec<ServerLibrary>> {
        let session = self.session().await?;
        if matches!(self.kind, EmbyAccountKind::ZSpace) {
            if let Ok(body) = self
                .read(&session, "Library/SelectableMediaFolders", &[])
                .await
            {
                if let Some(folders) = body.as_array().filter(|folders| folders.len() <= 256) {
                    let libraries = selectable_media_folders(folders)?;
                    if !libraries.is_empty() {
                        return Ok(libraries);
                    }
                }
            }
        }
        self.libraries().await
    }

    async fn refresh_library(&self, library_id: &str) -> Result<()> {
        if !valid_id(library_id) {
            return Err(invalid());
        }
        self.request_refresh(
            &format!("Items/{library_id}/Refresh"),
            &[("Recursive", "true")],
        )
        .await
    }

    async fn items_for_refresh(
        &self,
        _: Option<&ServerLibrary>,
        media: &Media,
    ) -> Result<Vec<ServerMedia>> {
        if !matches!(self.kind, EmbyAccountKind::ZSpace) {
            return Ok(Vec::new());
        }
        let item_type = if media.kind == "tv" {
            "Series"
        } else {
            "Movie"
        };
        let session = self.session().await?;
        let body = self
            .read(
                &session,
                "Items",
                &[
                    ("IncludeItemTypes", item_type),
                    ("Fields", "ProviderIds,Path,ProductionYear,MediaSources"),
                    ("Recursive", "true"),
                    ("SearchTerm", &media.title),
                    ("StartIndex", "0"),
                    ("Limit", "10"),
                    ("IncludeSearchTypes", "false"),
                    ("IsMissing", "false"),
                ],
            )
            .await?;
        let rows = array(&body, "Items", 10)?;
        if number(&body["TotalRecordCount"]).is_some_and(|total| total > rows.len() as u32)
            || (rows.len() == 10 && body["TotalRecordCount"].is_null())
        {
            return Ok(Vec::new());
        }
        rows.iter()
            .filter(|row| {
                row["Type"] == item_type
                    && row["IsMissing"] != true
                    && row["IsVirtualItem"] != true
                    && row["LocationType"] != "Virtual"
            })
            .map(|row| {
                let mut row = row.clone();
                row["Id"] = scalar_id(&row["Id"])?.into();
                video_item(&row, "", false)
            })
            .collect()
    }

    async fn play_url(&self, item_id: &str) -> Result<String> {
        if !valid_id(item_id) {
            return Err(invalid());
        }
        let session = self.session().await?;
        let server = match self.kind {
            EmbyAccountKind::ZSpace => Some(scalar_id(
                &self.read(&session, "System/Info", &[]).await?["Id"],
            )?),
            EmbyAccountKind::Ugreen => {
                let route = format!("Users/{}/Items", session.user);
                let body = self
                    .read(&session, &route, &[("Ids", item_id), ("Limit", "1")])
                    .await?;
                let matches = array(&body, "Items", 1)?;
                if matches.len() != 1 || scalar_id(&matches[0]["Id"])? != item_id {
                    return Err(invalid());
                }
                session.server
            }
        };
        self.item_link(item_id, server.as_deref())
    }
}
