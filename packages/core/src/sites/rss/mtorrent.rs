//! M-Team / mTorrent private RSS link generation via authenticated `api/rss/genlink`.
use super::failure;
use crate::{models::SiteConfig, Result};
use serde_json::{json, Value};

/// Default generator body: all categories, title field, fifty rows (NexusPHP `showrows` parity).
pub(in crate::sites) fn payload() -> Value {
    json!({
        "categories": [],
        "labels": 0,
        "onlyFav": 0,
        "tkeys": ["ttitle"],
        "pageSize": 50
    })
}

pub(in crate::sites) fn extract(value: &Value, config: &SiteConfig) -> Result<String> {
    let href = value["data"]["dlUrl"]
        .as_str()
        .or_else(|| value["data"]["dl_url"].as_str())
        .or_else(|| value["data"]["url"].as_str())
        .filter(|value| {
            !value.trim().is_empty() && value.len() <= 16384 && !value.chars().any(char::is_control)
        })
        .ok_or_else(|| failure("site_rss_response"))?;
    validate(href, config)
}

fn validate(href: &str, config: &SiteConfig) -> Result<String> {
    let feed = url::Url::parse(href).map_err(|_| failure("site_rss_response"))?;
    let site = url::Url::parse(&config.url).map_err(|_| failure("site_rss_response"))?;
    if !["http", "https"].contains(&feed.scheme())
        || feed.host_str().is_none()
        || !feed.username().is_empty()
        || feed.password().is_some()
        || feed.fragment().is_some()
    {
        return Err(failure("site_rss_origin"));
    }
    let path = feed.path().trim_end_matches('/');
    if path != "/api/rss/fetch" && !path.ends_with("/api/rss/fetch") {
        return Err(failure("site_rss_response"));
    }
    let site_host = site.host_str().unwrap_or_default().to_ascii_lowercase();
    let feed_host = feed.host_str().unwrap_or_default().to_ascii_lowercase();
    let site_root = site_host.strip_prefix("api.").unwrap_or(site_host.as_str());
    let feed_root = feed_host.strip_prefix("rss.").unwrap_or(feed_host.as_str());
    if site_root != feed_root && site_host != feed_host {
        return Err(failure("site_rss_origin"));
    }
    let private = feed.query_pairs().any(|(key, value)| {
        matches!(key.as_ref(), "sign" | "uid" | "passkey" | "t") && !value.is_empty()
    });
    if !private {
        return Err(failure("site_rss_response"));
    }
    Ok(feed.to_string())
}

#[cfg(test)]
#[path = "../../../tests/unit/sites/rss/mtorrent.rs"]
mod tests;
