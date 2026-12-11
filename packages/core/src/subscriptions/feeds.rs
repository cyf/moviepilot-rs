//! RSS configuration and versioned private URLs, shared by manual and site feeds.
use crate::{
    db::write_document,
    models::{RssFeed, RssFeedAuth},
    service::{id, lock},
    sites::rss::{SiteRssBinding, SiteRssResult},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

const MAX_COOKIE: usize = 16 * 1024;
const MAX_AUTHORIZATION: usize = 8 * 1024;

pub(crate) fn failure(code: &str) -> AppError {
    AppError::new(code, "Reload the feed and site settings before retrying. Private feed addresses remain in the OS credential store.")
}
fn key(feed_id: &str, revision: Option<&str>) -> String {
    revision.map_or_else(
        || format!("rss_url:{feed_id}"),
        |revision| format!("rss_credential:{feed_id}:{revision}"),
    )
}
fn valid_key(value: &str) -> bool {
    value
        .strip_prefix("rss_url:")
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
        || value.strip_prefix("rss_credential:").is_some_and(|parts| {
            parts.split_once(':').is_some_and(|(id, revision)| {
                uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
}
#[derive(Serialize, Deserialize)]
struct RssCredentialDocument {
    url: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
}
fn header_limit(name: &str) -> usize {
    match name {
        "Cookie" => MAX_COOKIE,
        _ => MAX_AUTHORIZATION,
    }
}
fn canonical_header(name: &str) -> Result<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "cookie" => Ok("Cookie"),
        "authorization" => Ok("Authorization"),
        _ => Err(failure("rss_headers")),
    }
}
fn set_header(headers: &mut BTreeMap<String, String>, name: &str, value: &str) -> Result<()> {
    let name = canonical_header(name)?;
    if value.is_empty() {
        headers.remove(name);
        return Ok(());
    }
    if value.len() > header_limit(name) || value.chars().any(char::is_control) {
        return Err(failure("rss_headers"));
    }
    headers.insert(name.into(), value.into());
    Ok(())
}
fn normalize_headers(raw: BTreeMap<String, String>) -> Result<BTreeMap<String, String>> {
    let mut headers = BTreeMap::new();
    for (name, value) in raw {
        let canonical = canonical_header(&name)?;
        if headers.contains_key(canonical) {
            return Err(failure("rss_headers"));
        }
        set_header(&mut headers, canonical, &value)?;
    }
    Ok(headers)
}
pub(crate) fn decode_credential(raw: &str) -> Result<(String, BTreeMap<String, String>)> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        let document: RssCredentialDocument =
            serde_json::from_str(trimmed).map_err(|_| failure("rss_url"))?;
        if document.url.len() > 16384 || document.url.chars().any(char::is_control) {
            return Err(failure("rss_url"));
        }
        crate::rss::validate_url(&document.url)?;
        Ok((document.url, normalize_headers(document.headers)?))
    } else {
        Ok((raw.to_string(), BTreeMap::new()))
    }
}
fn encode_credential(url: &str, headers: &BTreeMap<String, String>) -> Result<String> {
    if headers.is_empty() {
        return Ok(url.into());
    }
    serde_json::to_string(&RssCredentialDocument {
        url: url.into(),
        headers: headers.clone(),
    })
    .map_err(|_| failure("rss_headers"))
}
fn apply_auth(headers: &mut BTreeMap<String, String>, auth: &RssFeedAuth) -> Result<()> {
    if let Some(cookie) = &auth.cookie {
        set_header(headers, "Cookie", cookie)?;
    }
    if let Some(authorization) = &auth.authorization {
        set_header(headers, "Authorization", authorization)?;
    }
    Ok(())
}
impl Engine {
    pub fn rss_feeds(&self) -> Result<Vec<RssFeed>> {
        let mut feeds = self.db.list::<RssFeed>("rss_feeds")?;
        for feed in &mut feeds {
            feed.auth_saved = self
                .rss_credential(&feed.id)
                .map(|(_, headers)| !headers.is_empty())
                .unwrap_or(false);
        }
        Ok(feeds)
    }
    fn rss_url_key(&self, feed_id: &str) -> Result<String> {
        Ok(key(
            feed_id,
            self.db
                .get::<String>("rss_credentials", feed_id)?
                .as_deref(),
        ))
    }
    pub(crate) fn rss_credential(
        &self,
        feed_id: &str,
    ) -> Result<(String, BTreeMap<String, String>)> {
        decode_credential(&self.vault.get(&self.rss_url_key(feed_id)?)?)
    }
    pub(crate) fn rss_url(&self, feed_id: &str) -> Result<String> {
        Ok(self.rss_credential(feed_id)?.0)
    }
    pub(crate) fn cleanup_rss_credentials(&self, operation: &str) -> Result<()> {
        let Some(keys) = self.db.get::<Vec<String>>("rss_cleanup", operation)? else {
            return Ok(());
        };
        if keys.len() > 128 {
            return Err(failure("rss_limit"));
        }
        let active = self
            .db
            .list::<RssFeed>("rss_feeds")?
            .iter()
            .map(|feed| self.rss_url_key(&feed.id))
            .collect::<Result<HashSet<_>>>()?;
        let mut remaining = vec![];
        for key in keys {
            if valid_key(&key) && !active.contains(&key) && self.vault.set(&key, "").is_err() {
                remaining.push(key);
            }
        }
        if remaining.is_empty() {
            self.db.delete("rss_cleanup", operation)?;
        } else {
            self.db.put("rss_cleanup", operation, &remaining)?;
            tracing::warn!("Unused RSS credentials await vault cleanup");
        }
        Ok(())
    }
    pub(crate) fn recover_rss_credentials(&self) -> Result<()> {
        let operations = self.db.write_once(|tx| {
            let mut ids = tx.list_ids("rss_cleanup")?;
            ids.truncate(129);
            Ok(ids)
        })?;
        if operations.len() > 128 {
            return Err(failure("rss_limit"));
        }
        for operation in operations {
            self.cleanup_rss_credentials(&operation)?;
        }
        Ok(())
    }
    pub fn save_rss_feed(&self, feed: RssFeed, url: Option<&str>) -> Result<()> {
        self.save_rss_feed_with_auth(feed, url, None)
    }
    pub fn save_rss_feed_with_auth(
        &self,
        feed: RssFeed,
        url: Option<&str>,
        auth: Option<&RssFeedAuth>,
    ) -> Result<()> {
        let _gate = lock(&self.rss_config_gate)?;
        self.persist_rss_feed(feed, url, auth, None, None)
            .map(|_| ())
    }
    // Caller holds rss_config_gate. Site import additionally holds site_config_gate.
    pub(crate) fn persist_rss_feed(
        &self,
        mut feed: RssFeed,
        url: Option<&str>,
        auth: Option<&RssFeedAuth>,
        source: Option<&crate::sites::rss::SiteRssBinding>,
        result: Option<&crate::sites::rss::SiteRssResult>,
    ) -> Result<RssFeed> {
        if feed.name.trim().is_empty()
            || feed.name.len() > 160
            || feed.name.chars().any(char::is_control)
            || !(5..=10080).contains(&feed.interval_minutes)
        {
            return Err(failure("rss_configuration"));
        }
        feed.name = feed.name.trim().into();
        feed.auth_saved = false;
        let old = if feed.id.is_empty() {
            None
        } else {
            if uuid::Uuid::parse_str(&feed.id).is_err() {
                return Err(failure("validation"));
            }
            match self.db.get::<RssFeed>("rss_feeds", &feed.id)? {
                Some(old) => Some(old),
                None if source.is_some() && result.is_some() && feed.revision.is_empty() => None,
                None => return Err(failure("rss_changed")),
            }
        };
        if old
            .as_ref()
            .is_some_and(|old| old.revision != feed.revision)
        {
            return Err(failure("rss_changed"));
        }
        let url = url.filter(|url| !url.is_empty());
        if let Some(url) = url {
            if url.len() > 16384 || url.chars().any(char::is_control) {
                return Err(failure("rss_url"));
            }
            crate::rss::validate_url(url)?;
        } else if old.is_none() {
            return Err(failure("credentials"));
        }
        let auth = auth.filter(|auth| auth.cookie.is_some() || auth.authorization.is_some());
        let credential_changed = url.is_some() || auth.is_some();
        let old_key = if let Some(old) = &old {
            Some(self.rss_url_key(&old.id)?)
        } else {
            None
        };
        let (existing_url, mut headers) = if let Some(old) = &old {
            self.rss_credential(&old.id)?
        } else {
            (String::new(), BTreeMap::new())
        };
        if !credential_changed {
            self.rss_url(&feed.id)?;
        }
        let next_url = url.unwrap_or(existing_url.as_str());
        if let Some(auth) = auth {
            apply_auth(&mut headers, auth)?;
        }
        let payload = if credential_changed {
            Some(encode_credential(next_url, &headers)?)
        } else {
            None
        };
        if feed.id.is_empty() {
            feed.id = id();
        }
        // A site confirmation preassigns its revision so the result and feed agree.
        feed.revision = result.map_or_else(id, |result| result.feed.revision.clone());
        feed.last_run = old.as_ref().and_then(|old| old.last_run.clone());
        feed.last_error = if credential_changed {
            None
        } else {
            old.as_ref().and_then(|old| old.last_error.clone())
        };
        let new_revision = payload.as_ref().map(|_| id());
        let operation = id();
        if let (Some(revision), Some(payload)) = (&new_revision, &payload) {
            let key = key(&feed.id, Some(revision));
            self.db.put("rss_cleanup", &operation, &vec![key.clone()])?;
            if let Err(error) = self.vault.set(&key, payload) {
                self.cleanup_rss_credentials(&operation)?;
                return Err(error);
            }
        }
        let cleanup = id();
        let commit = self.db.write_once(|tx| {
            write_document(tx, "rss_feeds", &feed.id, &feed)?;
            if let Some(revision) = &new_revision {
                write_document(tx, "rss_credentials", &feed.id, revision)?;
            }
            tx.delete("rss_cleanup", &operation)?;
            if credential_changed {
                if let Some(key) = &old_key {
                    write_document(tx, "rss_cleanup", &cleanup, &vec![key.clone()])?;
                }
                // A manual address replacement detaches a generated feed from its site.
                // Auth-only updates keep the site association; URL replacement clears it.
                if url.is_some() {
                    for binding in tx.list::<SiteRssBinding>("site_rss")? {
                        if binding.feed_id == feed.id {
                            tx.delete("site_rss", &binding.site_id)?;
                        }
                    }
                }
            }
            if let Some(source) = source {
                write_document(tx, "site_rss", &source.site_id, source)?;
            }
            if let Some(result) = result {
                let mut result = result.clone();
                result.feed = feed.clone();
                write_document(tx, "site_rss_results", &result.preview_id, &result)?;
                let mut results = tx.list::<SiteRssResult>("site_rss_results")?;
                results.sort_by(|left, right| {
                    right
                        .completed_at
                        .cmp(&left.completed_at)
                        .then(right.preview_id.cmp(&left.preview_id))
                });
                for excess in results.into_iter().skip(50) {
                    tx.delete("site_rss_results", &excess.preview_id)?;
                }
            }
            Ok(())
        });
        if let Err(error) = commit {
            self.cleanup_rss_credentials(&operation)?;
            return Err(error);
        }
        self.cleanup_rss_credentials(&cleanup)?;
        feed.auth_saved = !headers.is_empty();
        self.emit("subscriptions", "RSS feed saved");
        Ok(feed)
    }
    pub fn delete_rss_feed(&self, feed_id: &str) -> Result<()> {
        let _gate = lock(&self.rss_config_gate)?;
        if uuid::Uuid::parse_str(feed_id).is_err() {
            return Err(failure("validation"));
        }
        let Some(_) = self.db.get::<RssFeed>("rss_feeds", feed_id)? else {
            return Ok(());
        };
        let key = self.rss_url_key(feed_id)?;
        let cleanup = id();
        self.db.write_once(|tx| {
            tx.delete("rss_feeds", feed_id)?;
            tx.delete("rss_credentials", feed_id)?;
            for binding in tx.list::<SiteRssBinding>("site_rss")? {
                if binding.feed_id == feed_id {
                    tx.delete("site_rss", &binding.site_id)?;
                }
            }
            write_document(tx, "rss_cleanup", &cleanup, &vec![key.clone()])?;
            Ok(())
        })?;
        self.cleanup_rss_credentials(&cleanup)?;
        self.emit("subscriptions", "RSS feed removed");
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/subscriptions/feeds.rs"]
mod tests;
