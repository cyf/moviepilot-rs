use crate::{
    metadata::bounded_bytes, models::*, providers::checked, service::id, AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CommunitySubscription {
    pub id: u32,
    pub title: String,
    pub name: String,
    pub comment: String,
    pub author: String,
    pub uses: u32,
    #[serde(default)]
    pub owned: bool,
    #[serde(default)]
    pub author_id: Option<String>,
    #[serde(default)]
    pub following: bool,
    pub template: Option<CommunitySubscriptionTemplate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CommunitySubscriptionTemplate {
    pub tmdb_id: u32,
    pub kind: String,
    pub season: Option<u32>,
    pub total_episodes: Option<u32>,
    pub query: String,
    pub required: String,
    pub excluded: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct CommunitySubscriptionFilters {
    pub genre_id: Option<u32>,
    pub min_rating: Option<f64>,
    pub max_rating: Option<f64>,
    pub sort_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CommunitySubscriptionRefresh {
    pub scanned: u32,
    pub added: u32,
}

impl CommunitySubscriptionFilters {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.genre_id == Some(0)
            || [self.min_rating, self.max_rating]
                .into_iter()
                .flatten()
                .any(|rating| !(0.0..=10.0).contains(&rating))
            || self
                .min_rating
                .zip(self.max_rating)
                .is_some_and(|(min, max)| min > max)
            || self
                .sort_type
                .as_deref()
                .is_some_and(|sort| !matches!(sort, "time" | "count" | "rating"))
        {
            return Err(AppError::new(
                "validation",
                "Choose valid community subscription filters.",
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Share {
    id: Option<u32>,
    share_title: Option<String>,
    name: Option<String>,
    share_comment: Option<String>,
    share_user: Option<String>,
    share_uid: Option<String>,
    count: Option<u32>,
    #[serde(rename = "type")]
    kind: Option<String>,
    media_source: Option<String>,
    media_id: Option<String>,
    tmdb_id: Option<u32>,
    season: Option<u32>,
    total_episode: Option<u32>,
    keyword: Option<String>,
    include: Option<String>,
    exclude: Option<String>,
}

pub(crate) fn community_item_url(route: &str, id: u32) -> Result<reqwest::Url> {
    let invalid = || AppError::new("community_url", "The community service URL is invalid.");
    let mut url = reqwest::Url::parse("https://movie-pilot.org").map_err(|_| invalid())?;
    url.path_segments_mut()
        .map_err(|_| invalid())?
        .extend(route.split('/'))
        .push(&id.to_string());
    Ok(url)
}

impl Engine {
    pub(crate) fn followed_community_authors(&self) -> Result<std::collections::BTreeSet<String>> {
        Ok(self
            .db
            .get("community", "followed_authors")?
            .unwrap_or_default())
    }
    pub(crate) fn community_publisher(&self) -> Result<String> {
        self.db.write(|tx| {
            if let Some(uid) = tx.get::<String>("community", "publisher")? {
                return Ok(uid);
            }
            let uid = id();
            tx.put("community", "publisher", &uid)?;
            Ok(uid)
        })
    }

    pub async fn save_community_subscription(
        &self,
        share_id: u32,
        subscription: Subscription,
    ) -> Result<()> {
        if share_id == 0 || !subscription.id.is_empty() || !subscription.revision.is_empty() {
            return Err(AppError::new(
                "validation",
                "Choose a new community subscription.",
            ));
        }
        self.save_subscription(subscription)?;
        let request = self
            .http
            .get(community_item_url("subscribe/fork", share_id)?)
            .header("User-Agent", "MoviePilot Desktop")
            .timeout(std::time::Duration::from_secs(5));
        let response = request.send().await;
        if !response.is_ok_and(|response| response.status().is_success()) {
            tracing::debug!(share_id, "Could not record community subscription use");
        }
        Ok(())
    }

    pub fn follow_community_author(&self, author_id: &str, following: bool) -> Result<()> {
        if !valid_author(author_id) {
            return Err(AppError::new(
                "validation",
                "Choose a community subscription author.",
            ));
        }
        self.db.write(|tx| {
            let mut authors: std::collections::BTreeSet<String> =
                tx.get("community", "followed_authors")?.unwrap_or_default();
            if following {
                authors.insert(author_id.to_owned());
            } else {
                authors.remove(author_id);
            }
            tx.put("community", "followed_authors", &authors)
        })
    }

    pub async fn refresh_followed_community_subscriptions(
        &self,
    ) -> Result<CommunitySubscriptionRefresh> {
        let result = self
            .refresh_followed_community_subscriptions_inner()
            .await?;
        self.db
            .put("community", "followed_refresh_at", &crate::service::now())?;
        Ok(result)
    }

    pub(crate) async fn refresh_followed_community_subscriptions_scheduled(
        &self,
    ) -> Result<Option<CommunitySubscriptionRefresh>> {
        let due = self
            .db
            .get::<String>("community", "followed_refresh_at")?
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok())
            .is_none_or(|last| {
                chrono::Utc::now().signed_duration_since(last).num_seconds() >= 3600
            });
        if !due {
            return Ok(None);
        }
        self.db
            .put("community", "followed_refresh_at", &crate::service::now())?;
        Ok(Some(
            self.refresh_followed_community_subscriptions_inner()
                .await?,
        ))
    }

    async fn refresh_followed_community_subscriptions_inner(
        &self,
    ) -> Result<CommunitySubscriptionRefresh> {
        let authors = self.followed_community_authors()?;
        if authors.is_empty() {
            return Ok(CommunitySubscriptionRefresh {
                scanned: 0,
                added: 0,
            });
        }
        let mut subscriptions = self.subscriptions()?;
        let history = self
            .db
            .list::<SubscriptionHistory>("subscription_history")?;
        let mut scanned = 0;
        let mut added = 0;
        for page in 1..=500 {
            let shares = self
                .community_subscriptions_page(
                    "",
                    page,
                    100,
                    CommunitySubscriptionFilters::default(),
                )
                .await?;
            if shares.is_empty() {
                break;
            }
            for share in shares.iter().filter(|share| {
                share
                    .author_id
                    .as_ref()
                    .is_some_and(|author| authors.contains(author))
            }) {
                scanned += 1;
                let Some(template) = share.template.clone() else {
                    continue;
                };
                let draft = match self.community_subscription_draft(template).await {
                    Ok(draft) => draft,
                    Err(error) => {
                        tracing::warn!(share_id = share.id, code = %error.code, "Followed community subscription was skipped");
                        continue;
                    }
                };
                let duplicate = subscriptions.iter().any(|current| {
                    current.media.id == draft.media.id
                        && current.media.kind == draft.media.kind
                        && current.season == draft.season
                        && current.media.same_episode_order(&draft.media)
                }) || history.iter().any(|record| {
                    record.subscription.media.id == draft.media.id
                        && record.subscription.media.kind == draft.media.kind
                        && record.subscription.season == draft.season
                        && record.subscription.media.same_episode_order(&draft.media)
                });
                if duplicate {
                    continue;
                }
                self.save_subscription(draft.clone())?;
                subscriptions.push(draft);
                added += 1;
            }
            if shares.len() < 100 {
                break;
            }
        }
        if added > 0 {
            self.emit(
                "subscriptions",
                "Followed community subscriptions refreshed",
            );
        }
        Ok(CommunitySubscriptionRefresh { scanned, added })
    }

    pub async fn publish_community_subscription(
        &self,
        subscription_id: &str,
        revision: &str,
        title: &str,
        comment: &str,
        author: &str,
    ) -> Result<()> {
        let (title, comment, author) = (title.trim(), comment.trim(), author.trim());
        if title.is_empty()
            || title.chars().count() > 200
            || author.is_empty()
            || author.chars().count() > 100
            || comment.chars().count() > 1000
        {
            return Err(AppError::new(
                "validation",
                "Enter a public title and display name, with an optional comment.",
            ));
        }
        let subscription = self
            .db
            .get::<Subscription>("subscriptions", subscription_id)?
            .filter(|entry| entry.revision == revision)
            .ok_or_else(|| {
                AppError::new(
                    "subscription_changed",
                    "Reload the subscription before publishing it.",
                )
            })?;
        let media = subscription.media;
        let kind = match (media.provider, media.kind.as_str()) {
            (MetadataProviderKind::Tmdb, "movie") => "电影",
            (MetadataProviderKind::Tmdb, "tv") => "电视剧",
            _ => {
                return Err(AppError::new(
                    "validation",
                    "Select a TMDB movie or TV subscription.",
                ))
            }
        };
        let uid = self.community_publisher()?;
        let regex = matches!(subscription.text_match_mode, TextMatchMode::Regex);
        let response = self
            .http
            .post("https://movie-pilot.org/subscribe/share")
            .timeout(std::time::Duration::from_secs(10))
            .header("User-Agent", "MoviePilot Desktop")
            .header("X-MoviePilot-User-Uid", &uid)
            .json(&serde_json::json!({
                "share_uid": uid,
                "share_title": title,
                "share_comment": comment,
                "share_user": author,
                "media_source": "themoviedb",
                "media_id": media.id.to_string(),
                "type": kind,
                "name": media.title,
                "year": media.year,
                "poster": media.poster,
                "backdrop": media.backdrop,
                "vote": media.rating,
                "description": media.overview,
                "season": subscription.season,
                "total_episode": subscription.end_episode,
                "keyword": subscription.query,
                "include": regex.then_some(subscription.required),
                "exclude": regex.then_some(subscription.excluded),
            }))
            .send()
            .await?;
        checked(response).await?;
        Ok(())
    }

    pub async fn withdraw_community_subscription(&self, share_id: u32) -> Result<()> {
        let uid = self
            .db
            .get::<String>("community", "publisher")?
            .ok_or_else(|| {
                AppError::new(
                    "validation",
                    "Publish a subscription from this profile first.",
                )
            })?;
        if share_id == 0 {
            return Err(AppError::new(
                "validation",
                "Choose a published subscription.",
            ));
        }
        let response = self
            .http
            .delete(community_item_url("subscribe/share", share_id)?)
            .timeout(std::time::Duration::from_secs(5))
            .header("User-Agent", "MoviePilot Desktop")
            .header("X-MoviePilot-User-Uid", &uid)
            .query(&[("share_uid", &uid)])
            .send()
            .await?;
        checked(response).await?;
        Ok(())
    }

    pub async fn community_subscription_draft(
        &self,
        template: CommunitySubscriptionTemplate,
    ) -> Result<Subscription> {
        if !matches!(template.kind.as_str(), "movie" | "tv") || template.tmdb_id == 0 {
            return Err(AppError::new(
                "validation",
                "Select a TMDB movie or TV subscription.",
            ));
        }
        let (provider, language) =
            self.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
        let media = provider
            .rich_details(template.tmdb_id, &template.kind, &language)
            .await?
            .media;
        let season = if media.kind == "tv" {
            template.season
        } else {
            None
        };
        let end_episode = season.and(template.total_episodes.filter(|total| *total != 0));
        let query = if template.query.trim().is_empty() {
            format!("{} {}", media.title, media.year).trim().to_owned()
        } else {
            template.query
        };
        super::share::SharedSubscription {
            media,
            query,
            search_imdb: false,
            min_seeders: 1,
            required: template.required,
            excluded: template.excluded,
            text_match_mode: TextMatchMode::Regex,
            custom_words: vec![],
            interval_minutes: None,
            season,
            start_episode: 1,
            end_episode,
            follow_new_seasons: false,
            quality: QualityPolicy::default(),
            episode_policy: EpisodePolicy::Manual,
            completion_policy: SubscriptionCompletionPolicy::KeepWatching,
        }
        .into_subscription()
    }

    pub async fn community_subscriptions(
        &self,
        query: &str,
        page: u32,
        filters: CommunitySubscriptionFilters,
    ) -> Result<Vec<CommunitySubscription>> {
        self.community_subscriptions_page(query, page, 30, filters)
            .await
    }

    pub(crate) async fn community_subscriptions_page(
        &self,
        query: &str,
        page: u32,
        count: u32,
        filters: CommunitySubscriptionFilters,
    ) -> Result<Vec<CommunitySubscription>> {
        if query.chars().count() > 100 || !(1..=500).contains(&page) || !(1..=100).contains(&count)
        {
            return Err(AppError::new(
                "validation",
                "Enter a search up to 100 characters and a page from 1 to 500.",
            ));
        }
        filters.validate()?;
        let request = self
            .http
            .get("https://movie-pilot.org/subscribe/shares")
            .header("User-Agent", "MoviePilot Desktop")
            .query(&[
                ("name", query.trim()),
                ("page", &page.to_string()),
                ("count", &count.to_string()),
            ]);
        let response = request.query(&filters).send().await?;
        let bytes = bounded_bytes(checked(response).await?, 2 * 1024 * 1024).await?;
        let shares: Vec<Share> = serde_json::from_slice(&bytes)?;
        let publisher = self.db.get::<String>("community", "publisher")?;
        let authors: std::collections::BTreeSet<String> = self
            .db
            .get("community", "followed_authors")?
            .unwrap_or_default();
        Ok(shares
            .into_iter()
            .take(count as usize)
            .filter_map(|entry| {
                let kind = match entry.kind.as_deref() {
                    Some("电影" | "movie") => Some("movie"),
                    Some("电视剧" | "tv") => Some("tv"),
                    _ => None,
                };
                let tmdb =
                    if matches!(entry.media_source.as_deref(), Some("themoviedb" | "tmdb")) {
                        entry
                            .media_id
                            .as_deref()
                            .and_then(|id| id.parse().ok())
                            .or(entry.tmdb_id)
                    } else {
                        entry.tmdb_id
                    }
                    .filter(|id| *id != 0);
                let template =
                    kind.zip(tmdb)
                        .map(|(kind, tmdb_id)| CommunitySubscriptionTemplate {
                            tmdb_id,
                            kind: kind.into(),
                            season: entry.season,
                            total_episodes: entry.total_episode,
                            query: entry.keyword.unwrap_or_default(),
                            required: entry.include.unwrap_or_default(),
                            excluded: entry.exclude.unwrap_or_default(),
                        });
                let owned = publisher
                    .as_ref()
                    .is_some_and(|uid| entry.share_uid.as_ref() == Some(uid));
                let author_id = entry.share_uid.filter(|uid| valid_author(uid));
                let following = author_id
                    .as_ref()
                    .is_some_and(|author| authors.contains(author));
                Some(CommunitySubscription {
                    id: entry.id?,
                    title: entry
                        .share_title
                        .or_else(|| entry.name.clone())?
                        .chars()
                        .take(200)
                        .collect(),
                    name: entry.name.unwrap_or_default().chars().take(200).collect(),
                    comment: entry
                        .share_comment
                        .unwrap_or_default()
                        .chars()
                        .take(1000)
                        .collect(),
                    author: entry
                        .share_user
                        .unwrap_or_default()
                        .chars()
                        .take(100)
                        .collect(),
                    uses: entry.count.unwrap_or_default(),
                    owned,
                    author_id,
                    following,
                    template,
                })
            })
            .collect())
    }
}

fn valid_author(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
}
