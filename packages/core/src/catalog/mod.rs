//! Paged, provider-neutral discovery. Provider paths and query syntax stay in Rust.
pub(crate) mod collections;
pub mod filters;
pub mod options;
pub(crate) mod people;
use crate::{
    metadata::{number, tmdb_image},
    models::*,
    providers::{CatalogProvider, MetadataProvider, Tmdb},
    AppError, Engine, Result,
};
use async_trait::async_trait;
use serde_json::Value;
use std::{borrow::Cow, collections::HashSet};

fn invalid(message: &str) -> AppError {
    AppError::new("metadata_response", message)
}
fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().into()
}
fn valid_kind(kind: &str) -> Result<()> {
    if ["movie", "tv"].contains(&kind) {
        Ok(())
    } else {
        Err(AppError::new("browse_request", "Select movies or TV."))
    }
}

pub(crate) fn title_search_query<'a>(
    query: &'a str,
    kind: &str,
) -> (Cow<'a, str>, Option<(&'static str, u32)>) {
    let query = query.trim();
    let explicit_year = query.rsplit_once('(').and_then(|(title, tail)| {
        let (year, suffix) = tail.split_once(')')?;
        let title = title.trim_end();
        if title.is_empty() || year.len() != 4 || !year.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let year = year.parse::<u32>().ok()?;
        (1870..=2200)
            .contains(&year)
            .then_some((title, year, suffix.trim()))
    });
    if let Some((title, year, suffix)) = explicit_year {
        if kind == "tv" {
            if suffix.is_empty() {
                let release = crate::recognize::recognize(title);
                let title = tv_search_title(release).map_or(Cow::Borrowed(title), Cow::Owned);
                return (title, Some(("first_air_date_year", year)));
            }
            let release = crate::recognize::recognize(&format!("{title} {suffix}"));
            if tv_search_title(release).is_some_and(|recognized| {
                crate::recognize::normalized_title(&recognized)
                    == crate::recognize::normalized_title(title)
            }) {
                return (Cow::Borrowed(title), Some(("first_air_date_year", year)));
            }
        } else if suffix.is_empty() {
            return (Cow::Borrowed(title), Some(("primary_release_year", year)));
        }
    }
    let release = crate::recognize::recognize(query);
    if release.title.is_empty() {
        return (Cow::Borrowed(query), None);
    }
    if kind == "tv" {
        if let Some(title) = tv_search_title(release) {
            return (Cow::Owned(title), None);
        }
    } else if release.season.is_none()
        && release.episodes.is_empty()
        && (release.resolution > 0 || release.source != ReleaseSource::Unknown)
    {
        if let Some(year) = release.year {
            return (
                Cow::Owned(release.title),
                Some(("primary_release_year", year)),
            );
        }
    }
    (Cow::Borrowed(query), None)
}

fn tv_search_title(release: ReleaseRecognition) -> Option<String> {
    (release.season_conflict != Some(true)
        && (release.season.is_some() || !release.episodes.is_empty())
        && !release.title.is_empty())
    .then_some(release.title)
}
pub(crate) fn parse_media(value: &Value, kind: &str) -> Result<Media> {
    let tv = kind == "tv";
    let title = text(value, if tv { "name" } else { "title" });
    let id = number(value, "id")
        .filter(|id| *id > 0)
        .ok_or_else(|| invalid("Media ID missing or invalid."))?;
    if title.trim().is_empty() {
        return Err(invalid("Media title missing."));
    }
    let rating = value["vote_average"].as_f64().unwrap_or_default();
    if !(0.0..=10.0).contains(&rating) {
        return Err(invalid("Invalid media rating."));
    }
    let original_title = text(
        value,
        if tv {
            "original_name"
        } else {
            "original_title"
        },
    );
    let aliases = media_aliases(value, kind, &title, &original_title);
    Ok(Media {
        episode_group: None,
        episode_order_revision: None,
        provider: Default::default(),
        imdb_id: crate::metadata::imdb_id(value)?,
        facts: crate::classification::facts::tmdb(value),
        id,
        original_language: value["original_language"]
            .as_str()
            .filter(|v| {
                (2..=8).contains(&v.len())
                    && v.bytes().all(|c| c.is_ascii_alphabetic() || c == b'-')
            })
            .map(str::to_owned),
        kind: kind.into(),
        title,
        original_title,
        aliases,
        year: text(value, if tv { "first_air_date" } else { "release_date" })
            .chars()
            .take(4)
            .collect(),
        overview: text(value, "overview"),
        poster: tmdb_image(value, "poster_path", "w500"),
        backdrop: tmdb_image(value, "backdrop_path", "w1280"),
        rating,
    })
}
fn push_alias(names: &mut Vec<String>, value: &str, title: &str, original: &str) {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 200
        || trimmed.chars().any(char::is_control)
        || names.len() >= 40
    {
        return;
    }
    let normalized = crate::recognize::normalized_title(trimmed);
    if normalized.is_empty()
        || normalized == crate::recognize::normalized_title(title)
        || normalized == crate::recognize::normalized_title(original)
        || names
            .iter()
            .any(|name| crate::recognize::normalized_title(name) == normalized)
    {
        return;
    }
    names.push(trimmed.to_string());
}
fn media_aliases(value: &Value, kind: &str, title: &str, original: &str) -> Vec<String> {
    let mut names = Vec::new();
    let alternatives = if kind == "tv" {
        &value["alternative_titles"]["results"]
    } else {
        &value["alternative_titles"]["titles"]
    };
    if let Some(rows) = alternatives.as_array() {
        for row in rows {
            let name = row["title"]
                .as_str()
                .or_else(|| row["name"].as_str())
                .unwrap_or("");
            push_alias(&mut names, name, title, original);
        }
    }
    if let Some(rows) = value["translations"]["translations"].as_array() {
        for row in rows {
            let data = &row["data"];
            let name = if kind == "tv" {
                data["name"].as_str().or_else(|| data["title"].as_str())
            } else {
                data["title"].as_str().or_else(|| data["name"].as_str())
            }
            .unwrap_or("");
            push_alias(&mut names, name, title, original);
        }
    }
    names
}
pub fn validate(request: &BrowseRequest) -> Result<()> {
    use BrowseSource::*;
    if request.kind != "all"
        || request.source != Trending
        || request.provider.unwrap_or_default() != MetadataProviderKind::Tmdb
    {
        valid_kind(&request.kind)?;
    }
    let reference = matches!(
        request.source,
        Collection | Recommendations | Similar | PersonCredits
    );
    let douban_filters =
        request.provider == Some(MetadataProviderKind::Douban) && request.source == Filtered;
    if !(1..=500).contains(&request.page)
        || request.bangumi_category.is_some_and(|category| {
            request.provider != Some(MetadataProviderKind::Bangumi)
                || request.source != Filtered
                || !matches!(category, 0 | 1 | 2 | 3 | 5)
        })
        || (!douban_filters && (request.douban_sort.is_some() || request.douban_tags.is_some()))
        || request
            .douban_sort
            .as_deref()
            .is_some_and(|sort| !matches!(sort, "U" | "R" | "T" | "S"))
        || request.douban_tags.as_ref().is_some_and(|tags| {
            tags.len() > 3
                || tags.iter().any(|tag| {
                    tag.trim().is_empty()
                        || tag.chars().count() > 32
                        || tag.contains(',')
                        || tag.chars().any(char::is_control)
                })
        })
        || request.query.chars().count() > 200
        || request.genre_ids.len() > 20
        || request.genre_ids.contains(&0)
        || request.genre_ids.iter().collect::<HashSet<_>>().len() != request.genre_ids.len()
        || request.year.is_some_and(|v| !(1870..=2200).contains(&v))
        || (reference && request.reference_id.is_none_or(|id| id == 0))
        || (!reference && request.reference_id.is_some())
        || (request.source == Search && request.query.trim().is_empty())
        || (request.source != Search && !request.query.trim().is_empty())
        || (request.source != Filtered
            && (request.year.is_some()
                || !request.genre_ids.is_empty()
                || request.sort != BrowseSort::Popularity))
        || (request.kind == "tv" && matches!(request.source, Upcoming | NowPlaying))
        || (request.kind == "movie" && matches!(request.source, AiringToday | OnTheAir))
        || (request.source == Collection
            && (request.kind != "movie"
                || request.provider.unwrap_or_default() != MetadataProviderKind::Tmdb))
    {
        return Err(invalid_browse_request());
    }
    filters::validate(request)
}

fn invalid_browse_request() -> AppError {
    AppError::new(
        "browse_request",
        "Check the discovery category, filters, reference and page (1–500).",
    )
}

fn browse_reference(request: &BrowseRequest) -> Result<u32> {
    request.reference_id.ok_or_else(invalid_browse_request)
}

fn related_page(items: Vec<Media>, page: u32) -> MediaPage {
    let full = items.len() == 20;
    MediaPage {
        total_results: page.saturating_mul(20),
        total_pages: if full {
            page.saturating_add(1).min(500)
        } else {
            page.max(1)
        },
        page,
        items,
    }
}

impl Engine {
    pub(crate) async fn browse_catalog(&self, request: &BrowseRequest) -> Result<MediaPage> {
        validate(request)?;
        let language = self.settings()?.language;
        match (request.provider.unwrap_or_default(), request.source) {
            (MetadataProviderKind::Tmdb, _) => self.tmdb()?.browse(request, &language).await,
            (MetadataProviderKind::Douban, BrowseSource::Search) => {
                self.douban()?
                    .search_page(&request.query, &request.kind, request.page, &language)
                    .await
            }
            (MetadataProviderKind::Douban, BrowseSource::Recommendations) => {
                let items = self
                    .douban()?
                    .related_titles(
                        browse_reference(request)?,
                        &request.kind,
                        ((request.page - 1) * 20) as usize,
                        20,
                    )
                    .await?;
                Ok(related_page(items, request.page))
            }
            (MetadataProviderKind::Bangumi, BrowseSource::Recommendations) => {
                let items = self
                    .bangumi()?
                    .subject_relations(
                        browse_reference(request)?,
                        false,
                        ((request.page - 1) * 20) as usize,
                        20,
                    )
                    .await?;
                Ok(related_page(items, request.page))
            }
            (MetadataProviderKind::AniList, BrowseSource::Recommendations) => {
                let items = self
                    .anilist()?
                    .related_anime(
                        browse_reference(request)?,
                        request.page,
                        20,
                        false,
                        &language,
                    )
                    .await?;
                Ok(related_page(items, request.page))
            }
            (MetadataProviderKind::AniList, BrowseSource::PersonCredits) => {
                let items = self
                    .anilist()?
                    .related_anime(
                        browse_reference(request)?,
                        request.page,
                        20,
                        true,
                        &language,
                    )
                    .await?;
                Ok(related_page(items, request.page))
            }
            (MetadataProviderKind::Douban, BrowseSource::PersonCredits) => {
                self.douban()?
                    .person_credits(browse_reference(request)?, &request.kind, request.page)
                    .await
            }
            (MetadataProviderKind::Douban, _) => self.douban()?.browse_chart(request).await,
            (MetadataProviderKind::Bangumi, BrowseSource::PersonCredits) => {
                self.bangumi()?
                    .person_credits(browse_reference(request)?, &request.kind, request.page)
                    .await
            }
            (MetadataProviderKind::Bangumi, BrowseSource::Trending) if request.kind == "tv" => {
                self.bangumi()?.browse_calendar(request.page).await
            }
            (MetadataProviderKind::Bangumi, BrowseSource::Filtered) if request.kind == "tv" => {
                self.bangumi()?.browse_subjects(request).await
            }
            (MetadataProviderKind::Tvdb, BrowseSource::Search) => {
                self.tvdb()?
                    .search_page(&request.query, &request.kind, request.page, &language)
                    .await
            }
            (MetadataProviderKind::Imdb, BrowseSource::Search) => {
                if request.page != 1 {
                    return Err(AppError::new(
                        "browse_request",
                        "IMDb search returns a single page.",
                    ));
                }
                let items = self
                    .imdb()?
                    .discover(&request.query, &request.kind, &language)
                    .await?;
                Ok(MediaPage {
                    total_results: items.len() as u32,
                    items,
                    page: 1,
                    total_pages: 1,
                })
            }
            (
                MetadataProviderKind::AniList,
                source @ (BrowseSource::Trending
                | BrowseSource::Popular
                | BrowseSource::TopRated
                | BrowseSource::Filtered
                | BrowseSource::Search),
            ) => {
                if request.filters.is_some() || !request.genre_ids.is_empty() {
                    return Err(AppError::new(
                        "browse_request",
                        "AniList uses its own discovery filters.",
                    ));
                }
                let sort = match source {
                    BrowseSource::Trending => "TRENDING_DESC",
                    BrowseSource::TopRated => "SCORE_DESC",
                    BrowseSource::Search => "SEARCH_MATCH",
                    _ => match request.sort {
                        BrowseSort::Popularity => "POPULARITY_DESC",
                        BrowseSort::Rating => "SCORE_DESC",
                        BrowseSort::ReleaseDate => "START_DATE_DESC",
                        BrowseSort::PopularityAscending => "POPULARITY",
                        BrowseSort::RatingAscending => "SCORE",
                        BrowseSort::ReleaseDateAscending => "START_DATE",
                    },
                };
                self.anilist()?.anime_page(serde_json::json!({
                    "page": request.page, "count": 20, "sort": [sort],
                    "search": (!request.query.trim().is_empty()).then(|| request.query.trim()),
                    "format": if request.kind == "movie" { "MOVIE" } else { "TV" },
                    "seasonYear": request.year,
                }), &language).await
            }
            _ => Err(AppError::new(
                "metadata_unsupported",
                "This provider does not offer the selected catalog view.",
            )),
        }
    }
}
#[async_trait]
impl CatalogProvider for Tmdb {
    async fn catalog_options(
        &self,
        kind: &str,
        region: Option<&str>,
        language: &str,
    ) -> Result<CatalogOptions> {
        self.fetch_catalog_options(kind, region, language).await
    }
    async fn catalog_keywords(
        &self,
        query: &str,
        page: u32,
        language: &str,
    ) -> Result<CatalogKeywordPage> {
        self.fetch_catalog_keywords(query, page, language).await
    }
    async fn browse(&self, request: &BrowseRequest, language: &str) -> Result<MediaPage> {
        use BrowseSource::*;
        validate(request)?;
        let kind = &request.kind;
        if request.source == Search {
            if let Some(mut items) = self
                .lookup_catalog_identity(&request.query, kind, language)
                .await?
            {
                let total_results = items.len() as u32;
                if request.page > 1 {
                    items.clear();
                }
                return Ok(MediaPage {
                    items,
                    page: request.page,
                    total_pages: u32::from(total_results > 0),
                    total_results,
                });
            }
        }
        let path = match request.source {
            Trending => format!("trending/{kind}/week"),
            Popular => format!("{kind}/popular"),
            TopRated => format!("{kind}/top_rated"),
            Upcoming => "movie/upcoming".into(),
            NowPlaying => "movie/now_playing".into(),
            AiringToday => "tv/airing_today".into(),
            OnTheAir => "tv/on_the_air".into(),
            Filtered => format!("discover/{kind}"),
            Search => format!("search/{kind}"),
            Collection => {
                let collection = self
                    .fetch_collection(browse_reference(request)?, language)
                    .await?;
                let total_results = collection.movies.len() as u32;
                return Ok(MediaPage {
                    items: if request.page == 1 {
                        collection.movies
                    } else {
                        Vec::new()
                    },
                    page: request.page,
                    total_pages: u32::from(total_results > 0),
                    total_results,
                });
            }
            Recommendations => format!("{kind}/{}/recommendations", browse_reference(request)?),
            Similar => format!("{kind}/{}/similar", browse_reference(request)?),
            PersonCredits => format!("person/{}/combined_credits", browse_reference(request)?),
            DoubanAnimation | DoubanWeeklyChinese | DoubanWeeklyGlobal => {
                return Err(AppError::new(
                    "metadata_unsupported",
                    "Choose Douban for this chart.",
                ));
            }
        };
        let mut params = vec![
            ("page".to_owned(), request.page.to_string()),
            ("include_adult".into(), "false".into()),
        ];
        if request.source == Search {
            let (title, year) = title_search_query(&request.query, kind);
            params.push(("query".into(), title.into_owned()));
            if let Some((key, year)) = year {
                params.push((key.into(), year.to_string()));
            }
        }
        if request.source == Filtered {
            params.extend(filters::parameters(request));
        }
        let borrowed = params
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect::<Vec<_>>();
        let value = self.json_query(&path, language, &borrowed).await?;
        if request.source == PersonCredits {
            return person_credits(&value, request);
        }
        let page = number(&value, "page")
            .filter(|page| *page == request.page)
            .ok_or_else(|| invalid("Response page does not match the requested page."))?;
        let total_pages = number(&value, "total_pages")
            .ok_or_else(|| invalid("Missing page count."))?
            .min(500);
        let total_results =
            number(&value, "total_results").ok_or_else(|| invalid("Missing result count."))?;
        let rows = value["results"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(|| invalid("Invalid discovery result list."))?;
        if (total_pages == 0 && (!rows.is_empty() || total_results > 0))
            || (total_results == 0 && !rows.is_empty())
        {
            return Err(invalid("Inconsistent discovery result counts."));
        }
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for row in rows {
            if row["adult"].as_bool() == Some(true) {
                continue;
            }
            let row_kind = if kind == "all" {
                match row["media_type"].as_str() {
                    Some("movie") => "movie",
                    Some("tv") => "tv",
                    _ => continue,
                }
            } else {
                kind.as_str()
            };
            let item = parse_media(row, row_kind)?;
            if seen.insert((row_kind, item.id)) {
                items.push(item);
            }
        }
        Ok(MediaPage {
            items,
            page,
            total_pages,
            total_results,
        })
    }
    async fn genres(&self, kind: &str, language: &str) -> Result<Vec<Genre>> {
        valid_kind(kind)?;
        let value = self
            .json_query(&format!("genre/{kind}/list"), language, &[])
            .await?;
        let rows = value["genres"]
            .as_array()
            .filter(|rows| rows.len() <= 200)
            .ok_or_else(|| invalid("Invalid genre list."))?;
        let mut seen = HashSet::new();
        let mut genres = Vec::new();
        for row in rows {
            let id = number(row, "id")
                .filter(|id| *id > 0 && seen.insert(*id))
                .ok_or_else(|| invalid("Invalid or duplicate genre."))?;
            let name = text(row, "name");
            if name.trim().is_empty() {
                return Err(invalid("Genre name missing."));
            }
            genres.push(Genre { id, name });
        }
        Ok(genres)
    }
    async fn person(&self, id: u32, language: &str) -> Result<PersonDetails> {
        people::validate_id(id)?;
        let value = self
            .json_query(&format!("person/{id}"), language, &[])
            .await?;
        let name = text(&value, "name");
        if number(&value, "id") != Some(id) || name.trim().is_empty() {
            return Err(invalid("Person response does not match the selection."));
        }
        Ok(PersonDetails {
            id,
            provider: MetadataProviderKind::Tmdb,
            name,
            biography: text(&value, "biography"),
            birthday: text(&value, "birthday"),
            deathday: text(&value, "deathday"),
            birthplace: text(&value, "place_of_birth"),
            department: text(&value, "known_for_department"),
            profile: tmdb_image(&value, "profile_path", "w500"),
        })
    }
    async fn search_collections(
        &self,
        query: &str,
        page: u32,
        language: &str,
    ) -> Result<CollectionPage> {
        self.fetch_collections(query, page, language).await
    }
    async fn search_people(&self, query: &str, page: u32, language: &str) -> Result<PersonPage> {
        self.fetch_people(query, page, language).await
    }
    async fn collection(&self, id: u32, language: &str) -> Result<CollectionDetails> {
        self.fetch_collection(id, language).await
    }
}
fn person_credits(value: &Value, request: &BrowseRequest) -> Result<MediaPage> {
    if number(value, "id") != request.reference_id {
        return Err(invalid(
            "Credits response does not match the selected person.",
        ));
    }
    let cast = value["cast"]
        .as_array()
        .ok_or_else(|| invalid("Person cast credits missing."))?;
    let crew = value["crew"]
        .as_array()
        .ok_or_else(|| invalid("Person crew credits missing."))?;
    if cast.len() + crew.len() > 10000 {
        return Err(AppError::new(
            "metadata_limit",
            "Person credits exceed the result limit.",
        ));
    }
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for row in cast.iter().chain(crew) {
        if row["media_type"].as_str() != Some(&request.kind) || row["adult"].as_bool() == Some(true)
        {
            continue;
        }
        let media = parse_media(row, &request.kind)?;
        if seen.insert(media.id) {
            entries.push((
                text(
                    row,
                    if request.kind == "tv" {
                        "first_air_date"
                    } else {
                        "release_date"
                    },
                ),
                media,
            ));
        }
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    let total_results = entries.len() as u32;
    let total_pages = total_results.div_ceil(20);
    let items = entries
        .into_iter()
        .skip((request.page as usize - 1) * 20)
        .take(20)
        .map(|(_, media)| media)
        .collect();
    Ok(MediaPage {
        items,
        page: request.page,
        total_pages,
        total_results,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/catalog/mod.rs"]
mod tests;
