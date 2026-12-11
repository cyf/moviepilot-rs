use crate::{
    db::write_document,
    models::{Site, SiteSearchBudgetStatus, SiteSearchDeferral, SiteSearchDeferralReason},
    service::{id, now},
    AppError, Engine, Result,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

const COLLECTION: &str = "site_search_budgets";
const LEASE_SECONDS: i64 = 900;
const BUSY_RETRY_SECONDS: i64 = 10;
const MAX_ERROR_CHARS: usize = 1_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BudgetRecord {
    #[serde(default = "record_version")]
    version: u32,
    site_id: String,
    lease_owner: Option<String>,
    lease_token: Option<String>,
    lease_expires_at: i64,
    next_allowed_at: i64,
    consecutive_failures: u32,
    success_streak: u32,
    last_outcome: Option<String>,
    last_error: Option<String>,
    updated_at: i64,
}

fn record_version() -> u32 {
    1
}

impl BudgetRecord {
    fn new(site_id: &str) -> Self {
        Self {
            version: 1,
            site_id: site_id.into(),
            lease_owner: None,
            lease_token: None,
            lease_expires_at: 0,
            next_allowed_at: 0,
            consecutive_failures: 0,
            success_streak: 0,
            last_outcome: None,
            last_error: None,
            updated_at: 0,
        }
    }

    fn busy(&self, at: i64) -> bool {
        self.lease_token.is_some() && self.lease_expires_at > at
    }

    fn cooling_down(&self, at: i64) -> bool {
        !matches!(
            self.last_outcome.as_deref(),
            None | Some("success" | "skipped")
        ) && self.next_allowed_at > at
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SiteSearchLease {
    pub(crate) site_id: String,
    pub(crate) token: String,
}

pub(crate) enum SiteSearchBudgetClaim {
    Acquired(SiteSearchLease),
    Deferred(SiteSearchDeferral),
}

fn retry_text(epoch: i64) -> String {
    DateTime::from_timestamp(epoch, 0)
        .map(|value| value.to_rfc3339_opts(SecondsFormat::Secs, true))
        .unwrap_or_else(now)
}

fn delay_seconds(outcome: &str, consecutive_failures: u32) -> i64 {
    if matches!(outcome, "success" | "skipped" | "deferred") {
        return 0;
    }
    let exponent = i64::from(consecutive_failures.min(5));
    let (base, ceiling) = match outcome {
        "rate_limited" | "forbidden" | "authentication" | "login_invalid" => (900, 21_600),
        "timeout" => (300, 7_200),
        _ => (180, 3_600),
    };
    (base * 2_i64.pow(exponent as u32)).min(ceiling)
}

pub(super) fn outcome_for_error(error: &AppError) -> &'static str {
    match error.code.as_str() {
        "rate_limited" => "rate_limited",
        "forbidden" => "forbidden",
        "authentication" | "site_authentication" => "authentication",
        "login_invalid" | "site_login" => "login_invalid",
        "timeout" => "timeout",
        _ => "error",
    }
}

fn bounded_error(error: Option<&str>) -> Option<String> {
    error.map(|value| value.chars().take(MAX_ERROR_CHARS).collect())
}

impl Engine {
    pub(crate) fn claim_site_search_budget(
        &self,
        site: &Site,
        owner: &str,
    ) -> Result<SiteSearchBudgetClaim> {
        let site_id = site.config.id.clone();
        let name = site.config.name.clone();
        self.db.write_once(|tx| {
            let mut record = tx
                .get::<BudgetRecord>(COLLECTION, &site_id)?
                .unwrap_or_else(|| BudgetRecord::new(&site_id));
            if record.version != 1 || record.site_id != site_id {
                record = BudgetRecord::new(&site_id);
            }
            let at = Utc::now().timestamp();
            if record.busy(at) || record.cooling_down(at) {
                let busy = record.busy(at);
                let retry_at = if busy {
                    record.lease_expires_at.min(at + BUSY_RETRY_SECONDS)
                } else {
                    record.next_allowed_at
                };
                return Ok(SiteSearchBudgetClaim::Deferred(SiteSearchDeferral {
                    site_id: site_id.clone(),
                    name: name.clone(),
                    retry_at: retry_text(retry_at),
                    reason: if busy {
                        SiteSearchDeferralReason::Busy
                    } else {
                        SiteSearchDeferralReason::Cooldown
                    },
                }));
            }
            let token = id();
            record.lease_owner = Some(owner.chars().take(128).collect());
            record.lease_token = Some(token.clone());
            record.lease_expires_at = at + LEASE_SECONDS;
            record.next_allowed_at = record.next_allowed_at.max(at);
            record.updated_at = at;
            write_document(tx, COLLECTION, &site_id, &record)?;
            Ok(SiteSearchBudgetClaim::Acquired(SiteSearchLease {
                site_id: site_id.clone(),
                token,
            }))
        })
    }

    pub(crate) fn finish_site_search_budget(
        &self,
        lease: &SiteSearchLease,
        outcome: &str,
        error: Option<&str>,
    ) -> Result<bool> {
        self.db.write_once(|tx| {
            let Some(mut record) = tx.get::<BudgetRecord>(COLLECTION, &lease.site_id)? else {
                return Ok(false);
            };
            if record.lease_token.as_deref() != Some(&lease.token) {
                return Ok(false);
            }
            let at = Utc::now().timestamp();
            let delay = delay_seconds(outcome, record.consecutive_failures);
            match outcome {
                "success" => {
                    record.consecutive_failures = record.consecutive_failures.saturating_sub(1);
                    record.success_streak = record.success_streak.saturating_add(1);
                }
                "skipped" | "deferred" => {}
                _ => {
                    record.consecutive_failures = record.consecutive_failures.saturating_add(1);
                    record.success_streak = 0;
                }
            }
            record.lease_owner = None;
            record.lease_token = None;
            record.lease_expires_at = 0;
            record.next_allowed_at = at + delay;
            record.last_outcome = Some(outcome.chars().take(32).collect());
            record.last_error = bounded_error(error);
            record.updated_at = at;
            write_document(tx, COLLECTION, &lease.site_id, &record)?;
            Ok(true)
        })
    }

    pub(crate) fn finish_site_search_failure(
        &self,
        lease: &SiteSearchLease,
        error: &AppError,
    ) -> Result<bool> {
        self.finish_site_search_budget(lease, outcome_for_error(error), Some(&error.message))
    }

    pub fn site_search_budgets(&self) -> Result<Vec<SiteSearchBudgetStatus>> {
        let at = Utc::now().timestamp();
        let mut items = self
            .db
            .list::<BudgetRecord>(COLLECTION)?
            .into_iter()
            .filter(|record| record.version == 1)
            .map(|record| {
                let busy = record.busy(at);
                let retry_at = if busy {
                    Some(retry_text(
                        record.lease_expires_at.min(at + BUSY_RETRY_SECONDS),
                    ))
                } else if record.cooling_down(at) {
                    Some(retry_text(record.next_allowed_at))
                } else {
                    None
                };
                SiteSearchBudgetStatus {
                    site_id: record.site_id,
                    busy,
                    retry_at,
                    consecutive_failures: record.consecutive_failures,
                    success_streak: record.success_streak,
                    last_outcome: record.last_outcome,
                    last_error: record.last_error,
                }
            })
            .collect::<Vec<_>>();
        items.sort_by(|left, right| left.site_id.cmp(&right.site_id));
        items.truncate(256);
        Ok(items)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/sites/budget.rs"]
mod tests;
