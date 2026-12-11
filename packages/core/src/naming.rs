//! Local, bounded Jinja-style path rendering. No loader, filesystem or service globals.
use crate::{models::*, recognize, AppError, Result};
pub(crate) mod customization;
use minijinja::{context, value::Value, Environment, UndefinedBehavior};
use std::{io::Write, path::PathBuf};

const VARIABLES: &[&str] = &[
    "title",
    "en_title",
    "original_title",
    "name",
    "en_name",
    "year",
    "release_date",
    "content_rating",
    "original_language",
    "status",
    "tmdbid",
    "imdbid",
    "tvdbid",
    "doubanid",
    "bangumiid",
    "anilistid",
    "media_id",
    "media_source",
    "vote_average",
    "overview",
    "tagline",
    "runtime",
    "genres",
    "studios",
    "countries",
    "networks",
    "customization",
    "poster",
    "backdrop",
    "kind",
    "type",
    "original_name",
    "fileExt",
    "multiple_files",
    "season",
    "season_fmt",
    "season_year",
    "episode",
    "season_episode",
    "season_number",
    "episode_numbers",
    "episode_group",
    "effect",
    "releaseGroup",
    "videoCodec",
    "audioCodec",
    "webSource",
    "fps",
    "videoFormat",
    "resourceType",
    "edition",
    "movie_cut",
    "resource_term",
    "videoBit",
    "title_year",
    "episode_title",
    "episode_date",
    "total_episodes",
    "episode_count",
    "next_episode_date",
    "actors",
    "directors",
    "writers",
    "part",
    "proper",
    "category",
    "category_name",
    "category_path",
    "collection_name",
    "collection_id",
];
#[derive(Debug, Clone, Default)]
pub(crate) struct NamingCatalog {
    pub english_title: Option<String>,
    pub imdb_id: Option<String>,
    pub overview: String,
    pub tagline: String,
    pub release_date: String,
    pub content_rating: String,
    pub original_language: String,
    pub status: String,
    pub tvdb_id: Option<u32>,
    pub douban_id: Option<u32>,
    pub bangumi_id: Option<u32>,
    pub anilist_id: Option<u32>,
    pub runtime: Option<u32>,
    pub episode_count: Option<u32>,
    pub next_episode_date: String,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub countries: Vec<String>,
    pub networks: Vec<String>,
    pub poster: Option<String>,
    pub backdrop: Option<String>,
    pub actors: String,
    pub directors: String,
    pub writers: String,
    pub collection_name: String,
    pub collection_id: Option<u32>,
    pub seasons: Vec<NamingSeason>,
}
#[derive(Debug, Clone)]
pub(crate) struct NamingSeason {
    pub season: u32,
    pub year: String,
    pub episodes: Vec<NamingEpisode>,
}
#[derive(Debug, Clone)]
pub(crate) struct NamingEpisode {
    pub episode: u32,
    pub title: String,
    pub air_date: String,
}
#[derive(Default, Clone, Copy)]
pub(crate) struct RenderContext<'a> {
    pub recognition: Option<&'a ReleaseRecognition>,
    pub classification: Option<&'a ClassificationSnapshot>,
    pub catalog: Option<&'a NamingCatalog>,
    pub customization: &'a [fancy_regex::Regex],
}

pub(crate) fn needs_catalog(rules: &NamingRules, media: &Media) -> bool {
    let templates: &[&str] = match media.kind.as_str() {
        "movie" => &[&rules.movie],
        "tv" => &[&rules.tv, &rules.unrecognized_tv],
        _ => return false,
    };
    let needs_imdb_id = media
        .imdb_id
        .as_deref()
        .is_none_or(|id| !crate::search::valid_imdb_id(id));
    let needs_provider_ids = media.provider == MetadataProviderKind::Tmdb;
    templates.iter().any(|template| {
        [
            "en_title",
            "actors",
            "directors",
            "writers",
            "collection_name",
            "collection_id",
            "tagline",
            "runtime",
            "genres",
            "studios",
            "countries",
            "networks",
            "release_date",
            "content_rating",
            "original_language",
            "status",
            "episode_count",
            "next_episode_date",
        ]
        .into_iter()
        .any(|name| mentions(template, name))
            || (needs_imdb_id && mentions(template, "imdbid"))
            || (needs_provider_ids
                && ["tvdbid", "doubanid", "bangumiid", "anilistid"]
                    .into_iter()
                    .any(|name| mentions(template, name)))
            || (media.overview.trim().is_empty() && mentions(template, "overview"))
            || (media
                .poster
                .as_deref()
                .is_none_or(|url| url.trim().is_empty())
                && mentions(template, "poster"))
            || (media
                .backdrop
                .as_deref()
                .is_none_or(|url| url.trim().is_empty())
                && mentions(template, "backdrop"))
    }) || (media.kind == "tv" && needs_season_catalog(rules))
}

pub(crate) fn needs_season_catalog(rules: &NamingRules) -> bool {
    [&rules.tv, &rules.unrecognized_tv]
        .into_iter()
        .any(|template| {
            [
                "episode_title",
                "episode_date",
                "total_episodes",
                "season_year",
            ]
            .into_iter()
            .any(|name| mentions(template, name))
        })
}
fn mentions(template: &str, name: &str) -> bool {
    template
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|word| word == name)
}

fn template_error(message: impl Into<String>) -> AppError {
    AppError::new("naming_template", message)
}
fn path_error() -> AppError {
    AppError::new("naming_path", "Naming rules must produce a portable relative media path, with its original extension and no empty, reserved or traversal components.")
}
fn filename_text(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        safe_name(trimmed)
    }
}
fn catalog_fields(
    catalog: Option<&NamingCatalog>,
    season: Option<u32>,
    episodes: &[u32],
) -> (String, String, u32, String) {
    let Some(catalog) = catalog else {
        return (String::new(), String::new(), 0, String::new());
    };
    let actors = filename_text(&catalog.actors);
    let Some(season) =
        season.and_then(|season| catalog.seasons.iter().find(|row| row.season == season))
    else {
        return (String::new(), String::new(), 0, actors);
    };
    let total = u32::try_from(season.episodes.len()).unwrap_or(u32::MAX);
    let matched = episodes.first().and_then(|number| {
        season
            .episodes
            .iter()
            .find(|episode| episode.episode == *number)
    });
    (
        filename_text(matched.map(|episode| episode.title.as_str()).unwrap_or("")),
        filename_text(
            matched
                .map(|episode| episode.air_date.as_str())
                .unwrap_or(""),
        ),
        total,
        actors,
    )
}
fn template_token(value: &Option<String>) -> String {
    match value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(value) => safe_name(value),
        None => String::new(),
    }
}
fn reserved(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_uppercase();
    ["CON", "PRN", "AUX", "NUL", "CLOCK$", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|v| {
                v.chars().count() == 1
                    && matches!(v.chars().next(), Some('1'..='9' | '¹' | '²' | '³'))
            })
        })
}

/// Field values cannot add path components. Keep byte lengths portable to Unix filesystems too.
pub fn safe_name(name: &str) -> String {
    let value: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut value = value.trim().trim_end_matches(['.', ' ']).to_string();
    while value.len() > 150 {
        value.pop();
    }
    value = value.trim_end_matches(['.', ' ']).to_string();
    if value.is_empty() || value == "." || value == ".." {
        value = "Untitled".into();
    }
    if reserved(&value) {
        value.insert(0, '_');
    }
    value
}

fn environment() -> Environment<'static> {
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.set_fuel(Some(20_000));
    env.set_recursion_limit(32);
    env
}

fn checked_template<'a>(
    env: &'a Environment<'_>,
    template: &'a str,
) -> Result<minijinja::Template<'a, 'a>> {
    if template.is_empty() || template.len() > 4096 {
        return Err(template_error(
            "Each naming template must contain 1–4096 bytes.",
        ));
    }
    let compiled = env
        .template_from_str(template)
        .map_err(|e| template_error(e.to_string()))?;
    if compiled
        .undeclared_variables(false)
        .iter()
        .any(|v| !VARIABLES.contains(&v.as_str()) && !env.globals().any(|(name, _)| name == v))
    {
        return Err(template_error(
            "The naming template references an unsupported variable.",
        ));
    }
    Ok(compiled)
}

struct Output(Vec<u8>);
impl Write for Output {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + buf.len() > 2048 {
            return Err(std::io::Error::other("Naming output exceeds 2048 bytes."));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn context(
    media: &Media,
    filename: &str,
    multiple_files: bool,
    details: RenderContext<'_>,
) -> Result<(Value, String, bool)> {
    crate::episode_groups::validate_selection(media.episode_group.as_deref())?;
    if media.episode_group.is_some()
        && (media.kind != "tv" || media.provider != MetadataProviderKind::Tmdb)
    {
        return Err(template_error(
            "Episode groups require a TMDB television identity.",
        ));
    }
    if media.id == 0
        || !["movie", "tv"].contains(&media.kind.as_str())
        || filename.len() > 1024
        || filename.contains(['/', '\\'])
        || filename.chars().any(char::is_control)
    {
        return Err(template_error(
            "Provide a movie/TV identity and a single video filename.",
        ));
    }
    let file = std::path::Path::new(filename);
    let ext = file
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default();
    if !crate::library::supported(file) {
        return Err(path_error());
    }
    let stem = file
        .file_stem()
        .and_then(|v| v.to_str())
        .unwrap_or_default();
    let fallback;
    let recognition = if let Some(recognized) = details.recognition {
        recognized
    } else {
        fallback = recognize::recognize(stem);
        &fallback
    };
    let season_number = recognition
        .season
        .or_else(|| (!recognition.episodes.is_empty()).then_some(1));
    let season = season_number.map(|v| format!("{v:02}")).unwrap_or_default();
    let season_fmt = season_number
        .map(|value| format!("S{value:02}"))
        .unwrap_or_default();
    let episode = recognition
        .episodes
        .iter()
        .map(|v| format!("{v:02}"))
        .collect::<Vec<_>>()
        .join("-");
    let known = season_number.is_some() && !recognition.episodes.is_empty();
    let season_episode = if known {
        format!(
            "S{season}{}",
            recognition
                .episodes
                .iter()
                .map(|v| format!("E{v:02}"))
                .collect::<String>()
        )
    } else {
        String::new()
    };
    let customization = customization::extract(details.customization, stem)?;
    let source = recognition.source.label();
    let video_format = if recognition.resolution > 0 {
        format!("{}p", recognition.resolution)
    } else {
        String::new()
    };
    let effect = recognition.effect.clone().unwrap_or_default();
    let edition = recognition.edition();
    let movie_cut = (media.kind == "movie")
        .then(|| recognize::movie_cut(stem))
        .flatten()
        .unwrap_or_default();
    let resource_term = [source, effect.as_str(), video_format.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let video_bit = recognition
        .video_codec
        .as_deref()
        .and_then(|codec| codec.split_whitespace().last())
        .filter(|bit| matches!(*bit, "8bit" | "10bit" | "12bit" | "16bit"))
        .unwrap_or("");
    let year = if media.year.trim().is_empty() {
        recognition
            .year
            .map(|year| year.to_string())
            .unwrap_or_default()
    } else {
        filename_text(&media.year)
    };
    let title_year = if year.is_empty() {
        safe_name(&media.title)
    } else {
        format!("{} ({year})", safe_name(&media.title))
    };
    let release_date = details
        .catalog
        .map(|catalog| filename_text(&catalog.release_date))
        .unwrap_or_default();
    let content_rating = details
        .catalog
        .map(|catalog| filename_text(&catalog.content_rating))
        .unwrap_or_default();
    let original_language = details
        .catalog
        .map(|catalog| filename_text(&catalog.original_language))
        .unwrap_or_default();
    let status = details
        .catalog
        .map(|catalog| filename_text(&catalog.status))
        .unwrap_or_default();
    let episode_count = details.catalog.and_then(|catalog| catalog.episode_count);
    let next_episode_date = details
        .catalog
        .map(|catalog| filename_text(&catalog.next_episode_date))
        .unwrap_or_default();
    let (episode_title, episode_date, total_episodes, actors) =
        catalog_fields(details.catalog, season_number, &recognition.episodes);
    let directors = details
        .catalog
        .map(|catalog| filename_text(&catalog.directors))
        .unwrap_or_default();
    let writers = details
        .catalog
        .map(|catalog| filename_text(&catalog.writers))
        .unwrap_or_default();
    let collection_name = details
        .catalog
        .map(|catalog| filename_text(&catalog.collection_name))
        .unwrap_or_default();
    let collection_id = details.catalog.and_then(|catalog| catalog.collection_id);
    let season_year = details
        .catalog
        .and_then(|catalog| {
            catalog
                .seasons
                .iter()
                .find(|season| Some(season.season) == season_number)
        })
        .map(|season| season.year.as_str())
        .unwrap_or_default();
    let extension = format!(".{ext}");
    let provider = serde_json::to_value(media.provider)?;
    let media_type = match media.kind.as_str() {
        "movie" => "电影",
        "tv" => "电视剧",
        _ => "",
    };
    let english_title = if media.original_language.as_deref() == Some("en") {
        &media.original_title
    } else {
        details
            .catalog
            .and_then(|catalog| catalog.english_title.as_deref())
            .unwrap_or(&media.original_title)
    };
    let english_title = filename_text(english_title);
    let is_english_name =
        |name: &str| name.is_ascii() && name.bytes().any(|byte| byte.is_ascii_alphabetic());
    let english_name = if is_english_name(&recognition.title) {
        filename_text(&recognition.title)
    } else {
        recognition
            .title
            .split(['/', '／'])
            .map(str::trim)
            .find(|name| is_english_name(name))
            .map(filename_text)
            .unwrap_or_default()
    };
    let imdb_id = media
        .imdb_id
        .as_deref()
        .filter(|value| crate::search::valid_imdb_id(value))
        .or_else(|| {
            details
                .catalog
                .and_then(|catalog| catalog.imdb_id.as_deref())
        })
        .unwrap_or_default();
    let tvdb_id = details
        .catalog
        .and_then(|catalog| catalog.tvdb_id)
        .or_else(|| (media.provider == MetadataProviderKind::Tvdb).then_some(media.id));
    let douban_id = details
        .catalog
        .and_then(|catalog| catalog.douban_id)
        .or_else(|| (media.provider == MetadataProviderKind::Douban).then_some(media.id));
    let bangumi_id = details
        .catalog
        .and_then(|catalog| catalog.bangumi_id)
        .or_else(|| (media.provider == MetadataProviderKind::Bangumi).then_some(media.id));
    let anilist_id = details
        .catalog
        .and_then(|catalog| catalog.anilist_id)
        .or_else(|| (media.provider == MetadataProviderKind::AniList).then_some(media.id));
    let overview = if media.overview.trim().is_empty() {
        details
            .catalog
            .map(|catalog| catalog.overview.as_str())
            .unwrap_or_default()
    } else {
        &media.overview
    };
    let poster = media
        .poster
        .as_deref()
        .filter(|url| !url.trim().is_empty())
        .or_else(|| {
            details
                .catalog
                .and_then(|catalog| catalog.poster.as_deref())
        })
        .unwrap_or_default();
    let backdrop = media
        .backdrop
        .as_deref()
        .filter(|url| !url.trim().is_empty())
        .or_else(|| {
            details
                .catalog
                .and_then(|catalog| catalog.backdrop.as_deref())
        })
        .unwrap_or_default();
    let tagline = details
        .catalog
        .map(|catalog| filename_text(&catalog.tagline))
        .unwrap_or_default();
    let runtime = details.catalog.and_then(|catalog| catalog.runtime);
    let catalog_names = |field: fn(&NamingCatalog) -> &[String]| {
        details
            .catalog
            .into_iter()
            .flat_map(field)
            .map(|value| filename_text(value))
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
    };
    if let Some(classification) = details.classification {
        crate::classification::validate_snapshot(classification, media)?;
    }
    let selected = details.classification.and_then(|s| s.effective.as_ref());
    Ok((
        context!(
            title => safe_name(&media.title), en_title => english_title,
            original_title => safe_name(&media.original_title),
            name => if recognition.title.is_empty() { String::new() } else { safe_name(&recognition.title) },
            en_name => english_name,
            year => year,
            release_date => release_date, content_rating => content_rating,
            original_language => original_language, status => status,
            tmdbid => (media.provider == MetadataProviderKind::Tmdb).then_some(media.id),
            kind => media.kind.clone(), type => media_type, original_name => safe_name(stem),
            imdbid => imdb_id,
            tvdbid => tvdb_id, doubanid => douban_id,
            bangumiid => bangumi_id, anilistid => anilist_id,
            media_id => media.id.to_string(), media_source => provider.as_str().unwrap_or_default(),
            vote_average => media.rating,
            overview => filename_text(overview),
            tagline => tagline,
            runtime => runtime,
            genres => catalog_names(|catalog| &catalog.genres),
            studios => catalog_names(|catalog| &catalog.studios),
            countries => catalog_names(|catalog| &catalog.countries),
            networks => catalog_names(|catalog| &catalog.networks),
            customization => filename_text(&customization),
            poster => filename_text(poster),
            backdrop => filename_text(backdrop),
            fileExt => extension.clone(), multiple_files => multiple_files,
            season => season, season_fmt => season_fmt, season_year => season_year,
            episode => episode, season_episode => season_episode,
            season_number => season_number, episode_numbers => &recognition.episodes,
            episode_group => media.episode_group.as_deref().unwrap_or("aired"),
            videoFormat => video_format, resourceType => source,
            edition => edition, movie_cut => movie_cut, resource_term => resource_term, videoBit => video_bit,
            title_year => title_year,
            episode_title => episode_title, episode_date => episode_date,
            total_episodes => total_episodes, actors => actors,
            episode_count => episode_count, next_episode_date => next_episode_date,
            directors => directors, writers => writers,
            collection_name => collection_name, collection_id => collection_id,
            part => recognition.part.clone().unwrap_or_default(), effect => effect,
            releaseGroup => template_token(&recognition.release_group),
            videoCodec => template_token(&recognition.video_codec),
            audioCodec => template_token(&recognition.audio_codec),
            webSource => template_token(&recognition.web_source),
            fps => recognition.fps,
            proper => recognition.proper,
            category => selected.map(|s| s.path.join("/")).unwrap_or_default(),
            category_name => selected.map(|s| safe_name(&s.name)).unwrap_or_default(),
            category_path => selected.map(|s| s.path.clone()).unwrap_or_default(),
        ),
        extension,
        known,
    ))
}

fn render(env: &Environment<'_>, template: &str, ctx: Value, extension: &str) -> Result<String> {
    let compiled = checked_template(env, template)?;
    let mut output = Output(Vec::new());
    compiled
        .render_captured_to(ctx, &mut output)
        .map_err(|e| template_error(e.to_string()))?;
    let output = String::from_utf8(output.0).map_err(|_| path_error())?;
    checked_path(output, extension)
}
pub(crate) fn checked_path(output: String, extension: &str) -> Result<String> {
    let parts = output.split('/').collect::<Vec<_>>();
    if output.len() > 2048
        || parts.len() > 12
        || parts.iter().any(|part| {
            part.is_empty()
                || *part == "."
                || *part == ".."
                || part.len() > 240
                || part.trim() != *part
                || part.ends_with('.')
                || reserved(part)
                || part
                    .chars()
                    .any(|c| c.is_control() || "<>:\"\\|?*".contains(c))
        })
        || !output.ends_with(extension)
        || parts.last().is_none_or(|v| v.len() <= extension.len())
    {
        return Err(path_error());
    }
    Ok(output)
}
fn classified(
    env: &Environment<'_>,
    template: &str,
    output: String,
    extension: &str,
    snapshot: Option<&ClassificationSnapshot>,
) -> Result<String> {
    let Some(snapshot) = snapshot.filter(|s| s.category_folders) else {
        return Ok(output);
    };
    let Some(selected) = snapshot.effective.as_ref().filter(|s| !s.path.is_empty()) else {
        return Ok(output);
    };
    let variables = checked_template(env, template)?.undeclared_variables(false);
    if ["category", "category_path", "category_name"]
        .iter()
        .any(|v| variables.contains(*v))
    {
        return Ok(output);
    }
    let category = selected.path.join("/");
    let path = if let Some((first, rest)) = output.split_once('/') {
        format!("{first}/{category}/{rest}")
    } else {
        format!("{category}/{output}")
    };
    checked_path(path, extension)
}

pub struct Renderer(Environment<'static>);
impl Renderer {
    pub fn new(rules: &NamingRules) -> Result<Self> {
        let env = environment();
        for template in [&rules.movie, &rules.tv, &rules.unrecognized_tv] {
            checked_template(&env, template)?;
        }
        Ok(Self(env))
    }
    pub fn path(
        &self,
        rules: &NamingRules,
        media: &Media,
        filename: &str,
        multiple_files: bool,
    ) -> Result<PathBuf> {
        self.path_with_recognition(rules, media, filename, multiple_files, None)
    }
    pub(crate) fn path_with_recognition(
        &self,
        rules: &NamingRules,
        media: &Media,
        filename: &str,
        multiple_files: bool,
        recognition: Option<&ReleaseRecognition>,
    ) -> Result<PathBuf> {
        self.path_in_context(
            rules,
            media,
            filename,
            multiple_files,
            RenderContext {
                recognition,
                ..RenderContext::default()
            },
        )
    }
    pub(crate) fn path_in_context(
        &self,
        rules: &NamingRules,
        media: &Media,
        filename: &str,
        multiple_files: bool,
        details: RenderContext<'_>,
    ) -> Result<PathBuf> {
        let (ctx, extension, known) = context(media, filename, multiple_files, details)?;
        let template = if media.kind == "movie" {
            &rules.movie
        } else if known {
            &rules.tv
        } else {
            &rules.unrecognized_tv
        };
        let output = render(&self.0, template, ctx, &extension)?;
        let output = classified(
            &self.0,
            template,
            output,
            &extension,
            details.classification,
        )?;
        Ok(output.split('/').collect())
    }
}

pub fn preview(request: &NamingPreviewRequest) -> Result<String> {
    preview_with_words(request, &crate::recognize::words::Words::new(&[])?)
}
pub(crate) fn preview_with_words(
    request: &NamingPreviewRequest,
    words: &crate::recognize::words::Words,
) -> Result<String> {
    preview_classified(request, words, None, &[])
}
pub(crate) fn preview_classified(
    request: &NamingPreviewRequest,
    words: &crate::recognize::words::Words,
    classification: Option<&ClassificationSnapshot>,
    customization: &[fancy_regex::Regex],
) -> Result<String> {
    let renderer = Renderer::new(&request.rules)?;
    let recognition = words.recognize(
        std::path::Path::new(&request.filename)
            .file_stem()
            .and_then(|v| v.to_str())
            .unwrap_or_default(),
    )?;
    let path = renderer.path_in_context(
        &request.rules,
        &request.media,
        &request.filename,
        request.multiple_files,
        RenderContext {
            recognition: Some(&recognition),
            classification,
            catalog: None,
            customization,
        },
    )?;
    Ok(path.to_string_lossy().replace('\\', "/"))
}

pub fn directory(template: &str, media: &Media, filename: &str) -> Result<std::path::PathBuf> {
    directory_classified(template, media, filename, None)
}
pub(crate) fn directory_classified(
    template: &str,
    media: &Media,
    filename: &str,
    classification: Option<&ClassificationSnapshot>,
) -> Result<PathBuf> {
    let env = environment();
    let (ctx, _, _) = context(
        media,
        filename,
        false,
        RenderContext {
            classification,
            ..RenderContext::default()
        },
    )?;
    let output = render(&env, template, ctx, "")?;
    let output = classified(&env, template, output, "", classification)?;
    Ok(output.split('/').collect())
}

pub fn validate(rules: &NamingRules) -> Result<()> {
    let renderer = Renderer::new(rules)?;
    // Validate representative branches; every real file is validated again at preview time.
    for kind in ["movie", "tv"] {
        for filename in ["Example.S01E02.1080p.WEB-DL.mkv", "Unknown.mp4"] {
            let mut media = Media {
                episode_group: None,
                episode_order_revision: None,
                provider: Default::default(),
                imdb_id: None,
                facts: Default::default(),
                original_language: None,
                id: 42,
                kind: kind.into(),
                title: "Example".into(),
                original_title: "Example".into(),
                aliases: Vec::new(),
                year: "2026".into(),
                overview: String::new(),
                poster: None,
                backdrop: None,
                rating: 0.0,
            };
            renderer.path(rules, &media, filename, false)?;
            media.year.clear();
            renderer.path(rules, &media, filename, true)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/naming.rs"]
mod tests;
