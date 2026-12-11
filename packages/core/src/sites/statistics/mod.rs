//! Account snapshots, daily traffic history and opt-in refresh scheduling.
mod alerts;
pub(super) mod messages;
pub(super) mod nexus;
pub(super) mod parse;
mod receipts;
mod types;
use crate::{
    models::*,
    providers::SiteProvider,
    service::{id, lock},
    AppError, Engine, Result,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
pub use types::*;

pub(in crate::sites) fn failure(code: &str) -> AppError {
    AppError::new(
        code,
        "Check the site's saved account credentials, adapter and statistics history.",
    )
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved {
    connection: String,
    revision: String,
    latest: Option<SiteAccountSnapshot>,
    last_attempt_at: Option<String>,
    last_error: Option<String>,
    running_job: Option<String>,
}
fn connection(site: &Site) -> Result<String> {
    let url = super::validate_url(&site.config.url)?;
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(&(
        site.config.kind,
        url.as_str().trim_end_matches('/'),
    ))?)))
}
impl Engine {
    pub fn site_statistics_policy(&self) -> Result<SiteStatisticsPolicy> {
        Ok(self
            .db
            .get("site_statistics_policy", "main")?
            .unwrap_or_default())
    }
    pub fn save_site_statistics_policy(
        &self,
        mut policy: SiteStatisticsPolicy,
    ) -> Result<SiteStatisticsPolicy> {
        let _gate = lock(&self.site_config_gate)?;
        if policy.revision != self.site_statistics_policy()?.revision {
            return Err(failure("site_statistics_changed"));
        }
        if !(30..=10080).contains(&policy.interval_minutes)
            || policy.site_ids.len() > 64
            || policy.enabled && policy.site_ids.is_empty()
        {
            return Err(failure("site_statistics_configuration"));
        }
        let mut seen = HashSet::new();
        for site in &policy.site_ids {
            if !seen.insert(site)
                || uuid::Uuid::parse_str(site).is_err()
                || self.db.get::<Site>("sites", site)?.is_none()
            {
                return Err(failure("site_statistics_configuration"));
            }
        }
        policy.revision = id();
        self.db.put("site_statistics_policy", "main", &policy)?;
        self.emit("sites", "Site statistics schedule saved");
        Ok(policy)
    }
    fn saved_site_statistics(&self, site: &Site) -> Result<Saved> {
        let key = connection(site)?;
        Ok(self
            .db
            .get::<Saved>("site_statistics", &site.config.id)?
            .filter(|s| s.connection == key)
            .unwrap_or(Saved {
                connection: key,
                ..Default::default()
            }))
    }
    pub fn site_statistics(&self, site_id: Option<&str>) -> Result<Vec<SiteStatistics>> {
        let mut sites = if let Some(site_id) = site_id {
            vec![self
                .db
                .get::<Site>("sites", site_id)?
                .ok_or_else(|| failure("not_found"))?]
        } else {
            self.db.list::<Site>("sites")?
        };
        sites.sort_by(|a, b| {
            (a.config.priority, &a.config.name, &a.config.id).cmp(&(
                b.config.priority,
                &b.config.name,
                &b.config.id,
            ))
        });
        sites
            .into_iter()
            .map(|site| {
                let mut saved = self.saved_site_statistics(&site)?;
                if let Some(job) = &saved.running_job {
                    if self
                        .db
                        .get::<Job>("jobs", job)?
                        .is_none_or(|j| j.state != "running")
                    {
                        saved.running_job = None;
                        saved.last_error = Some("site_statistics_interrupted".into());
                    }
                }
                let history = if let Some(latest) = &saved.latest {
                    let mut history = self
                        .db
                        .list::<SiteAccountSnapshot>("site_account_history")?
                        .into_iter()
                        .filter(|snapshot| {
                            snapshot.site_id == site.config.id
                                && snapshot.account_key == latest.account_key
                        })
                        .collect::<Vec<_>>();
                    history.sort_by(|a, b| b.day.cmp(&a.day));
                    history.truncate(31);
                    history.reverse();
                    history
                } else {
                    vec![]
                };
                Ok(SiteStatistics {
                    site_id: site.config.id,
                    stale: saved.revision != site.revision,
                    latest: saved.latest,
                    history,
                    last_attempt_at: saved.last_attempt_at,
                    last_error: saved.last_error,
                    running_job: saved.running_job,
                })
            })
            .collect()
    }
    pub fn start_site_statistics(self: &Arc<Self>, site_ids: Vec<String>) -> Result<Job> {
        self.start_site_statistics_inner(site_ids, None)
    }
    fn start_site_statistics_inner(
        self: &Arc<Self>,
        site_ids: Vec<String>,
        automatic: Option<String>,
    ) -> Result<Job> {
        let permit = self
            .site_statistics_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        if site_ids.is_empty() || site_ids.len() > 64 {
            return Err(failure("site_statistics_configuration"));
        }
        let mut seen = HashSet::new();
        let mut sites = vec![];
        for key in site_ids {
            if !seen.insert(key.clone()) || uuid::Uuid::parse_str(&key).is_err() {
                return Err(failure("site_statistics_configuration"));
            }
            let site = self
                .db
                .get::<Site>("sites", &key)?
                .filter(|s| s.config.enabled)
                .ok_or_else(|| failure("site_statistics_configuration"))?;
            sites.push(site);
        }
        let job = self.job("site_statistics", "Site statistics")?;
        let begin = (|| {
            let _gate = lock(&self.site_config_gate)?;
            let mut records = vec![];
            for site in &sites {
                if self
                    .db
                    .get::<Site>("sites", &site.config.id)?
                    .is_none_or(|s| s.revision != site.revision)
                {
                    return Err(failure("site_changed"));
                }
                let mut saved = self.saved_site_statistics(site)?;
                saved.running_job = Some(job.id.clone());
                saved.last_attempt_at = Some(job.created_at.clone());
                saved.last_error = None;
                records.push((site.config.id.clone(), saved));
            }
            self.db.write_once(|tx| {
                for (key, saved) in &records {
                    tx.put("site_statistics", key, saved)?;
                }
                Ok(())
            })?;
            Ok(())
        })();
        if let Err(error) = begin {
            let _ = self.finish(job, &Err(error.clone()));
            return Err(error);
        }
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let task = job.clone();
        let target_ids = sites
            .iter()
            .map(|site| site.config.id.clone())
            .collect::<Vec<_>>();
        tokio::spawn(async move {
            let work = engine.collect_site_statistics(&task.id, sites, flag.clone(), automatic);
            let result = tokio::select! {
                value = work => value,
                _ = async { while !flag.load(Ordering::Relaxed) { tokio::time::sleep(Duration::from_millis(25)).await; } } => Err(failure("cancelled")),
                _ = tokio::time::sleep(Duration::from_secs(300)) => Err(failure("timeout")),
            };
            let cleanup = (|| -> Result<()> {
                let _gate = lock(&engine.site_config_gate)?;
                for key in target_ids {
                    let Some(mut saved) = engine.db.get::<Saved>("site_statistics", &key)? else {
                        continue;
                    };
                    if saved.running_job.as_deref() == Some(&task.id) {
                        saved.running_job = None;
                        saved.last_error = Some(
                            result
                                .as_ref()
                                .err()
                                .map(|e| e.code.as_str())
                                .unwrap_or("site_statistics_interrupted")
                                .into(),
                        );
                        engine.db.put("site_statistics", &key, &saved)?;
                    }
                }
                Ok(())
            })();
            let result = result.and(cleanup);
            if let Ok(mut flags) = lock(&engine.cancellations) {
                flags.remove(&task.id);
            }
            let _ = engine.finish(task, &result);
            drop(permit);
            engine.emit("sites", "Site statistics updated");
        });
        Ok(job)
    }
    async fn collect_site_statistics(
        self: &Arc<Self>,
        job: &str,
        sites: Vec<Site>,
        flag: Arc<AtomicBool>,
        automatic: Option<String>,
    ) -> Result<()> {
        let mut queue = sites.into_iter();
        let mut tasks = tokio::task::JoinSet::new();
        let mut failed = false;
        let mut refreshed = false;
        loop {
            while tasks.len() < 4 {
                let Some(site) = queue.next() else {
                    break;
                };
                let engine = self.clone();
                tasks.spawn(async move {
                    let result = async {
                        let provider = engine.site_provider(&site)?;
                        tokio::time::timeout(Duration::from_secs(90), provider.account_statistics())
                            .await
                            .map_err(|_| failure("timeout"))?
                    }
                    .await;
                    (site, result)
                });
            }
            let Some(result) = tasks.join_next().await else {
                break;
            };
            if flag.load(Ordering::Relaxed) {
                return Err(failure("cancelled"));
            }
            if let Some(revision) = &automatic {
                let policy = self.site_statistics_policy()?;
                if !policy.enabled || &policy.revision != revision {
                    return Err(failure("site_statistics_changed"));
                }
            }
            let (site, result) = result.map_err(|_| failure("site_statistics_interrupted"))?;
            failed |= result.is_err();
            let success = result.is_ok();
            self.record_site_statistics(job, &site, result, automatic.as_deref(), &flag)?;
            refreshed |= success;
        }
        if refreshed {
            self.site_message_receipts(Some(&flag)).await?;
            let _gate = lock(&self.site_config_gate)?;
            if flag.load(Ordering::Relaxed) {
                return Err(failure("cancelled"));
            }
            if let Some(revision) = &automatic {
                let policy = self.site_statistics_policy()?;
                if !policy.enabled || &policy.revision != revision {
                    return Err(failure("site_statistics_changed"));
                }
            }
            let observed_at = Utc::now().to_rfc3339();
            self.db
                .write_once(|tx| alerts::event(tx, job, None, &observed_at))?;
        }
        if failed {
            Err(failure("site_statistics_partial"))
        } else {
            Ok(())
        }
    }
    fn record_site_statistics(
        &self,
        job: &str,
        site: &Site,
        result: Result<SiteAccount>,
        automatic: Option<&str>,
        flag: &AtomicBool,
    ) -> Result<()> {
        let _gate = lock(&self.site_config_gate)?;
        if flag.load(Ordering::Relaxed) {
            return Err(failure("cancelled"));
        }
        if let Some(revision) = automatic {
            let policy = self.site_statistics_policy()?;
            if !policy.enabled || policy.revision != revision {
                return Err(failure("site_statistics_changed"));
            }
        }
        if self
            .db
            .get::<Site>("sites", &site.config.id)?
            .is_none_or(|s| s.revision != site.revision || !s.config.enabled)
        {
            return Err(failure("site_changed"));
        }
        let mut saved = self.saved_site_statistics(site)?;
        if saved.running_job.as_deref() != Some(job) {
            return Err(failure("site_statistics_changed"));
        }
        saved.running_job = None;
        let mut snapshot = None;
        match result {
            Ok(account) => {
                saved.revision = site.revision.clone();
                let key = hex::encode(Sha256::digest(
                    format!("{}\0{}", saved.connection, account.user_id).as_bytes(),
                ));
                let at = Utc::now();
                let latest = SiteAccountSnapshot {
                    site_id: site.config.id.clone(),
                    account_key: key,
                    observed_at: at.to_rfc3339(),
                    day: at.format("%Y-%m-%d").to_string(),
                    account,
                };
                saved.latest = Some(latest.clone());
                saved.last_error = None;
                snapshot = Some(latest);
            }
            Err(error) => saved.last_error = Some(error.code),
        }
        let notices = self.db.write_once(|tx| {
            let mut notices = false;
            if let Some(mut snapshot) = snapshot {
                notices = alerts::publish(tx, job, site, &snapshot)?;
                receipts::enqueue(tx, site, &snapshot)?;
                snapshot.account.distribution.clear();
                snapshot.account.messages.clear();
                let history_id = format!(
                    "{}:{}:{}",
                    site.config.id, snapshot.account_key, snapshot.day
                );
                tx.put("site_account_history", &history_id, &snapshot)?;
                let mut history = tx
                    .list::<SiteAccountSnapshot>("site_account_history")?
                    .into_iter()
                    .filter(|entry| entry.site_id == site.config.id)
                    .collect::<Vec<_>>();
                history.sort_by(|a, b| b.observed_at.cmp(&a.observed_at));
                for entry in history.into_iter().skip(365) {
                    let id = format!("{}:{}:{}", entry.site_id, entry.account_key, entry.day);
                    tx.delete("site_account_history", &id)?;
                }
            }
            tx.put("site_statistics", &site.config.id, &saved)?;
            Ok(notices)
        })?;
        if notices {
            self.notification_wakeup.notify_one();
            self.emit("notifications", "Site account notifications updated");
        }
        Ok(())
    }
    pub fn schedule_site_statistics(self: &Arc<Self>) -> Result<Option<Job>> {
        let policy = self.site_statistics_policy()?;
        if !policy.enabled {
            return Ok(None);
        }
        let mut targets = vec![];
        for key in &policy.site_ids {
            let Some(site) = self
                .db
                .get::<Site>("sites", key)?
                .filter(|s| s.config.enabled)
            else {
                continue;
            };
            let due = self
                .saved_site_statistics(&site)?
                .last_attempt_at
                .and_then(|v| DateTime::parse_from_rfc3339(&v).ok())
                .is_none_or(|at| {
                    Utc::now().signed_duration_since(at).num_minutes()
                        >= i64::from(policy.interval_minutes)
                });
            if due {
                targets.push(key.clone());
            }
        }
        if targets.is_empty() {
            return Ok(None);
        }
        match self.start_site_statistics_inner(targets, Some(policy.revision)) {
            Ok(job) => Ok(Some(job)),
            Err(error) if error.code == "busy" => Ok(None),
            Err(error) => Err(error),
        }
    }
}
