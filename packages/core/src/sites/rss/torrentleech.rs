//! TorrentLeech private RSS discovery from an enabled profile edit page.
use super::failure;
use crate::{models::SiteConfig, Result};
use regex::Regex;
use std::sync::OnceLock;

fn feed_pattern() -> Option<&'static Regex> {
    static PATTERN: OnceLock<Option<Regex>> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(
            r#"(?i)https?://(?:rss\.)?[A-Za-z0-9.-]+(?::\d+)?/([0-9a-fA-F]{20,64})(?:/[A-Za-z0-9._~!$&'()*+,;=:@%/-]*)?"#,
        )
        .ok()
    })
    .as_ref()
}

pub(in crate::sites) fn extract(html: &str, config: &SiteConfig) -> Result<String> {
    let site = url::Url::parse(&config.url).map_err(|_| failure("site_rss_response"))?;
    let mut candidates = Vec::new();
    let mut saw_foreign = false;
    let Some(pattern) = feed_pattern() else {
        return Err(failure("site_rss_response"));
    };
    for capture in pattern.captures_iter(html) {
        let Some(href) = capture.get(0).map(|value| value.as_str()).filter(|value| {
            value.len() <= 16384
                && !value
                    .chars()
                    .any(|c| c.is_control() || c == '<' || c == '>')
        }) else {
            continue;
        };
        let Ok(feed) = url::Url::parse(href) else {
            continue;
        };
        match validate_family(&site, &feed) {
            Ok(()) => candidates.push(feed),
            Err(error) if error.code == "site_rss_origin" => saw_foreign = true,
            Err(error) => return Err(error),
        }
    }
    candidates.sort_by_key(|feed| {
        (
            feed.path().trim_end_matches('/').matches('/').count(),
            feed.as_str().len(),
        )
    });
    if let Some(feed) = candidates.into_iter().next() {
        return Ok(feed.to_string());
    }
    Err(failure(if saw_foreign {
        "site_rss_origin"
    } else {
        "site_rss_response"
    }))
}

fn validate_family(site: &url::Url, feed: &url::Url) -> Result<()> {
    if !["http", "https"].contains(&feed.scheme())
        || feed.host_str().is_none()
        || !feed.username().is_empty()
        || feed.password().is_some()
        || feed.fragment().is_some()
    {
        return Err(failure("site_rss_origin"));
    }
    let site_host = site.host_str().unwrap_or_default().to_ascii_lowercase();
    let feed_host = feed.host_str().unwrap_or_default().to_ascii_lowercase();
    let site_root = site_host.strip_prefix("www.").unwrap_or(site_host.as_str());
    let feed_root = feed_host.strip_prefix("rss.").unwrap_or(feed_host.as_str());
    if site_root != feed_root && feed_host != site_host {
        return Err(failure("site_rss_origin"));
    }
    if feed_host != site_host && !feed_host.starts_with("rss.") {
        return Err(failure("site_rss_origin"));
    }
    let key = feed
        .path_segments()
        .and_then(|mut segments| segments.next())
        .filter(|segment| {
            (20..=64).contains(&segment.len()) && segment.bytes().all(|b| b.is_ascii_hexdigit())
        });
    if key.is_none() {
        return Err(failure("site_rss_response"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/unit/sites/rss/torrentleech.rs"]
mod tests;
