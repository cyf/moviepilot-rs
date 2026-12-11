//! Native CookieCloud synchronization. Plaintext cookie reviews live only in memory.
mod cookies;
mod crypto;
mod types;
pub use types::*;
pub(crate) const LOCAL_UPLOAD_LIMIT: usize = 2 * 1024 * 1024;

use crate::{
    models::*,
    service::{id, lock, now},
    AppError, Engine, Result,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved {
    config: CookieCloudConfig,
    credential_revision: Option<String>,
    last_attempt_at: Option<String>,
    last_success_at: Option<String>,
    last_error: Option<String>,
    last_result: Option<CookieCloudResult>,
}

#[derive(Deserialize, Serialize)]
struct LocalUpload {
    credential_revision: String,
    encrypted: String,
}

fn local_url(value: &str) -> Option<url::Url> {
    let url = url::Url::parse(value).ok()?;
    let loopback = match url.host()? {
        url::Host::Domain(host) => host == "localhost",
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
    };
    (loopback && url.path() == "/cookiecloud" && url.query().is_none()).then_some(url)
}
impl Saved {
    fn public(self) -> CookieCloudState {
        CookieCloudState {
            config: self.config,
            credentials_saved: self.credential_revision.is_some(),
            last_attempt_at: self.last_attempt_at,
            last_success_at: self.last_success_at,
            last_error: self.last_error,
            last_result: self.last_result,
        }
    }
}
struct Target {
    site: Site,
    cookie: String,
    new_site: bool,
}
struct Review {
    preview: CookieCloudPreview,
    targets: Vec<Target>,
}
#[derive(Default)]
pub(crate) struct Reviews {
    pending: HashMap<String, Review>,
}
pub(super) fn failure(code: &str) -> AppError {
    AppError::new(
        code,
        "Check CookieCloud settings, the selected sites and synchronization history.",
    )
}
fn secret_key(revision: &str) -> String {
    format!("cookiecloud_credential:{revision}")
}
fn check_cancel(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(failure("cancelled"))
    } else {
        Ok(())
    }
}
async fn cancellable<T>(flag: &AtomicBool, future: impl Future<Output = Result<T>>) -> Result<T> {
    check_cancel(flag)?;
    tokio::select! {
        result=future=>result,
        _=async { while !flag.load(Ordering::Relaxed) { tokio::time::sleep(Duration::from_millis(25)).await; } }=>Err(failure("cancelled")),
    }
}

impl Engine {
    fn saved_cookiecloud(&self) -> Result<Saved> {
        Ok(self.db.get("cookiecloud", "main")?.unwrap_or_default())
    }
    pub fn cookiecloud(&self) -> Result<CookieCloudState> {
        Ok(self.saved_cookiecloud()?.public())
    }

    pub(crate) fn local_cookiecloud_enabled(&self, port: u16) -> Result<bool> {
        let saved = self.saved_cookiecloud()?;
        Ok(saved.config.enabled
            && saved.credential_revision.is_some()
            && local_url(&saved.config.url)
                .is_some_and(|url| url.port_or_known_default() == Some(port)))
    }

    fn local_cookiecloud_credentials(
        &self,
        port: u16,
        key: &str,
    ) -> Result<(String, CookieCloudCredentials)> {
        let saved = self.saved_cookiecloud()?;
        if !saved.config.enabled
            || local_url(&saved.config.url)
                .is_none_or(|url| url.port_or_known_default() != Some(port))
        {
            return Err(AppError::new(
                "not_found",
                "Local CookieCloud is unavailable.",
            ));
        }
        let revision = saved
            .credential_revision
            .ok_or_else(|| failure("cookiecloud_credentials"))?;
        let credential: CookieCloudCredentials =
            serde_json::from_str(&self.vault.get(&secret_key(&revision))?)
                .map_err(|_| failure("cookiecloud_credentials"))?;
        if key != credential.key {
            return Err(AppError::new(
                "not_found",
                "The CookieCloud profile was not found.",
            ));
        }
        Ok((revision, credential))
    }

    pub(crate) fn store_local_cookiecloud(
        &self,
        port: u16,
        key: &str,
        encrypted: String,
    ) -> Result<()> {
        if encrypted.is_empty() || encrypted.len() > LOCAL_UPLOAD_LIMIT {
            return Err(failure("cookiecloud_limit"));
        }
        let _gate = lock(&self.cookiecloud_config_gate)?;
        let (credential_revision, credential) = self.local_cookiecloud_credentials(port, key)?;
        let envelope = json!({"encrypted": encrypted});
        cookies::Cookies::parse(crypto::decrypt(
            &serde_json::to_vec(&envelope)?,
            &credential,
        )?)?;
        self.db.put(
            "cookiecloud",
            "local_upload",
            &LocalUpload {
                credential_revision,
                encrypted,
            },
        )
    }

    pub(crate) fn read_local_cookiecloud(
        &self,
        port: u16,
        key: &str,
        password: Option<&str>,
    ) -> Result<Value> {
        let _gate = lock(&self.cookiecloud_config_gate)?;
        let (revision, credentials) = self.local_cookiecloud_credentials(port, key)?;
        let envelope = self.local_cookiecloud_envelope(&revision)?;
        match password {
            None => Ok(envelope),
            Some(password) => {
                let request = CookieCloudCredentials {
                    key: credentials.key,
                    password: password.to_owned(),
                };
                Ok(crypto::decrypt(&serde_json::to_vec(&envelope)?, &request)
                    .unwrap_or(Value::Null))
            }
        }
    }

    fn local_cookiecloud_envelope(&self, revision: &str) -> Result<Value> {
        let saved = self
            .db
            .get::<LocalUpload>("cookiecloud", "local_upload")?
            .filter(|saved| saved.credential_revision == revision)
            .ok_or_else(|| {
                AppError::new(
                    "not_found",
                    "Upload an encrypted CookieCloud snapshot first.",
                )
            })?;
        Ok(json!({"encrypted": saved.encrypted}))
    }
    pub(in crate::sites) fn check_cookiecloud_revision(&self, revision: &str) -> Result<()> {
        if self.saved_cookiecloud()?.config.revision != revision {
            return Err(failure("cookiecloud_changed"));
        }
        Ok(())
    }
    pub fn save_cookiecloud(
        &self,
        mut config: CookieCloudConfig,
        credentials: Option<CookieCloudCredentials>,
    ) -> Result<CookieCloudState> {
        let _gate = lock(&self.cookiecloud_config_gate)?;
        let old = self.saved_cookiecloud()?;
        if old.config.revision != config.revision {
            return Err(failure("cookiecloud_changed"));
        }
        config.url = config.url.trim().trim_end_matches('/').into();
        if config.url.len() > 2048
            || !(5..=10080).contains(&config.interval_minutes)
            || !(3..=60).contains(&config.timeout_seconds)
            || config.site_ids.len() > 64
            || config.excluded_domains.len() > 64
        {
            return Err(failure("cookiecloud_configuration"));
        }
        if !config.url.is_empty() {
            crate::providers::endpoint(&config.url, "")
                .map_err(|_| failure("cookiecloud_configuration"))?;
        }
        let mut selected = HashSet::new();
        for site in &config.site_ids {
            if !selected.insert(site) || self.db.get::<Site>("sites", site)?.is_none() {
                return Err(failure("cookiecloud_configuration"));
            }
        }
        for domain in &mut config.excluded_domains {
            if domain.len() > 253 {
                return Err(failure("cookiecloud_configuration"));
            }
            *domain =
                cookies::host(domain.trim()).map_err(|_| failure("cookiecloud_configuration"))?;
        }
        config.excluded_domains.sort();
        config.excluded_domains.dedup();
        if old.config.url != config.url
            && old.credential_revision.is_some()
            && credentials.is_none()
        {
            return Err(failure("cookiecloud_credential_target"));
        }
        if let Some(value) = &credentials {
            if !(value.key.is_empty() && value.password.is_empty())
                && (value.key.is_empty()
                    || value.password.is_empty()
                    || value.key.len() > 128
                    || !value
                        .key
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                    || value.password.len() > 1024
                    || value.password.chars().any(char::is_control))
            {
                return Err(failure("cookiecloud_credentials"));
            }
        }
        let has_credentials = credentials
            .as_ref()
            .map(|v| !v.key.is_empty())
            .unwrap_or(old.credential_revision.is_some());
        if config.enabled && (config.url.is_empty() || !has_credentials) {
            return Err(failure("cookiecloud_configuration"));
        }
        config.revision = id();
        let mut saved = Saved {
            config,
            credential_revision: old.credential_revision.clone(),
            last_attempt_at: None,
            last_success_at: old.last_success_at,
            last_error: None,
            last_result: old.last_result,
        };
        let mut new_keys = vec![];
        let operation = id();
        if let Some(credentials) = credentials {
            if credentials.key.is_empty() {
                saved.credential_revision = None;
            } else {
                let revision = id();
                let key = secret_key(&revision);
                new_keys.push(key.clone());
                self.db.put("cookiecloud_cleanup", &operation, &new_keys)?;
                if let Err(error) = self.vault.set(&key, &serde_json::to_string(&credentials)?) {
                    self.cleanup_cookiecloud_keys(&operation)?;
                    return Err(error);
                }
                saved.credential_revision = Some(revision);
            }
        }
        let old_keys = old
            .credential_revision
            .filter(|v| Some(v) != saved.credential_revision.as_ref())
            .map(|v| secret_key(&v))
            .into_iter()
            .collect::<Vec<_>>();
        let cleanup = id();
        let result = self.db.write_once(|tx| {
            tx.put("cookiecloud", "main", &saved)?;
            tx.delete("cookiecloud_cleanup", &operation)?;
            if !old_keys.is_empty() {
                tx.put("cookiecloud_cleanup", &cleanup, &old_keys)?;
                tx.delete("cookiecloud", "local_upload")?;
            }
            Ok(())
        });
        if let Err(error) = result {
            self.cleanup_cookiecloud_keys(&operation)?;
            return Err(error);
        }
        self.cleanup_cookiecloud_keys(&cleanup)?;
        lock(&self.cookiecloud_reviews)?.pending.clear();
        self.emit("sites", "CookieCloud configuration saved");
        Ok(saved.public())
    }
    fn cleanup_cookiecloud_keys(&self, operation: &str) -> Result<()> {
        let Some(keys) = self
            .db
            .get::<Vec<String>>("cookiecloud_cleanup", operation)?
        else {
            return Ok(());
        };
        if keys.len() > 128 {
            return Err(failure("cookiecloud_limit"));
        }
        let mut active = self
            .db
            .list::<Site>("sites")?
            .iter()
            .map(super::key)
            .collect::<HashSet<_>>();
        if let Some(revision) = self.saved_cookiecloud()?.credential_revision {
            active.insert(secret_key(&revision));
        }
        let mut remaining = vec![];
        for key in keys {
            if (!key.starts_with("site_credential:") && !key.starts_with("cookiecloud_credential:"))
                || active.contains(&key)
            {
                continue;
            }
            if self.vault.set(&key, "").is_err() {
                remaining.push(key);
            }
        }
        if remaining.is_empty() {
            self.db.delete("cookiecloud_cleanup", operation)?;
        } else {
            self.db.put("cookiecloud_cleanup", operation, &remaining)?;
            tracing::warn!("Unused CookieCloud credential versions await vault cleanup");
        }
        Ok(())
    }
    pub(crate) fn recover_cookiecloud_credentials(&self) -> Result<()> {
        let operations = self
            .db
            .write_once(|tx| tx.list_ids("cookiecloud_cleanup"))?;
        if operations.len() > 128 {
            return Err(failure("cookiecloud_limit"));
        }
        for operation in operations {
            self.cleanup_cookiecloud_keys(&operation)?;
        }
        Ok(())
    }
    fn cookiecloud_attempt(&self, revision: &str, error: Option<&str>) -> Result<()> {
        let _gate = lock(&self.cookiecloud_config_gate)?;
        let mut saved = self.saved_cookiecloud()?;
        if saved.config.revision == revision {
            saved.last_attempt_at = Some(now());
            saved.last_error = error.map(str::to_owned);
            self.db.put("cookiecloud", "main", &saved)?;
        }
        Ok(())
    }
    async fn prepare_cookiecloud(
        &self,
        job_id: &str,
        saved: &Saved,
        flag: &AtomicBool,
        automatic: bool,
    ) -> Result<Review> {
        let config = &saved.config;
        self.check_cookiecloud_revision(&config.revision)?;
        if config.url.is_empty() {
            return Err(failure("cookiecloud_configuration"));
        }
        let revision = saved
            .credential_revision
            .as_deref()
            .ok_or_else(|| failure("cookiecloud_credentials"))?;
        let raw = self.vault.get(&secret_key(revision))?;
        let credentials: CookieCloudCredentials =
            serde_json::from_str(&raw).map_err(|_| failure("cookiecloud_credentials"))?;
        let local = if let Some(url) = local_url(&config.url) {
            let mcp = self.mcp_state()?;
            mcp.config.enabled && url.port_or_known_default() == Some(mcp.config.port)
        } else {
            false
        };
        let bytes = if local {
            serde_json::to_vec(&self.local_cookiecloud_envelope(revision)?)?
        } else {
            let mut url =
                url::Url::parse(&config.url).map_err(|_| failure("cookiecloud_configuration"))?;
            url.path_segments_mut()
                .map_err(|_| failure("cookiecloud_configuration"))?
                .pop_if_empty()
                .push("get")
                .push(&credentials.key);
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(8))
                .timeout(Duration::from_secs(config.timeout_seconds.into()))
                .build()?;
            let read = async {
                let response = crate::providers::get(&client, url.as_str(), &[], &[]).await?;
                crate::metadata::bounded_bytes(response, 2 * 1024 * 1024)
                    .await
                    .map_err(|error| {
                        if error.code == "metadata_limit" {
                            failure("cookiecloud_limit")
                        } else {
                            error
                        }
                    })
            };
            let bytes = cancellable(flag, async {
                tokio::time::timeout(Duration::from_secs(config.timeout_seconds.into()), read)
                    .await
                    .map_err(|_| failure("timeout"))?
            })
            .await?;
            bytes
        };
        check_cancel(flag)?;
        let cookies = cookies::Cookies::parse(crypto::decrypt(&bytes, &credentials)?)?;
        let at = Utc::now();
        let mut entries = vec![];
        let mut targets = vec![];
        let mut sites = self.db.list::<Site>("sites")?;
        sites.sort_by(|a, b| (&a.config.name, &a.config.id).cmp(&(&b.config.name, &b.config.id)));
        if sites.len() > 64 {
            return Err(failure("cookiecloud_limit"));
        }
        let mut configured_hosts = HashSet::new();
        for site in sites {
            check_cancel(flag)?;
            let host = url::Url::parse(&site.config.url)
                .map_err(|_| failure("site_configuration"))?
                .host_str()
                .ok_or_else(|| failure("site_configuration"))?
                .to_owned();
            configured_hosts.insert(host.clone());
            use CookieCloudEntryState::*;
            let mut entry = CookieCloudEntry {
                site_id: site.config.id.clone(),
                name: site.config.name.clone(),
                host: host.clone(),
                state: Ready,
                cookie_count: 0,
            };
            entry.state = if matches!(
                site.config.kind,
                SiteKind::Mtorrent
                    | SiteKind::Milkie
                    | SiteKind::Yema
                    | SiteKind::Hddolby
                    | SiteKind::Rousi
                    | SiteKind::Sunnypt
                    | SiteKind::Unit3d
            ) {
                Unsupported
            } else if !config.site_ids.contains(&site.config.id) {
                NotSelected
            } else if !site.config.enabled {
                Disabled
            } else if config
                .excluded_domains
                .iter()
                .any(|d| cookies::domain_matches(&host, d))
            {
                Excluded
            } else {
                match cookies.for_site(&site, at.timestamp() as f64)? {
                    cookies::Selection::Empty => NoCookies,
                    cookies::Selection::Ambiguous => Ambiguous,
                    cookies::Selection::Header(cookie, count) => {
                        entry.cookie_count = count;
                        let prior = if site.credential_saved {
                            match self.vault.get(&super::key(&site)) {
                                Ok(value) => Some(value),
                                Err(error) if error.code == "credentials" => None,
                                Err(error) => return Err(error),
                            }
                        } else {
                            None
                        };
                        if prior.as_ref() == Some(&cookie) {
                            Unchanged
                        } else {
                            targets.push(Target {
                                site: site.clone(),
                                cookie,
                                new_site: false,
                            });
                            Ready
                        }
                    }
                }
            };
            entries.push(entry);
        }
        if !automatic {
            for tracker in super::catalog::TRACKERS.iter().filter(|tracker| {
                matches!(
                    tracker.adapter,
                    SiteKind::NexusPhp
                        | SiteKind::Tnode
                        | SiteKind::TorrentLeech
                        | SiteKind::Iptorrents
                )
            }) {
                check_cancel(flag)?;
                if configured_hosts
                    .iter()
                    .any(|host| cookies::domain_matches(host, tracker.domain))
                    || config
                        .excluded_domains
                        .iter()
                        .any(|host| cookies::domain_matches(tracker.domain, host))
                {
                    continue;
                }
                let site = Site {
                    config: SiteConfig {
                        id: id(),
                        name: tracker.name.into(),
                        url: format!("https://{}/", tracker.domain),
                        kind: tracker.adapter,
                        ..SiteConfig::default()
                    },
                    revision: id(),
                    credential_saved: false,
                    last_checked: None,
                    last_error: None,
                    last_results: None,
                    truncated: false,
                };
                let cookies::Selection::Header(cookie, count) =
                    cookies.for_site(&site, at.timestamp() as f64)?
                else {
                    continue;
                };
                entries.push(CookieCloudEntry {
                    site_id: site.config.id.clone(),
                    name: site.config.name.clone(),
                    host: tracker.domain.into(),
                    state: CookieCloudEntryState::NewSite,
                    cookie_count: count,
                });
                targets.push(Target {
                    site,
                    cookie,
                    new_site: true,
                });
            }
        }
        self.check_cookiecloud_revision(&config.revision)?;
        Ok(Review {
            preview: CookieCloudPreview {
                id: job_id.into(),
                revision: config.revision.clone(),
                created_at: at.to_rfc3339(),
                expires_at: (at + chrono::Duration::minutes(5)).to_rfc3339(),
                entries,
            },
            targets,
        })
    }
    pub fn start_cookiecloud_preview(self: &Arc<Self>) -> Result<Job> {
        self.start_cookiecloud(false)
    }
    pub(crate) fn start_cookiecloud(self: &Arc<Self>, automatic: bool) -> Result<Job> {
        let permit = self
            .cookiecloud_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        let saved = self.saved_cookiecloud()?;
        self.launch_cookiecloud(saved, automatic, permit)
    }
    fn launch_cookiecloud(
        self: &Arc<Self>,
        saved: Saved,
        automatic: bool,
        permit: tokio::sync::OwnedSemaphorePermit,
    ) -> Result<Job> {
        if saved.config.url.is_empty() || (automatic && saved.config.site_ids.is_empty()) {
            return Err(failure("cookiecloud_configuration"));
        }
        if saved.credential_revision.is_none() {
            return Err(failure("cookiecloud_credentials"));
        }
        if automatic && !saved.config.enabled {
            return Err(failure("cookiecloud_changed"));
        }
        let job = self.job("cookiecloud", "CookieCloud")?;
        self.cookiecloud_attempt(&saved.config.revision, None)?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let task = job.clone();
        tokio::spawn(async move {
            let result = async {
                let review = engine.prepare_cookiecloud(&task.id, &saved, &flag, automatic).await?;
                check_cancel(&flag)?;
                let selected = review
                    .targets
                    .iter()
                    .map(|target| target.site.config.id.clone())
                    .collect::<Vec<_>>();
                let rss_sites = if automatic {
                    review.preview.entries.iter()
                        .filter(|site| matches!(site.state, CookieCloudEntryState::Ready | CookieCloudEntryState::Unchanged))
                        .map(|site| site.site_id.clone())
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                {
                    let _gate = lock(&engine.cookiecloud_config_gate)?;
                    engine.check_cookiecloud_revision(&saved.config.revision)?;
                    let mut cache = lock(&engine.cookiecloud_reviews)?;
                    cache.pending.retain(|_, r| r.preview.expires_at > now());
                    if cache.pending.len() >= 8 {
                        return Err(failure("cookiecloud_limit"));
                    }
                    cache.pending.insert(task.id.clone(), review);
                }
                if automatic {
                    engine.apply_cookiecloud(&task.id, selected, true, &flag)?;
                    for site in rss_sites {
                        check_cancel(&flag)?;
                        engine.check_cookiecloud_revision(&saved.config.revision)?;
                        let supports_feed = engine.db.get::<Site>("sites", &site)?
                            .is_some_and(|site| super::rss::supports_generated_rss(&site.config)
                                || site.config.kind == SiteKind::TorrentLeech);
                        if !supports_feed {
                            continue;
                        }
                        if let Err(error) = engine.generate_cookiecloud_site_rss(
                            &site, flag.clone(), saved.config.revision.clone(),
                        ).await {
                            tracing::warn!(code = %error.code, site = %site, "Automatic tracker RSS generation deferred");
                        }
                    }
                }
                Ok(())
            }
            .await;
            if let Err(error) = &result {
                let _ = engine.cookiecloud_attempt(&saved.config.revision, Some(&error.code));
            }
            if let Ok(mut flags) = lock(&engine.cancellations) {
                flags.remove(&task.id);
            }
            // Observing a terminal job must also mean a new preview can start.
            drop(permit);
            let _ = engine.finish(task, &result);
            engine.emit("sites", "CookieCloud synchronization updated");
        });
        Ok(job)
    }
    pub fn cookiecloud_review(&self, job_id: &str) -> Result<CookieCloudReview> {
        let job = self
            .db
            .get::<Job>("jobs", job_id)?
            .filter(|j| j.kind == "cookiecloud")
            .ok_or_else(|| failure("not_found"))?;
        let mut cache = lock(&self.cookiecloud_reviews)?;
        cache.pending.retain(|_, r| r.preview.expires_at > now());
        Ok(CookieCloudReview {
            job,
            preview: cache.pending.get(job_id).map(|r| r.preview.clone()),
        })
    }
    pub fn discard_cookiecloud_preview(&self, preview_id: &str) -> Result<()> {
        lock(&self.cookiecloud_reviews)?.pending.remove(preview_id);
        Ok(())
    }
    pub fn apply_cookiecloud_preview(
        &self,
        preview_id: &str,
        site_ids: Vec<String>,
    ) -> Result<CookieCloudResult> {
        if site_ids.is_empty() {
            return Err(failure("cookiecloud_selection"));
        }
        self.apply_cookiecloud(preview_id, site_ids, false, &AtomicBool::new(false))
    }
    fn apply_cookiecloud(
        &self,
        preview_id: &str,
        mut site_ids: Vec<String>,
        automatic: bool,
        flag: &AtomicBool,
    ) -> Result<CookieCloudResult> {
        let _gate = lock(&self.cookiecloud_config_gate)?;
        let _sites = lock(&self.site_config_gate)?;
        site_ids.sort();
        if site_ids.len() > 64 || site_ids.windows(2).any(|w| w[0] == w[1]) {
            return Err(failure("cookiecloud_selection"));
        }
        if let Some(result) = self
            .db
            .get::<CookieCloudResult>("cookiecloud_results", preview_id)?
        {
            if result.updated_site_ids == site_ids && result.automatic == automatic {
                return Ok(result);
            }
            return Err(failure("cookiecloud_selection"));
        }
        let mut cache = lock(&self.cookiecloud_reviews)?;
        let review = cache
            .pending
            .get(preview_id)
            .ok_or_else(|| failure("cookiecloud_expired"))?;
        if review.preview.expires_at <= now() {
            return Err(failure("cookiecloud_expired"));
        }
        self.check_cookiecloud_revision(&review.preview.revision)?;
        if site_ids.iter().any(|id| {
            !review
                .targets
                .iter()
                .any(|target| &target.site.config.id == id)
        }) {
            return Err(failure("cookiecloud_selection"));
        }
        let mut saved = self.saved_cookiecloud()?;
        if automatic && !saved.config.enabled {
            return Err(failure("cookiecloud_changed"));
        }
        let mut updates = vec![];
        let mut new_keys = vec![];
        let mut old_keys = vec![];
        let mut configured_sites = self.db.list::<Site>("sites")?;
        // Every selected revision is checked before any credential or database mutation.
        for target in &review.targets {
            if !site_ids.contains(&target.site.config.id) {
                continue;
            }
            if target.new_site {
                let url = url::Url::parse(&target.site.config.url)
                    .map_err(|_| failure("site_configuration"))?;
                let host = url
                    .host_str()
                    .ok_or_else(|| failure("site_configuration"))?;
                if automatic
                    || configured_sites.len() >= 64
                    || configured_sites.iter().any(|site| {
                        url::Url::parse(&site.config.url)
                            .ok()
                            .and_then(|url| url.host_str().map(str::to_owned))
                            .is_some_and(|configured| cookies::domain_matches(&configured, host))
                    })
                {
                    return Err(failure("cookiecloud_changed"));
                }
                let mut site = target.site.clone();
                site.credential_saved = true;
                new_keys.push(super::key(&site));
                configured_sites.push(site.clone());
                updates.push((site, &target.cookie));
                continue;
            }
            let current = configured_sites
                .iter()
                .find(|site| site.config.id == target.site.config.id)
                .ok_or_else(|| failure("cookiecloud_changed"))?;
            if current.revision != target.site.revision || !current.config.enabled {
                return Err(failure("cookiecloud_changed"));
            }
            let mut updated = current.clone();
            updated.revision = id();
            updated.credential_saved = true;
            updated.last_checked = None;
            updated.last_error = None;
            updated.last_results = None;
            updated.truncated = false;
            new_keys.push(super::key(&updated));
            if current.credential_saved {
                old_keys.push(super::key(&current));
            }
            updates.push((updated, &target.cookie));
        }
        let operation = id();
        let cleanup = id();
        check_cancel(flag)?;
        if !new_keys.is_empty() {
            self.db.put("cookiecloud_cleanup", &operation, &new_keys)?;
        }
        let mut rss_candidates = Vec::new();
        for (site, _) in &updates {
            if !super::rss::supports_generated_rss(&site.config)
                && site.config.kind != SiteKind::TorrentLeech
            {
                continue;
            }
            if self
                .db
                .get::<crate::sites::rss::SiteRssBinding>("site_rss", &site.config.id)?
                .is_some()
            {
                continue;
            }
            rss_candidates.push(site.config.id.clone());
        }
        rss_candidates.sort();
        let result = CookieCloudResult {
            id: preview_id.into(),
            automatic,
            completed_at: now(),
            entries: review.preview.entries.clone(),
            updated_site_ids: site_ids,
            rss_candidate_site_ids: rss_candidates,
        };
        let commit = (|| {
            for (site, cookie) in &updates {
                check_cancel(flag)?;
                self.vault.set(&super::key(site), cookie)?;
            }
            check_cancel(flag)?;
            saved.last_success_at = Some(now());
            saved.last_error = None;
            saved.last_result = Some(result.clone());
            self.db.write_once(|tx| {
                for (site, _) in &updates {
                    tx.put("sites", &site.config.id, site)?;
                }
                tx.put("cookiecloud", "main", &saved)?;
                tx.put("cookiecloud_results", preview_id, &result)?;
                tx.delete("cookiecloud_cleanup", &operation)?;
                if !old_keys.is_empty() {
                    tx.put("cookiecloud_cleanup", &cleanup, &old_keys)?;
                }
                let mut results = tx.list::<CookieCloudResult>("cookiecloud_results")?;
                results.sort_by(|a, b| b.completed_at.cmp(&a.completed_at));
                for stale in results.into_iter().skip(50) {
                    tx.delete("cookiecloud_results", &stale.id)?;
                }
                Ok(())
            })?;
            Ok::<(), AppError>(())
        })();
        if let Err(error) = commit {
            self.cleanup_cookiecloud_keys(&operation)?;
            return Err(error);
        }
        cache.pending.remove(preview_id);
        drop(cache);
        self.cleanup_cookiecloud_keys(&cleanup)?;
        self.emit("sites", "CookieCloud site credentials synchronized");
        Ok(result)
    }
    pub fn schedule_cookiecloud(self: &Arc<Self>) -> Result<()> {
        let Ok(permit) = self.cookiecloud_gate.clone().try_acquire_owned() else {
            return Ok(());
        };
        let saved = self.saved_cookiecloud()?;
        if !saved.config.enabled || saved.config.site_ids.is_empty() {
            return Ok(());
        }
        let due = saved
            .last_attempt_at
            .as_deref()
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .is_none_or(|last| {
                Utc::now().signed_duration_since(last).num_seconds()
                    >= i64::from(saved.config.interval_minutes) * 60
            });
        if due {
            self.launch_cookiecloud(saved, true, permit)?;
        }
        Ok(())
    }
}
