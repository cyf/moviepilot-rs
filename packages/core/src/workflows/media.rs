//! Media workflow actions use the same catalog/subscription services as interactive actions.
use crate::subscriptions::activity::{record_change, SubscriptionChangeKind};
use crate::{automation, catalog, db::write_document, models::*, AppError, Engine, Result};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::atomic::{AtomicBool, Ordering},
};

fn invalid() -> AppError {
    AppError::new("workflow_media", "Check media identities, rating/year filters, fetch limits (1–5 pages, 1–100 items) and subscription policy.")
}
fn check_cancelled(cancelled: &AtomicBool) -> Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        Err(AppError::new(
            "cancelled",
            "Workflow stopped before publishing media results.",
        ))
    } else {
        Ok(())
    }
}
async fn cancellation(cancelled: &AtomicBool) {
    while !cancelled.load(Ordering::Relaxed) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
pub(super) fn validate_medias(medias: &[Media]) -> Result<()> {
    if medias.len() > 100
        || medias.iter().any(|media| {
            media.id == 0
                || !["movie", "tv"].contains(&media.kind.as_str())
                || crate::episode_groups::validate_selection(media.episode_group.as_deref())
                    .is_err()
                || (media.episode_group.is_some()
                    && (media.kind != "tv" || media.provider != MetadataProviderKind::Tmdb))
                || media.title.trim().is_empty()
                || !(0.0..=10.0).contains(&media.rating)
                || media
                    .imdb_id
                    .as_deref()
                    .is_some_and(|id| !crate::search::valid_imdb_id(id))
                || (!media.year.is_empty()
                    && !media
                        .year
                        .parse::<u32>()
                        .is_ok_and(|year| (1870..=2200).contains(&year)))
        })
    {
        return Err(invalid());
    }
    super::expressions::check_output(&serde_json::to_value(medias)?).map_err(|_| invalid())
}
pub(super) fn subscription(media: &Media, policy: &WorkflowSubscriptionPolicy) -> Subscription {
    scoped_subscription(media, policy, policy.season)
}
fn scoped_subscription(
    media: &Media,
    policy: &WorkflowSubscriptionPolicy,
    season: Option<u32>,
) -> Subscription {
    let tv = media.kind == "tv";
    let season = if tv { season } else { None };
    let mut media = media.clone();
    media.episode_order_revision = None;
    Subscription {
        search_imdb: policy.search_imdb,
        category_id: policy.category_id.clone(),
        downloader_id: policy.downloader_id.clone(),
        download_directory: policy.download_directory.clone(),
        custom_words: policy.custom_words.clone(),
        revision: crate::service::id(),
        id: media.subscription_key(season),
        media: media.clone(),
        query: media.title.clone(),
        min_seeders: policy.min_seeders,
        required: policy.required.clone(),
        excluded: policy.excluded.clone(),
        text_match_mode: policy.text_match_mode,
        interval_minutes: policy.interval_minutes,
        enabled: policy.enabled,
        last_run: None,
        completion_policy: policy.completion_policy,
        source: policy.source.clone(),
        source_policy: policy.source_policy.clone(),
        season,
        start_episode: if tv { policy.start_episode } else { 1 },
        end_episode: if tv { policy.end_episode } else { None },
        follow_new_seasons: false,
        quality: QualityPolicy {
            full_season_upgrades: tv && policy.quality.full_season_upgrades,
            ..policy.quality.clone()
        },
        episode_policy: if tv {
            policy.episode_policy
        } else {
            EpisodePolicy::Manual
        },
    }
}
pub(super) fn validate(action: &WorkflowAction) -> Result<()> {
    match action {
        WorkflowAction::FetchMedia {
            request,
            max_pages,
            max_items,
        } => {
            catalog::validate(request)?;
            if !(1..=5).contains(max_pages) || !(1..=100).contains(max_items) {
                return Err(invalid());
            }
        }
        WorkflowAction::FetchMediaCharts { charts } => {
            if !(2..=13).contains(&charts.len())
                || charts.iter().collect::<HashSet<_>>().len() != charts.len()
            {
                return Err(invalid());
            }
            for chart in charts {
                super::upstream::chart_request(chart)?;
            }
        }
        WorkflowAction::FilterMedia { medias, filter } => {
            validate_medias(medias)?;
            if filter
                .kind
                .as_ref()
                .is_some_and(|kind| !["movie", "tv"].contains(&kind.as_str()))
                || filter
                    .min_rating
                    .is_some_and(|rating| !(0.0..=10.0).contains(&rating))
                || filter
                    .year
                    .is_some_and(|year| !(1870..=2200).contains(&year))
            {
                return Err(invalid());
            }
        }
        WorkflowAction::AddSubscriptions { medias, policy } => {
            validate_medias(medias)?;
            if policy.required.len() > 4000 || policy.excluded.len() > 4000 {
                return Err(invalid());
            }
            // Validate even an empty batch and validate the TV bounds independently of movie input.
            let sample = Media {
                episode_group: None,
                episode_order_revision: None,
                provider: Default::default(),
                imdb_id: None,
                facts: Default::default(),
                original_language: None,
                id: 1,
                kind: "tv".into(),
                title: "Policy".into(),
                original_title: String::new(),
                aliases: Vec::new(),
                year: String::new(),
                overview: String::new(),
                poster: None,
                backdrop: None,
                rating: 0.0,
            };
            automation::validate_subscription(&subscription(&sample, policy))?;
        }
        _ => {}
    }
    Ok(())
}
pub(super) fn filter(
    medias: &[Media],
    filter: &WorkflowMediaFilter,
    cancelled: &AtomicBool,
) -> Result<Value> {
    let mut seen = HashSet::new();
    let mut selected = Vec::new();
    for media in medias {
        check_cancelled(cancelled)?;
        if filter.kind.as_ref().is_none_or(|kind| kind == &media.kind)
            && filter
                .min_rating
                .is_none_or(|rating| media.rating >= rating)
            && filter
                .year
                .is_none_or(|year| media.year == year.to_string())
            && seen.insert((
                media.provider,
                media.kind.as_str(),
                media.id,
                media.episode_group.as_deref(),
            ))
        {
            selected.push(media);
        }
    }
    Ok(json!({"count":selected.len(),"input_count":medias.len(),"medias":selected}))
}
impl Engine {
    pub(crate) async fn subscribe_collection(
        &self,
        id: u32,
        movie_ids: Vec<u32>,
    ) -> Result<WorkflowSubscriptionResult> {
        use crate::providers::CatalogProvider;

        crate::catalog::collections::validate_id(id)?;
        let selection: HashSet<_> = movie_ids.iter().copied().collect();
        if selection.is_empty()
            || movie_ids.len() > 1000
            || selection.len() != movie_ids.len()
            || selection.contains(&0)
        {
            return Err(AppError::new(
                "validation",
                "Select up to 1,000 distinct movies from the collection.",
            ));
        }
        let collection = self
            .tmdb()?
            .collection(id, &self.settings()?.language)
            .await?;
        let movies: Vec<_> = collection
            .movies
            .into_iter()
            .filter(|movie| selection.contains(&movie.id))
            .collect();
        if movies.len() != selection.len() {
            return Err(AppError::new(
                "source_changed",
                "The collection changed. Open it again before subscribing.",
            ));
        }
        self.add_workflow_subscriptions(
            &movies,
            &WorkflowSubscriptionPolicy {
                enabled: false,
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .await
    }

    pub(super) async fn fetch_workflow_charts(
        &self,
        charts: &[String],
        cancelled: &AtomicBool,
    ) -> Result<Value> {
        let mut medias = Vec::new();
        let mut seen = HashSet::new();
        let mut truncated = false;
        for chart in charts {
            check_cancelled(cancelled)?;
            let request = super::upstream::chart_request(chart)?;
            let result = tokio::select! {
                result = self.browse_catalog(&request) => result?,
                _ = cancellation(cancelled) => return Err(AppError::new("cancelled", "Media fetch cancelled.")),
            };
            truncated |= result.page < result.total_pages;
            for media in result.items {
                if !seen.insert((media.provider, media.kind.clone(), media.id)) {
                    continue;
                }
                if medias.len() == 100 {
                    truncated = true;
                    break;
                }
                medias.push(media);
            }
            if medias.len() == 100 {
                truncated = true;
                break;
            }
        }
        check_cancelled(cancelled)?;
        validate_medias(&medias)?;
        Ok(json!({"medias": medias, "count": medias.len(), "truncated": truncated}))
    }

    pub(super) async fn fetch_workflow_media(
        &self,
        request: &BrowseRequest,
        max_pages: u32,
        max_items: u32,
        cancelled: &AtomicBool,
    ) -> Result<Value> {
        let mut request = request.clone();
        let mut seen = HashSet::new();
        let mut medias = Vec::new();
        let mut pages_read = 0;
        let mut has_more = false;
        let mut total_results = 0;
        for _ in 0..max_pages {
            check_cancelled(cancelled)?;
            let result = tokio::select! {
                result = self.browse_catalog(&request) => result?,
                _ = cancellation(cancelled) => return Err(AppError::new("cancelled", "Media fetch cancelled.")),
            };
            check_cancelled(cancelled)?;
            pages_read += 1;
            total_results = result.total_results;
            has_more = result.page < result.total_pages;
            for media in result.items {
                if !seen.insert((media.kind.clone(), media.id)) {
                    continue;
                }
                if medias.len() == max_items as usize {
                    has_more = true;
                    break;
                }
                medias.push(media);
            }
            if !has_more || medias.len() == max_items as usize || request.page == 500 {
                break;
            }
            request.page += 1;
        }
        validate_medias(&medias)?;
        Ok(
            json!({"medias":medias,"count":medias.len(),"pages_read":pages_read,"last_page":request.page,"total_results":total_results,"truncated":has_more}),
        )
    }
    pub(super) async fn add_workflow_subscriptions(
        &self,
        medias: &[Media],
        policy: &WorkflowSubscriptionPolicy,
        cancelled: &AtomicBool,
    ) -> Result<WorkflowSubscriptionResult> {
        check_cancelled(cancelled)?;
        let mut resolved = Vec::with_capacity(medias.len());
        let mut unresolved = Vec::new();
        for media in medias {
            check_cancelled(cancelled)?;
            if media.provider == MetadataProviderKind::Tmdb {
                resolved.push(subscription(media, policy));
                continue;
            }
            let matches = tokio::select! {
                result = self.find_tmdb_identity(media) => result?,
                _ = cancellation(cancelled) => return Err(AppError::new("cancelled", "Media matching cancelled.")),
            };
            let [matched] = matches.as_slice() else {
                unresolved.push(media.clone());
                continue;
            };
            let mut season = policy.season;
            if season.is_none() && media.kind == "tv" {
                let recognition = crate::recognize::recognize(&media.title);
                if recognition.season_conflict == Some(true) {
                    unresolved.push(media.clone());
                    continue;
                }
                if let Some(number) = recognition.season {
                    let language = self.settings()?.language;
                    tokio::select! {
                        result = self.ordered_season(matched, number, &language) => { result?; }
                        _ = cancellation(cancelled) => return Err(AppError::new("cancelled", "Media matching cancelled.")),
                    }
                    season = Some(number);
                }
            }
            resolved.push(scoped_subscription(matched, policy, season));
        }
        if resolved.is_empty() {
            if let Some(media) = unresolved.first() {
                return Err(AppError::new(
                    "workflow_media",
                    format!("Review the TMDB title and season for {}.", media.title),
                ));
            }
        }
        self.release_rules(&policy.quality.rule_groups)?;
        if policy.enabled && policy.downloader_id.is_some() {
            self.resolve_downloader(policy.downloader_id.as_deref())?;
        }
        // Resolve references before taking the database mutex for the batch transaction.
        for value in &resolved {
            self.validate_category(policy.category_id.as_deref(), &value.media.kind)?;
        }
        let mut seen = HashSet::new();
        let mut result = WorkflowSubscriptionResult {
            created: 0,
            existing: 0,
            duplicates: 0,
            completed: 0,
            subscription_ids: vec![],
            history_ids: vec![],
            unresolved: (!unresolved.is_empty()).then_some(unresolved),
        };
        self.db.write_once(|tx| {
            let mut subscriptions = tx.list::<Subscription>("subscriptions")?;
            let history = tx.list::<SubscriptionHistory>("subscription_history")?;
            for value in resolved {
                check_cancelled(cancelled)?;
                let media = &value.media;
                automation::validate_subscription(&value)?;
                if !seen.insert(value.id.clone()) {
                    result.duplicates += 1;
                    continue;
                }
                let existing = subscriptions.iter().find(|previous| {
                    previous.id == value.id
                        || (previous.media.kind == media.kind
                            && previous.media.id == media.id
                            && (media.kind == "movie" || previous.season == value.season)
                            && previous.media.episode_group == media.episode_group)
                });
                if let Some(previous) = existing {
                    if previous.media.id != media.id
                        || previous.media.kind != media.kind
                        || previous.season != value.season
                        || !previous.media.same_episode_order(media)
                    {
                        return Err(AppError::new(
                            "subscription_identity",
                            "An existing subscription has a different identity.",
                        ));
                    }
                    result.existing += 1;
                    result.subscription_ids.push(previous.id.clone());
                } else {
                    // Scheduled creation must not reopen an archived scope every cycle.
                    let completed = history
                        .iter()
                        .filter(|record| {
                            record.subscription.media.kind == media.kind
                                && record.subscription.media.id == media.id
                                && (media.kind == "movie"
                                    || record.subscription.season == value.season)
                                && record.subscription.media.episode_group == media.episode_group
                        })
                        .max_by(|a, b| a.completed_at.cmp(&b.completed_at).then(a.id.cmp(&b.id)));
                    if let Some(record) = completed {
                        result.completed += 1;
                        result.history_ids.push(record.id.clone());
                        continue;
                    }
                    write_document(tx, "subscriptions", &value.id, &value)?;
                    record_change(tx, &value.id, SubscriptionChangeKind::Created)?;
                    subscriptions.push(value.clone());
                    result.created += 1;
                    result.subscription_ids.push(value.id);
                }
            }
            check_cancelled(cancelled)?;
            Ok(())
        })?;
        self.import_legacy_acquisitions()?;
        self.import_download_tasks()?;
        if result.created > 0 {
            self.emit("subscriptions", "Subscriptions created");
        }
        Ok(result)
    }
}
