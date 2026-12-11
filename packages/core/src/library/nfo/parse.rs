//! Bounded Kodi NFO reader. Episode TMDB IDs are never interpreted as show IDs.
use super::failure;
use crate::{
    models::*,
    xml::{is_xml_char, resolve_reference},
    Result,
};
use quick_xml::{events::Event, Reader};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Document {
    pub kind: String,
    fields: Vec<(String, String, String)>,
    ratings: Vec<Rating>,
}

#[derive(Default)]
struct Rating {
    preferred: bool,
    maximum: Option<String>,
    value: String,
}

impl Rating {
    fn score(&self) -> Result<f64> {
        let maximum = self
            .maximum
            .as_deref()
            .unwrap_or("10")
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite() && *value > 0.0)
            .ok_or_else(|| failure("nfo_invalid"))?;
        let score = self
            .value
            .parse::<f64>()
            .ok()
            .filter(|value| (0.0..=maximum).contains(value))
            .ok_or_else(|| failure("nfo_invalid"))?;
        Ok(score / maximum * 10.0)
    }
}

impl Document {
    pub fn episode_group(&self) -> Result<Option<String>> {
        let group = self.field("episodegroup")?;
        let group = (!group.is_empty()).then_some(group);
        crate::episode_groups::validate_selection(group.as_deref())
            .map_err(|_| failure("nfo_identity"))?;
        if group.is_some() && self.kind == "movie" {
            return Err(failure("nfo_identity"));
        }
        Ok(group)
    }
    fn values<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.fields
            .iter()
            .filter(move |v| v.0 == key)
            .map(|v| v.2.as_str())
    }
    fn field(&self, key: &str) -> Result<String> {
        let values: HashSet<_> = self.values(key).filter(|v| !v.is_empty()).collect();
        if values.len() > 1 {
            return Err(failure("nfo_identity"));
        }
        Ok(values.into_iter().next().unwrap_or_default().to_owned())
    }
    fn rating(&self) -> Result<f64> {
        let legacy = self.field("rating")?;
        if !legacy.is_empty() {
            return legacy
                .parse::<f64>()
                .ok()
                .filter(|value| (0.0..=10.0).contains(value))
                .ok_or_else(|| failure("nfo_invalid"));
        }
        let mut preferred = self.ratings.iter().filter(|rating| rating.preferred);
        if let Some(rating) = preferred.next() {
            if preferred.next().is_some() {
                return Err(failure("nfo_invalid"));
            }
            return rating.score();
        }
        self.ratings.first().map_or(Ok(0.0), Rating::score)
    }
    fn typed_ids(&self, tag: &str) -> Result<Vec<u32>> {
        self.fields
            .iter()
            .filter(|v| v.0 == tag && ["tmdb", "themoviedb"].contains(&v.1.as_str()))
            .filter(|v| !v.2.is_empty())
            .map(|v| positive(&v.2))
            .collect()
    }
    pub fn identity(&self) -> Result<Option<u32>> {
        let mut ids = self.typed_ids(if self.kind == "episodedetails" {
            "showid"
        } else {
            "uniqueid"
        })?;
        // Kodi episode tmdbid/uniqueid values identify the episode, not its parent.
        if self.kind != "episodedetails" {
            for v in self.values("tmdbid").filter(|v| !v.is_empty()) {
                ids.push(positive(v)?);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        if ids.len() > 1 {
            return Err(failure("nfo_identity"));
        }
        Ok(ids.first().copied())
    }
    pub fn imdb_id(&self) -> Result<Option<String>> {
        let ids: HashSet<_> = self
            .values("imdbid")
            .chain(self.fields.iter().filter_map(|(tag, kind, value)| {
                (tag == "uniqueid" && kind == "imdb").then_some(value.as_str())
            }))
            .chain(self.values("id").filter(|id| {
                matches!(self.kind.as_str(), "movie" | "tvshow") && crate::search::valid_imdb_id(id)
            }))
            .filter(|id| !id.is_empty())
            .collect();
        if ids.len() > 1 || ids.iter().any(|id| !crate::search::valid_imdb_id(id)) {
            return Err(failure("nfo_identity"));
        }
        Ok(ids.into_iter().next().map(str::to_owned))
    }

    pub(super) fn tvdb_id(&self) -> Result<Option<u32>> {
        let ids: HashSet<_> = self
            .values("tvdbid")
            .chain(self.fields.iter().filter_map(|(tag, kind, value)| {
                (tag == "uniqueid" && kind == "tvdb").then_some(value.as_str())
            }))
            .filter(|id| !id.is_empty())
            .map(positive)
            .collect::<Result<_>>()?;
        if ids.len() > 1 {
            return Err(failure("nfo_identity"));
        }
        Ok(ids.into_iter().next())
    }
}
fn positive(text: &str) -> Result<u32> {
    text.parse::<u32>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| failure("nfo_identity"))
}

fn is_rating_value(stack: &[String]) -> bool {
    stack.len() == 4 && stack[1..] == ["ratings", "rating", "value"]
}

pub(super) fn documents(bytes: &[u8]) -> Result<Vec<Document>> {
    if bytes.len() > 1024 * 1024 {
        return Err(failure("nfo_limit"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| failure("nfo_invalid"))?;
    if !text.chars().all(is_xml_char) {
        return Err(failure("nfo_invalid"));
    }
    let mut reader = Reader::from_str(text.trim_start_matches('\u{feff}'));
    reader.config_mut().expand_empty_elements = true;
    let mut stack = Vec::new();
    let mut docs = Vec::new();
    let mut current = Document::default();
    let mut value = String::new();
    let mut type_name = String::new();
    let mut rating = Rating::default();
    let mut nodes = 0;
    loop {
        nodes += 1;
        if nodes > 50_000 {
            return Err(failure("nfo_limit"));
        }
        match reader.read_event().map_err(|_| failure("nfo_invalid"))? {
            Event::Start(start) => {
                let tag = start.name().into_inner().to_owned();
                if stack.is_empty() {
                    if !["movie", "tvshow", "episodedetails"].contains(&tag.as_str())
                        || docs.len() >= 500
                    {
                        return Err(failure("nfo_invalid"));
                    }
                    current = Document {
                        kind: tag.clone(),
                        ..Document::default()
                    };
                }
                if stack.len() >= 32 {
                    return Err(failure("nfo_limit"));
                }
                if stack.len() == 1 {
                    value.clear();
                    type_name.clear();
                    for attribute in start.attributes() {
                        let attribute = attribute.map_err(|_| failure("nfo_invalid"))?;
                        if attribute.key.as_ref() == "type" {
                            type_name = attribute
                                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                .map_err(|_| failure("nfo_invalid"))?
                                .to_ascii_lowercase();
                        }
                    }
                }
                if stack.len() == 2 && stack[1] == "ratings" && tag == "rating" {
                    rating = Rating::default();
                    for attribute in start.attributes() {
                        let attribute = attribute.map_err(|_| failure("nfo_invalid"))?;
                        let attribute_value = || {
                            attribute
                                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                .map_err(|_| failure("nfo_invalid"))
                        };
                        match attribute.key.as_ref() {
                            "default" => {
                                let default = attribute_value()?;
                                rating.preferred =
                                    default == "1" || default.eq_ignore_ascii_case("true");
                            }
                            "max" => rating.maximum = Some(attribute_value()?.into_owned()),
                            _ => {}
                        }
                    }
                }
                stack.push(tag);
                if is_rating_value(&stack) {
                    value.clear();
                }
            }
            Event::End(_) => {
                if is_rating_value(&stack) {
                    if !rating.value.is_empty() {
                        return Err(failure("nfo_invalid"));
                    }
                    rating.value = value.trim().to_owned();
                    value.clear();
                } else if stack.len() == 3 && stack[1..] == ["ratings", "rating"] {
                    if !rating.value.is_empty() {
                        current.ratings.push(std::mem::take(&mut rating));
                    }
                } else if stack.len() == 2 {
                    current.fields.push((
                        stack[1].clone(),
                        type_name.clone(),
                        value.trim().to_owned(),
                    ));
                }
                if stack.pop().is_none() {
                    return Err(failure("nfo_invalid"));
                }
                if stack.is_empty() {
                    docs.push(std::mem::take(&mut current));
                }
            }
            Event::Text(text) => {
                if stack.len() == 2 || is_rating_value(&stack) {
                    value.push_str(&text);
                } else if stack.is_empty() && !text.trim().is_empty() {
                    return Err(failure("nfo_invalid"));
                }
            }
            Event::CData(text) => {
                if stack.len() == 2 || is_rating_value(&stack) {
                    value.push_str(&text);
                } else if stack.is_empty() {
                    return Err(failure("nfo_invalid"));
                }
            }
            Event::GeneralRef(reference) => {
                let c = resolve_reference(&reference).ok_or_else(|| failure("nfo_invalid"))?;
                if stack.len() == 2 || is_rating_value(&stack) {
                    value.push(c);
                } else if stack.is_empty() && !c.is_whitespace() {
                    return Err(failure("nfo_invalid"));
                }
            }
            Event::Decl(decl) => {
                if !stack.is_empty()
                    || !docs.is_empty()
                    || decl
                        .encoding()
                        .transpose()
                        .map_err(|_| failure("nfo_invalid"))?
                        .is_some_and(|e| !e.eq_ignore_ascii_case("utf-8"))
                {
                    return Err(failure("nfo_invalid"));
                }
            }
            Event::DocType(_) | Event::PI(_) => return Err(failure("nfo_invalid")),
            Event::Eof => break,
            _ => {}
        }
        if value.len() > 65536 {
            return Err(failure("nfo_limit"));
        }
    }
    if !stack.is_empty() || docs.is_empty() {
        return Err(failure("nfo_invalid"));
    }
    Ok(docs)
}
fn short(text: String, limit: usize) -> Result<String> {
    if text.len() > limit || text.chars().any(char::is_control) {
        return Err(failure("nfo_invalid"));
    }
    Ok(text)
}
pub(super) fn local_media(doc: &Document) -> Result<Media> {
    if let Some(id) = doc.identity()? {
        return media(doc, id, None);
    }
    let (id, provider) = if let Some(imdb) = doc.imdb_id()? {
        (
            crate::providers::imdb::imdb_number(&imdb).map_err(|_| failure("nfo_identity"))?,
            MetadataProviderKind::Imdb,
        )
    } else if doc.kind == "tvshow" {
        (
            doc.tvdb_id()?.ok_or_else(|| failure("nfo_identity"))?,
            MetadataProviderKind::Tvdb,
        )
    } else {
        return Err(failure("nfo_identity"));
    };
    let mut media = media(doc, id, None)?;
    if media.episode_group.is_some() {
        return Err(failure("nfo_identity"));
    }
    media.provider = provider;
    Ok(media)
}

pub(super) fn media(doc: &Document, id: u32, title: Option<String>) -> Result<Media> {
    let title = short(title.unwrap_or(doc.field("title")?), 200)?;
    if title.is_empty() {
        return Err(failure("nfo_identity"));
    }
    let mut year = doc.field("year")?;
    if year.is_empty() {
        year = doc.field("premiered")?.chars().take(4).collect();
    }
    if !year.is_empty() && (year.len() != 4 || year.parse::<u32>().is_err()) {
        return Err(failure("nfo_invalid"));
    }
    let overview = doc.field("plot")?;
    if overview.len() > 16384 {
        return Err(failure("nfo_limit"));
    }
    let rating = doc.rating()?;
    let list = |key: &str| -> Result<Option<Vec<String>>> {
        let values = doc
            .values(key)
            .map(|v| short(v.to_owned(), 200))
            .collect::<Result<Vec<_>>>()?;
        if values.len() > 64 {
            return Err(failure("nfo_limit"));
        }
        Ok((!values.is_empty()).then_some(values))
    };
    let runtime = doc.field("runtime")?;
    let runtime = if runtime.is_empty() {
        None
    } else {
        Some(
            runtime
                .parse::<u32>()
                .ok()
                .filter(|v| *v <= 10000)
                .ok_or_else(|| failure("nfo_invalid"))?,
        )
    };
    Ok(Media {
        episode_group: doc.episode_group()?,
        episode_order_revision: None,
        provider: Default::default(),
        imdb_id: doc.imdb_id()?,
        facts: MediaFacts {
            genre_names: list("genre")?,
            companies: list("studio")?,
            runtime,
            content_rating: {
                let value = short(doc.field("mpaa")?, 200)?;
                (!value.is_empty()).then_some(value)
            },
            ..Default::default()
        },
        id,
        kind: if doc.kind == "movie" { "movie" } else { "tv" }.into(),
        title,
        original_title: short(doc.field("originaltitle")?, 200)?,
        aliases: Vec::new(),
        original_language: None,
        year,
        overview,
        // Import never fetches or displays arbitrary sidecar URLs.
        poster: None,
        backdrop: None,
        rating,
    })
}
pub(super) fn episodes(docs: &[Document]) -> Result<(u32, Vec<u32>, Option<u32>)> {
    let mut season = None;
    let mut ids = HashSet::new();
    let mut episodes = Vec::new();
    for doc in docs {
        if doc.kind != "episodedetails" {
            return Err(failure("nfo_identity"));
        }
        let current = doc
            .field("season")?
            .parse::<u32>()
            .ok()
            .filter(|v| *v <= 99)
            .ok_or_else(|| failure("nfo_identity"))?;
        if season.is_some_and(|s| s != current) {
            return Err(failure("nfo_identity"));
        }
        season = Some(current);
        let episode = positive(&doc.field("episode")?)?;
        if episode > 999 || episodes.contains(&episode) {
            return Err(failure("nfo_identity"));
        }
        episodes.push(episode);
        if let Some(id) = doc.identity()? {
            ids.insert(id);
        }
    }
    if ids.len() > 1 || episodes.is_empty() {
        return Err(failure("nfo_identity"));
    }
    // Missing per-episode show IDs are resolved from the same validated parent sidecar.
    episodes.sort_unstable();
    Ok((
        season.ok_or_else(|| failure("nfo_identity"))?,
        episodes,
        ids.into_iter().next(),
    ))
}
pub(super) fn episode_group(docs: &[Document]) -> Result<Option<String>> {
    let groups = docs
        .iter()
        .map(Document::episode_group)
        .collect::<Result<HashSet<_>>>()?;
    if groups.len() != 1 {
        return Err(failure("nfo_identity"));
    }
    Ok(groups.into_iter().next().flatten())
}
pub(super) fn show_title(docs: &[Document]) -> Result<String> {
    let titles = docs
        .iter()
        .map(|d| d.field("showtitle"))
        .collect::<Result<HashSet<_>>>()?;
    if titles.len() != 1 {
        return Err(failure("nfo_identity"));
    }
    titles
        .into_iter()
        .next()
        .ok_or_else(|| failure("nfo_identity"))
}
