//! Cached movie/episode calendars never submit downloads or change subscription bounds.
use crate::{
    automation,
    db::write_document,
    media_server::EpisodeCoordinates,
    models::*,
    service::{lock, now},
    AppError, Engine, Result,
};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

const PAGE_SIZE: usize = 50;
const MAX_EPISODES: usize = 5000;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CalendarSnapshot {
    pub subscription_id: String,
    pub episodes: Vec<SubscriptionCalendarEpisode>,
    pub release_date: Option<String>,
    pub runtime_minutes: Option<u32>,
    pub refreshed_at: Option<String>,
    pub attempted_at: String,
    pub error_code: Option<String>,
    pub language: String,
    #[serde(default, skip_serializing_if = "EpisodeCoordinates::is_empty")]
    episode_coordinates: EpisodeCoordinates,
}
fn clip(value: &str) -> String {
    value.chars().take(400).collect()
}
impl CalendarSnapshot {
    fn empty(sub: &Subscription, language: &str) -> Self {
        Self {
            subscription_id: sub.id.clone(),
            episodes: vec![],
            release_date: None,
            runtime_minutes: None,
            refreshed_at: None,
            attempted_at: now(),
            error_code: None,
            language: language.into(),
            episode_coordinates: EpisodeCoordinates::new(),
        }
    }
    pub(crate) fn from_ordered(
        sub: &Subscription,
        season: &crate::episode_groups::service::OrderedSeason,
        language: &str,
    ) -> Self {
        let episode_coordinates = if sub.media.episode_group.is_some() {
            season
                .episodes
                .iter()
                .map(|ep| (ep.id, (ep.season, ep.episode)))
                .collect()
        } else {
            EpisodeCoordinates::new()
        };
        Self {
            episodes: season
                .episodes
                .iter()
                .map(|ep| SubscriptionCalendarEpisode {
                    season: ep.season,
                    episode: ep.episode,
                    title: clip(&ep.title),
                    air_date: (!ep.air_date.is_empty()).then(|| ep.air_date.clone()),
                    runtime_minutes: ep.runtime_minutes,
                })
                .collect(),
            refreshed_at: Some(now()),
            episode_coordinates,
            ..Self::empty(sub, language)
        }
    }
}
fn recent(value: Option<&str>, minutes: i64) -> bool {
    value
        .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
        .is_some_and(|v| (0..minutes).contains(&Utc::now().signed_duration_since(v).num_minutes()))
}
fn parse_date(value: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").ok().filter(|v| v.to_string() == value && (1870..=2200).contains(&v.year()))
        .ok_or_else(|| AppError::new("calendar_date", "Enter valid dates between 1870 and 2200, with an inclusive range of at most 93 days."))
}
pub(crate) fn validate_snapshot(snapshot: &CalendarSnapshot) -> Result<()> {
    if snapshot.episodes.len() > MAX_EPISODES {
        return Err(AppError::new("calendar_limit", "This subscription has more than 5000 episodes. Follow individual seasons to refresh its calendar."));
    }
    let mut seen = BTreeSet::new();
    for ep in &snapshot.episodes {
        if ep.season > 99
            || !(1..=999).contains(&ep.episode)
            || !seen.insert((ep.season, ep.episode))
        {
            return Err(AppError::new(
                "invalid_data",
                "Invalid calendar episode scope.",
            ));
        }
        if let Some(date) = &ep.air_date {
            parse_date(date)?;
        }
    }
    if snapshot
        .episode_coordinates
        .iter()
        .any(|(id, coordinates)| *id == 0 || !seen.contains(coordinates))
    {
        return Err(AppError::new(
            "invalid_data",
            "Invalid calendar episode scope.",
        ));
    }
    if let Some(date) = &snapshot.release_date {
        parse_date(date)?;
    }
    Ok(())
}
fn stopped(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(AppError::new(
            "cancelled",
            "Calendar refresh cancelled. Previously refreshed titles are preserved.",
        ))
    } else {
        Ok(())
    }
}

impl Engine {
    fn calendar_snapshot(
        &self,
        sub: &Subscription,
        language: &str,
    ) -> Result<Option<CalendarSnapshot>> {
        let mut saved = self
            .db
            .get::<CalendarSnapshot>("subscription_calendar", &sub.id)?;
        if let Some(metadata) = self.subscription_metadata(sub)? {
            if saved.is_none() {
                saved = Some(CalendarSnapshot {
                    episodes: metadata
                        .episodes
                        .iter()
                        .map(|ep| SubscriptionCalendarEpisode {
                            season: sub.season.unwrap_or_default(),
                            episode: ep.episode,
                            title: String::new(),
                            air_date: ep.air_date.clone(),
                            runtime_minutes: None,
                        })
                        .collect(),
                    refreshed_at: metadata.refreshed_at.clone(),
                    attempted_at: metadata.attempted_at.clone(),
                    // Older catalogs did not record a language. Request a rich refresh.
                    language: String::new(),
                    ..CalendarSnapshot::empty(sub, language)
                });
            }
            if let Some(saved) = &mut saved {
                saved.error_code = metadata.error_code;
                saved.attempted_at = metadata.attempted_at;
            }
        }
        Ok(saved)
    }
    fn commit_calendar_snapshot(
        &self,
        sub: &Subscription,
        snapshot: &CalendarSnapshot,
    ) -> Result<()> {
        self.db.write_once(|tx| {
            let latest = tx.get::<Subscription>("subscriptions", &sub.id)?;
            if !latest.is_some_and(|v| v.revision == sub.revision) {
                return Err(AppError::new(
                    "subscription_changed",
                    "The subscription changed during calendar refresh.",
                ));
            }
            write_document(tx, "subscription_calendar", &sub.id, snapshot)?;
            Ok(())
        })
    }
    async fn refresh_calendar_title(&self, sub: &Subscription, flag: &AtomicBool) -> Result<()> {
        automation::validate_subscription(sub)?;
        stopped(flag)?;
        if sub.episode_policy == EpisodePolicy::Metadata {
            return self.refresh_episode_catalog(sub, flag).await.map(|_| ());
        }
        let language = self.settings()?.language;
        let mut saved = self
            .calendar_snapshot(sub, &language)?
            .unwrap_or_else(|| CalendarSnapshot::empty(sub, &language));
        let result = async {
            let provider = self.metadata_provider_for(MetadataProviderKind::Tmdb)?;
            let mut snapshot = CalendarSnapshot::empty(sub, &language);
            if sub.media.kind == "movie" {
                let details = provider
                    .rich_details(sub.media.id, "movie", &language)
                    .await?;
                snapshot.release_date =
                    (!details.release_date.is_empty()).then_some(details.release_date);
                snapshot.runtime_minutes = details.runtime_minutes;
            } else {
                let seasons = if let Some(season) = sub.season {
                    vec![season]
                } else {
                    provider
                        .rich_details(sub.media.id, "tv", &language)
                        .await?
                        .seasons
                        .into_iter()
                        .map(|v| v.season)
                        .collect()
                };
                for season in seasons {
                    stopped(flag)?;
                    let value = self.ordered_season(&sub.media, season, &language).await?;
                    let season = CalendarSnapshot::from_ordered(sub, &value, &language);
                    snapshot.episodes.extend(season.episodes);
                    snapshot
                        .episode_coordinates
                        .extend(season.episode_coordinates);
                    if snapshot.episodes.len() > MAX_EPISODES {
                        break;
                    }
                }
            }
            validate_snapshot(&snapshot)?;
            snapshot.refreshed_at = Some(now());
            Ok(snapshot)
        };
        let result: Result<CalendarSnapshot> = tokio::select! { biased;
            _ = crate::subscriptions::progress::cancellation(flag) => return stopped(flag),
            value = result => value,
        };
        stopped(flag)?;
        match &result {
            Ok(snapshot) => saved = snapshot.clone(),
            Err(error) => saved.error_code = Some(error.code.clone()),
        }
        saved.attempted_at = now();
        self.commit_calendar_snapshot(sub, &saved)?;
        self.emit("subscriptions", "Subscription calendar refreshed");
        result.map(|_| ())
    }
    pub fn start_calendar_refresh(self: &Arc<Self>, key: Option<&str>) -> Result<Job> {
        let subscriptions: Vec<_> = self
            .subscriptions()?
            .into_iter()
            .filter(|v| key.is_none_or(|key| key == v.id))
            .collect();
        if subscriptions.is_empty() {
            return Err(AppError::new("not_found", "No matching subscriptions."));
        }
        let permit = self
            .automation_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let job = self.job(
            "subscription_calendar",
            if subscriptions.len() == 1 {
                &subscriptions[0].media.title
            } else {
                "Subscription calendar"
            },
        )?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let background_job = job.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let mut result = Ok(());
            for sub in subscriptions {
                if let Err(error) = engine.refresh_calendar_title(&sub, &flag).await {
                    let stop = error.code == "cancelled";
                    result = Err(error);
                    if stop {
                        break;
                    }
                }
            }
            if let Err(error) = stopped(&flag) {
                result = Err(error);
            }
            let _ = lock(&engine.cancellations).map(|mut values| values.remove(&background_job.id));
            if let Err(error) = engine.finish(background_job, &result) {
                tracing::warn!(code=%error.code, "Calendar job result could not be saved");
            }
            engine.emit("subscriptions", "Calendar refresh finished");
        });
        Ok(job)
    }
    pub async fn subscription_calendar(
        &self,
        request: &SubscriptionCalendarRequest,
    ) -> Result<SubscriptionCalendarPage> {
        let start = parse_date(&request.start)?;
        let end = parse_date(&request.end)?;
        if end < start
            || (end - start).num_days() > 92
            || request.page == 0
            || request
                .media_kind
                .as_ref()
                .is_some_and(|v| !["movie", "tv"].contains(&v.as_str()))
        {
            return Err(AppError::new(
                "calendar_date",
                "Select a valid date range, media filter and page.",
            ));
        }
        let language = self.settings()?.language;
        let mut items = Vec::new();
        let mut issues = Vec::new();
        let mut undated = 0;
        let mut refresh_needed = false;
        for sub in self.subscriptions()?.into_iter().filter(|v| {
            (request.include_paused || v.enabled)
                && request
                    .subscription_id
                    .as_ref()
                    .is_none_or(|key| key == &v.id)
                && request
                    .media_kind
                    .as_ref()
                    .is_none_or(|kind| kind == &v.media.kind)
        }) {
            let Some(snapshot) = self.calendar_snapshot(&sub, &language)? else {
                issues.push(SubscriptionCalendarIssue {
                    subscription_id: sub.id,
                    title: sub.media.title,
                    code: "calendar_missing".into(),
                    attempted_at: None,
                });
                refresh_needed = true;
                continue;
            };
            if let Err(error) = validate_snapshot(&snapshot) {
                issues.push(SubscriptionCalendarIssue {
                    subscription_id: sub.id,
                    title: sub.media.title,
                    code: error.code,
                    attempted_at: Some(snapshot.attempted_at),
                });
                refresh_needed = true;
                continue;
            }
            let stale =
                !recent(snapshot.refreshed_at.as_deref(), 24 * 60) || snapshot.error_code.is_some();
            refresh_needed |= (snapshot.language != language
                || !recent(snapshot.refreshed_at.as_deref(), 60)
                || (sub.media.episode_group.is_some()
                    && !snapshot.episodes.is_empty()
                    && snapshot.episode_coordinates.is_empty()))
                && !snapshot
                    .error_code
                    .as_ref()
                    .is_some_and(|_| recent(Some(&snapshot.attempted_at), 5));
            let mut issue_codes = BTreeSet::new();
            if let Some(code) = &snapshot.error_code {
                issue_codes.insert(code.clone());
            }
            if snapshot.refreshed_at.is_none() {
                issue_codes.insert("calendar_missing".into());
            } else if !recent(snapshot.refreshed_at.as_deref(), 24 * 60) {
                issue_codes.insert("calendar_stale".into());
            }
            let coverage =
                match self.cached_server_acquisitions(&sub, &snapshot.episode_coordinates) {
                    Ok(records) => {
                        self.acquisition_coverage_with_server_records(&sub, records)
                            .await
                    }
                    Err(error) => Err(error),
                };
            if let Err(error) = &coverage {
                issue_codes.insert(error.code.clone());
            }
            let records = coverage.as_ref().map(Vec::as_slice).unwrap_or_default();
            let mut groups: BTreeMap<(String, Option<u32>), Vec<SubscriptionCalendarEpisode>> =
                BTreeMap::new();
            if sub.media.kind == "movie" {
                if let Some(date) = &snapshot.release_date {
                    if date >= &request.start && date <= &request.end {
                        groups.insert((date.clone(), None), vec![]);
                    }
                } else {
                    undated += 1;
                }
            } else {
                for ep in snapshot.episodes.iter().filter(|ep| {
                    sub.season.is_none_or(|s| s == ep.season)
                        && ep.episode >= sub.start_episode
                        && sub.end_episode.is_none_or(|end| ep.episode <= end)
                }) {
                    if let Some(date) = &ep.air_date {
                        if date >= &request.start && date <= &request.end {
                            groups
                                .entry((date.clone(), Some(ep.season)))
                                .or_default()
                                .push(ep.clone());
                        }
                    } else {
                        undated += 1;
                    }
                }
            }
            for ((date, season), mut episodes) in groups {
                episodes.sort_by_key(|v| v.episode);
                let targets: Vec<_> = if let Some(season) = season {
                    episodes
                        .iter()
                        .map(|v| AcquisitionScope::Episodes {
                            season,
                            episodes: vec![v.episode],
                        })
                        .collect()
                } else {
                    vec![AcquisitionScope::Movie]
                };
                let mut acquired = 0;
                let mut available = 0;
                let mut upgrades = 0;
                let mut needs_review = false;
                for target in &targets {
                    let matched: Vec<_> = records
                        .iter()
                        .filter(|v| {
                            automation::relevant_acquisition(&sub, v)
                                && automation::covers(&v.scope, target)
                        })
                        .collect();
                    needs_review |= matched.iter().any(|v| {
                        matches!(
                            v.state,
                            AcquisitionState::Pending | AcquisitionState::Uncertain
                        ) || v.scope == AcquisitionScope::Legacy
                    });
                    let accepted: Vec<_> = matched
                        .into_iter()
                        .filter(|v| {
                            v.state == AcquisitionState::Submitted
                                && v.scope != AcquisitionScope::Legacy
                        })
                        .collect();
                    acquired += u32::from(!accepted.is_empty());
                    available += u32::from(
                        accepted
                            .iter()
                            .any(|v| v.id.starts_with("library:") || v.id.starts_with("server:")),
                    );
                    upgrades += u32::from(
                        !accepted.is_empty()
                            && sub.quality.allow_upgrades
                            && (sub.quality.upgrade_until == 0
                                || !accepted.iter().any(|v| {
                                    v.recognition.resolution >= sub.quality.upgrade_until
                                })),
                    );
                }
                let availability = if coverage.is_err() {
                    CalendarAvailability::Unknown
                } else if available == targets.len() as u32 {
                    CalendarAvailability::Available
                } else if available > 0 {
                    CalendarAvailability::Partial
                } else {
                    CalendarAvailability::Missing
                };
                let runtime_minutes = if episodes.is_empty() {
                    snapshot.runtime_minutes
                } else {
                    episodes
                        .iter()
                        .map(|ep| ep.runtime_minutes)
                        .try_fold(0u32, |sum, value| sum.checked_add(value?))
                };
                items.push(SubscriptionCalendarEvent {
                    id: format!(
                        "{}:{}:{date}",
                        sub.id,
                        season
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "movie".into())
                    ),
                    subscription_id: sub.id.clone(),
                    media: sub.media.clone(),
                    enabled: sub.enabled,
                    date,
                    season,
                    episodes,
                    runtime_minutes,
                    acquired,
                    available,
                    upgrades,
                    availability,
                    needs_review,
                    stale,
                    snapshot_at: snapshot.refreshed_at.clone(),
                });
            }
            issues.extend(
                issue_codes
                    .into_iter()
                    .map(|code| SubscriptionCalendarIssue {
                        subscription_id: sub.id.clone(),
                        title: sub.media.title.clone(),
                        code,
                        attempted_at: Some(snapshot.attempted_at.clone()),
                    }),
            );
        }
        items.sort_by(|a, b| {
            a.date
                .cmp(&b.date)
                .then_with(|| {
                    a.media
                        .title
                        .to_lowercase()
                        .cmp(&b.media.title.to_lowercase())
                })
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut days: BTreeMap<String, SubscriptionCalendarDay> = BTreeMap::new();
        for event in &items {
            let day = days
                .entry(event.date.clone())
                .or_insert_with(|| SubscriptionCalendarDay {
                    date: event.date.clone(),
                    events: 0,
                    releases: 0,
                    titles: vec![],
                });
            day.events += 1;
            day.releases += event.episodes.len().max(1) as u32;
            if day.titles.len() < 2 && !day.titles.contains(&event.media.title) {
                day.titles.push(clip(&event.media.title));
            }
        }
        let total = items.len() as u32;
        let pages = items.len().div_ceil(PAGE_SIZE) as u32;
        let page = request.page.min(pages.max(1));
        let items = items
            .into_iter()
            .skip((page as usize - 1) * PAGE_SIZE)
            .take(PAGE_SIZE)
            .collect();
        Ok(SubscriptionCalendarPage {
            items,
            days: days.into_values().collect(),
            issues,
            undated,
            total,
            page,
            pages,
            today: Utc::now().date_naive().to_string(),
            refresh_needed,
        })
    }
}
