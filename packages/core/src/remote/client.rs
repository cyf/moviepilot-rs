//! Authenticated HTTP client for a MoviePilot Desktop daemon in server mode.
use crate::{
    accounts::{Account, AccountRequest},
    control::{DesktopNotification, EventPage, MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES},
    operations::Operation,
    AppError, Result,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct RemoteStatus {
    pub state: String,
    pub version: String,
    pub instance: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteOperationCatalog {
    pub total: usize,
    pub operations: Vec<Operation>,
}

#[derive(Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct Envelope<T> {
    ok: bool,
    #[serde(default, deserialize_with = "present_data")]
    data: Option<T>,
    error: Option<AppError>,
}

// Missing data is malformed on success, but an explicit JSON null is a valid command result.
fn present_data<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Clone)]
pub struct RemoteClient {
    http: reqwest::Client,
    endpoint: String,
    token: zeroize::Zeroizing<String>,
}

fn unavailable() -> AppError {
    AppError::new(
        "remote_unavailable",
        "The remote MoviePilot server could not be reached. Check its address, network access and server mode.",
    )
}

fn interrupted() -> AppError {
    AppError::retryable(
        "remote_interrupted",
        "The remote connection ended without a confirmed result. Check jobs and history before repeating an action.",
    )
}

pub fn normalize_endpoint(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 2048 {
        return Err(AppError::new(
            "remote_endpoint",
            "Enter the remote server URL, for example http://192.0.2.10:3032.",
        ));
    }
    let mut url = url::Url::parse(value).map_err(|_| {
        AppError::new(
            "remote_endpoint",
            "The remote server URL is invalid. Use an http:// or https:// address.",
        )
    })?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::new(
            "remote_endpoint",
            "Remote server URLs require http or https, a host, no embedded credentials, and no query or fragment.",
        ));
    }
    let path = url.path().trim_end_matches('/');
    if !matches!(path, "" | "/api" | "/api/v1" | "/mcp") {
        return Err(AppError::new(
            "remote_endpoint",
            "Enter the server base URL or its /api path. The desktop adds /api and /mcp automatically.",
        ));
    }
    url.set_path("");
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn valid_token(value: &str) -> bool {
    value.strip_prefix("mp_").is_some_and(|token| {
        token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn connection_error(error: reqwest::Error) -> AppError {
    if error.is_timeout() {
        AppError::retryable(
            "remote_timeout",
            "The remote MoviePilot server did not respond in time. Check the connection before retrying.",
        )
    } else {
        unavailable()
    }
}

async fn bounded_json<T: DeserializeOwned>(mut response: reqwest::Response) -> Result<T> {
    let too_large = || {
        AppError::new(
            "remote_output_limit",
            "The remote response exceeds the 16 MiB limit.",
        )
    };
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err(too_large());
    }
    let status = response.status();
    let invalid = || {
        AppError::new(
            "remote_response",
            format!("The remote server returned HTTP {status} without a valid response."),
        )
    };
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        if error.is_timeout() {
            connection_error(error)
        } else {
            interrupted()
        }
    })? {
        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(too_large());
        }
        bytes.extend_from_slice(&chunk);
    }
    let envelope: Envelope<T> = serde_json::from_slice(&bytes).map_err(|error| {
        tracing::warn!(%status, bytes = bytes.len(), reason = ?error.classify(), "Invalid MoviePilot response");
        if status.is_success() && error.is_eof() { interrupted() } else { invalid() }
    })?;
    match (envelope.ok, envelope.data, envelope.error) {
        (true, Some(data), None) if status.is_success() => Ok(data),
        (false, None, Some(error)) => Err(error),
        _ => Err(invalid()),
    }
}

impl RemoteClient {
    pub async fn login(endpoint: &str, username: &str, password: &str) -> Result<Self> {
        let endpoint = normalize_endpoint(endpoint)?;
        let url = url::Url::parse(&endpoint)
            .map_err(|_| AppError::new("remote_endpoint", "Enter a valid server URL."))?;
        let loopback = match url.host() {
            Some(url::Host::Domain(host)) => host == "localhost",
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        };
        if url.scheme() != "https" && !loopback {
            return Err(AppError::new(
                "remote_https_required",
                "Use HTTPS to sign in to a remote server.",
            ));
        }
        #[derive(Serialize)]
        struct Credentials<'a> {
            username: &'a str,
            password: &'a str,
        }
        #[derive(Deserialize)]
        struct Session {
            token: String,
        }
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .build()?;
        let response = http
            .post(format!("{endpoint}/api/v1/auth/login"))
            .json(&Credentials { username, password })
            .send()
            .await
            .map_err(connection_error)?;
        let session: Session = bounded_json(response).await?;
        let token = zeroize::Zeroizing::new(session.token);
        Self::connect(&endpoint, &token).await
    }

    pub fn session_token(&self) -> &str {
        &self.token
    }

    pub async fn account(&self) -> Result<Account> {
        self.account_request(reqwest::Method::GET, "/api/v1/auth/session", None)
            .await
    }

    pub async fn manage_accounts(&self, request: &AccountRequest) -> Result<Value> {
        use reqwest::Method;
        let account = self.account().await?;
        let (method, path, body) = match request {
            AccountRequest::List => (Method::GET, "/api/v1/accounts".to_owned(), None),
            AccountRequest::Create {
                username,
                password,
                role,
            } => (
                Method::POST,
                "/api/v1/accounts".to_owned(),
                Some(
                    serde_json::json!({ "username": username, "password": password, "role": role }),
                ),
            ),
            AccountRequest::SetAccess { id, role, enabled } => (
                Method::PATCH,
                format!("/api/v1/accounts/{id}"),
                Some(serde_json::json!({ "role": role, "enabled": enabled })),
            ),
            AccountRequest::Tokens { account_id } if *account_id == account.id => {
                (Method::GET, "/api/v1/auth/tokens".to_owned(), None)
            }
            AccountRequest::IssueToken {
                account_id,
                access,
                days,
            } if *account_id == account.id => (
                Method::POST,
                "/api/v1/auth/tokens".to_owned(),
                Some(serde_json::json!({ "access": access, "days": days })),
            ),
            AccountRequest::RevokeToken {
                account_id,
                token_id,
            } if *account_id == account.id => (
                Method::DELETE,
                format!("/api/v1/auth/tokens/{token_id}"),
                None,
            ),
            _ => {
                return Err(AppError::new(
                    "forbidden",
                    "Manage tokens for the signed-in account.",
                ))
            }
        };
        self.account_request(method, &path, body.as_ref()).await
    }

    async fn account_request<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<T> {
        let request = self
            .http
            .request(method, format!("{}{path}", self.endpoint))
            .bearer_auth(self.token.as_str());
        let request = if let Some(body) = body {
            request.json(body)
        } else {
            request
        };
        let response = request.send().await.map_err(connection_error)?;
        bounded_json(response).await
    }

    pub async fn connect(endpoint: &str, token: &str) -> Result<Self> {
        let endpoint = normalize_endpoint(endpoint)?;
        if !valid_token(token) {
            return Err(AppError::new(
                "remote_credentials",
                "Sign in with a MoviePilot account.",
            ));
        }
        let build_http = |cleartext_http2| {
            let builder = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(20));
            if cleartext_http2 {
                builder.http2_prior_knowledge().build()
            } else {
                builder.build()
            }
        };
        let cleartext = endpoint.starts_with("http://");
        let mut client = Self {
            http: build_http(cleartext)?,
            endpoint,
            token: zeroize::Zeroizing::new(token.to_owned()),
        };
        let status: RemoteStatus = if cleartext {
            // Probe using the read-only status route before any application commands.
            let probe = client
                .status_request()
                .timeout(Duration::from_secs(3))
                .send()
                .await;
            match probe {
                Ok(response) => bounded_json(response).await?,
                Err(_) => {
                    client.http = build_http(false)?;
                    client.status().await?
                }
            }
        } else {
            client.status().await?
        };
        if status.version != env!("CARGO_PKG_VERSION") {
            return Err(AppError::new(
                "remote_version",
                "The remote MoviePilot server version does not match this client. Update both applications before connecting.",
            ));
        }
        Ok(client)
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    fn status_request(&self) -> reqwest::RequestBuilder {
        self.http
            .get(format!("{}/api/v1/status", self.endpoint))
            .bearer_auth(self.token.as_str())
    }

    pub async fn status(&self) -> Result<RemoteStatus> {
        let response = self
            .status_request()
            .send()
            .await
            .map_err(connection_error)?;
        bounded_json(response).await
    }

    pub async fn operations(&self) -> Result<RemoteOperationCatalog> {
        let response = self
            .http
            .get(format!("{}/api/v1/operations", self.endpoint))
            .bearer_auth(self.token.as_str())
            .send()
            .await
            .map_err(connection_error)?;
        let catalog: RemoteOperationCatalog = bounded_json(response).await?;
        if catalog.total != catalog.operations.len() {
            return Err(AppError::new(
                "remote_response",
                "The remote server returned an inconsistent operation catalog.",
            ));
        }
        Ok(catalog)
    }

    pub async fn execute(&self, command: &Value) -> Result<Value> {
        let bytes = serde_json::to_vec(command)?;
        if bytes.len() > MAX_REQUEST_BYTES {
            return Err(AppError::new(
                "remote_input_limit",
                "The command exceeds the 16 MiB remote input limit.",
            ));
        }
        let response = self
            .http
            .post(format!("{}/api/v1", self.endpoint))
            .bearer_auth(self.token.as_str())
            .header("Content-Type", "application/json")
            .body(bytes)
            .send()
            .await
            .map_err(connection_error)?;
        bounded_json(response).await
    }

    pub async fn next_desktop_notification(&self) -> Result<Option<DesktopNotification>> {
        #[derive(Deserialize)]
        struct Poll {
            notification: Option<DesktopNotification>,
        }
        let response = self
            .http
            .post(format!("{}/api/v1/desktop/notifications", self.endpoint))
            .bearer_auth(self.token.as_str())
            .timeout(Duration::from_secs(
                u64::from(crate::notifications::desktop::POLL_SECONDS) + 5,
            ))
            .json(&serde_json::json!({"action":"poll"}))
            .send()
            .await
            .map_err(connection_error)?;
        Ok(bounded_json::<Poll>(response).await?.notification)
    }

    pub async fn confirm_desktop_notification(&self, id: String, shown: bool) -> Result<()> {
        let body = serde_json::json!({"action":"confirm","id":id,"shown":shown});
        self.account_request::<Value>(
            reqwest::Method::POST,
            "/api/v1/desktop/notifications",
            Some(&body),
        )
        .await?;
        Ok(())
    }

    pub async fn events(&self, cursor: Option<&str>, wait_seconds: u32) -> Result<EventPage> {
        let response = self
            .http
            .post(format!("{}/api/v1/events", self.endpoint))
            .bearer_auth(self.token.as_str())
            .timeout(Duration::from_secs(u64::from(wait_seconds.min(25)) + 5))
            .json(&serde_json::json!({
                "cursor": cursor,
                "wait_seconds": wait_seconds.min(25),
            }))
            .send()
            .await
            .map_err(connection_error)?;
        bounded_json(response).await
    }
}

#[cfg(test)]
#[path = "../../tests/unit/remote.rs"]
mod tests;
