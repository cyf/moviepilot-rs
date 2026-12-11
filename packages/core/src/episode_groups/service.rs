//! Resolve aired/grouped coordinates and freeze metadata before accepting work.
use super::{EpisodeGroupDetails, EpisodeGroupSummary};
use crate::{
    models::{EpisodeMetadata, Media, MediaMetadata, MetadataProviderKind},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

fn production_state_name(state: crate::models::ProductionState) -> String {
    match state {
        crate::models::ProductionState::Unknown => "unknown",
        crate::models::ProductionState::Planned => "planned",
        crate::models::ProductionState::InProduction => "in_production",
        crate::models::ProductionState::Released => "released",
        crate::models::ProductionState::Returning => "returning",
        crate::models::ProductionState::Ended => "ended",
        crate::models::ProductionState::Cancelled => "cancelled",
    }
    .into()
}

#[derive(Clone, Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    language: String,
    details: EpisodeGroupDetails,
}

pub(crate) struct OrderedSeason {
    pub metadata_id: Option<u32>,
    pub season: u32,
    pub title: String,
    pub overview: String,
    pub air_date: String,
    pub poster: Option<String>,
    pub episodes: Vec<EpisodeMetadata>,
}

fn provider(source: Option<MetadataProviderKind>) -> Result<()> {
    if source.unwrap_or_default() != MetadataProviderKind::Tmdb {
        return Err(AppError::new(
            "episode_group_provider",
            "Episode groups are available for TMDB television identities only.",
        ));
    }
    Ok(())
}

impl Engine {
    pub async fn media_episode_groups(
        &self,
        id: u32,
        source: Option<MetadataProviderKind>,
    ) -> Result<Vec<EpisodeGroupSummary>> {
        provider(source)?;
        self.tmdb()?
            .episode_groups(id, &self.settings()?.language)
            .await
    }

    pub async fn media_episode_group(
        &self,
        id: u32,
        group: &str,
        source: Option<MetadataProviderKind>,
    ) -> Result<EpisodeGroupDetails> {
        provider(source)?;
        self.tmdb()?
            .episode_group(id, group, &self.settings()?.language)
            .await
    }

    pub(crate) async fn selected_episode_group(
        &self,
        media: &Media,
        language: &str,
    ) -> Result<EpisodeGroupDetails> {
        media.require_tmdb()?;
        let group = media.episode_group.as_deref().ok_or_else(|| {
            AppError::new("episode_group_validation", "Select an episode group first.")
        })?;
        if let Some(revision) = &media.episode_order_revision {
            return self.saved_episode_group(media, group, revision);
        }
        self.tmdb()?.episode_group(media.id, group, language).await
    }

    pub(crate) fn saved_episode_group(
        &self,
        media: &Media,
        group: &str,
        revision: &str,
    ) -> Result<EpisodeGroupDetails> {
        let snapshot: Snapshot = self.db.get("episode_orders", revision)?.ok_or_else(|| AppError::new(
            "episode_group_unavailable", "The accepted episode ordering is unavailable. Restore the profile containing its snapshot."
        ))?;
        let digest = hex::encode(Sha256::digest(serde_json::to_vec(&snapshot)?));
        if snapshot.version != 1
            || snapshot.details.media_id != media.id
            || snapshot.details.id != group
            || digest != revision
        {
            return Err(AppError::new(
                "episode_group_changed",
                "The saved episode ordering does not match this media identity.",
            ));
        }
        Ok(snapshot.details)
    }

    /// Downloads and organization plans keep their accepted coordinate mapping
    /// even if TMDB contributors later edit the shared group.
    pub(crate) async fn pin_episode_order(&self, media: &Media) -> Result<Media> {
        media.require_tmdb()?;
        let mut selected = media.clone();
        if media.episode_group.is_none() {
            return Ok(selected);
        }
        let language = self.settings()?.language;
        let details = self.selected_episode_group(media, &language).await?;
        if media.episode_order_revision.is_none() {
            let snapshot = Snapshot {
                version: 1,
                language,
                details,
            };
            let revision = hex::encode(Sha256::digest(serde_json::to_vec(&snapshot)?));
            // A content-addressed snapshot is immutable; identical writes have
            // identical contents and cannot replace another accepted mapping.
            self.db.put("episode_orders", &revision, &snapshot)?;
            selected.episode_order_revision = Some(revision);
        }
        Ok(selected)
    }

    pub(crate) async fn ordered_season(
        &self,
        media: &Media,
        season: u32,
        language: &str,
    ) -> Result<OrderedSeason> {
        media.require_tmdb()?;
        if media.episode_group.is_none() {
            let value = self
                .metadata_provider_for(MetadataProviderKind::Tmdb)?
                .season(media.id, season, language)
                .await?;
            return Ok(OrderedSeason {
                metadata_id: Some(value.id),
                season: value.season,
                title: value.title,
                overview: value.overview,
                air_date: value.air_date,
                poster: value.poster,
                episodes: value.episodes,
            });
        }
        let group = self.selected_episode_group(media, language).await?;
        let value = group.seasons.into_iter().find(|value| value.season == season)
            .ok_or_else(|| AppError::new("episode_group_scope", "The selected season is absent from this episode group. Refresh and choose a grouped season."))?;
        let air_date = value
            .episodes
            .iter()
            .map(|entry| &entry.episode.air_date)
            .filter(|date| !date.is_empty())
            .min()
            .cloned()
            .unwrap_or_default();
        Ok(OrderedSeason {
            metadata_id: None,
            season,
            title: value.title,
            overview: group.description,
            air_date,
            poster: None,
            episodes: value
                .episodes
                .into_iter()
                .map(|entry| entry.episode)
                .collect(),
        })
    }

    pub(crate) async fn naming_catalog(
        &self,
        media: &Media,
        seasons: &[u32],
        language: &str,
    ) -> Result<crate::naming::NamingCatalog> {
        let details = self.ordered_rich_details(media, language).await?;
        let mut cast = details.cast;
        cast.sort_by_key(|member| member.order);
        let actors = cast
            .into_iter()
            .map(|member| member.name.trim().to_string())
            .filter(|name| !name.is_empty())
            .take(5)
            .collect::<Vec<_>>()
            .join("、 ");
        let directors = details
            .directors
            .iter()
            .map(String::as_str)
            .filter(|name| !name.trim().is_empty())
            .take(5)
            .collect::<Vec<_>>()
            .join("、 ");
        let writers = details
            .writers
            .iter()
            .map(String::as_str)
            .filter(|name| !name.trim().is_empty())
            .take(5)
            .collect::<Vec<_>>()
            .join("、 ");
        let collection = details.collection.as_ref();
        let mut rows = Vec::new();
        if media.kind == "tv" {
            for season in seasons {
                let ordered = self.ordered_season(media, *season, language).await?;
                rows.push(crate::naming::NamingSeason {
                    season: ordered.season,
                    year: details
                        .seasons
                        .iter()
                        .filter(|summary| summary.season == *season)
                        .map(|summary| summary.air_date.as_str())
                        .chain(std::iter::once(ordered.air_date.as_str()))
                        .find_map(|date| chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
                        .map(|date| date.format("%Y").to_string())
                        .unwrap_or_default(),
                    episodes: ordered
                        .episodes
                        .into_iter()
                        .map(|episode| crate::naming::NamingEpisode {
                            episode: episode.episode,
                            title: episode.title,
                            air_date: episode.air_date,
                        })
                        .collect(),
                });
            }
        }
        Ok(crate::naming::NamingCatalog {
            english_title: details.english_title,
            imdb_id: details.imdb_id,
            overview: details.media.overview,
            tagline: details.tagline,
            release_date: details.release_date,
            content_rating: details.media.facts.content_rating.unwrap_or_default(),
            original_language: details.media.original_language.unwrap_or_default(),
            status: production_state_name(details.status),
            tvdb_id: details.tvdb_id,
            douban_id: details.douban_id,
            bangumi_id: details.bangumi_id,
            anilist_id: details.anilist_id,
            runtime: details.runtime_minutes,
            episode_count: details.episode_count,
            next_episode_date: details
                .next_episode
                .map(|episode| episode.air_date)
                .unwrap_or_default(),
            genres: details.genres,
            studios: details.studios,
            countries: details.countries,
            networks: details.media.facts.networks.unwrap_or_default(),
            poster: details.media.poster,
            backdrop: details.media.backdrop,
            actors,
            directors,
            writers,
            collection_name: collection
                .map(|value| value.name.clone())
                .unwrap_or_default(),
            collection_id: collection.map(|value| value.id),
            seasons: rows,
        })
    }

    pub(crate) async fn ordered_rich_details(
        &self,
        media: &Media,
        language: &str,
    ) -> Result<MediaMetadata> {
        media.require_tmdb()?;
        let mut value = self
            .metadata_provider_for(MetadataProviderKind::Tmdb)?
            .rich_details(media.id, &media.kind, language)
            .await?;
        value.media.episode_group = media.episode_group.clone();
        value.media.episode_order_revision = media.episode_order_revision.clone();
        if media.episode_group.is_some() {
            let group = self.selected_episode_group(media, language).await?;
            value.episode_count = Some(
                group
                    .seasons
                    .iter()
                    .map(|season| season.episodes.len() as u32)
                    .sum(),
            );
            // Group season IDs are opaque. Canonical numeric summaries and the
            // aired next-episode record cannot represent this numbering.
            value.seasons.clear();
            value.next_episode = None;
        }
        Ok(value)
    }
}
