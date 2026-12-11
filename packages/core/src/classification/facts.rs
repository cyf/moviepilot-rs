use super::{conditions, invalid, types::*};
use crate::{
    models::{Media, MetadataProviderKind},
    AppError, Result,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(super) fn from_media(media: &Media) -> Result<ClassificationFacts> {
    if media.id == 0 || !["movie", "tv"].contains(&media.kind.as_str()) {
        return Err(invalid());
    }
    use ClassificationField::*;
    let source = match media.provider {
        MetadataProviderKind::Tmdb => "tmdb",
        MetadataProviderKind::Bangumi => "bangumi",
        MetadataProviderKind::AniList => "anilist",
        MetadataProviderKind::Douban => "douban",
        MetadataProviderKind::Tvdb => "tvdb",
        MetadataProviderKind::Imdb => "imdb",
    };
    let mut values = BTreeMap::from([
        (Source, json!(source)),
        (MediaType, json!(media.kind)),
        (Title, json!(media.title)),
        (
            Year,
            media
                .year
                .parse::<u32>()
                .ok()
                .map_or(Value::Null, |v| json!(v)),
        ),
        (
            Language,
            json!(media.original_language.as_ref().map(|s| s.to_lowercase())),
        ),
        (
            Countries,
            json!(media
                .facts
                .countries
                .as_ref()
                .map(|v| v.iter().map(|s| s.to_uppercase()).collect::<Vec<_>>())),
        ),
        (GenreKeys, json!(media.facts.genre_keys)),
        (GenreNames, json!(media.facts.genre_names)),
        (Adult, json!(media.facts.adult)),
        (Runtime, json!(media.facts.runtime)),
        (ContentRating, json!(media.facts.content_rating)),
        (Companies, json!(media.facts.companies)),
        (Networks, json!(media.facts.networks)),
    ]);
    for definition in conditions::fields() {
        if let Some(value) = values.get_mut(&definition.id) {
            if value.as_str().is_some_and(|s| s.trim().is_empty()) {
                *value = Value::Null;
            }
            if !value.is_null() && !conditions::valid_value(definition.value_type, value) {
                return Err(AppError::new("classification_facts", "Media classification facts exceed their field type, text or list limits. Refresh the media metadata."));
            }
        }
    }
    Ok(ClassificationFacts {
        entity_id: media.id.to_string(),
        source: source.into(),
        media_id: media.id,
        media_kind: media.kind.clone(),
        values,
    })
}

pub(super) fn from_music(subject: &MusicClassificationSubject) -> Result<ClassificationFacts> {
    if subject.source.trim() != "musicbrainz"
        || subject.id.trim().is_empty()
        || subject.id.chars().count() > 128
        || subject.id.chars().any(char::is_control)
        || subject.title.trim().is_empty()
        || subject.title.chars().count() > 200
        || subject.title.chars().any(char::is_control)
        || !["album", "recording", "artist"].contains(&subject.entity_type.as_str())
    {
        return Err(invalid());
    }
    use ClassificationField::*;
    let mut values = BTreeMap::from([
        (Source, json!("musicbrainz")),
        (MediaType, json!("music")),
        (Title, json!(subject.title.trim())),
        (Year, Value::Null),
        (Language, Value::Null),
        (Countries, Value::Null),
        (GenreKeys, Value::Null),
        (GenreNames, Value::Null),
        (Adult, Value::Null),
        (Runtime, Value::Null),
        (ContentRating, Value::Null),
        (Companies, Value::Null),
        (Networks, Value::Null),
        (MusicEntityType, json!(subject.entity_type)),
        (MusicAlbumType, json!(subject.album_type)),
        (MusicSecondaryTypes, json!(subject.secondary_types)),
        (MusicGenres, json!(subject.genres)),
        (MusicTags, json!(subject.tags)),
        (MusicArtists, json!(subject.artists)),
        (MusicArtistCountry, json!(subject.artist_country)),
        (MusicReleaseStatus, json!(subject.release_status)),
    ]);
    for definition in conditions::fields() {
        if let Some(value) = values.get_mut(&definition.id) {
            if value.as_str().is_some_and(|value| value.trim().is_empty()) {
                *value = Value::Null;
            }
            if !value.is_null() && !conditions::valid_value(definition.value_type, value) {
                return Err(AppError::new(
                    "classification_facts",
                    "Music classification facts exceed their field type, text or list limits.",
                ));
            }
        }
    }
    Ok(ClassificationFacts {
        entity_id: subject.id.clone(),
        source: "musicbrainz".into(),
        media_id: 0,
        media_kind: "music".into(),
        values,
    })
}
pub(super) fn merge(original: &Media, enriched: Media) -> Result<Media> {
    if original.provider != enriched.provider
        || original.id != enriched.id
        || original.kind != enriched.kind
    {
        return Err(invalid());
    }
    merge_missing(original, enriched)
}

pub(super) fn merge_missing(original: &Media, mut enriched: Media) -> Result<Media> {
    macro_rules! merge { ($($name:ident),*) => { $(enriched.facts.$name = original.facts.$name.clone().or(enriched.facts.$name);)* }; }
    merge!(
        countries,
        genre_keys,
        genre_names,
        adult,
        runtime,
        companies,
        networks
    );
    enriched.facts.content_rating = original
        .facts
        .content_rating
        .as_ref()
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .or(enriched.facts.content_rating);
    let mut media = original.clone();
    if original.year.parse::<u32>().is_err() {
        media.year = enriched.year;
    }
    media.original_language = original
        .original_language
        .as_ref()
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .or(enriched.original_language);
    media.facts = enriched.facts;
    from_media(&media)?;
    Ok(media)
}

// Canonical TMDB genre vocabulary.
fn genre(id: u64) -> Option<&'static str> {
    Some(match id {
        12 => "adventure",
        14 => "fantasy",
        16 => "animation",
        18 => "drama",
        27 => "horror",
        28 => "action",
        35 => "comedy",
        36 => "history",
        37 => "western",
        53 => "thriller",
        80 => "crime",
        99 => "documentary",
        878 => "science_fiction",
        9648 => "mystery",
        10402 => "music",
        10749 => "romance",
        10751 => "family",
        10752 => "war",
        10762 => "kids",
        10764 => "reality",
        10767 => "talk",
        10770 => "tv_movie",
        _ => return None,
    })
}
pub(crate) fn legacy_tmdb_genre_id(key: &str) -> Option<u64> {
    [
        12, 14, 16, 18, 27, 28, 35, 36, 37, 53, 80, 99, 878, 9648, 10402, 10749, 10751, 10752,
        10762, 10764, 10767, 10770,
    ]
    .into_iter()
    .find(|&id| genre(id) == Some(key))
}

fn list(value: &Value, key: Option<&str>) -> Option<Vec<String>> {
    Some(
        value
            .as_array()?
            .iter()
            .take(64)
            .filter_map(|v| key.map_or(v, |key| &v[key]).as_str().map(str::to_owned))
            .collect(),
    )
}
pub(crate) fn tmdb(value: &Value) -> MediaFacts {
    let genres = value["genre_ids"]
        .as_array()
        .or_else(|| value["genres"].as_array());
    MediaFacts {
        tvdb_id: crate::metadata::number(&value["external_ids"], "tvdb_id").filter(|id| *id > 0),
        countries: list(&value["origin_country"], None)
            .or_else(|| list(&value["production_countries"], Some("iso_3166_1"))),
        genre_keys: genres.map(|v| {
            v.iter()
                .filter_map(|v| v.as_u64().or_else(|| v["id"].as_u64()))
                .filter_map(genre)
                .map(str::to_owned)
                .collect()
        }),
        genre_names: list(&value["genres"], Some("name")),
        adult: value["adult"].as_bool(),
        runtime: value["runtime"]
            .as_u64()
            .or_else(|| value["episode_run_time"].as_array()?.first()?.as_u64())
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| *v > 0),
        content_rating: value["content_rating"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        companies: list(&value["production_companies"], Some("name")),
        networks: list(&value["networks"], Some("name")),
    }
}
