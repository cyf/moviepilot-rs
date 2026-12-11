use crate::{
    db::{write_document, WriteTxn},
    models::{Job, Subscription, SubscriptionCompletionBasis, SubscriptionHistory},
    service::{id, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct SubscriptionActivityPage {
    pub searches: Vec<Job>,
    #[serde(default)]
    pub changes: Vec<SubscriptionChange>,
    pub completion: Option<SubscriptionActivityCompletion>,
    pub next_cursor: Option<String>,
}

const CHANGES: &str = "subscription_changes";

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct SubscriptionChange {
    pub id: String,
    pub at: String,
    pub kind: SubscriptionChangeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionChangeKind {
    Created,
    Updated,
    Paused,
    Resumed,
    Restored,
}

fn change_prefix(subscription_id: &str) -> String {
    format!("{}:{subscription_id}/", subscription_id.len())
}

pub(crate) fn record_change(
    tx: &mut WriteTxn,
    subscription_id: &str,
    kind: SubscriptionChangeKind,
) -> Result<()> {
    let change = SubscriptionChange {
        id: id(),
        at: now(),
        kind,
    };
    let key = format!("{}{}", change_prefix(subscription_id), change.id);
    write_document(tx, CHANGES, &key, &change)
}

pub(crate) fn classify_update(
    mut previous: Subscription,
    next: &Subscription,
) -> Result<Option<SubscriptionChangeKind>> {
    let enabled_changed = previous.enabled != next.enabled;
    previous.enabled = next.enabled;
    previous.revision.clone_from(&next.revision);
    if serde_json::to_value(previous)? != serde_json::to_value(next)? {
        Ok(Some(SubscriptionChangeKind::Updated))
    } else if enabled_changed {
        Ok(Some(if next.enabled {
            SubscriptionChangeKind::Resumed
        } else {
            SubscriptionChangeKind::Paused
        }))
    } else {
        Ok(None)
    }
}

enum TimelineEntry {
    Search(Box<Job>),
    Change(SubscriptionChange),
}

impl TimelineEntry {
    fn key(&self) -> (&str, &str) {
        match self {
            Self::Search(job) => (&job.created_at, &job.id),
            Self::Change(change) => (&change.at, &change.id),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct SubscriptionActivityCompletion {
    pub completed_at: String,
    pub basis: SubscriptionCompletionBasis,
}

impl Engine {
    pub(crate) fn subscription_activity_target(
        &self,
        id: &str,
        history: bool,
    ) -> Result<(String, Option<SubscriptionHistory>)> {
        if history {
            if let Some(record) = self
                .db
                .get::<SubscriptionHistory>("subscription_history", id)?
            {
                return Ok((record.subscription.id.clone(), Some(record)));
            }
        } else if self.db.get::<Subscription>("subscriptions", id)?.is_some() {
            return Ok((id.to_owned(), None));
        }
        Err(AppError::new("not_found", "Subscription not found."))
    }

    pub(crate) fn subscription_search_jobs(
        &self,
        id: &str,
        completed_at: Option<&str>,
    ) -> Result<Vec<Job>> {
        let mut jobs = self.db.list::<Job>("jobs")?;
        jobs.retain(|job| {
            completed_at.is_none_or(|cutoff| job.created_at.as_str() <= cutoff)
                && job
                    .subscription_search
                    .as_ref()
                    .is_some_and(|search| search.subscription_id == id)
        });
        jobs.sort_unstable_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then(right.id.cmp(&left.id))
        });
        Ok(jobs)
    }

    pub(crate) fn subscription_changes(
        &self,
        id: &str,
        completed_at: Option<&str>,
    ) -> Result<Vec<SubscriptionChange>> {
        let mut changes: Vec<SubscriptionChange> = self
            .db
            .list_id_prefix(CHANGES, &change_prefix(id))?
            .into_iter()
            .map(|(_, change)| change)
            .collect();
        changes.retain(|change| completed_at.is_none_or(|cutoff| change.at.as_str() <= cutoff));
        changes.sort_unstable_by(|left, right| right.at.cmp(&left.at).then(right.id.cmp(&left.id)));
        if let Some(start) = changes.iter().position(|change| {
            matches!(
                change.kind,
                SubscriptionChangeKind::Created | SubscriptionChangeKind::Restored
            )
        }) {
            changes.truncate(start + 1);
        }
        Ok(changes)
    }

    pub(crate) fn subscription_activity(
        &self,
        id: &str,
        history: bool,
        before: Option<&str>,
    ) -> Result<SubscriptionActivityPage> {
        const PAGE_SIZE: usize = 30;
        let (id, archive) = self.subscription_activity_target(id, history)?;
        let cutoff = archive.as_ref().map(|record| record.completed_at.as_str());
        let changes = self.subscription_changes(&id, cutoff)?;
        let start = changes.last().filter(|event| {
            matches!(
                event.kind,
                SubscriptionChangeKind::Created | SubscriptionChangeKind::Restored
            )
        });
        let mut entries: Vec<_> = self
            .subscription_search_jobs(&id, cutoff)?
            .into_iter()
            .filter(|job| start.is_none_or(|event| job.created_at >= event.at))
            .map(|job| TimelineEntry::Search(Box::new(job)))
            .collect();
        entries.extend(changes.into_iter().map(TimelineEntry::Change));
        entries.sort_unstable_by(|left, right| right.key().cmp(&left.key()));
        let offset = match before {
            Some(cursor) => entries
                .iter()
                .position(|entry| entry.key().1 == cursor)
                .map(|index| index + 1)
                .ok_or_else(|| {
                    AppError::new("validation", "The activity cursor is unavailable.")
                })?,
            None => 0,
        };
        let more = entries.len().saturating_sub(offset) > PAGE_SIZE;
        let mut next_cursor = None;
        let mut searches = Vec::new();
        let mut changes = Vec::new();
        for entry in entries.into_iter().skip(offset).take(PAGE_SIZE) {
            if more {
                next_cursor = Some(entry.key().1.to_owned());
            }
            match entry {
                TimelineEntry::Search(job) => searches.push(*job),
                TimelineEntry::Change(change) => changes.push(change),
            }
        }
        let completion = archive.map(|record| SubscriptionActivityCompletion {
            completed_at: record.completed_at,
            basis: record.basis,
        });
        Ok(SubscriptionActivityPage {
            searches,
            changes,
            completion,
            next_cursor,
        })
    }

    pub(crate) fn subscription_log_rows(
        &self,
        id: &str,
        limit: usize,
    ) -> Result<Vec<(String, String)>> {
        let (id, _) = self.subscription_activity_target(id, false)?;
        let mut jobs = self.subscription_search_jobs(&id, None)?;
        jobs.truncate(limit);
        Ok(jobs
            .into_iter()
            .rev()
            .filter_map(|job| {
                let search = job.subscription_search?;
                let date = search
                    .finished_at
                    .or(search.started_at)
                    .unwrap_or(job.created_at);
                let detail: String = job.detail.chars().take(512).collect();
                let line = format!("{date} [{}] {}", job.state, detail);
                Some((job.id, line))
            })
            .collect())
    }

    pub(crate) fn subscription_search_log(&self, id: &str) -> Result<String> {
        Ok(self
            .subscription_log_rows(id, 600)?
            .into_iter()
            .map(|(_, line)| line)
            .collect::<Vec<_>>()
            .join("\n"))
    }
}
