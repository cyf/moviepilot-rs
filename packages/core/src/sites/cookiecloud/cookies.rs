//! Browser cookie scope checks. Unrelated browser domains never cross the UI boundary.
use super::failure;
use crate::{models::Site, Result};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
struct Cookie {
    domain: String,
    name: String,
    value: String,
    #[serde(default = "root_path")]
    path: String,
    #[serde(default, rename = "hostOnly")]
    host_only: Option<bool>,
    #[serde(default)]
    secure: bool,
    #[serde(default)]
    session: bool,
    #[serde(default, rename = "expirationDate")]
    expires: Option<f64>,
    #[serde(default, rename = "partitionKey")]
    partition: Value,
}
fn root_path() -> String {
    "/".into()
}
pub(super) fn host(value: &str) -> Result<String> {
    // A cookie domain is a host, never a URL or authority. URL parsing would
    // silently discard default ports, trailing slashes and some control bytes.
    let value = value.strip_prefix('.').unwrap_or(value);
    if value.is_empty()
        || value.starts_with('.')
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
        || value.contains(['/', '\\', '%', '?', '#', '@'])
    {
        return Err(failure("cookiecloud_response"));
    }
    url::Host::parse(value)
        .map(|host| host.to_string())
        .map_err(|_| failure("cookiecloud_response"))
}
pub(super) fn domain_matches(target: &str, domain: &str) -> bool {
    target == domain
        || target
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}
pub(super) struct Cookies(Vec<Cookie>);
pub(super) enum Selection {
    Empty,
    Ambiguous,
    Header(String, u32),
}
impl Cookies {
    pub(super) fn parse(value: Value) -> Result<Self> {
        let contents = value
            .get("cookie_data")
            .unwrap_or(&value)
            .as_object()
            .ok_or_else(|| failure("cookiecloud_response"))?;
        if contents.len() > 2000 {
            return Err(failure("cookiecloud_limit"));
        }
        let mut cookies = Vec::new();
        for values in contents.values() {
            let values = values
                .as_array()
                .ok_or_else(|| failure("cookiecloud_response"))?;
            if cookies.len() + values.len() > 10000 {
                return Err(failure("cookiecloud_limit"));
            }
            for value in values {
                let cookie: Cookie = serde_json::from_value(value.clone())
                    .map_err(|_| failure("cookiecloud_response"))?;
                cookies.push(cookie);
            }
        }
        Ok(Self(cookies))
    }
    pub(super) fn for_site(&self, site: &Site, at: f64) -> Result<Selection> {
        let url = url::Url::parse(&site.config.url).map_err(|_| failure("site_configuration"))?;
        let target = url
            .host_str()
            .ok_or_else(|| failure("site_configuration"))?;
        let request_path = format!("{}/", url.path().trim_end_matches('/'));
        let mut candidates = Vec::new();
        for cookie in &self.0 {
            let Ok(domain) = host(&cookie.domain) else {
                continue;
            };
            let host_only = cookie.host_only.unwrap_or(!cookie.domain.starts_with('.'));
            if (host_only && domain != target)
                || (!host_only
                    && (!domain_matches(target, &domain) || psl::domain_str(&domain).is_none()))
                || (cookie.secure && url.scheme() != "https")
                || !cookie.partition.is_null()
                || (!cookie.session
                    && cookie
                        .expires
                        .is_some_and(|time| !time.is_finite() || time <= at))
                || !cookie.path.starts_with('/')
                || cookie.path.chars().any(char::is_control)
                || !(request_path == cookie.path
                    || request_path
                        .strip_prefix(&cookie.path)
                        .is_some_and(|rest| cookie.path.ends_with('/') || rest.starts_with('/')))
                || [
                    "CookieAutoDeleteBrowsingDataCleanup",
                    "CookieAutoDeleteCleaningDiscarded",
                ]
                .contains(&cookie.name.as_str())
                || cookie.name.is_empty()
                || cookie.name.len() > 256
                || cookie.value.len() > 16384
                || !cookie
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
                || !cookie.value.bytes().all(|b| {
                    b == 0x21
                        || (0x23..=0x2b).contains(&b)
                        || (0x2d..=0x3a).contains(&b)
                        || (0x3c..=0x5b).contains(&b)
                        || (0x5d..=0x7e).contains(&b)
                })
            {
                continue;
            }
            candidates.push((cookie, domain.len()));
        }
        candidates.sort_by(|(a, ad), (b, bd)| {
            (b.path.len(), bd)
                .cmp(&(a.path.len(), ad))
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut selected: HashMap<&str, (&str, usize, usize)> = HashMap::new();
        let mut parts = Vec::new();
        let mut names = HashSet::new();
        for (cookie, specificity) in candidates {
            if let Some((value, path_len, domain_len)) = selected.get(cookie.name.as_str()) {
                if *path_len == cookie.path.len()
                    && *domain_len == specificity
                    && *value != cookie.value
                {
                    return Ok(Selection::Ambiguous);
                }
                continue;
            }
            selected.insert(
                &cookie.name,
                (&cookie.value, cookie.path.len(), specificity),
            );
            names.insert(cookie.name.as_str());
            parts.push(format!("{}={}", cookie.name, cookie.value));
        }
        if names.is_empty()
            || names
                .iter()
                .all(|name| ["cf_clearance", "__cf_bm", "_cfuvid"].contains(name))
        {
            return Ok(Selection::Empty);
        }
        let header = parts.join("; ");
        if header.len() > 16384 {
            return Err(failure("cookiecloud_limit"));
        }
        Ok(Selection::Header(header, parts.len() as u32))
    }
}
