use crate::{models::*, AppError, Result};

pub fn matches(release: &Release, subscription: &Subscription) -> Result<bool> {
    subscription_matcher(subscription)?.matches(release)
}
pub(crate) fn subscription_matcher(subscription: &Subscription) -> Result<ReleaseMatcher<'_>> {
    ReleaseMatcher::new(
        subscription.text_match_mode,
        &subscription.required,
        &subscription.excluded,
        subscription.min_seeders,
        &subscription.quality,
    )
}
pub(crate) struct ReleaseMatcher<'a> {
    text: crate::filters::TextMatcher,
    min_seeders: u32,
    policy: &'a QualityPolicy,
}
impl<'a> ReleaseMatcher<'a> {
    pub fn new(
        mode: TextMatchMode,
        required: &str,
        excluded: &str,
        min_seeders: u32,
        policy: &'a QualityPolicy,
    ) -> Result<Self> {
        Ok(Self {
            text: crate::filters::TextMatcher::new(mode, required, excluded)?,
            min_seeders,
            policy,
        })
    }
    pub fn matches(&self, release: &Release) -> Result<bool> {
        let recognized = crate::recognize::recognize(&release.title);
        self.matches_recognized(release, &recognized)
    }
    pub(crate) fn matches_recognized(
        &self,
        release: &Release,
        recognized: &ReleaseRecognition,
    ) -> Result<bool> {
        Ok(self.text_matches(release)? && self.quality_matches(release, recognized))
    }
    pub(crate) fn text_matches(&self, release: &Release) -> Result<bool> {
        self.text.matches(release)
    }
    pub(crate) fn quality_matches(
        &self,
        release: &Release,
        recognized: &ReleaseRecognition,
    ) -> bool {
        let policy = self.policy;
        release.seeders >= self.min_seeders
            && (policy.min_resolution == 0 || recognized.resolution >= policy.min_resolution)
            && (policy.max_resolution == 0
                || (recognized.resolution > 0 && recognized.resolution <= policy.max_resolution))
            && (policy.sources.is_empty() || policy.sources.contains(&recognized.source))
    }
}

pub fn validate_subscription(value: &Subscription) -> Result<()> {
    value.media.require_tmdb()?;
    crate::downloads::connections::validate_selection(value.downloader_id.as_deref())?;
    crate::recognize::words::Words::new(&value.custom_words)?;
    crate::downloads::directory::validate(value.download_directory.as_deref())?;
    crate::filters::rules::validate_selection(&value.quality.rule_groups)?;
    crate::subscriptions::sources::validate(&value.source_policy, &value.source)?;
    crate::filters::TextMatcher::new(value.text_match_mode, &value.required, &value.excluded)?;
    if value.quality.full_season_upgrades
        && (!value.quality.allow_upgrades
            || value.media.kind != "tv"
            || value.season.is_none()
            || value.episode_policy == EpisodePolicy::Manual && value.end_episode.is_none())
    {
        return Err(AppError::new(
            "subscription_full_season_policy",
            "Complete-season upgrades require upgrades enabled, a TV season, and manual episode bounds or TMDB tracking.",
        ));
    }
    let resolutions = [0, 480, 576, 720, 1080, 2160, 4320];
    if value.query.trim().is_empty()
        || value.query.len() > 500
        || value.query.chars().any(char::is_control)
        || value
            .media
            .imdb_id
            .as_deref()
            .is_some_and(|id| !crate::search::valid_imdb_id(id))
        || value
            .interval_minutes
            .is_some_and(|v| !(5..=525600).contains(&v))
        || !["movie", "tv"].contains(&value.media.kind.as_str())
        || value.media.id == 0
        || (value.media.episode_group.is_some() && value.season.is_none())
        || (value.episode_policy == EpisodePolicy::Metadata
            && (value.media.kind != "tv" || value.season.is_none() || value.end_episode.is_some()))
        || value.start_episode == 0
        || value.start_episode > 999
        || value.season.is_some_and(|v| v > 99)
        || value
            .end_episode
            .is_some_and(|v| v < value.start_episode || v > 999)
        || !resolutions.contains(&value.quality.min_resolution)
        || !resolutions.contains(&value.quality.max_resolution)
        || !resolutions.contains(&value.quality.upgrade_until)
        || (value.quality.max_resolution > 0
            && value.quality.min_resolution > value.quality.max_resolution)
        || (value.quality.max_resolution > 0
            && value.quality.upgrade_until > value.quality.max_resolution)
        || value.media.aliases.len() > 40
        || value.media.aliases.iter().any(|name| {
            let trimmed = name.trim();
            trimmed.is_empty()
                || trimmed.chars().count() > 200
                || trimmed.chars().any(char::is_control)
        })
    {
        return Err(AppError::new(
            "subscription_policy",
            "Check the interval, season, episode range, and quality limits.",
        ));
    }
    Ok(())
}
pub(crate) fn matches_release_identity(
    media: &Media,
    release: &ReleaseRecognition,
    season_year: Option<u32>,
) -> bool {
    if release.season_conflict == Some(true)
        || release.tmdb_tv.is_some_and(|tv| tv != (media.kind == "tv"))
    {
        return false;
    }
    let imdb = media.imdb_id.as_ref().zip(release.imdb_id.as_ref());
    if imdb.is_some_and(|(expected, actual)| expected != actual) {
        return false;
    }
    if let Some(ids) = &release.tmdb_ids {
        return media.provider == MetadataProviderKind::Tmdb && ids.as_slice() == [media.id];
    }
    if imdb.is_some() {
        return true;
    }
    if !crate::recognize::matches_media_title(media, &release.title) {
        return false;
    }
    let catalog_year = media.year.parse::<u32>().ok();
    if media.kind == "movie" {
        // Festival and regional release dates may be one year apart.
        catalog_year.is_none_or(|year| release.year.is_some_and(|y| year.abs_diff(y) <= 1))
    } else {
        release.year.is_none_or(|year| {
            catalog_year.is_none_or(|premiere_year| premiere_year == year)
                || season_year == Some(year)
        })
    }
}

pub fn scope(
    subscription: &Subscription,
    release: &ReleaseRecognition,
) -> Option<AcquisitionScope> {
    scope_with_season_year(subscription, release, None)
}

pub(crate) fn aired_release_season(release: &ReleaseRecognition) -> Option<u32> {
    release
        .season
        .or_else(|| (!release.episodes.is_empty()).then_some(1))
}

pub(crate) fn scope_with_season_year(
    subscription: &Subscription,
    release: &ReleaseRecognition,
    season_year: Option<u32>,
) -> Option<AcquisitionScope> {
    if !matches_release_identity(&subscription.media, release, season_year) {
        return None;
    }
    if subscription.media.kind == "movie" {
        return (release.season.is_none() && release.episodes.is_empty())
            .then_some(AcquisitionScope::Movie);
    }
    let season = if subscription.media.episode_group.is_some() && subscription.season.is_none() {
        release.season?
    } else {
        aired_release_season(release)?
    };
    if subscription.season.is_some_and(|v| v != season) {
        return None;
    }
    if release.episodes.is_empty() {
        if let Some(end) = subscription.end_episode {
            return Some(AcquisitionScope::Episodes {
                season,
                episodes: (subscription.start_episode..=end).collect(),
            });
        }
        return (subscription.start_episode == 1
            || subscription.episode_policy == EpisodePolicy::Metadata)
            .then_some(AcquisitionScope::Season { season });
    }
    let outside = release.episodes.iter().any(|episode| {
        *episode < subscription.start_episode
            || subscription.end_episode.is_some_and(|end| *episode > end)
    });
    if outside {
        let episodes = if let Some(end) = subscription.end_episode {
            let episodes: Vec<u32> = (subscription.start_episode..=end).collect();
            if !episodes
                .iter()
                .all(|episode| release.episodes.contains(episode))
            {
                return None;
            }
            episodes
        } else {
            let mut episodes: Vec<u32> = release
                .episodes
                .iter()
                .copied()
                .filter(|episode| *episode >= subscription.start_episode)
                .collect();
            episodes.sort_unstable();
            episodes.dedup();
            if episodes.is_empty() {
                return None;
            }
            episodes
        };
        return Some(AcquisitionScope::Episodes { season, episodes });
    }
    Some(AcquisitionScope::Episodes {
        season,
        episodes: release.episodes.clone(),
    })
}

/// A season pack for an ongoing subscription that starts after episode 1.
/// The episode list comes from the torrent files, not the title.
pub(crate) fn open_ended_pack_floor(
    subscription: &Subscription,
    release: &ReleaseRecognition,
) -> Option<u32> {
    if subscription.media.kind != "tv"
        || subscription.episode_policy != EpisodePolicy::Manual
        || subscription.end_episode.is_some()
        || subscription.start_episode <= 1
        || !release.episodes.is_empty()
    {
        return None;
    }
    let season = release.season?;
    if subscription.season.is_some_and(|value| value != season) {
        return None;
    }
    matches_release_identity(&subscription.media, release, None)
        .then_some(subscription.start_episode)
}

fn targets(scope: &AcquisitionScope, sub: &Subscription) -> Vec<AcquisitionScope> {
    match (scope, sub.end_episode) {
        (AcquisitionScope::Episodes { season, episodes }, _) => episodes
            .iter()
            .map(|ep| AcquisitionScope::Episodes {
                season: *season,
                episodes: vec![*ep],
            })
            .collect(),
        (AcquisitionScope::Season { season }, Some(end)) => (sub.start_episode..=end)
            .map(|ep| AcquisitionScope::Episodes {
                season: *season,
                episodes: vec![ep],
            })
            .collect(),
        (other, _) => vec![other.clone()],
    }
}
pub(crate) fn covers(existing: &AcquisitionScope, target: &AcquisitionScope) -> bool {
    match (existing, target) {
        (AcquisitionScope::Legacy, _) | (AcquisitionScope::Movie, AcquisitionScope::Movie) => true,
        (
            AcquisitionScope::Season { season: a },
            AcquisitionScope::Season { season: b } | AcquisitionScope::Episodes { season: b, .. },
        ) => a == b,
        (
            AcquisitionScope::Episodes {
                season: a,
                episodes: eps,
            },
            AcquisitionScope::Episodes {
                season: b,
                episodes: targets,
            },
        ) => a == b && targets.iter().all(|v| eps.contains(v)),
        _ => false,
    }
}
fn overlap(a: &AcquisitionScope, b: &AcquisitionScope) -> bool {
    match (a, b) {
        (AcquisitionScope::Legacy, _) | (_, AcquisitionScope::Legacy) => true,
        (
            AcquisitionScope::Episodes {
                season: a,
                episodes: ea,
            },
            AcquisitionScope::Episodes {
                season: b,
                episodes: eb,
            },
        ) => a == b && ea.iter().any(|v| eb.contains(v)),
        _ => covers(a, b) || covers(b, a),
    }
}
pub(crate) fn relevant_acquisition(sub: &Subscription, record: &SubscriptionAcquisition) -> bool {
    record.episode_group == sub.media.episode_group
        && (record.subscription_id == sub.id
            || (record.media_id == sub.media.id && record.media_kind == sub.media.kind))
}
pub fn eligible(
    sub: &Subscription,
    recognized: &ReleaseRecognition,
    scope: &AcquisitionScope,
    records: &[SubscriptionAcquisition],
) -> bool {
    eligible_scope(sub, recognized, scope, records).is_some()
}

pub(crate) fn eligible_scope(
    sub: &Subscription,
    recognized: &ReleaseRecognition,
    scope: &AcquisitionScope,
    records: &[SubscriptionAcquisition],
) -> Option<AcquisitionScope> {
    if pending_overlap(sub, scope, records) {
        return None;
    }
    let relevant: Vec<_> = records
        .iter()
        .filter(|a| relevant_acquisition(sub, a))
        .collect();
    let targets = targets(scope, sub);
    // A pack must not reduce the quality of an episode already covered by a better version.
    if sub.quality.full_season_upgrades
        && targets.iter().any(|target| {
            relevant.iter().any(|old| {
                old.state == AcquisitionState::Submitted
                    && covers(&old.scope, target)
                    && (crate::recognize::quality_score(&old.recognition)
                        > crate::recognize::quality_score(recognized)
                        || crate::filters::rules::compare(&old.recognition, recognized).is_gt())
            })
        })
    {
        return None;
    }
    let mut eligible = targets.into_iter().filter(|target| {
        let existing: Vec<_> = relevant
            .iter()
            .filter(|a| a.state == AcquisitionState::Submitted && covers(&a.scope, target))
            .collect();
        existing.is_empty()
            || (sub.quality.allow_upgrades
                && existing.iter().all(|old| {
                    (sub.quality.upgrade_until == 0
                        || old.recognition.resolution < sub.quality.upgrade_until)
                        && crate::filters::rules::compare(recognized, &old.recognition).is_gt()
                }))
    });
    let first = eligible.next()?;
    if sub.quality.full_season_upgrades {
        return Some(scope.clone());
    }
    match first {
        AcquisitionScope::Episodes {
            season,
            mut episodes,
        } => {
            for target in eligible {
                if let AcquisitionScope::Episodes {
                    episodes: needed, ..
                } = target
                {
                    episodes.extend(needed);
                }
            }
            Some(AcquisitionScope::Episodes { season, episodes })
        }
        whole => Some(whole),
    }
}
pub(crate) fn pending_overlap(
    sub: &Subscription,
    scope: &AcquisitionScope,
    records: &[SubscriptionAcquisition],
) -> bool {
    records.iter().any(|record| {
        relevant_acquisition(sub, record)
            && matches!(
                record.state,
                AcquisitionState::Pending | AcquisitionState::Uncertain
            )
            && overlap(&record.scope, scope)
    })
}
pub fn subscription_done(sub: &Subscription, records: &[SubscriptionAcquisition]) -> bool {
    let records: Vec<_> = records
        .iter()
        .filter(|a| relevant_acquisition(sub, a))
        .cloned()
        .collect();
    if records.iter().any(|a| {
        a.scope == AcquisitionScope::Legacy
            && matches!(
                a.state,
                AcquisitionState::Submitted
                    | AcquisitionState::Uncertain
                    | AcquisitionState::Pending
            )
    }) {
        return true;
    }
    if sub.quality.allow_upgrades && sub.quality.upgrade_until == 0 {
        return false;
    }
    let scope = if sub.media.kind == "movie" {
        AcquisitionScope::Movie
    } else if let (Some(season), Some(_)) = (sub.season, sub.end_episode) {
        AcquisitionScope::Season { season }
    } else {
        return false;
    };
    targets(&scope, sub).iter().all(|target| {
        records.iter().any(|a| {
            a.state == AcquisitionState::Submitted
                && covers(&a.scope, target)
                && (!sub.quality.allow_upgrades
                    || a.recognition.resolution >= sub.quality.upgrade_until)
        })
    })
}
pub fn due(
    subscription: &Subscription,
    default_interval_hours: u32,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    subscription.enabled
        && subscription
            .last_run
            .as_ref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|last| {
                now.signed_duration_since(last).num_minutes()
                    >= i64::from(
                        subscription
                            .interval_minutes
                            .unwrap_or(default_interval_hours.clamp(1, 8760) * 60),
                    )
            })
            .unwrap_or(true)
}
pub fn validate_workflow(workflow: &Workflow) -> Result<()> {
    crate::workflows::normalized(workflow.clone()).map(|_| ())
}
