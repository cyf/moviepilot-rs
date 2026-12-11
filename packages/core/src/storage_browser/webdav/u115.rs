use super::{
    alipan::{self, AliPanAuthorization, AliPanAuthorizationStatus, TokenResponse, Tokens},
    bounded_body, error, join_remote,
    listing::Entry,
    validate_segment, StorageConnectionConfig, MAX_ENTRIES, MAX_RESPONSE_BYTES,
};
use crate::{
    service::id,
    storage_browser::{digest, failure, transfer::check_cancelled, StorageEntry, StorageEntryKind},
    Engine, Result,
};
use base64::Engine as _;
use reqwest::RequestBuilder;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

const PASSPORT: &str = "https://passportapi.115.com";
const API: &str = "https://proapi.115.com";

#[path = "u115_upload.rs"]
mod upload;

#[cfg(test)]
#[path = "../../../tests/unit/storage_browser/webdav/u115.rs"]
mod tests;

#[derive(Deserialize)]
struct Device {
    uid: String,
    time: u64,
    sign: String,
    qrcode: String,
}

pub(crate) struct Pending {
    flow: Flow,
    revision: String,
    expires_at: Instant,
    next_poll: Instant,
    status: AliPanAuthorizationStatus,
    tokens: Option<Tokens>,
}

enum Flow {
    Device { device: Device, verifier: String },
    Browser { broker: String, state: String },
}

#[derive(Deserialize)]
struct BrowserStart {
    success: bool,
    data: Option<BrowserLink>,
}

#[derive(Deserialize)]
struct BrowserLink {
    auth_url: String,
    state: String,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum BrowserStatus {
    Pending,
    Expired,
    Completed { data: TokenResponse },
}

async fn broker_request<T: DeserializeOwned>(request: RequestBuilder) -> Result<T> {
    let response = request.send().await.map_err(|_| failed())?;
    if !response.status().is_success() {
        return Err(failed());
    }
    let body = bounded_body(response, 32 * 1024, failed()).await?;
    serde_json::from_slice(&body).map_err(|_| failed())
}

#[derive(Deserialize)]
struct Status {
    status: i32,
}

fn failed() -> crate::AppError {
    error("storage_remote", "115 did not return a valid response.")
}

pub(super) fn validate_app_id(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 32 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(error(
            "storage_connection_validation",
            "Enter a 115 application ID.",
        ));
    }
    Ok(())
}

async fn request<T: DeserializeOwned>(request: RequestBuilder) -> Result<T> {
    let response = request.send().await.map_err(|_| failed())?;
    let status = response.status();
    if matches!(status.as_u16(), 401 | 403) {
        return Err(error(
            "authentication",
            "Authorize this storage connection with 115.",
        ));
    }
    if !status.is_success() {
        return Err(failed());
    }
    let data = bounded_body(response, MAX_RESPONSE_BYTES as u64, failed()).await?;
    let envelope: Value = serde_json::from_slice(&data).map_err(|_| failed())?;
    let accepted = envelope
        .get("state")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            envelope
                .get("code")
                .is_some_and(|code| code.as_i64() == Some(0) || code.as_str() == Some("0"))
        });
    if !accepted {
        return Err(failed());
    }
    serde_json::from_value(envelope.get("data").cloned().unwrap_or(Value::Null))
        .map_err(|_| failed())
}

fn qr_image(content: &str) -> Result<crate::storage_browser::StorageImagePreview> {
    let code = qrcode::QrCode::new(content).map_err(|_| failed())?;
    let modules = code.width();
    let colors = code.to_colors();
    let scale = 5;
    let width = (modules + 8) * scale;
    let raster = image::GrayImage::from_fn(width as u32, width as u32, |column, row| {
        let row = (row as usize / scale).checked_sub(4);
        let column = (column as usize / scale).checked_sub(4);
        let dark = row.zip(column).is_some_and(|(row, column)| {
            row < modules
                && column < modules
                && colors[row * modules + column] == qrcode::Color::Dark
        });
        image::Luma([if dark { 0 } else { 255 }])
    });
    let mut output = std::io::Cursor::new(Vec::new());
    raster
        .write_to(&mut output, image::ImageFormat::Png)
        .map_err(|_| failed())?;
    super::super::image_preview(output.get_ref(), "qr.png", String::new())
}

impl Engine {
    pub async fn begin_u115_authorization(
        &self,
        connection_id: &str,
    ) -> Result<AliPanAuthorization> {
        let mut pending = self.u115_authorizations.lock().await;
        pending.retain(|_, attempt| attempt.expires_at > Instant::now());
        let saved = self.saved_storage_connection(connection_id)?;
        if saved.config.kind != "u115" {
            return Err(error(
                "storage_connection_validation",
                "Select a 115 connection.",
            ));
        }
        let verifier = format!("{}{}", id(), id());
        let challenge =
            base64::engine::general_purpose::STANDARD.encode(Sha256::digest(verifier.as_bytes()));
        let device: Device = request(
            self.http
                .post(format!("{PASSPORT}/open/authDeviceCode"))
                .form(&[
                    ("client_id", saved.config.url.as_str()),
                    ("code_challenge", &challenge),
                    ("code_challenge_method", "sha256"),
                ]),
        )
        .await?;
        if device.qrcode.len() > 2048 || device.uid.is_empty() || device.sign.is_empty() {
            return Err(failed());
        }
        let qr_url = alipan::https_url(&device.qrcode)?.to_string();
        let image = qr_image(&qr_url)?;
        self.validate_storage_connection(&saved.config)?;
        pending.insert(
            connection_id.to_owned(),
            Pending {
                flow: Flow::Device { device, verifier },
                revision: saved.config.revision,
                expires_at: Instant::now() + Duration::from_secs(300),
                next_poll: Instant::now(),
                status: AliPanAuthorizationStatus::Waiting,
                tokens: None,
            },
        );
        Ok(AliPanAuthorization {
            qr_url,
            image: Some(image),
        })
    }

    pub async fn begin_u115_browser_authorization(
        &self,
        connection_id: &str,
        broker_url: &str,
    ) -> Result<String> {
        self.begin_u115_browser_session(connection_id, broker_url)
            .await
            .map(|(url, _)| url)
    }

    pub(crate) async fn begin_u115_browser_session(
        &self,
        connection_id: &str,
        broker_url: &str,
    ) -> Result<(String, String)> {
        let mut pending = self.u115_authorizations.lock().await;
        pending.retain(|_, attempt| attempt.expires_at > Instant::now());
        let saved = self.saved_storage_connection(connection_id)?;
        if saved.config.kind != "u115" {
            return Err(error(
                "storage_connection_validation",
                "Select a 115 connection.",
            ));
        }
        if broker_url.len() > 2048 {
            return Err(error(
                "storage_connection_validation",
                "Enter a valid HTTPS 115 authorization server URL.",
            ));
        }
        let broker = crate::providers::endpoint(broker_url, "")?;
        let broker = alipan::https_url(&broker)?.to_string();
        let broker = broker.trim_end_matches('/');
        let start: BrowserStart =
            broker_request(self.http.get(format!("{broker}/u115/auth_url"))).await?;
        let link = start
            .data
            .filter(|link| {
                start.success
                    && !link.state.is_empty()
                    && link.state.len() <= 2048
                    && link.auth_url.len() <= 4096
            })
            .ok_or_else(failed)?;
        let url = alipan::https_url(&link.auth_url)?;
        if url.host_str() != Some("passportapi.115.com") || url.port().is_some() {
            return Err(error(
                "storage_remote",
                "The authorization server did not return a 115 sign-in URL.",
            ));
        }
        self.validate_storage_connection(&saved.config)?;
        pending.insert(
            connection_id.to_owned(),
            Pending {
                flow: Flow::Browser {
                    broker: broker.to_owned(),
                    state: link.state.clone(),
                },
                revision: saved.config.revision,
                expires_at: Instant::now() + Duration::from_secs(300),
                next_poll: Instant::now(),
                status: AliPanAuthorizationStatus::Waiting,
                tokens: None,
            },
        );
        Ok((url.to_string(), link.state))
    }

    pub async fn poll_u115_authorization(
        &self,
        connection_id: &str,
    ) -> Result<AliPanAuthorizationStatus> {
        let mut pending = self.u115_authorizations.lock().await;
        let Some(attempt) = pending.get_mut(connection_id) else {
            return Ok(AliPanAuthorizationStatus::Expired);
        };
        let saved = self.saved_storage_connection(connection_id)?;
        if saved.config.revision != attempt.revision || attempt.expires_at <= Instant::now() {
            pending.remove(connection_id);
            return Ok(AliPanAuthorizationStatus::Expired);
        }
        if attempt.next_poll > Instant::now() {
            return Ok(attempt.status);
        }
        attempt.next_poll = Instant::now() + Duration::from_secs(2);
        if attempt.tokens.is_none() {
            if let Flow::Browser { broker, state } = &attempt.flow {
                let status: BrowserStatus = broker_request(
                    self.http
                        .get(format!("{broker}/u115/token"))
                        .query(&[("state", state)]),
                )
                .await?;
                match status {
                    BrowserStatus::Pending => return Ok(AliPanAuthorizationStatus::Waiting),
                    BrowserStatus::Expired => {
                        pending.remove(connection_id);
                        return Ok(AliPanAuthorizationStatus::Expired);
                    }
                    BrowserStatus::Completed { data } => attempt.tokens = Some(data.into_tokens()?),
                }
            } else if let Flow::Device { device, verifier } = &attempt.flow {
                let status: Status = request(
                    self.http
                        .get("https://qrcodeapi.115.com/get/status/")
                        .query(&[
                            ("uid", device.uid.as_str()),
                            ("time", &device.time.to_string()),
                            ("sign", &device.sign),
                        ]),
                )
                .await?;
                attempt.status = match status.status {
                    0 => AliPanAuthorizationStatus::Waiting,
                    1 => AliPanAuthorizationStatus::Scanned,
                    2 => {
                        let token: TokenResponse = request(
                            self.http
                                .post(format!("{PASSPORT}/open/deviceCodeToToken"))
                                .form(&[("uid", device.uid.as_str()), ("code_verifier", verifier)]),
                        )
                        .await?;
                        attempt.tokens = Some(token.into_tokens()?);
                        AliPanAuthorizationStatus::Scanned
                    }
                    -2 | -1 => {
                        pending.remove(connection_id);
                        return Ok(AliPanAuthorizationStatus::Expired);
                    }
                    _ => return Err(failed()),
                };
            }
        }
        if let Some(tokens) = &attempt.tokens {
            self.save_storage_connection_inner(
                saved.config,
                Some(alipan::encode_credentials(tokens)?),
            )?;
            pending.remove(connection_id);
            return Ok(AliPanAuthorizationStatus::Connected);
        }
        Ok(attempt.status)
    }
}

pub(super) async fn refresh(engine: &Engine, token: &str) -> Result<Tokens> {
    let response: TokenResponse = request(
        engine
            .http
            .post(format!("{PASSPORT}/open/refreshToken"))
            .form(&[("refresh_token", token)]),
    )
    .await?;
    response.into_tokens()
}

fn numeric(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

pub(super) struct Session<'a> {
    engine: &'a Engine,
    config: &'a StorageConnectionConfig,
    api: &'a str,
    token: String,
}

impl<'a> Session<'a> {
    pub(super) async fn open(
        engine: &'a Engine,
        config: &'a StorageConnectionConfig,
    ) -> Result<Self> {
        let token = alipan::shared_access_token(engine, config).await?;
        Ok(Self {
            engine,
            config,
            api: API,
            token,
        })
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.api)
    }

    async fn directory(&self, path: &str) -> Result<u64> {
        let path = join_remote(&self.config.base_path, path);
        if path.is_empty() {
            return Ok(0);
        }
        let data: Value = request(
            self.engine
                .http
                .post(self.endpoint("/open/folder/get_info"))
                .bearer_auth(&self.token)
                .form(&[("path", format!("/{}", path.trim_end_matches('/')))]),
        )
        .await?;
        if numeric(&data["file_category"]) != Some(0) {
            return Err(failed());
        }
        numeric(&data["file_id"]).ok_or_else(failed)
    }

    async fn listing(&self, path: &str) -> Result<Vec<(Entry, String, u64)>> {
        let directory = self.directory(path).await?;
        let mut entries = Vec::new();
        let mut names = HashSet::new();
        let page_size = 250;
        loop {
            let page: Vec<Value> = request(
                self.engine
                    .http
                    .get(self.endpoint("/open/ufile/files"))
                    .bearer_auth(&self.token)
                    .query(&[
                        ("cid", directory),
                        ("limit", page_size),
                        ("offset", entries.len() as u64),
                        ("cur", 1),
                        ("show_dir", 1),
                    ]),
            )
            .await?;
            let count = page.len();
            if count > page_size as usize || entries.len() + count > MAX_ENTRIES {
                return Err(super::super::failure("storage_limit"));
            }
            for item in page {
                let name = item["fn"].as_str().ok_or_else(failed)?;
                validate_segment(name)?;
                if !names.insert(name.to_owned()) {
                    return Err(failed());
                }
                let file_id = numeric(&item["fid"]).ok_or_else(failed)?;
                let kind = match numeric(&item["fc"]) {
                    Some(0) => StorageEntryKind::Directory,
                    Some(1) => StorageEntryKind::File,
                    _ => return Err(failed()),
                };
                let length = if matches!(kind, StorageEntryKind::File) {
                    numeric(&item["fs"])
                } else {
                    None
                };
                let modified = numeric(&item["upt"])
                    .and_then(|stamp| i64::try_from(stamp).ok())
                    .and_then(|stamp| chrono::DateTime::from_timestamp(stamp, 0))
                    .map(|stamp| stamp.to_rfc3339());
                let item_path = join_remote(path, name);
                let revision = digest(&(
                    &self.config.revision,
                    &item_path,
                    file_id,
                    kind,
                    length,
                    &item["upt"],
                    &item["sha"],
                ))?;
                entries.push((
                    Entry {
                        public: StorageEntry {
                            path: item_path,
                            name: name.into(),
                            hidden: name.starts_with('.'),
                            kind,
                            size: length.unwrap_or_default() as f64,
                            modified_at: modified,
                            revision,
                        },
                        etag: None,
                        length,
                    },
                    item["pc"].as_str().unwrap_or_default().to_owned(),
                    file_id,
                ));
            }
            if count < page_size as usize {
                break;
            }
        }
        entries.sort_by_key(|(entry, _, _)| {
            (
                !matches!(entry.public.kind, StorageEntryKind::Directory),
                entry.public.name.to_lowercase(),
                entry.public.name.clone(),
            )
        });
        Ok(entries)
    }

    pub(super) async fn list(&self, path: &str) -> Result<Vec<Entry>> {
        Ok(self
            .listing(path)
            .await?
            .into_iter()
            .map(|(entry, _, _)| entry)
            .collect())
    }

    pub(super) async fn usage(&self) -> Result<(u64, u64)> {
        let data: Value = request(
            self.engine
                .http
                .get(self.endpoint("/open/user/info"))
                .bearer_auth(&self.token),
        )
        .await?;
        let space = &data["rt_space_info"];
        Ok((
            numeric(&space["all_total"]["size"]).ok_or_else(failed)?,
            numeric(&space["all_remain"]["size"]).ok_or_else(failed)?,
        ))
    }

    pub(super) async fn mkdir(&self, parent: &str, name: &str) -> Result<()> {
        self.create_folder(parent, name).await.map(|_| ())
    }

    async fn create_folder(&self, parent: &str, name: &str) -> Result<u64> {
        if self
            .list(parent)
            .await?
            .iter()
            .any(|entry| entry.public.name.eq_ignore_ascii_case(name))
        {
            return Err(super::super::failure("storage_exists"));
        }
        let directory = self.directory(parent).await?;
        self.engine.validate_storage_connection(self.config)?;
        let data: Value = request(
            self.engine
                .http
                .post(self.endpoint("/open/folder/add"))
                .bearer_auth(&self.token)
                .form(&[
                    ("pid", directory.to_string()),
                    ("file_name", name.to_owned()),
                ]),
        )
        .await?;
        numeric(&data["file_id"]).ok_or_else(failed)
    }

    async fn reviewed_id(
        &self,
        path: &str,
        revision: &str,
        destination: Option<&str>,
    ) -> Result<u64> {
        let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
        let entries = self.listing(parent).await?;
        if let Some(name) = destination {
            if entries.iter().any(|(entry, _, _)| {
                entry.public.path != path && entry.public.name.eq_ignore_ascii_case(name)
            }) {
                return Err(super::super::failure("storage_exists"));
            }
        }
        entries
            .into_iter()
            .find_map(|(entry, _, id)| {
                (entry.public.path == path && entry.public.revision == revision).then_some(id)
            })
            .ok_or_else(|| super::super::failure("storage_changed"))
    }

    pub(super) async fn rename(&self, path: &str, revision: &str, name: &str) -> Result<()> {
        let id = self.reviewed_id(path, revision, Some(name)).await?;
        self.rename_id(id, name).await
    }

    async fn rename_id(&self, id: u64, name: &str) -> Result<()> {
        self.engine.validate_storage_connection(self.config)?;
        let _: Value = request(
            self.engine
                .http
                .post(self.endpoint("/open/ufile/update"))
                .bearer_auth(&self.token)
                .form(&[("file_id", id.to_string()), ("file_name", name.to_owned())]),
        )
        .await?;
        Ok(())
    }

    pub(super) async fn move_file(
        &self,
        path: &str,
        revision: &str,
        directory: &str,
        name: &str,
    ) -> Result<()> {
        let (parent, old_name) = path.rsplit_once('/').unwrap_or(("", path));
        if parent == directory {
            return self.rename(path, revision, name).await;
        }
        let id = self.reviewed_id(path, revision, None).await?;
        if self.list(directory).await?.iter().any(|entry| {
            entry.public.name.eq_ignore_ascii_case(old_name)
                || entry.public.name.eq_ignore_ascii_case(name)
        }) {
            return Err(super::super::failure("storage_exists"));
        }
        let directory_id = self.directory(directory).await?;
        self.engine.validate_storage_connection(self.config)?;
        let _: Value = request(
            self.engine
                .http
                .post(self.endpoint("/open/ufile/move"))
                .bearer_auth(&self.token)
                .form(&[
                    ("file_ids", id.to_string()),
                    ("to_cid", directory_id.to_string()),
                ]),
        )
        .await?;
        if old_name != name {
            let moved = self.listing(directory).await?;
            if !moved
                .iter()
                .any(|(entry, _, moved_id)| *moved_id == id && entry.public.name == old_name)
            {
                return Err(super::super::failure("storage_changed"));
            }
            if moved.iter().any(|(entry, _, other_id)| {
                *other_id != id && entry.public.name.eq_ignore_ascii_case(name)
            }) {
                return Err(super::super::failure("storage_exists"));
            }
            self.rename_id(id, name).await?;
        }
        if !self
            .listing(directory)
            .await?
            .iter()
            .any(|(entry, _, moved_id)| *moved_id == id && entry.public.name == name)
        {
            return Err(super::super::failure("storage_changed"));
        }
        Ok(())
    }

    pub(super) async fn copy_file(
        &self,
        path: &str,
        revision: &str,
        directory: &str,
        name: &str,
        size: u64,
        cancelled: &AtomicBool,
    ) -> Result<()> {
        let (parent, old_name) = path.rsplit_once('/').unwrap_or(("", path));
        let (_, _, source_id) = self
            .listing(parent)
            .await?
            .into_iter()
            .find(|(entry, _, _)| {
                entry.public.path == path
                    && entry.public.revision == revision
                    && matches!(entry.public.kind, StorageEntryKind::File)
                    && entry.length == Some(size)
            })
            .ok_or_else(|| failure("storage_changed"))?;
        if self
            .list(directory)
            .await?
            .iter()
            .any(|entry| entry.public.name.eq_ignore_ascii_case(name))
        {
            return Err(failure("storage_exists"));
        }
        check_cancelled(cancelled)?;
        let staging_name = format!("mp-transfer-{}", id());
        let staging = join_remote(directory, &staging_name);
        let staging_id = self.create_folder(directory, &staging_name).await?;
        if self.directory(&staging).await? != staging_id || !self.list(&staging).await?.is_empty() {
            return Err(failure("storage_changed"));
        }
        self.engine.validate_storage_connection(self.config)?;
        check_cancelled(cancelled)?;
        let _: Value = request(
            self.engine
                .http
                .post(self.endpoint("/open/ufile/copy"))
                .bearer_auth(&self.token)
                .form(&[
                    ("file_id", source_id.to_string()),
                    ("pid", staging_id.to_string()),
                ]),
        )
        .await?;
        let (copy, _, copy_id) = self
            .listing(&staging)
            .await?
            .into_iter()
            .find(|(entry, _, entry_id)| {
                *entry_id != source_id
                    && entry.public.name == old_name
                    && matches!(entry.public.kind, StorageEntryKind::File)
                    && entry.length == Some(size)
            })
            .ok_or_else(|| failure("storage_changed"))?;
        check_cancelled(cancelled)?;
        let copy = if old_name == name {
            copy
        } else {
            self.rename(&copy.public.path, &copy.public.revision, name)
                .await?;
            self.listing(&staging)
                .await?
                .into_iter()
                .find_map(|(entry, _, entry_id)| {
                    (entry_id == copy_id && entry.public.name == name && entry.length == Some(size))
                        .then_some(entry)
                })
                .ok_or_else(|| failure("storage_changed"))?
        };
        if self.reviewed_id(path, revision, None).await? != source_id {
            return Err(failure("storage_changed"));
        }
        check_cancelled(cancelled)?;
        self.move_file(&copy.public.path, &copy.public.revision, directory, name)
            .await?;
        if let Ok(entries) = self.listing(directory).await {
            if let Some((entry, _, _)) = entries.into_iter().find(|(entry, _, entry_id)| {
                *entry_id == staging_id && entry.public.path == staging
            }) {
                if self
                    .list(&staging)
                    .await
                    .is_ok_and(|children| children.is_empty())
                {
                    let _ = self
                        .delete(&staging, &entry.public.revision, cancelled)
                        .await;
                }
            }
        }
        Ok(())
    }

    pub(super) async fn delete(&self, path: &str, revision: &str, flag: &AtomicBool) -> Result<()> {
        let id = self.reviewed_id(path, revision, None).await?;
        self.engine.validate_storage_connection(self.config)?;
        if flag.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(error("cancelled", "The operation was cancelled."));
        }
        let _: Value = request(
            self.engine
                .http
                .post(self.endpoint("/open/ufile/delete"))
                .bearer_auth(&self.token)
                .form(&[("file_ids", id.to_string())]),
        )
        .await?;
        Ok(())
    }

    pub(super) async fn download(&self, path: &str, revision: &str) -> Result<reqwest::Response> {
        let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
        let (_, pick_code, file_id) = self
            .listing(parent)
            .await?
            .into_iter()
            .find(|(entry, code, _)| {
                entry.public.path == path
                    && entry.public.revision == revision
                    && matches!(entry.public.kind, StorageEntryKind::File)
                    && !code.is_empty()
            })
            .ok_or_else(|| super::super::failure("storage_changed"))?;
        let data: HashMap<String, Value> = request(
            self.engine
                .http
                .post(self.endpoint("/open/ufile/downurl"))
                .bearer_auth(&self.token)
                .form(&[("pick_code", pick_code)]),
        )
        .await?;
        let url = data
            .get(&file_id.to_string())
            .and_then(|entry| entry["url"]["url"].as_str())
            .ok_or_else(failed)?;
        self.engine
            .http
            .get(alipan::https_url(url)?)
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .send()
            .await
            .map_err(|_| failed())
    }
}
