use regex::Regex;
use std::{borrow::Cow, sync::LazyLock};

pub(crate) static TMDB: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)[\[{(](?:tmdb|tmdbid)[=:-]\s*(\d+)\s*[\]})]").ok());
pub(crate) static BRACED: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\{\[([^\[\]{}]+)\]\}").ok());

#[derive(Default)]
pub(crate) struct Tags {
    pub ids: Vec<u32>,
    pub tv: Option<bool>,
    pub season: Option<u32>,
    pub episodes: Option<Vec<u32>>,
    pub conflict: bool,
}

fn merge<T: PartialEq>(field: &mut Option<T>, value: T) -> bool {
    match field {
        Some(previous) => *previous == value,
        None => {
            *field = Some(value);
            true
        }
    }
}

pub(crate) fn tmdb_tags(title: &str) -> (Tags, Cow<'_, str>) {
    let mut parsed = Tags::default();
    let Some(braced) = BRACED.as_ref() else {
        return (parsed, Cow::Borrowed(title));
    };
    let tags = braced.replace_all(title, |capture: &regex::Captures<'_>| {
        let mut recognized = false;
        for (key, value) in capture[1]
            .split(';')
            .filter_map(|part| part.split_once('='))
        {
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "tmdb" | "tmdbid" => remember(&mut parsed.ids, value),
                "type" if value.eq_ignore_ascii_case("tv") => {
                    parsed.conflict |= !merge(&mut parsed.tv, true);
                }
                "type"
                    if ["movie", "movies"]
                        .iter()
                        .any(|kind| value.eq_ignore_ascii_case(kind)) =>
                {
                    parsed.conflict |= !merge(&mut parsed.tv, false);
                }
                "s" => {
                    parsed.conflict |= !merge(&mut parsed.tv, true);
                    let season = value.parse::<u32>().ok().filter(|season| *season <= 99);
                    parsed.conflict |=
                        !season.is_some_and(|season| merge(&mut parsed.season, season));
                }
                "e" => {
                    parsed.conflict |= !merge(&mut parsed.tv, true);
                    let (first, last) = value.split_once('-').unwrap_or((value, value));
                    let episodes = first
                        .trim()
                        .parse::<u32>()
                        .ok()
                        .zip(last.trim().parse::<u32>().ok())
                        .filter(|(first, _)| *first > 0)
                        .map_or_else(Vec::new, |(first, last)| super::range(first, last));
                    parsed.conflict |=
                        episodes.is_empty() || !merge(&mut parsed.episodes, episodes);
                }
                _ => continue,
            }
            recognized = true;
        }
        if recognized {
            " ".into()
        } else {
            capture[0].to_owned()
        }
    });
    let Some(tmdb) = TMDB.as_ref() else {
        return (parsed, tags);
    };
    let title = tmdb.replace_all(&tags, |capture: &regex::Captures<'_>| {
        let tag = capture[0].as_bytes();
        if !matches!(
            (tag[0], tag[tag.len() - 1]),
            (b'[', b']') | (b'{', b'}') | (b'(', b')')
        ) {
            return capture[0].to_owned();
        }
        remember(&mut parsed.ids, &capture[1]);
        " ".to_owned()
    });
    match title {
        Cow::Owned(title) => (parsed, Cow::Owned(title)),
        Cow::Borrowed(_) => (parsed, tags),
    }
}

fn remember(ids: &mut Vec<u32>, raw: &str) {
    if let Ok(id) = raw.parse::<u32>() {
        if id > 0 && ids.len() < 2 && !ids.contains(&id) {
            ids.push(id);
        }
    }
}
