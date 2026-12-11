//! rTorrent XML-RPC over HTTP(S) gateways or native SCGI sockets.
use crate::{
    metadata::bounded_bytes,
    models::{Download, DownloaderStatistics, Release},
    providers::xmlrpc::{self, Value, MAX_BYTES},
    providers::{checked, DownloadProvider, TorrentAdd},
    AppError, Result,
};
use async_trait::async_trait;
use reqwest::Client;
use std::{collections::HashSet, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

mod directory;
mod settings;

const FIELDS: [&str; 13] = [
    "d.hash=",
    "d.name=",
    "d.size_bytes=",
    "d.completed_bytes=",
    "d.down.rate=",
    "d.state=",
    "d.complete=",
    "d.base_path=",
    "d.custom1=",
    "d.is_active=",
    "d.is_open=",
    "d.hashing=",
    "d.hashing_failed=",
];
const HEADER_LIMIT: usize = 64 * 1024;

fn configuration() -> AppError {
    AppError::new("rtorrent_endpoint", "Enter an HTTP(S) XML-RPC gateway, scgi://host:port, or scgi+unix:///absolute/socket URL without credentials, query or fragment.")
}
fn response_error() -> AppError {
    AppError::new(
        "download_response",
        "rTorrent returned an invalid or oversized RPC response.",
    )
}
fn socket_error(_: std::io::Error) -> AppError {
    AppError::retryable("connection", "Cannot communicate with the rTorrent SCGI socket. Check its address and access permissions.")
}
pub fn rpc_endpoint(base: &str) -> Result<String> {
    let mut url = url::Url::parse(base).map_err(|_| configuration())?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(configuration());
    }
    match url.scheme() {
        "http" | "https" | "scgi" => {
            if url.host_str().is_none() {
                return Err(configuration());
            }
            if url.path().is_empty() || url.path() == "/" {
                url.set_path("/RPC2");
            }
            if url.scheme() == "scgi" && url.port().is_none() {
                url.set_port(Some(5000)).map_err(|_| configuration())?;
            }
        }
        "scgi+unix" => {
            if url.host_str().is_some_and(|host| !host.is_empty())
                || url.port().is_some()
                || url.path() == "/"
            {
                return Err(configuration());
            }
            let path = percent_encoding::percent_decode_str(url.path())
                .decode_utf8()
                .map_err(|_| configuration())?;
            if !path.starts_with('/') || path.contains('\0') {
                return Err(configuration());
            }
        }
        _ => return Err(configuration()),
    }
    Ok(url.into())
}

pub struct Rtorrent {
    client: Client,
    url: url::Url,
    username: String,
    password: Option<String>,
    directory_supported: bool,
    recheck_supported: bool,
    directory_settings_supported: bool,
    speed_methods: Option<[settings::Setter; 2]>,
    settings_session: tokio::sync::Mutex<Option<settings::Session>>,
}
impl Rtorrent {
    pub async fn connect(
        client: Client,
        base: &str,
        username: &str,
        password: Option<String>,
    ) -> Result<Self> {
        let provider = Self {
            client,
            url: url::Url::parse(&rpc_endpoint(base)?).map_err(|_| configuration())?,
            username: username.into(),
            password,
            directory_supported: false,
            recheck_supported: false,
            directory_settings_supported: false,
            speed_methods: None,
            settings_session: tokio::sync::Mutex::new(None),
        };
        let version = provider.rpc("system.client_version", &[], true).await?;
        if version
            .text()
            .is_none_or(|v| v.is_empty() || v.len() > 256 || v.chars().any(char::is_control))
        {
            return Err(response_error());
        }
        let methods = provider.rpc("system.listMethods", &[], true).await?;
        let methods = methods.array().ok_or_else(response_error)?;
        let available: HashSet<&str> = methods
            .iter()
            .map(|v| v.text().ok_or_else(response_error))
            .collect::<Result<_>>()?;
        if [
            "d.multicall2",
            "load.start",
            "d.start",
            "d.stop",
            "d.custom1.set",
        ]
        .into_iter()
        .chain(FIELDS.iter().map(|field| field.trim_end_matches('=')))
        .any(|method| !available.contains(method))
        {
            return Err(AppError::new("rtorrent_capabilities", "The rTorrent gateway must expose load.start, d.multicall2, torrent state/path/custom1 fields, d.start and d.stop."));
        }
        Ok(Self {
            directory_supported: available.contains("d.directory.set"),
            recheck_supported: available.contains("d.check_hash"),
            directory_settings_supported: ["d.directory", "d.directory.set", "d.is_multi_file"]
                .iter()
                .all(|method| available.contains(method)),
            speed_methods: settings::methods(&available),
            ..provider
        })
    }
    async fn rpc(&self, method: &str, params: &[Value], read: bool) -> Result<Value> {
        let request = xmlrpc::encode_call(method, params)?;
        let attempts = if read { 3 } else { 1 };
        for attempt in 0..attempts {
            let result = async {
                let bytes = match self.url.scheme() {
                    "http" | "https" => {
                        let mut call = self
                            .client
                            .post(self.url.clone())
                            .header("Content-Type", "text/xml; charset=utf-8")
                            .body(request.clone());
                        if !self.username.is_empty() {
                            call = call.basic_auth(&self.username, self.password.as_deref());
                        }
                        bounded_bytes(checked(call.send().await?).await?, MAX_BYTES)
                            .await
                            .map_err(|error| {
                                if error.code == "metadata_limit" {
                                    response_error()
                                } else {
                                    error
                                }
                            })?
                    }
                    _ => {
                        // Keep the socket buffer out of every RPC future, including
                        // HTTP requests nested inside settings consistency checks.
                        tokio::time::timeout(Duration::from_secs(25), Box::pin(self.scgi(&request)))
                            .await
                            .map_err(|_| {
                                AppError::retryable(
                                    "timeout",
                                    "The rTorrent SCGI operation timed out.",
                                )
                            })??
                    }
                };
                xmlrpc::decode_response(&bytes)
            }
            .await;
            match result {
                Err(error) if error.retryable && attempt + 1 < attempts => {
                    tokio::time::sleep(Duration::from_millis(100 * (attempt + 1))).await
                }
                other => return other,
            }
        }
        unreachable!()
    }
    async fn scgi(&self, request: &[u8]) -> Result<Vec<u8>> {
        let headers = format!(
            "CONTENT_LENGTH\0{}\0SCGI\x001\0REQUEST_METHOD\0POST\0REQUEST_URI\0{}\0",
            request.len(),
            if self.url.scheme() == "scgi" {
                self.url.path()
            } else {
                "/RPC2"
            }
        );
        let mut frame = format!("{}:", headers.len()).into_bytes();
        frame.extend_from_slice(headers.as_bytes());
        frame.push(b',');
        frame.extend_from_slice(request);
        if self.url.scheme() == "scgi" {
            let host = self
                .url
                .host_str()
                .ok_or_else(configuration)?
                .trim_matches(['[', ']']);
            let mut socket = tokio::time::timeout(
                Duration::from_secs(8),
                tokio::net::TcpStream::connect((host, self.url.port().unwrap_or(5000))),
            )
            .await
            .map_err(|_| AppError::retryable("timeout", "The rTorrent SCGI connection timed out."))?
            .map_err(socket_error)?;
            exchange_socket(&mut socket, &frame).await
        } else {
            #[cfg(unix)]
            {
                let path = percent_encoding::percent_decode_str(self.url.path())
                    .decode_utf8()
                    .map_err(|_| configuration())?;
                let mut socket = tokio::time::timeout(
                    Duration::from_secs(8),
                    tokio::net::UnixStream::connect(path.as_ref()),
                )
                .await
                .map_err(|_| {
                    AppError::retryable("timeout", "The rTorrent Unix socket connection timed out.")
                })?
                .map_err(socket_error)?;
                exchange_socket(&mut socket, &frame).await
            }
            #[cfg(not(unix))]
            {
                Err(AppError::new("rtorrent_transport","Unix SCGI sockets require macOS or Linux. Use an HTTP(S) gateway or a TCP SCGI endpoint on Windows."))
            }
        }
    }
    async fn read_downloads(&self, category_only: bool) -> Result<Vec<Download>> {
        let params: Vec<Value> = ["", "main"]
            .into_iter()
            .chain(FIELDS)
            .map(Value::from)
            .collect();
        let result = self.rpc("d.multicall2", &params, true).await?;
        let mut hashes = HashSet::new();
        let mut downloads = Vec::new();
        for row in result.array().ok_or_else(response_error)? {
            let download = parse_download(row)?;
            if !hashes.insert(download.hash.clone()) {
                return Err(response_error());
            }
            if !category_only || download.category == "moviepilot" {
                downloads.push(download);
            }
        }
        Ok(downloads)
    }
    fn directory_command(&self, directory: Option<&str>) -> Result<Option<Value>> {
        crate::downloads::directory::validate(directory)?;
        directory.map(|path| {
            if !self.directory_supported {
                return Err(AppError::new("downloader_directory", "The rTorrent gateway must expose d.directory.set to select a download directory."));
            }
            let quoted = path.replace('\\', "\\\\").replace('"', "\\\"");
            Ok(Value::String(format!("d.directory.set=\"{quoted}\"")))
        }).transpose()
    }
    async fn add(
        &self,
        release: &Release,
        options: Option<TorrentAdd<'_>>,
        paused: bool,
    ) -> Result<()> {
        let directory_command =
            self.directory_command(options.and_then(|options| options.directory))?;
        let url = url::Url::parse(&release.download_url)
            .map_err(|_| AppError::new("validation", "Invalid torrent URL."))?;
        if !["magnet", "http", "https"].contains(&url.scheme())
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(AppError::new(
                "validation",
                "The release must use an HTTP(S) or magnet URL.",
            ));
        }
        if options.is_some_and(|options| {
            let r = options.reference;
            r.is_empty()
                || r.len() > 128
                || !r.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        }) {
            return Err(AppError::new("validation", "Invalid submission reference."));
        }
        if let Some(hash) = &release.info_hash {
            if self
                .snapshot()
                .await?
                .iter()
                .any(|d| d.hash.eq_ignore_ascii_case(hash))
            {
                return Err(AppError::new("download_present","This torrent is already in rTorrent. Inspect and explicitly match it before retrying."));
            }
        }
        let tags = if let Some(options) = options {
            options.validate_labels()?;
            format!("moviepilot,{}", options.tags())
        } else {
            "moviepilot".into()
        };
        let mut params = vec![
            Value::from(""),
            Value::from(release.download_url.as_str()),
            Value::String(format!("d.custom1.set=\"{tags}\"")),
        ];
        if let Some(command) = directory_command {
            params.push(command);
        }
        let method = if paused { "load.normal" } else { "load.start" };
        let result = self.rpc(method, &params, false).await?;
        accepted(result)
    }
}
fn accepted(result: Value) -> Result<()> {
    if result.integer() == Some(0) || result.text() == Some("") || matches!(result, Value::Nil) {
        Ok(())
    } else {
        Err(response_error())
    }
}
fn valid_hash(hash: &str) -> bool {
    [40, 64].contains(&hash.len()) && hash.bytes().all(|c| c.is_ascii_hexdigit())
}
fn parse_download(value: &Value) -> Result<Download> {
    let row = value
        .array()
        .filter(|r| r.len() == FIELDS.len())
        .ok_or_else(response_error)?;
    let text = |i: usize| row[i].text().ok_or_else(response_error);
    let number = |i: usize| {
        row[i]
            .integer()
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(response_error)
    };
    let flag = |i: usize| {
        let value = number(i)?;
        if value > 1 {
            Err(response_error())
        } else {
            Ok(value == 1)
        }
    };
    let hash = text(0)?;
    let name = text(1)?;
    let size = number(2)?;
    let done = number(3)?;
    let speed = number(4)?;
    let started = flag(5)?;
    let complete = flag(6)?;
    let path = text(7)?;
    let tags: Vec<String> = text(8)?
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect();
    let active = flag(9)?;
    let open = flag(10)?;
    let checking = number(11)? != 0;
    let failed = flag(12)?;
    if !valid_hash(hash)
        || name.is_empty()
        || name.len() > 4096
        || name.chars().any(char::is_control)
        || path.len() > 8192
        || path.chars().any(char::is_control)
        || tags.len() > 1000
        || tags
            .iter()
            .any(|t| t.len() > 1024 || t.chars().any(char::is_control))
    {
        return Err(response_error());
    }
    let finished = complete && size > 0 && done >= size;
    let state = if failed {
        "error"
    } else if checking {
        "checkingDL"
    } else if !started {
        if finished {
            "pausedUP"
        } else {
            "pausedDL"
        }
    } else if !open || complete && !finished {
        "unknown"
    } else if finished {
        if active {
            "uploading"
        } else {
            "stalledUP"
        }
    } else if active {
        "downloading"
    } else {
        "stalledDL"
    };
    Ok(Download {
        hash: hash.to_ascii_lowercase(),
        name: name.into(),
        progress: if size > 0 {
            (done as f64 / size as f64).min(1.0)
        } else {
            0.0
        },
        state: state.into(),
        size: size as f64,
        speed: speed as f64,
        content_path: path.into(),
        category: if tags.iter().any(|t| t == "moviepilot") {
            "moviepilot"
        } else {
            ""
        }
        .into(),
        tags,
    })
}

async fn exchange_socket<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut S,
    frame: &[u8],
) -> Result<Vec<u8>> {
    socket.write_all(frame).await.map_err(socket_error)?;
    socket.flush().await.map_err(socket_error)?;
    let mut data = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let count = socket.read(&mut chunk).await.map_err(socket_error)?;
        if data.len() + count > MAX_BYTES + HEADER_LIMIT {
            return Err(response_error());
        }
        data.extend_from_slice(&chunk[..count]);
        if let Some(body) = scgi_body(&data, count == 0)? {
            return Ok(body);
        }
        if count == 0 {
            return Err(response_error());
        }
    }
}
fn scgi_body(data: &[u8], eof: bool) -> Result<Option<Vec<u8>>> {
    let raw = data
        .iter()
        .position(|c| !c.is_ascii_whitespace())
        .is_some_and(|i| data[i] == b'<');
    if raw {
        if data.len() > MAX_BYTES {
            return Err(response_error());
        }
        return Ok(eof.then(|| data.to_vec()));
    }
    let separator = data
        .windows(4)
        .position(|s| s == b"\r\n\r\n")
        .map(|i| (i, 4))
        .or_else(|| data.windows(2).position(|s| s == b"\n\n").map(|i| (i, 2)));
    let Some((end, seplen)) = separator else {
        if data.len() > HEADER_LIMIT {
            return Err(response_error());
        }
        return Ok(None);
    };
    if end > HEADER_LIMIT {
        return Err(response_error());
    }
    let headers = std::str::from_utf8(&data[..end]).map_err(|_| response_error())?;
    let mut length = None;
    let mut status = None;
    for (i, line) in headers.lines().enumerate() {
        if i == 0 && line.starts_with("HTTP/") {
            status = Some(line.split_whitespace().nth(1).ok_or_else(response_error)?);
            continue;
        }
        let (key, value) = line.split_once(':').ok_or_else(response_error)?;
        let value = value.trim();
        if key.eq_ignore_ascii_case("Content-Length") {
            let parsed = value.parse::<usize>().map_err(|_| response_error())?;
            if length.replace(parsed).is_some() || parsed > MAX_BYTES {
                return Err(response_error());
            }
        } else if key.eq_ignore_ascii_case("Status") {
            if status
                .replace(value.split_whitespace().next().ok_or_else(response_error)?)
                .is_some()
            {
                return Err(response_error());
            }
        } else if key.eq_ignore_ascii_case("Transfer-Encoding") {
            return Err(response_error());
        }
    }
    let status = status
        .unwrap_or("200")
        .parse::<u16>()
        .map_err(|_| response_error())?;
    if status == 401 || status == 403 {
        return Err(AppError::new(
            "authentication",
            "The rTorrent SCGI gateway rejected the request.",
        ));
    }
    if status == 429 || status >= 500 {
        return Err(AppError::retryable(
            "service_unavailable",
            "The rTorrent SCGI gateway is unavailable.",
        ));
    }
    if !(200..300).contains(&status) {
        return Err(AppError::new(
            "rtorrent_gateway",
            "The rTorrent SCGI gateway rejected the request. Check its endpoint.",
        ));
    }
    let body = &data[end + seplen..];
    if body.len() > MAX_BYTES || length.is_some_and(|len| body.len() > len) {
        return Err(response_error());
    }
    if length == Some(body.len()) || eof && length.is_none() {
        return Ok(Some(body.to_vec()));
    }
    Ok(None)
}

impl Rtorrent {
    async fn load_metainfo(
        &self,
        method: &str,
        release: &Release,
        metainfo: &[u8],
        options: TorrentAdd<'_>,
    ) -> Result<String> {
        options.validate_labels()?;
        let directory_command = self.directory_command(options.directory)?;
        let reference = options.reference;
        let hash = crate::torrent::verify(release, metainfo)?;
        let methods = self.rpc("system.listMethods", &[], true).await?;
        if !methods.array().is_some_and(|methods| {
            methods
                .iter()
                .any(|candidate| candidate.text() == Some(method))
        }) {
            return Err(AppError::new(
                "downloader_payload",
                if method == "load.raw_start" {
                    "The rTorrent gateway must expose load.raw_start to receive torrent files."
                } else {
                    "The rTorrent gateway must expose load.raw to add a paused torrent before selecting episode files."
                },
            ));
        }
        if reference.is_empty()
            || reference.len() > 128
            || !reference
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return Err(AppError::new("validation", "Invalid submission reference."));
        }
        if self
            .snapshot()
            .await?
            .iter()
            .any(|download| download.hash == hash)
        {
            return Err(AppError::new(
                "download_present",
                "This torrent is already in rTorrent. Inspect it before matching or retrying.",
            ));
        }
        let mut params = vec![
            Value::from(""),
            Value::Binary(metainfo.into()),
            Value::String(format!("d.custom1.set=\"moviepilot,{}\"", options.tags())),
        ];
        if let Some(command) = directory_command {
            params.push(command);
        }
        accepted(self.rpc(method, &params, false).await?)?;
        Ok(hash)
    }

    async fn listed_files(
        &self,
        hash: &str,
        attempts: u32,
        delay_ms: u64,
    ) -> Result<Vec<(u32, String)>> {
        let attempts = attempts.max(1);
        for attempt in 0..attempts {
            let value = self
                .rpc(
                    "f.multicall",
                    &[
                        Value::String(hash.to_ascii_uppercase()),
                        Value::String(String::new()),
                        Value::String("f.path=".into()),
                    ],
                    true,
                )
                .await
                .map_err(|_| crate::downloads::selection::selection_failed())?;
            let Some(rows) = value.array() else {
                return Err(crate::downloads::selection::selection_failed());
            };
            if !rows.is_empty() {
                let mut files = Vec::new();
                for (index, row) in rows.iter().enumerate() {
                    let path = row
                        .array()
                        .and_then(|columns| columns.first())
                        .and_then(Value::text)
                        .ok_or_else(crate::downloads::selection::selection_failed)?;
                    if path.is_empty()
                        || path.len() > 8192
                        || path.chars().any(char::is_control)
                        || index > u32::MAX as usize
                    {
                        return Err(crate::downloads::selection::selection_failed());
                    }
                    files.push((index as u32, path.to_string()));
                }
                return Ok(files);
            }
            if attempt + 1 < attempts {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
        }
        Err(crate::downloads::selection::selection_failed())
    }

    async fn set_priority(&self, hash: &str, ids: &[u32], priority: i64) -> Result<()> {
        for id in ids {
            accepted(
                self.rpc(
                    "f.priority.set",
                    &[
                        Value::String(format!("{}:f{id}", hash.to_ascii_uppercase())),
                        Value::Integer(priority),
                    ],
                    false,
                )
                .await
                .map_err(|_| crate::downloads::selection::selection_failed())?,
            )
            .map_err(|_| crate::downloads::selection::selection_failed())?;
        }
        Ok(())
    }
}

#[async_trait]
impl DownloadProvider for Rtorrent {
    async fn transfer_statistics(&self) -> Result<DownloaderStatistics> {
        let (download_speed, upload_speed, downloaded, uploaded) = tokio::try_join!(
            self.rpc("throttle.global_down.rate", &[], true),
            self.rpc("throttle.global_up.rate", &[], true),
            self.rpc("throttle.global_down.total", &[], true),
            self.rpc("throttle.global_up.total", &[], true),
        )?;
        let count = |value: Value| {
            value
                .integer()
                .filter(|value| *value >= 0)
                .map(|value| value as f64)
                .ok_or_else(response_error)
        };
        Ok(DownloaderStatistics {
            download_speed: count(download_speed)?,
            upload_speed: count(upload_speed)?,
            downloaded: count(downloaded)?,
            uploaded: count(uploaded)?,
            free_space: None,
        })
    }

    fn torrent_operations(
        &self,
        current: &crate::downloads::settings::TorrentSettings,
        patch: &crate::downloads::settings::TorrentSettingsPatch,
    ) -> Result<Vec<crate::downloads::settings::TorrentOperation>> {
        self.settings_operations(current, patch)
    }
    async fn torrent_settings(
        &self,
        hash: &str,
    ) -> Result<crate::downloads::settings::TorrentSettings> {
        self.read_settings(hash).await
    }
    async fn update_torrent(
        &self,
        current: &crate::downloads::settings::TorrentSettings,
        patch: &crate::downloads::settings::TorrentSettingsPatch,
        op: crate::downloads::settings::TorrentOperation,
    ) -> Result<()> {
        self.write_settings(current, patch, op).await
    }
    async fn remove(&self, hash: &str, delete_files: bool) -> Result<()> {
        if !valid_hash(hash) {
            return Err(AppError::new("validation", "Invalid torrent hash."));
        }
        if delete_files {
            return Err(AppError::new(
                "download_removal_unsupported",
                "rTorrent removal preserves downloaded files.",
            ));
        }
        accepted(
            self.rpc(
                "d.erase",
                &[Value::String(hash.to_ascii_uppercase())],
                false,
            )
            .await?,
        )
    }
    async fn downloads(&self) -> Result<Vec<Download>> {
        self.read_downloads(true).await
    }
    async fn snapshot(&self) -> Result<Vec<Download>> {
        self.read_downloads(false).await
    }
    async fn submit(&self, release: &Release) -> Result<()> {
        self.add(release, None, false).await
    }
    async fn submit_link_with(&self, release: &Release, options: TorrentAdd<'_>) -> Result<()> {
        self.add(release, Some(options), false).await
    }
    async fn add_paused_link_with(
        &self,
        release: &Release,
        options: TorrentAdd<'_>,
    ) -> Result<String> {
        let hash = crate::recognize::info_hash(release)
            .ok_or_else(crate::subscriptions::packs::unverified)?;
        let methods = self.rpc("system.listMethods", &[], true).await?;
        let available = methods.array().ok_or_else(response_error)?;
        if !available
            .iter()
            .any(|method| method.text() == Some("load.normal"))
        {
            return Err(AppError::new(
                "downloader_payload",
                "The rTorrent gateway must expose load.normal to add a paused magnet before selecting episode files.",
            ));
        }
        self.add(release, Some(options), true).await?;
        Ok(hash)
    }
    async fn link_files(&self, hash: &str) -> Result<Vec<(u32, String)>> {
        self.listed_files(hash, 8, 400).await
    }
    async fn content_files(
        &self,
        hash: &str,
    ) -> Result<Vec<crate::downloads::files::TorrentContentFile>> {
        use crate::downloads::files::{progress_percent, unavailable, TorrentContentFile};
        let fields = [
            Value::String(hash.to_ascii_uppercase()),
            Value::String(String::new()),
            Value::String("f.path=".into()),
            Value::String("f.size_bytes=".into()),
            Value::String("f.priority=".into()),
            Value::String("f.completed_chunks=".into()),
            Value::String("f.size_chunks=".into()),
        ];
        let value = match self.rpc("f.multicall", &fields, true).await {
            Err(error) if error.code == "download_rpc_fault" => {
                self.rpc("f.multicall", &fields[..5], true).await
            }
            result => result,
        }
        .map_err(|_| unavailable())?;
        let rows = value.array().ok_or_else(unavailable)?;
        let mut files = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let Some([path, size, priority, chunks @ ..]) = row.array() else {
                return Err(unavailable());
            };
            let path = path.text().ok_or_else(unavailable)?;
            if path.is_empty() || path.len() > 8192 || path.chars().any(char::is_control) {
                return Err(unavailable());
            }
            let size = size
                .integer()
                .and_then(|size| u64::try_from(size).ok())
                .ok_or_else(unavailable)?;
            let priority = priority
                .integer()
                .and_then(|priority| u32::try_from(priority).ok())
                .ok_or_else(unavailable)?;
            files.push(TorrentContentFile {
                index: u32::try_from(index).map_err(|_| unavailable())?,
                name: path.to_string(),
                size,
                priority,
                progress_percent: match chunks {
                    [] => None,
                    [completed, total] => completed
                        .integer()
                        .and_then(|value| u64::try_from(value).ok())
                        .zip(total.integer().and_then(|value| u64::try_from(value).ok()))
                        .and_then(|(completed, total)| progress_percent(completed, total)),
                    _ => return Err(unavailable()),
                },
            });
        }
        Ok(files)
    }
    async fn assign_link_files(&self, hash: &str, wanted: &[u32], unwanted: &[u32]) -> Result<()> {
        self.set_priority(hash, unwanted, 0).await?;
        self.set_priority(hash, wanted, 1).await?;
        accepted(
            self.rpc(
                "d.update_priorities",
                &[Value::String(hash.to_ascii_uppercase())],
                false,
            )
            .await
            .map_err(|_| crate::downloads::selection::selection_failed())?,
        )
        .map_err(|_| crate::downloads::selection::selection_failed())
    }
    async fn submit_torrent_with(
        &self,
        release: &Release,
        metainfo: &[u8],
        options: TorrentAdd<'_>,
    ) -> Result<()> {
        self.load_metainfo("load.raw_start", release, metainfo, options)
            .await?;
        Ok(())
    }
    async fn submit_episode_files_with(
        &self,
        release: &Release,
        metainfo: &[u8],
        options: TorrentAdd<'_>,
        plan: &crate::downloads::selection::EpisodeFilePlan,
    ) -> Result<()> {
        let methods = self.rpc("system.listMethods", &[], true).await?;
        let available = methods.array().ok_or_else(response_error)?;
        for name in [
            "load.raw",
            "f.multicall",
            "f.priority.set",
            "d.update_priorities",
            "d.start",
        ] {
            if !available.iter().any(|method| method.text() == Some(name)) {
                return Err(AppError::new(
                    "downloader_payload",
                    "The rTorrent gateway must expose load.raw, file priorities and priority updates to select episode files.",
                ));
            }
        }
        let hash = self
            .load_metainfo("load.raw", release, metainfo, options)
            .await?;
        let listed = self.listed_files(&hash, 5, 50).await?;
        let listed = listed
            .iter()
            .map(|(id, name)| (*id, name.as_str()))
            .collect::<Vec<_>>();
        let (wanted, unwanted) = crate::downloads::selection::assign_file_ids(&listed, plan)?;
        self.assign_link_files(&hash, &wanted, &unwanted).await?;
        crate::downloads::selection::confirm_and_resume(self, &hash, &listed, &wanted).await
    }
    async fn control(&self, hash: &str, action: &str) -> Result<()> {
        if !valid_hash(hash) {
            return Err(AppError::new("validation", "Invalid torrent hash."));
        }
        let method = match action {
            "pause" => "d.stop",
            "resume" => "d.start",
            "recheck" if self.recheck_supported => "d.check_hash",
            "recheck" => {
                return Err(AppError::new(
                    "download_recheck_unsupported",
                    "This rTorrent connection does not expose hash checking.",
                ));
            }
            _ => return Err(AppError::new("validation", "Unsupported download action.")),
        };
        accepted(
            self.rpc(method, &[Value::String(hash.to_ascii_uppercase())], false)
                .await?,
        )
    }
}
