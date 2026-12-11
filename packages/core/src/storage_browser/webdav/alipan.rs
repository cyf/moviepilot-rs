use super::{bounded_body, credential_key, error, join_remote, listing::Entry, validate_segment};
use super::{
    StorageConnectionConfig, StorageConnectionCredentials, MAX_ENTRIES, MAX_RESPONSE_BYTES,
};
use crate::{
    service::{id, lock},
    storage_browser::{digest, StorageEntry, StorageEntryKind},
    Engine, Result,
};
use reqwest::{Method, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncReadExt};
use ts_rs::TS;

const API: &str = "https://openapi.alipan.com";
const QR_TTL: Duration = Duration::from_secs(300);
const POLL_INTERVAL: Duration = Duration::from_secs(2);

#[cfg(test)]
#[path = "../../../tests/unit/storage_browser/webdav/alipan.rs"]
mod tests;

#[derive(Serialize, TS)]
pub struct AliPanAuthorization {
    pub qr_url: String,
    pub image: Option<crate::storage_browser::StorageImagePreview>,
}

#[derive(Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AliPanAuthorizationStatus {
    Waiting,
    Scanned,
    Connected,
    Expired,
}

#[derive(Default)]
pub(crate) struct Runtime {
    pending: HashMap<String, Pending>,
    rotated: HashMap<String, Tokens>,
}

struct Pending {
    revision: String,
    sid: String,
    verifier: String,
    expires_at: Instant,
    next_poll: Instant,
    status: AliPanAuthorizationStatus,
    tokens: Option<Tokens>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QrCode {
    sid: String,
    qr_code_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QrStatus {
    status: String,
    auth_code: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct TokenResponse {
    access_token: String,
    refresh_token: String,
    expires_in: u32,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_at: i64,
}

#[derive(Deserialize)]
struct Drives {
    resource_drive_id: Option<String>,
    backup_drive_id: Option<String>,
    default_drive_id: Option<String>,
}

#[derive(Deserialize)]
struct Item {
    file_id: String,
    name: String,
    #[serde(rename = "type")]
    kind: String,
    size: Option<u64>,
    updated_at: Option<String>,
    content_hash: Option<String>,
}

#[derive(Deserialize)]
struct Page {
    items: Vec<Item>,
    next_marker: Option<String>,
}

#[derive(Deserialize)]
struct Located {
    file_id: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct Download {
    url: String,
}

#[derive(Deserialize)]
struct Upload {
    #[serde(default)]
    exist: bool,
    file_id: Option<String>,
    upload_id: Option<String>,
    #[serde(default)]
    part_info_list: Vec<UploadPart>,
}

#[derive(Deserialize)]
struct UploadUrls {
    part_info_list: Vec<UploadPart>,
}

#[derive(Deserialize)]
struct UploadPart {
    part_number: u32,
    upload_url: String,
}

fn service_error() -> crate::AppError {
    error("storage_remote", "AliPan did not return a valid response.")
}

fn auth_error() -> crate::AppError {
    error(
        "authentication",
        "Authorize this storage connection with AliPan.",
    )
}

pub(super) fn https_url(value: &str) -> Result<Url> {
    Url::parse(value)
        .ok()
        .filter(|url| {
            url.scheme() == "https"
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
        .ok_or_else(service_error)
}

pub(super) fn validate_app_id(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(error(
            "storage_connection_validation",
            "Enter an AliPan application ID.",
        ));
    }
    Ok(())
}

struct Client<'a> {
    http: &'a reqwest::Client,
    api: &'a str,
}

impl Client<'_> {
    async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        route: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> Result<T> {
        let mut request = self.http.request(method, format!("{}{route}", self.api));
        if let Some(body) = body {
            request = request.json(&body);
        }
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.map_err(|_| service_error())?;
        let status = response.status();
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(auth_error());
        }
        let bytes = bounded_body(response, MAX_RESPONSE_BYTES as u64, service_error()).await?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| service_error())?;
        if let Some(code) = value
            .get("code")
            .and_then(Value::as_str)
            .filter(|code| !code.is_empty())
        {
            return Err(match code {
                "AccessTokenInvalid"
                | "AccessTokenExpired"
                | "InvalidAccessToken"
                | "InvalidRefreshToken"
                | "RefreshTokenExpired"
                | "invalid_grant" => auth_error(),
                "AlreadyExist.File" | "AlreadyExists.File" | "FileAlreadyExists" => {
                    super::super::failure("storage_exists")
                }
                "NotFound.File" => error(
                    "storage_remote_missing",
                    "This AliPan item no longer exists.",
                ),
                _ => service_error(),
            });
        }
        if !status.is_success() {
            if status == StatusCode::CONFLICT {
                return Err(super::super::failure("storage_exists"));
            }
            return Err(service_error());
        }
        serde_json::from_value(value).map_err(|_| service_error())
    }

    async fn token(&self, body: Value) -> Result<Tokens> {
        let response: TokenResponse = self
            .request(Method::POST, "/oauth/access_token", None, Some(body))
            .await?;
        response.into_tokens()
    }
}

impl TokenResponse {
    pub(super) fn into_tokens(self) -> Result<Tokens> {
        if self.access_token.is_empty()
            || self.refresh_token.is_empty()
            || self.access_token.len() > 3072
            || self.refresh_token.len() > 3072
            || self.expires_in == 0
        {
            return Err(service_error());
        }
        Ok(Tokens {
            access_token: self.access_token,
            refresh_token: self.refresh_token,
            expires_at: chrono::Utc::now().timestamp() + i64::from(self.expires_in),
        })
    }
}

impl Engine {
    pub async fn begin_alipan_authorization(
        &self,
        connection_id: &str,
    ) -> Result<AliPanAuthorization> {
        let mut authorization = self.begin_alipan_at(connection_id, API).await?;
        authorization.image = self.alipan_qr_image(&authorization.qr_url).await.ok();
        Ok(authorization)
    }

    async fn alipan_qr_image(
        &self,
        url: &str,
    ) -> Result<crate::storage_browser::StorageImagePreview> {
        let response = self
            .http
            .get(https_url(url)?)
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .map_err(|_| service_error())?;
        if response.status() != StatusCode::OK {
            return Err(service_error());
        }
        let bytes = bounded_body(response, 512 * 1024, service_error()).await?;
        let name = match image::guess_format(&bytes).map_err(|_| service_error())? {
            image::ImageFormat::Png => "qr.png",
            image::ImageFormat::Jpeg => "qr.jpg",
            _ => return Err(service_error()),
        };
        let preview = super::super::image_preview(&bytes, name, String::new())?;
        if preview.width > 1024 || preview.height > 1024 {
            return Err(service_error());
        }
        Ok(preview)
    }

    async fn begin_alipan_at(&self, connection_id: &str, api: &str) -> Result<AliPanAuthorization> {
        let mut runtime = self.alipan_runtime.lock().await;
        let pending = &mut runtime.pending;
        pending.retain(|_, attempt| attempt.expires_at > Instant::now());
        let saved = self.saved_storage_connection(connection_id)?;
        if saved.config.kind != "alipan" {
            return Err(error(
                "storage_connection_validation",
                "Select an AliPan connection.",
            ));
        }
        let verifier = format!("{}{}", id(), id());
        let qr: QrCode = Client {
            http: &self.http,
            api,
        }
        .request(
            Method::POST,
            "/oauth/authorize/qrcode",
            None,
            Some(json!({
                "client_id": saved.config.url,
                "scopes": ["user:base", "file:all:read", "file:all:write"],
                "code_challenge": verifier,
                "code_challenge_method": "plain",
            })),
        )
        .await?;
        validate_segment(&qr.sid).map_err(|_| service_error())?;
        if qr.sid.len() > 256 || qr.qr_code_url.len() > 4096 {
            return Err(service_error());
        }
        let qr_url = https_url(&qr.qr_code_url)?.to_string();
        self.validate_storage_connection(&saved.config)?;
        pending.insert(
            connection_id.into(),
            Pending {
                revision: saved.config.revision,
                sid: qr.sid,
                verifier,
                expires_at: Instant::now() + QR_TTL,
                next_poll: Instant::now(),
                status: AliPanAuthorizationStatus::Waiting,
                tokens: None,
            },
        );
        Ok(AliPanAuthorization {
            qr_url,
            image: None,
        })
    }

    pub async fn poll_alipan_authorization(
        &self,
        connection_id: &str,
    ) -> Result<AliPanAuthorizationStatus> {
        self.poll_alipan_at(connection_id, API).await
    }

    async fn poll_alipan_at(
        &self,
        connection_id: &str,
        api: &str,
    ) -> Result<AliPanAuthorizationStatus> {
        let mut runtime = self.alipan_runtime.lock().await;
        let pending = &mut runtime.pending;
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
        attempt.next_poll = Instant::now() + POLL_INTERVAL;
        let client = Client {
            http: &self.http,
            api,
        };
        if attempt.tokens.is_none() {
            let mut url = Url::parse(API).expect("AliPan URL");
            url.path_segments_mut().expect("AliPan URL").extend([
                "oauth",
                "qrcode",
                &attempt.sid,
                "status",
            ]);
            let status: QrStatus = client.request(Method::GET, url.path(), None, None).await?;
            attempt.status = match status.status.as_str() {
                "WaitLogin" => AliPanAuthorizationStatus::Waiting,
                "ScanSuccess" => AliPanAuthorizationStatus::Scanned,
                "QRCodeExpired" => {
                    pending.remove(connection_id);
                    return Ok(AliPanAuthorizationStatus::Expired);
                }
                "LoginSuccess" => {
                    attempt.tokens = Some(client.token(json!({
                        "client_id": saved.config.url,
                        "grant_type": "authorization_code",
                        "code": status.auth_code.filter(|code| !code.is_empty()).ok_or_else(service_error)?,
                        "code_verifier": attempt.verifier,
                    })).await?);
                    AliPanAuthorizationStatus::Scanned
                }
                _ => return Err(service_error()),
            };
        }
        if let Some(tokens) = &attempt.tokens {
            self.save_storage_connection_inner(saved.config, Some(encode_credentials(tokens)?))?;
            pending.remove(connection_id);
            return Ok(AliPanAuthorizationStatus::Connected);
        }
        Ok(attempt.status)
    }
}

pub(super) fn encode_credentials(tokens: &Tokens) -> Result<StorageConnectionCredentials> {
    Ok(StorageConnectionCredentials {
        username: "oauth".into(),
        password: serde_json::to_string(tokens)?,
    })
}

pub(super) struct Session<'a> {
    client: Client<'a>,
    config: &'a StorageConnectionConfig,
    token: String,
    drive: String,
}

impl<'a> Session<'a> {
    pub(super) async fn open(
        engine: &'a Engine,
        config: &'a StorageConnectionConfig,
    ) -> Result<Self> {
        Self::open_at(engine, config, API).await
    }

    async fn open_at(
        engine: &'a Engine,
        config: &'a StorageConnectionConfig,
        api: &'a str,
    ) -> Result<Self> {
        let client = Client {
            http: &engine.http,
            api,
        };
        let token = access_token(engine, config, &client).await?;
        let drives: Drives = client
            .request(
                Method::POST,
                "/adrive/v1.0/user/getDriveInfo",
                Some(&token),
                Some(json!({})),
            )
            .await?;
        let drive = [
            drives.resource_drive_id,
            drives.backup_drive_id,
            drives.default_drive_id,
        ]
        .into_iter()
        .flatten()
        .find(|drive| !drive.is_empty())
        .ok_or_else(service_error)?;
        Ok(Self {
            client,
            config,
            token,
            drive,
        })
    }

    async fn file_request<T: DeserializeOwned>(&self, route: &str, body: Value) -> Result<T> {
        self.client
            .request(
                Method::POST,
                &format!("/adrive/v1.0/openFile/{route}"),
                Some(&self.token),
                Some(body),
            )
            .await
    }

    pub(super) async fn usage(&self) -> Result<(u64, u64)> {
        let result: Value = self
            .client
            .request(
                Method::POST,
                "/adrive/v1.0/user/getSpaceInfo",
                Some(&self.token),
                None,
            )
            .await?;
        let space = &result["personal_space_info"];
        let size = |field| {
            space[field]
                .as_u64()
                .or_else(|| space[field].as_str()?.parse().ok())
                .unwrap_or_default()
        };
        let total: u64 = size("total_size");
        Ok((total, total.saturating_sub(size("used_size"))))
    }

    async fn locate(&self, path: &str) -> Result<Located> {
        let file_path = format!(
            "/{}",
            join_remote(&self.config.base_path, path).trim_end_matches('/')
        );
        self.file_request(
            "get_by_path",
            json!({ "drive_id": self.drive, "file_path": file_path }),
        )
        .await
    }

    async fn directory_id(&self, path: &str) -> Result<String> {
        if path.is_empty() && self.config.base_path.is_empty() {
            Ok("root".into())
        } else {
            let item = self.locate(path).await?;
            if item.kind != "folder" || item.file_id.is_empty() {
                return Err(error("storage_path", "Choose an AliPan folder to browse."));
            }
            Ok(item.file_id)
        }
    }

    pub(super) async fn list(&self, path: &str) -> Result<Vec<Entry>> {
        Ok(self
            .list_with_ids(path)
            .await?
            .into_iter()
            .map(|(entry, _)| entry)
            .collect())
    }

    async fn list_with_ids(&self, path: &str) -> Result<Vec<(Entry, String)>> {
        let parent = self.directory_id(path).await?;
        let mut entries = Vec::new();
        let mut names = std::collections::HashSet::new();
        let mut markers = std::collections::HashSet::new();
        let mut marker = String::new();
        loop {
            let page: Page = self.file_request("list", json!({
                "drive_id": self.drive, "parent_file_id": parent, "limit": 100, "marker": marker,
            })).await?;
            if entries.len() + page.items.len() > MAX_ENTRIES {
                return Err(super::super::failure("storage_limit"));
            }
            for item in page.items {
                validate_segment(&item.name)?;
                if !names.insert(item.name.clone()) || item.file_id.is_empty() {
                    return Err(service_error());
                }
                let kind = match item.kind.as_str() {
                    "file" => StorageEntryKind::File,
                    "folder" => StorageEntryKind::Directory,
                    _ => return Err(service_error()),
                };
                let length = if matches!(kind, StorageEntryKind::File) {
                    item.size
                } else {
                    None
                };
                let item_path = join_remote(path, &item.name);
                let revision = digest(&(
                    &self.config.revision,
                    &self.drive,
                    &item.file_id,
                    &item_path,
                    kind,
                    length,
                    &item.updated_at,
                    &item.content_hash,
                ))?;
                entries.push((
                    Entry {
                        public: StorageEntry {
                            path: item_path,
                            hidden: item.name.starts_with('.'),
                            name: item.name,
                            kind,
                            size: length.unwrap_or_default() as f64,
                            modified_at: item.updated_at,
                            revision,
                        },
                        etag: None,
                        length,
                    },
                    item.file_id,
                ));
            }
            let Some(next) = page.next_marker.filter(|next| !next.is_empty()) else {
                break;
            };
            if markers.len() >= MAX_ENTRIES.div_ceil(100) || !markers.insert(next.clone()) {
                return Err(super::super::failure("storage_limit"));
            }
            marker = next;
        }
        entries.sort_by_key(|(entry, _)| {
            (
                !matches!(entry.public.kind, StorageEntryKind::Directory),
                entry.public.name.to_lowercase(),
                entry.public.name.clone(),
            )
        });
        Ok(entries)
    }

    async fn reviewed_entry(
        &self,
        path: &str,
        revision: &str,
        destination: Option<&str>,
    ) -> Result<(Entry, String)> {
        let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
        let entries = self.list_with_ids(parent).await?;
        if let Some(name) = destination {
            if entries.iter().any(|(entry, _)| {
                entry.public.path != path && entry.public.name.eq_ignore_ascii_case(name)
            }) {
                return Err(super::super::failure("storage_exists"));
            }
        }
        entries
            .into_iter()
            .find(|(entry, _)| entry.public.path == path && entry.public.revision == revision)
            .ok_or_else(|| super::super::failure("storage_changed"))
    }

    pub(super) async fn mkdir(&self, engine: &Engine, parent: &str, name: &str) -> Result<()> {
        let parent_id = self.directory_id(parent).await?;
        engine.validate_storage_connection(self.config)?;
        let created: Value = self
            .file_request(
                "create",
                json!({
                    "drive_id": self.drive, "parent_file_id": parent_id, "name": name,
                    "type": "folder", "check_name_mode": "refuse",
                }),
            )
            .await?;
        if created.get("exist").and_then(Value::as_bool) == Some(true) {
            return Err(super::super::failure("storage_exists"));
        }
        if created
            .get("file_id")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        {
            return Err(service_error());
        }
        Ok(())
    }

    pub(super) async fn upload(
        &self,
        engine: &Engine,
        path: &str,
        size: u64,
        mut source: impl AsyncRead + Unpin,
        flag: &AtomicBool,
    ) -> Result<()> {
        use crate::storage_browser::transfer::check_cancelled;
        const PART_BYTES: u64 = 10 * 1024 * 1024;
        let count = size.div_ceil(PART_BYTES);
        if count > 10_000 {
            return Err(super::super::failure("storage_limit"));
        }
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        let parent_id = self.directory_id(parent).await?;
        engine.validate_storage_connection(self.config)?;
        check_cancelled(flag)?;
        let parts = (1..=count)
            .map(|part| json!({"part_number": part}))
            .collect::<Vec<_>>();
        let upload: Upload = self
            .file_request(
                "create",
                json!({
                    "drive_id": self.drive, "parent_file_id": parent_id, "name": name,
                    "type": "file", "check_name_mode": "refuse", "size": size,
                    "part_info_list": parts,
                }),
            )
            .await?;
        if upload.exist {
            return Err(super::super::failure("storage_exists"));
        }
        let file_id = upload
            .file_id
            .filter(|id| !id.is_empty())
            .ok_or_else(service_error)?;
        if size == 0 && upload.upload_id.as_deref().is_none_or(str::is_empty) {
            return Ok(());
        }
        let upload_id = upload
            .upload_id
            .filter(|id| !id.is_empty())
            .ok_or_else(service_error)?;
        let mut parts = upload.part_info_list;
        parts.sort_unstable_by_key(|part| part.part_number);
        if parts.len() as u64 != count
            || parts
                .iter()
                .zip(1..)
                .any(|(part, expected)| part.part_number != expected)
        {
            return Err(service_error());
        }
        for part in parts {
            check_cancelled(flag)?;
            let offset = u64::from(part.part_number - 1) * PART_BYTES;
            let mut bytes = vec![0; (size - offset).min(PART_BYTES) as usize];
            source.read_exact(&mut bytes).await?;
            self.upload_part(&file_id, &upload_id, part, &bytes, flag)
                .await?;
        }
        engine.validate_storage_connection(self.config)?;
        check_cancelled(flag)?;
        let completed: Located = self
            .file_request(
                "complete",
                json!({
                    "drive_id": self.drive, "file_id": file_id, "upload_id": upload_id,
                }),
            )
            .await?;
        if completed.kind != "file" || completed.file_id != file_id {
            return Err(service_error());
        }
        Ok(())
    }

    async fn upload_part(
        &self,
        file_id: &str,
        upload_id: &str,
        mut part: UploadPart,
        bytes: &[u8],
        flag: &AtomicBool,
    ) -> Result<()> {
        for attempt in 0..3 {
            if attempt > 0 {
                crate::storage_browser::transfer::check_cancelled(flag)?;
                let urls: UploadUrls = self
                    .file_request(
                        "getUploadUrl",
                        json!({
                            "drive_id": self.drive, "file_id": file_id, "upload_id": upload_id,
                            "part_info_list": [{"part_number": part.part_number}],
                        }),
                    )
                    .await?;
                part = urls
                    .part_info_list
                    .into_iter()
                    .find(|url| url.part_number == part.part_number)
                    .ok_or_else(service_error)?;
            }
            let request = self
                .client
                .http
                .put(https_url(&part.upload_url)?)
                .timeout(Duration::from_secs(60))
                .body(bytes.to_vec());
            match super::transfer::send_upload(request, flag).await {
                Ok(response) if response.status().is_success() => return Ok(()),
                Err(error) if error.code == "cancelled" => return Err(error),
                _ => {}
            }
        }
        Err(error(
            "storage_remote",
            "AliPan could not receive an upload part.",
        ))
    }

    pub(super) async fn rename(
        &self,
        engine: &Engine,
        path: &str,
        revision: &str,
        name: &str,
    ) -> Result<()> {
        let (_, file_id) = self.reviewed_entry(path, revision, Some(name)).await?;
        engine.validate_storage_connection(self.config)?;
        let response: Value = self.file_request("update", json!({
            "drive_id": self.drive, "file_id": file_id, "name": name, "check_name_mode": "refuse",
        })).await?;
        if response.get("file_id").and_then(Value::as_str) != Some(&file_id) {
            return Err(service_error());
        }
        Ok(())
    }

    pub(super) async fn trash(
        &self,
        engine: &Engine,
        path: &str,
        revision: &str,
        flag: &std::sync::atomic::AtomicBool,
    ) -> Result<()> {
        let (_, file_id) = self.reviewed_entry(path, revision, None).await?;
        engine.validate_storage_connection(self.config)?;
        if flag.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(error("cancelled", "The operation was cancelled."));
        }
        let _: Value = self
            .file_request(
                "recyclebin/trash",
                json!({ "drive_id": self.drive, "file_id": file_id }),
            )
            .await?;
        Ok(())
    }

    pub(super) async fn move_file(
        &self,
        engine: &Engine,
        path: &str,
        revision: &str,
        directory: &str,
        name: &str,
    ) -> Result<()> {
        let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
        if parent == directory {
            return self.rename(engine, path, revision, name).await;
        }
        let (entry, file_id) = self.reviewed_entry(path, revision, None).await?;
        let parent_id = self.directory_id(directory).await?;
        engine.validate_storage_connection(self.config)?;
        let _: Value = self
            .file_request(
                "move",
                json!({
                    "drive_id": self.drive, "file_id": file_id, "to_parent_file_id": parent_id,
                    "new_name": name, "check_name_mode": "refuse",
                }),
            )
            .await?;
        if !self
            .list_with_ids(directory)
            .await?
            .iter()
            .any(|(moved, id)| {
                id == &file_id
                    && moved.public.name == name
                    && moved.public.size == entry.public.size
            })
        {
            return Err(super::super::failure("storage_changed"));
        }
        Ok(())
    }

    pub(super) async fn copy_file(
        &self,
        engine: &Engine,
        source: &super::super::StorageFileDownloadRequest,
        directory: &str,
        name: &str,
        size: u64,
        cancelled: &std::sync::atomic::AtomicBool,
    ) -> Result<()> {
        use crate::storage_browser::{failure, transfer::check_cancelled};
        let (entry, file_id) = self
            .reviewed_entry(&source.path, &source.revision, None)
            .await?;
        if !matches!(entry.public.kind, StorageEntryKind::File) || entry.length != Some(size) {
            return Err(failure("storage_changed"));
        }
        check_cancelled(cancelled)?;
        let staging_name = format!("mp-transfer-{}", id());
        self.mkdir(engine, directory, &staging_name).await?;
        let staging = join_remote(directory, &staging_name);
        let parent_id = self.directory_id(&staging).await?;
        if !self.list(&staging).await?.is_empty() {
            return Err(failure("storage_changed"));
        }
        engine.validate_storage_connection(self.config)?;
        check_cancelled(cancelled)?;
        let response: Value = self
            .file_request(
                "copy",
                json!({
                    "drive_id": self.drive, "file_id": file_id,
                    "to_drive_id": self.drive, "to_parent_file_id": parent_id,
                }),
            )
            .await?;
        let copy_id = response["file_id"]
            .as_str()
            .filter(|id| !id.is_empty() && *id != file_id)
            .ok_or_else(service_error)?;
        let (copy, _) = self
            .list_with_ids(&staging)
            .await?
            .into_iter()
            .find(|(copy, id)| {
                id == copy_id
                    && matches!(copy.public.kind, StorageEntryKind::File)
                    && copy.length == Some(size)
            })
            .ok_or_else(|| failure("storage_changed"))?;
        self.reviewed_entry(&source.path, &source.revision, None)
            .await?;
        check_cancelled(cancelled)?;
        self.move_file(
            engine,
            &copy.public.path,
            &copy.public.revision,
            directory,
            name,
        )
        .await?;
        if self
            .list(&staging)
            .await
            .is_ok_and(|entries| entries.is_empty())
        {
            if let Ok(entries) = self.list_with_ids(directory).await {
                if let Some((entry, _)) = entries
                    .into_iter()
                    .find(|(entry, id)| id == &parent_id && entry.public.path == staging)
                {
                    let _ = self
                        .trash(engine, &staging, &entry.public.revision, cancelled)
                        .await;
                }
            }
        }
        Ok(())
    }

    pub(super) async fn download(&self, path: &str, revision: &str) -> Result<reqwest::Response> {
        let (entry, file_id) = self.reviewed_entry(path, revision, None).await?;
        if !matches!(entry.public.kind, StorageEntryKind::File) {
            return Err(error(
                "storage_remote_file",
                "Choose an AliPan file to download.",
            ));
        }
        let download: Download = self
            .file_request(
                "getDownloadUrl",
                json!({ "drive_id": self.drive, "file_id": file_id }),
            )
            .await?;
        self.client
            .http
            .get(https_url(&download.url)?)
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .send()
            .await
            .map_err(|_| service_error())
    }
}

async fn access_token(
    engine: &Engine,
    config: &StorageConnectionConfig,
    client: &Client<'_>,
) -> Result<String> {
    let mut runtime = engine.alipan_runtime.lock().await;
    let saved = engine.saved_storage_connection(&config.id)?;
    if saved.config.revision != config.revision {
        return Err(super::super::failure("storage_changed"));
    }
    let revision = saved
        .credential_revision
        .as_deref()
        .ok_or_else(auth_error)?;
    if !runtime.rotated.contains_key(revision) {
        let credentials = engine.storage_credentials(&saved)?.ok_or_else(auth_error)?;
        let tokens: Tokens =
            serde_json::from_str(&credentials.password).map_err(|_| auth_error())?;
        if tokens.expires_at > chrono::Utc::now().timestamp() + 45 {
            return Ok(tokens.access_token);
        }
        if runtime.rotated.len() >= super::MAX_CONNECTIONS {
            let active = engine.db.list::<super::Saved>("storage_connections")?;
            runtime.rotated.retain(|revision, _| {
                active
                    .iter()
                    .any(|saved| saved.credential_revision.as_ref() == Some(revision))
            });
        }
        let tokens = if config.kind == "u115" {
            super::u115::refresh(engine, &tokens.refresh_token).await?
        } else {
            client
                .token(json!({
                    "client_id": config.url,
                    "grant_type": "refresh_token",
                    "refresh_token": tokens.refresh_token,
                }))
                .await?
        };
        runtime.rotated.insert(revision.into(), tokens);
    }
    let _gate = lock(&engine.storage_config_gate)?;
    let current = engine.saved_storage_connection(&config.id)?;
    if current.credential_revision.as_deref() != Some(revision) {
        runtime.rotated.remove(revision);
        return Err(super::super::failure("storage_changed"));
    }
    let tokens = runtime.rotated.get(revision).ok_or_else(auth_error)?;
    engine.vault.set(
        &credential_key(config, revision),
        &serde_json::to_string(&encode_credentials(tokens)?)?,
    )?;
    Ok(runtime
        .rotated
        .remove(revision)
        .ok_or_else(auth_error)?
        .access_token)
}

pub(super) async fn shared_access_token(
    engine: &Engine,
    config: &StorageConnectionConfig,
) -> Result<String> {
    access_token(
        engine,
        config,
        &Client {
            http: &engine.http,
            api: API,
        },
    )
    .await
}
