//! Shared HTTP configuration, endpoint validation and read retry policy.
use crate::{AppError, Result};
use reqwest::{Client, Response};
use std::time::Duration;

#[cfg(test)]
#[path = "../../tests/unit/providers/http.rs"]
mod tests;

pub fn client() -> Result<Client> {
    client_builder().build().map_err(Into::into)
}
pub(crate) fn parse_rss_proxy(value: &str) -> Result<reqwest::Proxy> {
    let invalid = || {
        AppError::new(
            "configuration",
            "Enter an HTTP(S) or SOCKS5 proxy URL with a host and optional port.",
        )
    };
    let url = url::Url::parse(value).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    reqwest::Proxy::all(url).map_err(|_| invalid())
}

pub(crate) fn rss_client(
    direct: bool,
    timeout: Option<Duration>,
    proxy: Option<reqwest::Proxy>,
) -> Result<Client> {
    let mut builder = client_builder();
    if direct {
        builder = builder.no_proxy();
    } else if let Some(proxy) = proxy {
        builder = builder.proxy(proxy);
    }
    if let Some(timeout) = timeout {
        builder = builder.timeout(timeout);
    }
    builder.build().map_err(Into::into)
}
fn client_builder() -> reqwest::ClientBuilder {
    Client::builder()
        .timeout(Duration::from_secs(25))
        .connect_timeout(Duration::from_secs(8))
        .cookie_store(true)
        .user_agent("MoviePilot-Desktop/0.1")
        .redirect(reqwest::redirect::Policy::none())
}
pub fn endpoint(base: &str, path: &str) -> Result<String> {
    let url = url::Url::parse(base)
        .map_err(|_| AppError::new("configuration", "Enter a valid service URL."))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::new(
            "configuration",
            "Service URLs must use HTTP(S), without credentials, query strings, or fragments.",
        ));
    }
    Ok(format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    ))
}
pub async fn checked(response: Response) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        Ok(response)
    } else if status.as_u16() == 401 || status.as_u16() == 403 {
        Err(AppError::new(
            "authentication",
            "Service rejected the credentials. Check Settings.",
        ))
    } else if status.as_u16() == 429 || status.is_server_error() {
        Err(AppError::retryable(
            "service_unavailable",
            format!(
                "Service returned HTTP {}. Try again later.",
                status.as_u16()
            ),
        ))
    } else {
        Err(AppError::new(
            "service_response",
            format!("Service returned HTTP {}.", status.as_u16()),
        ))
    }
}
// Only reads are retried. Writes may have succeeded even when the response was lost.
pub(crate) async fn get(
    client: &Client,
    url: &str,
    headers: &[(&str, &str)],
    query: &[(&str, &str)],
) -> Result<Response> {
    for attempt in 0..3 {
        let mut request = client.get(url).query(query);
        for (key, value) in headers {
            request = request.header(*key, *value);
        }
        let result = match request.send().await {
            Ok(r) => checked(r).await,
            Err(e) => Err(e.into()),
        };
        match result {
            Err(e) if e.retryable && attempt < 2 => {
                tokio::time::sleep(Duration::from_millis(300 * (1 << attempt))).await
            }
            result => return result,
        }
    }
    unreachable!()
}
