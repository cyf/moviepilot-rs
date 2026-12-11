//! Kodi-compatible NFO output. XML text is escaped and invalid XML 1.0 controls are removed.
use crate::{models::*, AppError, Result};
use quick_xml::{
    events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event},
    Writer,
};

struct Xml(Writer<Vec<u8>>);
impl Xml {
    fn new() -> Result<Self> {
        let mut xml = Self(Writer::new_with_indent(Vec::new(), b' ', 2));
        xml.0.write_event(Event::Decl(BytesDecl::new(
            "1.0",
            Some("UTF-8"),
            Some("yes"),
        )))?;
        Ok(xml)
    }
    fn start(&mut self, tag: &str, attrs: &[(&str, &str)]) -> Result<()> {
        let mut event = BytesStart::new(tag);
        for (key, value) in attrs {
            event.push_attribute((*key, *value));
        }
        self.0.write_event(Event::Start(event))?;
        Ok(())
    }
    fn end(&mut self, tag: &str) -> Result<()> {
        self.0.write_event(Event::End(BytesEnd::new(tag)))?;
        Ok(())
    }
    fn value(&mut self, tag: &str, value: impl ToString) -> Result<()> {
        self.attr_value(tag, &value.to_string(), &[])
    }
    fn attr_value(&mut self, tag: &str, value: &str, attrs: &[(&str, &str)]) -> Result<()> {
        self.start(tag, attrs)?;
        let value: String = value
            .chars()
            .filter(|c| {
                matches!(*c, '\t' | '\r' | '\n')
                    || (*c >= '\u{20}' && *c != '\u{fffe}' && *c != '\u{ffff}')
            })
            .collect();
        self.0.write_event(Event::Text(BytesText::new(&value)))?;
        self.end(tag)
    }
    fn done(self) -> Result<String> {
        String::from_utf8(self.0.into_inner())
            .map_err(|_| AppError::new("nfo_output", "Generated NFO is not valid UTF-8."))
    }
    fn year_from_date(&mut self, date: &str) -> Result<()> {
        let year = date
            .get(..4)
            .filter(|year| year.bytes().all(|digit| digit.is_ascii_digit()))
            .unwrap_or_default();
        self.value("year", year)
    }
    fn people(
        &mut self,
        directors: &[String],
        writers: &[String],
        cast: &[CastMember],
    ) -> Result<()> {
        for name in directors {
            self.value("director", name)?;
        }
        for name in writers {
            self.value("credits", name)?;
        }
        for actor in cast {
            self.start("actor", &[])?;
            self.value("name", &actor.name)?;
            self.value("type", "Actor")?;
            self.value("role", &actor.role)?;
            self.value("order", actor.order)?;
            if let Some(id) = actor.id.filter(|id| *id > 0) {
                self.value("tmdbid", id)?;
                self.value("profile", format!("https://www.themoviedb.org/person/{id}"))?;
            }
            if let Some(url) = &actor.thumbnail {
                self.value("thumb", url)?;
            }
            self.end("actor")?;
        }
        Ok(())
    }
    fn art(&mut self, poster: Option<&str>, fanart: Option<&str>) -> Result<()> {
        if let Some(url) = poster {
            self.attr_value("thumb", url, &[("aspect", "poster")])?;
        }
        if let Some(url) = fanart {
            self.start("fanart", &[])?;
            self.value("thumb", url)?;
            self.end("fanart")?;
        }
        Ok(())
    }
}
pub fn media(metadata: &MediaMetadata) -> Result<String> {
    metadata.media.require_tmdb()?;
    let mut xml = Xml::new()?;
    let m = &metadata.media;
    let root = if m.kind == "tv" { "tvshow" } else { "movie" };
    xml.start(root, &[])?;
    if let Some(group) = &m.episode_group {
        xml.value("episodegroup", group)?;
    }
    xml.value("title", &m.title)?;
    xml.value("originaltitle", &m.original_title)?;
    xml.value("year", &m.year)?;
    xml.value("plot", &m.overview)?;
    xml.value("outline", &m.overview)?;
    xml.value("tagline", &metadata.tagline)?;
    xml.value("premiered", &metadata.release_date)?;
    if let Some(collection) = metadata.collection.as_ref().filter(|_| m.kind == "movie") {
        xml.start("set", &[])?;
        xml.value("name", &collection.name)?;
        if !collection.overview.trim().is_empty() {
            xml.value("overview", &collection.overview)?;
        }
        xml.end("set")?;
    }
    if m.kind == "tv" {
        xml.value("season", -1)?;
        xml.value("episode", -1)?;
    }
    xml.value("rating", m.rating)?;
    if let Some(rating) = m
        .facts
        .content_rating
        .as_deref()
        .map(str::trim)
        .filter(|rating| !rating.is_empty())
    {
        xml.value("mpaa", rating)?;
    }
    if let Some(runtime) = metadata.runtime_minutes {
        xml.value("runtime", runtime)?;
    }
    let imdb_id = metadata
        .imdb_id
        .as_deref()
        .into_iter()
        .chain(m.imdb_id.as_deref())
        .find(|id| crate::search::valid_imdb_id(id));
    xml.attr_value(
        "uniqueid",
        &m.id.to_string(),
        &[
            ("type", "tmdb"),
            ("default", if imdb_id.is_some() { "false" } else { "true" }),
        ],
    )?;
    xml.value("tmdbid", m.id)?;
    if let Some(id) = imdb_id {
        xml.attr_value("uniqueid", id, &[("type", "imdb"), ("default", "true")])?;
        xml.value("imdbid", id)?;
    }
    if let Some(id) = metadata.tvdb_id.filter(|id| *id > 0) {
        xml.value("tvdbid", id)?;
        xml.attr_value(
            "uniqueid",
            &id.to_string(),
            &[("type", "tvdb"), ("default", "false")],
        )?;
    }
    for genre in &metadata.genres {
        xml.value("genre", genre)?;
    }
    for studio in &metadata.studios {
        xml.value("studio", studio)?;
    }
    for country in &metadata.countries {
        xml.value("country", country)?;
    }
    xml.people(&metadata.directors, &metadata.writers, &metadata.cast)?;
    xml.art(m.poster.as_deref(), m.backdrop.as_deref())?;
    xml.end(root)?;
    xml.done()
}
pub fn season(show: &MediaMetadata, season: &SeasonMetadata) -> Result<String> {
    show.media.require_tmdb()?;
    let mut xml = Xml::new()?;
    xml.start("season", &[])?;
    if let Some(group) = &show.media.episode_group {
        xml.value("episodegroup", group)?;
    }
    xml.value("title", &season.title)?;
    xml.value("showtitle", &show.media.title)?;
    xml.value("seasonnumber", season.season)?;
    xml.value("plot", &season.overview)?;
    xml.value("outline", &season.overview)?;
    xml.value("premiered", &season.air_date)?;
    xml.value("releasedate", &season.air_date)?;
    xml.year_from_date(&season.air_date)?;
    xml.attr_value(
        "uniqueid",
        &season.id.to_string(),
        &[("type", "tmdb"), ("default", "true")],
    )?;
    xml.art(season.poster.as_deref(), None)?;
    xml.end("season")?;
    xml.done()
}
/// Render an ordered season without inventing a TMDB ID for an alternate group.
pub(crate) fn ordered_season(
    show: &MediaMetadata,
    season: &crate::episode_groups::service::OrderedSeason,
) -> Result<String> {
    show.media.require_tmdb()?;
    let mut xml = Xml::new()?;
    xml.start("season", &[])?;
    if let Some(group) = &show.media.episode_group {
        xml.value("episodegroup", group)?;
    }
    xml.value("title", &season.title)?;
    xml.value("showtitle", &show.media.title)?;
    xml.value("seasonnumber", season.season)?;
    xml.value("plot", &season.overview)?;
    xml.value("outline", &season.overview)?;
    xml.value("premiered", &season.air_date)?;
    xml.value("releasedate", &season.air_date)?;
    xml.year_from_date(&season.air_date)?;
    if let Some(id) = season.metadata_id {
        xml.attr_value(
            "uniqueid",
            &id.to_string(),
            &[("type", "tmdb"), ("default", "true")],
        )?;
    }
    xml.art(season.poster.as_deref(), None)?;
    xml.end("season")?;
    xml.done()
}
pub fn episodes(show: &MediaMetadata, episodes: &[EpisodeMetadata]) -> Result<String> {
    show.media.require_tmdb()?;
    let mut xml = Xml::new()?;
    // Kodi's multi-episode NFO convention uses one sibling block per episode, even for non-contiguous episodes.
    for ep in episodes {
        xml.start("episodedetails", &[])?;
        if let Some(group) = &show.media.episode_group {
            xml.value("episodegroup", group)?;
        }
        xml.value("title", &ep.title)?;
        xml.value("showtitle", &show.media.title)?;
        xml.value("season", ep.season)?;
        xml.value("episode", ep.episode)?;
        xml.value("plot", &ep.overview)?;
        xml.value("outline", &ep.overview)?;
        xml.value("aired", &ep.air_date)?;
        xml.year_from_date(&ep.air_date)?;
        xml.value("rating", ep.rating)?;
        if let Some(runtime) = ep.runtime_minutes {
            xml.value("runtime", runtime)?;
        }
        xml.attr_value(
            "uniqueid",
            &ep.id.to_string(),
            &[("type", "tmdb"), ("default", "true")],
        )?;
        xml.value("id", ep.id)?;
        xml.value("tmdbid", ep.id)?;
        xml.attr_value("showid", &show.media.id.to_string(), &[("type", "tmdb")])?;
        xml.people(&ep.directors, &ep.writers, &ep.cast)?;
        if let Some(url) = &ep.still {
            xml.value("thumb", url)?;
        }
        xml.end("episodedetails")?;
    }
    xml.done()
}
