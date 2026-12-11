//! Typed search intent and metadata resolution shared by subscriptions and workflows.
use crate::{models::*, AppError, Engine, Result};

pub fn valid_imdb_id(value: &str) -> bool {
    value.strip_prefix("tt").is_some_and(|digits| {
        (7..=12).contains(&digits.len()) && digits.bytes().all(|c| c.is_ascii_digit())
    })
}

pub(crate) fn imdb_title_id(query: &str) -> Option<String> {
    let query = query.trim();
    if valid_imdb_id(query) {
        return Some(query.into());
    }
    let url = url::Url::parse(query).ok()?;
    if url.scheme() != "https"
        || !matches!(url.host_str(), Some("imdb.com" | "www.imdb.com"))
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let mut path = url.path_segments()?;
    if path.next()? != "title" {
        return None;
    }
    let id = path.next()?;
    valid_imdb_id(id).then(|| id.into())
}

pub(crate) fn reported_imdb_id(value: &serde_json::Value) -> Option<String> {
    if let Some(id) = value.as_str().and_then(imdb_title_id) {
        return id[2..].bytes().any(|digit| digit != b'0').then_some(id);
    }
    let number = value.as_u64().or_else(|| {
        let digits = value.as_str()?.trim();
        if digits.len() > 12 || !digits.bytes().all(|digit| digit.is_ascii_digit()) {
            return None;
        }
        digits.parse().ok()
    })?;
    (1..=999_999_999_999)
        .contains(&number)
        .then(|| format!("tt{number:07}"))
}
impl ResourceQuery {
    pub fn validate(&self) -> Result<()> {
        let valid_query = |query: &str| {
            !query.trim().is_empty() && query.len() <= 500 && !query.chars().any(char::is_control)
        };
        let valid_media = |media: &Media, kind: &str| {
            media.kind == kind
                && media.id != 0
                && valid_query(&media.title)
                && (media.original_title.is_empty() || valid_query(&media.original_title))
                && media.aliases.len() <= 40
                && media.aliases.iter().all(|alias| valid_query(alias))
                && media.imdb_id.as_deref().is_none_or(valid_imdb_id)
        };
        let valid = match self {
            Self::Text { query } | Self::Categorized { query, .. } => valid_query(query),
            Self::TvSeason { query, media, .. } => {
                valid_query(query)
                    && media
                        .as_deref()
                        .is_none_or(|media| valid_media(media, "tv"))
            }
            Self::MovieTitle { query, media } => valid_query(query) && valid_media(media, "movie"),
            Self::Imdb { id, .. } => valid_imdb_id(id),
        };
        if !valid {
            return Err(AppError::new("resource_query", "Enter a query of at most 500 bytes without control characters, or an IMDb ID (tt followed by 7–12 digits) and movie/TV type."));
        }
        Ok(())
    }
    pub fn keyword(&self) -> &str {
        match self {
            Self::Text { query }
            | Self::Categorized { query, .. }
            | Self::TvSeason { query, .. }
            | Self::MovieTitle { query, .. } => query.trim(),
            Self::Imdb { id, .. } => id,
        }
    }

    pub(crate) fn media_kind(&self) -> Option<ResourceMediaKind> {
        match self {
            Self::Text { .. } => None,
            Self::TvSeason { .. } => Some(ResourceMediaKind::Tv),
            Self::MovieTitle { .. } => Some(ResourceMediaKind::Movie),
            Self::Categorized { kind, .. } | Self::Imdb { kind, .. } => Some(*kind),
        }
    }

    pub(crate) fn alternate_title_query(&self, selected: Option<&Media>) -> Option<Self> {
        let searched = crate::recognize::normalized_title(self.keyword());
        let media = match self {
            Self::MovieTitle { media, .. } => media.as_ref(),
            Self::Text { .. } | Self::TvSeason { .. } => {
                let media =
                    selected.filter(|media| matches!(media.kind.as_str(), "movie" | "tv"))?;
                let title = crate::recognize::normalized_title(&media.title);
                if searched != title && searched != format!("{title}{}", media.year) {
                    return None;
                }
                media
            }
            _ => return None,
        };
        let displayed_title = crate::recognize::normalized_title(&media.title);
        std::iter::once(&media.original_title)
            .chain(&media.aliases)
            .map(|title| title.trim())
            .find(|title| {
                let candidate = crate::recognize::normalized_title(title);
                !candidate.is_empty()
                    && candidate != searched
                    && (media.kind != "tv" || candidate != displayed_title)
            })
            .and_then(|title| {
                let query = match self {
                    Self::TvSeason { season, media, .. } => Self::TvSeason {
                        query: title.into(),
                        season: *season,
                        media: media.clone(),
                    },
                    _ if media.kind == "tv" => Self::Text {
                        query: title.into(),
                    },
                    _ => Self::MovieTitle {
                        query: title.into(),
                        media: Box::new(media.clone()),
                    },
                };
                query.validate().ok().map(|_| query)
            })
    }
}
impl Engine {
    pub(crate) async fn resource_query_for_media(
        &self,
        media: &Media,
        title_query: &str,
        prefer_imdb: bool,
    ) -> Result<ResourceQuery> {
        let title = ResourceQuery::Text {
            query: title_query.trim().into(),
        };
        title.validate()?;
        if !prefer_imdb {
            return Ok(title);
        }
        let kind = match media.kind.as_str() {
            "movie" => ResourceMediaKind::Movie,
            "tv" => ResourceMediaKind::Tv,
            _ => {
                return Err(AppError::new(
                    "resource_query",
                    "Select a movie or TV identity for IMDb search.",
                ))
            }
        };
        let id = if let Some(id) = &media.imdb_id {
            Some(id.clone())
        } else {
            // Only an absent ID falls back to the saved title query. Authentication, timeout
            // and malformed metadata remain actionable failures rather than changing intent.
            let (provider, language) = self.metadata_provider_snapshot(Some(media.provider))?;
            provider
                .details(media.id, &media.kind, &language)
                .await?
                .imdb_id
        };
        match id {
            Some(id) => {
                let query = ResourceQuery::Imdb { id, kind };
                query.validate()?;
                Ok(query)
            }
            None => Ok(title),
        }
    }
}
