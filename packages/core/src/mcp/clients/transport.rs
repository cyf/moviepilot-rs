use super::{events::Events, failure, McpClientConfig, McpClientCredentials, McpClientTransport};
use crate::{metadata::bounded_bytes, providers::checked, service::id, Result};
use reqwest::{
    header::{HeaderMap, HeaderName, HeaderValue},
    Client, Response,
};
use serde_json::{json, Value};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
};

const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const LIMIT: usize = 1024 * 1024;

struct Process {
    _child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    bytes: usize,
}
struct Http {
    client: Client,
    original: String,
    endpoint: String,
    headers: HeaderMap,
    legacy: bool,
    incoming: Option<Events>,
    session: Option<String>,
    protocol: Option<String>,
    pending: Option<String>,
}
impl Drop for Http {
    fn drop(&mut self) {
        // HTTP disconnection alone does not cancel an MCP request. Notify first, then
        // release a Streamable HTTP session. Neither cleanup operation replays tools.
        if self.pending.is_none() && (self.legacy || self.session.is_none()) {
            return;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let client = self.client.clone();
            let endpoint = self.endpoint.clone();
            let original = self.original.clone();
            let pending = self.pending.clone();
            let terminate = !self.legacy && self.session.is_some();
            let mut headers = self.headers.clone();
            if let Some(session) = &self.session {
                if let Ok(value) = HeaderValue::from_str(session) {
                    headers.insert("mcp-session-id", value);
                }
            }
            if let Some(protocol) = &self.protocol {
                if let Ok(value) = HeaderValue::from_str(protocol) {
                    headers.insert("mcp-protocol-version", value);
                }
            }
            runtime.spawn(async move {
                    if let Some(request_id) = pending {
                        let notification = json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":request_id,"reason":"Client operation ended"}});
                        let _ = tokio::time::timeout(Duration::from_secs(1),client.post(endpoint).headers(headers.clone()).json(&notification).send()).await;
                    }
                    if terminate {
                        let _ = tokio::time::timeout(Duration::from_secs(1),client.delete(original).headers(headers).send()).await;
                    }
                });
        }
    }
}
enum Backend {
    Process(Box<Process>),
    Http(Box<Http>),
}
pub(super) struct Session {
    backend: Backend,
}
impl Session {
    pub async fn open(
        config: &McpClientConfig,
        credentials: &McpClientCredentials,
    ) -> Result<Self> {
        if config.transport == McpClientTransport::Stdio {
            let mut command = Command::new(&config.command);
            command
                .args(&config.arguments)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .env_clear();
            // Give runtimes the platform essentials without inheriting unrelated host API keys.
            for key in [
                "PATH",
                "SystemRoot",
                "WINDIR",
                "COMSPEC",
                "PATHEXT",
                "TEMP",
                "TMP",
                "HOME",
                "USERPROFILE",
                "APPDATA",
                "LOCALAPPDATA",
                "LANG",
                "LC_ALL",
            ] {
                if let Some(value) = std::env::var_os(key) {
                    command.env(key, value);
                }
            }
            command.envs(&credentials.environment);
            if !config.working_directory.is_empty() {
                command.current_dir(&config.working_directory);
            }
            #[cfg(windows)]
            command.creation_flags(0x08000000);
            let mut child = command.spawn().map_err(|_| failure("mcp_client_process"))?;
            let input = child
                .stdin
                .take()
                .ok_or_else(|| failure("mcp_client_process"))?;
            let output = child
                .stdout
                .take()
                .ok_or_else(|| failure("mcp_client_process"))?;
            return Ok(Self {
                backend: Backend::Process(Box::new(Process {
                    _child: child,
                    input,
                    output: BufReader::new(output),
                    bytes: 0,
                })),
            });
        }
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("MoviePilot-Desktop/0.1")
            .build()?;
        let mut headers = HeaderMap::new();
        for (key, value) in &credentials.headers {
            headers.insert(
                HeaderName::from_bytes(key.as_bytes())
                    .map_err(|_| failure("mcp_client_configuration"))?,
                HeaderValue::from_str(value).map_err(|_| failure("mcp_client_configuration"))?,
            );
        }
        headers.insert(
            "accept",
            HeaderValue::from_static("application/json, text/event-stream"),
        );
        let mut http = Http {
            client,
            original: config.url.clone(),
            endpoint: config.url.clone(),
            headers,
            legacy: config.transport == McpClientTransport::Sse,
            incoming: None,
            session: None,
            protocol: None,
            pending: None,
        };
        if http.legacy {
            let response = checked(
                http.client
                    .get(&http.original)
                    .headers(http.headers.clone())
                    .send()
                    .await?,
            )
            .await?;
            if !is_sse(&response) {
                return Err(failure("mcp_client_response"));
            }
            let mut events = Events::new(response);
            let mut found = false;
            for _ in 0..128 {
                let (name, data) = events.next().await?;
                if name == "endpoint" {
                    let original = url::Url::parse(&http.original)
                        .map_err(|_| failure("mcp_client_configuration"))?;
                    let endpoint = original
                        .join(&data)
                        .map_err(|_| failure("mcp_client_response"))?;
                    if data.len() > 2048
                        || endpoint.origin() != original.origin()
                        || !endpoint.username().is_empty()
                        || endpoint.password().is_some()
                        || endpoint.fragment().is_some()
                    {
                        return Err(failure("mcp_client_response"));
                    }
                    http.endpoint = endpoint.into();
                    found = true;
                    break;
                }
            }
            if !found {
                return Err(failure("mcp_client_response"));
            }
            http.incoming = Some(events);
        }
        Ok(Self {
            backend: Backend::Http(Box::new(http)),
        })
    }
    pub async fn initialize(&mut self) -> Result<()> {
        let result=self.request("initialize",json!({"protocolVersion":VERSIONS[0],"capabilities":{},"clientInfo":{"name":"MoviePilot Desktop","version":env!("CARGO_PKG_VERSION")}})).await?;
        let version = result["protocolVersion"]
            .as_str()
            .filter(|version| VERSIONS.contains(version))
            .ok_or_else(|| failure("mcp_client_protocol"))?;
        if !result["capabilities"]["tools"].is_object() || !result["serverInfo"]["name"].is_string()
        {
            return Err(failure("mcp_client_protocol"));
        }
        if let Backend::Http(http) = &mut self.backend {
            http.protocol = Some(version.into());
        }
        self.write(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await
    }
    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let request_id = id();
        if let Backend::Http(http) = &mut self.backend {
            http.pending = (method != "initialize").then(|| request_id.clone());
        }
        let payload = json!({"jsonrpc":"2.0","id":request_id,"method":method,"params":params});
        let mut immediate = self.send(&payload).await?;
        for _ in 0..128 {
            let message = match immediate.take() {
                Some(value) => value,
                None => self.receive().await?,
            };
            if message["jsonrpc"] != "2.0" || !message.is_object() {
                return Err(failure("mcp_client_response"));
            }
            if let Some(method) = message["method"].as_str() {
                if !message["id"].is_null() {
                    let response = if method == "ping" {
                        json!({"jsonrpc":"2.0","id":message["id"],"result":{}})
                    } else {
                        json!({"jsonrpc":"2.0","id":message["id"],"error":{"code":-32601,"message":"Client capability unavailable"}})
                    };
                    self.write(&response).await?;
                }
                continue;
            }
            if message["id"] != request_id {
                return Err(failure("mcp_client_response"));
            }
            if let Backend::Http(http) = &mut self.backend {
                http.pending = None;
                if !http.legacy {
                    http.incoming = None;
                }
            }
            if message.get("error").is_some() {
                return Err(failure("mcp_client_rpc"));
            }
            return message
                .get("result")
                .cloned()
                .ok_or_else(|| failure("mcp_client_response"));
        }
        Err(failure("mcp_client_response"))
    }
    async fn send(&mut self, payload: &Value) -> Result<Option<Value>> {
        if let Backend::Http(http) = &mut self.backend {
            if !http.legacy {
                let response = http.post(payload).await?;
                if let Some(value) = response.headers().get("mcp-session-id") {
                    let value = value.to_str().map_err(|_| failure("mcp_client_response"))?;
                    if value.is_empty()
                        || value.len() > 1024
                        || !value.bytes().all(|b| b.is_ascii_graphic())
                        || http.session.as_ref().is_some_and(|saved| saved != value)
                    {
                        return Err(failure("mcp_client_response"));
                    }
                    http.session = Some(value.into());
                }
                if is_sse(&response) {
                    http.incoming = Some(Events::new(response));
                    return Ok(None);
                }
                let value = serde_json::from_slice(&bounded_bytes(response, LIMIT).await?)
                    .map_err(|_| failure("mcp_client_response"))?;
                return Ok(Some(value));
            }
        }
        self.write(payload).await?;
        Ok(None)
    }
    async fn write(&mut self, payload: &Value) -> Result<()> {
        match &mut self.backend {
            Backend::Process(process) => {
                let mut bytes = serde_json::to_vec(payload)?;
                if bytes.len() > 65536 {
                    return Err(failure("mcp_client_response"));
                }
                bytes.push(b'\n');
                process
                    .input
                    .write_all(&bytes)
                    .await
                    .map_err(|_| failure("mcp_client_process"))?;
                process
                    .input
                    .flush()
                    .await
                    .map_err(|_| failure("mcp_client_process"))?;
            }
            Backend::Http(http) => {
                let response = http.post(payload).await?;
                if !matches!(response.status().as_u16(), 202 | 204) {
                    return Err(failure("mcp_client_response"));
                }
            }
        }
        Ok(())
    }
    async fn receive(&mut self) -> Result<Value> {
        match &mut self.backend {
            Backend::Process(process) => {
                let mut line = Vec::new();
                let len = (&mut process.output)
                    .take((LIMIT + 1) as u64)
                    .read_until(b'\n', &mut line)
                    .await
                    .map_err(|_| failure("mcp_client_process"))?;
                process.bytes += len;
                if len == 0
                    || len > LIMIT
                    || process.bytes > 8 * LIMIT
                    || line.last() != Some(&b'\n')
                {
                    return Err(failure("mcp_client_response"));
                }
                serde_json::from_slice(&line).map_err(|_| failure("mcp_client_response"))
            }
            Backend::Http(http) => {
                for _ in 0..128 {
                    let (event, data) = http
                        .incoming
                        .as_mut()
                        .ok_or_else(|| failure("mcp_client_response"))?
                        .next()
                        .await?;
                    if event == "message" || event == "messages" {
                        return serde_json::from_str(&data)
                            .map_err(|_| failure("mcp_client_response"));
                    }
                }
                Err(failure("mcp_client_response"))
            }
        }
    }
}
impl Http {
    async fn post(&self, payload: &Value) -> Result<Response> {
        let mut request = self
            .client
            .post(&self.endpoint)
            .headers(self.headers.clone())
            .json(payload);
        if let Some(session) = &self.session {
            request = request.header("mcp-session-id", session);
        }
        if let Some(protocol) = &self.protocol {
            request = request.header("mcp-protocol-version", protocol);
        }
        checked(request.send().await?).await
    }
}
fn is_sse(response: &Response) -> bool {
    response
        .headers()
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|value| {
            value
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .eq_ignore_ascii_case("text/event-stream")
        })
}
