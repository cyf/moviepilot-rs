//! Versioned, portable watch lists. Import validates the whole list before an
//! atomic insert, preserves existing subscriptions and starts new ones paused.
use super::activity::{record_change, SubscriptionChangeKind};
use crate::{automation, db::write_document, models::*, service::id, AppError, Engine, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use ts_rs::TS;

const SHARE_VERSION: u32 = 1;
const MAX_SHARE_BYTES: usize = 4 * 1024 * 1024;
const MAX_SUBSCRIPTIONS: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SubscriptionShare {
    pub version: u32,
    pub subscriptions: Vec<SharedSubscription>,
}

/// Local routing, rule-group IDs, source selections, credentials, timestamps
/// and acquisition history do not belong to a portable subscription.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SharedSubscription {
    pub media: Media,
    pub query: String,
    pub search_imdb: bool,
    pub min_seeders: u32,
    pub required: String,
    pub excluded: String,
    pub text_match_mode: TextMatchMode,
    pub custom_words: Vec<String>,
    pub interval_minutes: Option<u32>,
    pub season: Option<u32>,
    pub start_episode: u32,
    pub end_episode: Option<u32>,
    #[serde(default)]
    pub follow_new_seasons: bool,
    pub quality: QualityPolicy,
    pub episode_policy: EpisodePolicy,
    pub completion_policy: SubscriptionCompletionPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionImportEntry {
    pub subscription: Subscription,
    pub duplicate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionImportPreview {
    pub entries: Vec<SubscriptionImportEntry>,
    pub new_count: u32,
    pub duplicate_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionImportResult {
    pub imported: u32,
    pub skipped: u32,
    pub total: u32,
}

fn invalid() -> AppError {
    AppError::new("subscription_share", "Choose a version 1 MoviePilot Desktop subscription share with at most 500 valid entries and 4 MiB of text.")
}

fn identity(subscription: &Subscription) -> String {
    subscription.media.subscription_key(subscription.season)
}

impl From<Subscription> for SharedSubscription {
    fn from(mut subscription: Subscription) -> Self {
        subscription.media.episode_order_revision = None;
        let mut quality = subscription.quality;
        quality.rule_groups.clear();
        Self {
            media: subscription.media,
            query: subscription.query,
            search_imdb: subscription.search_imdb,
            min_seeders: subscription.min_seeders,
            required: subscription.required,
            excluded: subscription.excluded,
            text_match_mode: subscription.text_match_mode,
            custom_words: subscription.custom_words,
            interval_minutes: subscription.interval_minutes,
            season: subscription.season,
            start_episode: subscription.start_episode,
            end_episode: subscription.end_episode,
            follow_new_seasons: subscription.follow_new_seasons,
            quality,
            episode_policy: subscription.episode_policy,
            completion_policy: subscription.completion_policy,
        }
    }
}

impl SharedSubscription {
    pub(super) fn into_subscription(mut self) -> Result<Subscription> {
        self.media.episode_order_revision = None;
        // A share cannot silently select a destination profile's custom groups.
        if !self.quality.rule_groups.is_empty()
            || self.media.title.trim().is_empty()
            || self.media.title.chars().any(char::is_control)
            || self.media.original_title.len() > 500
            || self.media.original_title.chars().any(char::is_control)
            || self.media.aliases.len() > 40
            || self.media.aliases.iter().any(|name| {
                let trimmed = name.trim();
                trimmed.is_empty()
                    || trimmed.chars().count() > 200
                    || trimmed.chars().any(char::is_control)
            })
            || self.media.year.len() > 16
            || self.media.year.chars().any(char::is_control)
            || self.media.overview.len() > 65536
            || !(0.0..=10.0).contains(&self.media.rating)
            || self.media.kind == "movie" && self.season.is_some()
        {
            return Err(invalid());
        }
        for image in [&self.media.poster, &self.media.backdrop]
            .into_iter()
            .flatten()
        {
            let url = url::Url::parse(image).map_err(|_| invalid())?;
            if image.len() > 4096
                || !["https", "http"].contains(&url.scheme())
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Err(invalid());
            }
        }
        let mut value = Subscription {
            id: String::new(),
            revision: id(),
            media: self.media,
            query: self.query,
            search_imdb: self.search_imdb,
            min_seeders: self.min_seeders,
            required: self.required,
            excluded: self.excluded,
            text_match_mode: self.text_match_mode,
            custom_words: self.custom_words,
            interval_minutes: self.interval_minutes,
            season: self.season,
            start_episode: self.start_episode,
            end_episode: self.end_episode,
            follow_new_seasons: self.follow_new_seasons,
            quality: self.quality,
            episode_policy: self.episode_policy,
            completion_policy: self.completion_policy,
            downloader_id: None,
            category_id: None,
            download_directory: None,
            enabled: false,
            last_run: None,
            source: SubscriptionSource::Search,
            source_policy: SubscriptionSourcePolicy::default(),
        };
        automation::validate_subscription(&value)?;
        crate::classification::evaluate(&ClassificationPolicy::default(), &value.media, None)?;
        value.id = identity(&value);
        Ok(value)
    }
}

fn parse(payload: &str) -> Result<Vec<Subscription>> {
    if payload.len() > MAX_SHARE_BYTES {
        return Err(invalid());
    }
    let share: SubscriptionShare = serde_json::from_str(payload).map_err(|_| invalid())?;
    if share.version != SHARE_VERSION || share.subscriptions.len() > MAX_SUBSCRIPTIONS {
        return Err(invalid());
    }
    share
        .subscriptions
        .into_iter()
        .map(SharedSubscription::into_subscription)
        .collect()
}

impl Engine {
    pub fn export_subscriptions(&self) -> Result<String> {
        let subscriptions = self
            .subscriptions()?
            .into_iter()
            .map(SharedSubscription::from)
            .collect::<Vec<_>>();
        if subscriptions.len() > MAX_SUBSCRIPTIONS {
            return Err(invalid());
        }
        let payload = serde_json::to_string_pretty(&SubscriptionShare {
            version: SHARE_VERSION,
            subscriptions,
        })?;
        if payload.len() > MAX_SHARE_BYTES {
            return Err(invalid());
        }
        Ok(payload)
    }

    pub fn preview_subscription_import(&self, payload: &str) -> Result<SubscriptionImportPreview> {
        let candidates = parse(payload)?;
        let mut seen = self
            .subscriptions()?
            .iter()
            .map(identity)
            .collect::<HashSet<_>>();
        let mut new_count = 0;
        let mut duplicate_count = 0;
        let entries = candidates
            .into_iter()
            .map(|subscription| {
                let duplicate = !seen.insert(identity(&subscription));
                if duplicate {
                    duplicate_count += 1;
                } else {
                    new_count += 1;
                }
                SubscriptionImportEntry {
                    subscription,
                    duplicate,
                }
            })
            .collect();
        Ok(SubscriptionImportPreview {
            entries,
            new_count,
            duplicate_count,
        })
    }

    pub fn import_subscriptions(&self, payload: &str) -> Result<SubscriptionImportResult> {
        let candidates = parse(payload)?;
        let (imported, skipped) = self.db.write_once(|tx| {
            let mut seen = tx
                .list::<Subscription>("subscriptions")?
                .into_iter()
                .map(|subscription| identity(&subscription))
                .collect::<HashSet<_>>();
            let mut imported = 0;
            let mut skipped = 0;
            for subscription in candidates {
                if !seen.insert(identity(&subscription)) {
                    skipped += 1;
                    continue;
                }
                // Recheck the canonical ID inside the same transaction as publication.
                if tx.get_raw("subscriptions", &subscription.id)?.is_some() {
                    skipped += 1;
                    continue;
                }
                write_document(tx, "subscriptions", &subscription.id, &subscription)?;
                record_change(tx, &subscription.id, SubscriptionChangeKind::Created)?;
                imported += 1;
            }
            Ok((imported, skipped))
        })?;
        if imported > 0 {
            self.emit("subscriptions", "Subscriptions imported");
        }
        Ok(SubscriptionImportResult {
            imported,
            skipped,
            total: imported + skipped,
        })
    }
}
