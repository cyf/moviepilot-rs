//! Python-free release recognition shared by automation and file organization.
pub(crate) mod episode_format;
mod groups;
pub(crate) mod identity;
mod offset;
mod platforms;
mod subtitle;
pub mod words;
use crate::models::*;
use regex::{Captures, Match, Regex, Replacer};
use std::{path::Path, sync::LazyLock};

trait OptionalRegex {
    fn captures<'text>(&self, text: &'text str) -> Option<Captures<'text>>;
    fn captures_at<'text>(&self, text: &'text str, start: usize) -> Option<Captures<'text>>;
    fn captures_iter<'regex, 'text>(
        &'regex self,
        text: &'text str,
    ) -> impl Iterator<Item = Captures<'text>> + 'regex
    where
        'text: 'regex;
    fn find<'text>(&self, text: &'text str) -> Option<Match<'text>>;
    fn find_iter<'regex, 'text>(
        &'regex self,
        text: &'text str,
    ) -> impl Iterator<Item = Match<'text>> + 'regex
    where
        'text: 'regex;
    fn is_match(&self, text: &str) -> bool;
    fn replace<'text, R: Replacer>(
        &self,
        text: &'text str,
        replacement: R,
    ) -> std::borrow::Cow<'text, str>;
    fn replace_all<'text, R: Replacer>(
        &self,
        text: &'text str,
        replacement: R,
    ) -> std::borrow::Cow<'text, str>;
}

impl OptionalRegex for Option<Regex> {
    fn captures<'text>(&self, text: &'text str) -> Option<Captures<'text>> {
        self.as_ref()?.captures(text)
    }

    fn captures_at<'text>(&self, text: &'text str, start: usize) -> Option<Captures<'text>> {
        self.as_ref()?.captures_at(text, start)
    }

    fn captures_iter<'regex, 'text>(
        &'regex self,
        text: &'text str,
    ) -> impl Iterator<Item = Captures<'text>> + 'regex
    where
        'text: 'regex,
    {
        self.iter().flat_map(move |regex| regex.captures_iter(text))
    }

    fn find<'text>(&self, text: &'text str) -> Option<Match<'text>> {
        self.as_ref()?.find(text)
    }

    fn find_iter<'regex, 'text>(
        &'regex self,
        text: &'text str,
    ) -> impl Iterator<Item = Match<'text>> + 'regex
    where
        'text: 'regex,
    {
        self.iter().flat_map(move |regex| regex.find_iter(text))
    }

    fn is_match(&self, text: &str) -> bool {
        self.as_ref().is_some_and(|regex| regex.is_match(text))
    }

    fn replace<'text, R: Replacer>(
        &self,
        text: &'text str,
        replacement: R,
    ) -> std::borrow::Cow<'text, str> {
        self.as_ref().map_or_else(
            || std::borrow::Cow::Borrowed(text),
            |regex| regex.replace(text, replacement),
        )
    }

    fn replace_all<'text, R: Replacer>(
        &self,
        text: &'text str,
        replacement: R,
    ) -> std::borrow::Cow<'text, str> {
        self.as_ref().map_or_else(
            || std::borrow::Cow::Borrowed(text),
            |regex| regex.replace_all(text, replacement),
        )
    }
}

static SEASON: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:^|[ ._\-\[(])s(0\d{2}|\d{1,2})",
        r"([ ._]*ep?\d{1,3}(?:v\d{1,2})?(?:(?:-(?:ep?)?|ep?)\d{1,3}(?:v\d{1,2})?)*)?",
    ))
    .ok()
});
static EPISODES: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)ep?(\d{1,3})(?:v\d{1,2})?(?:-(?:ep?)?(\d{1,3})(?:v\d{1,2})?)?").ok()
});
static SEASON_EPISODE_RANGE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^[ ._]+([0-9]{1,3})\s*[-~]\s*([0-9]{1,3})(?:$|[ ._\[(])").ok());
static CROSS: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[ ._\-\[(])(\d{1,2})x(\d{1,3})(?:-(\d{1,3}))?").ok());
static WORD_SEASON: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)\bseason[ ._-]*(0\d{2}|\d{1,2})\b").ok());
static CHINESE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?x)第[\p{Zs}\t]*([0-9一二三四五六七八九十百两零〇]+)[\p{Zs}\t]*季
        (?:[\p{Zs}\t._-]*第?[\p{Zs}\t]*([0-9一二三四五六七八九十百两零〇]+)
        (?:[\p{Zs}\t]*[集话話]?[\p{Zs}\t]*[-~～至][\p{Zs}\t]*第?[\p{Zs}\t]*([0-9一二三四五六七八九十百两零〇]+))?
        [\p{Zs}\t]*[集话話])?",
    )
    .ok()
});
static CHINESE_EPISODE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?x)第[\p{Zs}\t]*([0-9一二三四五六七八九十百两零〇]+)
        (?:[\p{Zs}\t]*[集话話]?[\p{Zs}\t]*[-~～至][\p{Zs}\t]*第?[\p{Zs}\t]*([0-9一二三四五六七八九十百两零〇]+))?
        [\p{Zs}\t]*[集话話]",
    )
    .ok()
});
static ABSOLUTE_EP: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[ ._\-\[(])(?:(?:episode|ep)[ ._-]*|e)(\d{1,3})(?:v\d{1,2})?(?:[ ._-]*(?:-|~|to)[ ._-]*(?:episode|ep|e)?[ ._-]*(\d{1,3})(?:v\d{1,2})?)?(?:$|[ ._\-\[)\]])").ok()
});
static FANSUB_NUMBER_EP: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?:^|\s)#(\d{1,3})(?:\s*[-~]\s*#?(\d{1,3}))?(?:\s|$|\[|\()").ok()
});
static FANSUB_EP: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|\s)-\s*(\d{1,3})(?:v\d{1,2})?(?:[ ._-]*(?:-|~)[ ._-]*(\d{1,3}))?(?:\s|$|\[|\()",
    )
    .ok()
});
static BRACKET_EP: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\[(?:tv\s+)?0*(\d{1,3})(?:v\d{1,2})?(?:\s*[-~]\s*0*(\d{1,3}))?\s*(?:fin|end)?\]",
    )
    .ok()
});
static BRACKETS: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\[([^\[\]]+)\]").ok());
static DISC: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[ ._\-\[(])((?:disc|disk|dvd|cd|part)[ ._\-]*(?:[0-9]{1,2}|iii|ii|i|[abc]))(?:$|[ ._\-\[)\]])").ok()
});
static EFFECT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[ ._\-\[(])(sdr|repack|hdr10\+|hdr10|hdrvivid|hdr|dovi|dolby[ ._-]?vision|dv|hlg|3d)(?:$|[ ._\-\[)\]])").ok()
});
static MOVIE_CUT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        (?:[\s._\-\[(]+(?:
            (?P<director>director['’]?s[\s._-]+cut)
            |(?P<extended>extended(?:[\s._-]+(?:cut|version))?)
            |(?P<theatrical>theatrical[\s._-]+(?:cut|version))
            |(?P<unrated>unrated?)
            |(?P<extras>with[\s._-]+extras)
        )|(?P<uncut>[\s._\-\[(]+uncut|未删减版|未刪減版))
        (?:$|[\s._\-)\]])",
    )
    .ok()
});

pub(crate) fn movie_cut(stem: &str) -> Option<&'static str> {
    let marker = MOVIE_CUT.captures_iter(stem).find(|capture| {
        let matched = capture.get_match();
        stem[..matched.start()].chars().any(char::is_alphanumeric)
    })?;
    [
        ("director", "Director's Cut"),
        ("extended", "Extended"),
        ("theatrical", "Theatrical"),
        ("unrated", "Unrated"),
        ("extras", "With Extras"),
        ("uncut", "Uncut"),
    ]
    .into_iter()
    .find_map(|(group, label)| marker.name(group).map(|_| label))
}
static VIDEO_CODEC: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[ ._\-\[(])(h[ .]?26[45]|x\.?26[45]|hevc|avc|av1|xvid|divx|vc-?1|mpeg-?2|avs(?:\+|2|3)?)(?:$|[ ._\-\[)\]])").ok()
});
static VIDEO_BIT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])((8|10|12|16)[\s._-]*bits?)(?:$|[^a-z0-9])").ok()
});
static AUDIO_CODEC: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[ ._\-\[(])(dts-hd(?:[ ._-]ma(?:[257]\.[01])?)?|dts-x|truehd(?:[ ._-]atmos)?|dtshdma|dtshd|e-?ac-?3|ac-?3|ddp\d(?:\.\d)?|dd\+\d(?:\.\d)?|ddp|dd\+|atmos|dts|aac|flac|lpcm|opus|vorbis|ma|hd)(?:$|[ ._\-\[)\]])").ok()
});
static AUDIO_CHANNELS: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)[ ._\-]*([257])\.([01])(?:$|[ ._\-\[)\]])").ok());
static LEADING_GROUP: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\[([^\[\]/]{2,40})\]").ok());
static TRAILING_GROUP: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)[-@&]([\p{L}\p{N}][\p{L}\p{N}]{1,30})(?:\.(?:mkv|mp4|avi|m4v|ts|mov|wmv|m2ts|mpg|mpeg|webm))?$").ok()
});
static FPS: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[ ._\-\[(])(\d{2,3})fps(?:$|[ ._\-\[)\]])").ok());
static YEAR: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?:^|[ ._\-\[(])((?:19|20)\d{2})(?:\b|_)").ok());
static ALTERNATE_TITLE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[\s._\[(])aka(?:$|[\s._\])])").ok());
static QUALITY: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[ ._\-\[(])(?:4320p|2160p|1080[pi]|720p|576p|480p|[48]k|\d{3,4}x\d{3,4}|web[ ._-]?(?:dl|rip)|blu[ ._-]?ray|bdrip|hdtv|remux|dvdrip|cam|hdcam|telesync)(?:$|[ ._\-\])])").ok()
});
static RESOLUTION: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[ ._\-\[(])(4320p|2160p|1080[pi]|720p|576p|480p|[48]k)(?:$|[ ._\-\])])")
        .ok()
});
static PIXELS: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[ ._\-\[(])(\d{3,4})x(\d{3,4})(?:$|[ ._\-\])])").ok());
static ANIME_MARK: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"新番|月?番|[日美国][漫剧劇]").ok());
static ANIME_PREFIX: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r".*番.|.*[日美国][漫剧劇].").ok());
static CATEGORY_TAG: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)[动動漫画畫纪录錄片电影視视连续續剧劇集日美韩韓中港台海外亚洲亞洲华語语大陆陸综艺綜藝原盘盤高清]{2,}|TV|Animations?|Movies?|Documentar(?:y|ies)|Anime").ok()
});
static FILE_SIZE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)[0-9.]+\s*[MGT]i?B(?:[^A-Za-z]|$)").ok());
static ANIME_CODE_BRACKET: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"【[+0-9XVPI-]+】\s*【").ok());
static ANIME_DASH_EPISODE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)\s+-\s+[\dv]{1,4}\s+").ok());
static VIDEO_SEASON_EPISODE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)S\d{2}\s*-\s*S\d{2}|S\d{2}|\s+S\d{1,2}|EP?\d{2,4}\s*-\s*EP?\d{2,4}|EP?\d{2,4}|\s+EP?\d{1,4}").ok()
});
static ANIME_SQUARE_BRACKET: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)\[[+0-9XVPI-]+]\s*\[").ok());
static TV_BRACKET: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)\[TV\s+(\d{1,4})").ok());
static FOUR_K_BRACKET: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?i)\[4k]").ok());
static SOURCES: LazyLock<Vec<(ReleaseSource, Option<Regex>)>> = LazyLock::new(|| {
    [
        (ReleaseSource::Remux, "remux"),
        (ReleaseSource::Bluray, "blu[ ._-]?ray|bdrip"),
        (ReleaseSource::Webdl, "web[ ._-]?dl"),
        (ReleaseSource::Webrip, "web[ ._-]?rip"),
        (ReleaseSource::Hdtv, "hdtv"),
        (ReleaseSource::Dvd, "dvdrip"),
        (ReleaseSource::Cam, "cam|hdcam|telesync"),
    ]
    .into_iter()
    .map(|(source, pattern)| {
        (
            source,
            Regex::new(&format!(
                r"(?i)(?:^|[ ._\-\[(])(?:{pattern})(?:$|[ ._\-\])])"
            ))
            .ok(),
        )
    })
    .collect()
});

pub fn normalized_title(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn auxiliary_filename_uses_parent(stem: &str, parent: &str) -> bool {
    const LABELS: &[&str] = &[
        "双语",
        "字幕",
        "特效",
        "内封",
        "外挂",
        "官译",
        "简体",
        "繁体",
        "繁中",
        "简中",
        "中英",
        "简英",
        "多语",
        "国英",
        "台粤",
        "音轨",
        "评论",
        "国配",
        "台配",
        "粤语",
        "韩语",
        "日语",
        "杜比",
        "全景声",
        "无损",
        "中字",
        "国语",
        "原声",
    ];
    if stem.is_empty()
        || stem.chars().count() > 16
        || !parent
            .as_bytes()
            .windows(2)
            .any(|pair| pair.iter().all(u8::is_ascii_alphabetic))
    {
        return false;
    }
    let mut remaining = stem;
    while !remaining.is_empty() {
        let Some(suffix) = LABELS
            .iter()
            .find_map(|label| remaining.strip_prefix(label))
        else {
            return false;
        };
        remaining = suffix;
    }
    true
}

pub fn matches_media_title(media: &Media, title: &str) -> bool {
    let names = std::iter::once(media.title.as_str())
        .chain(std::iter::once(media.original_title.as_str()))
        .chain(media.aliases.iter().map(String::as_str));
    let titles: Vec<_> = release_title_parts(title)
        .into_iter()
        .map(release_title_key)
        .filter(|part| !part.is_empty())
        .collect();
    names
        .map(release_title_key)
        .any(|name| titles.contains(&name))
}

fn release_title_key(title: &str) -> String {
    let normalized = normalized_title(title);
    if normalized
        .chars()
        .any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
    {
        zhconv::zhconv(&normalized, zhconv::Variant::ZhHans)
    } else {
        normalized
    }
}

pub(crate) fn release_title_parts(title: &str) -> Vec<&str> {
    let parts: Vec<&str> = title
        .split(['/', '／'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    let han = |value: &str| {
        value
            .chars()
            .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    };
    let latin = |value: &str| value.chars().any(|c| c.is_ascii_alphabetic());
    let mixed = parts.len() >= 2
        && parts.iter().any(|part| han(part))
        && parts.iter().any(|part| latin(part));
    let named = parts.len() >= 2
        && (title.contains(" / ") || title.contains(" ／ "))
        && parts
            .iter()
            .all(|part| part.chars().filter(|c| c.is_alphanumeric()).count() >= 2);
    if mixed || named {
        parts
    } else {
        vec![title]
    }
}

pub(crate) fn tmdb_title_queries(title: &str) -> Vec<String> {
    let mut queries = Vec::new();
    for part in release_title_parts(title) {
        let simplified = zhconv::zhconv(part, zhconv::Variant::ZhHans);
        for query in [part.to_owned(), simplified] {
            if !queries.contains(&query) {
                queries.push(query);
            }
        }
    }
    queries
}

pub(crate) fn season_folder_number(folder: &str) -> Option<u32> {
    if folder.eq_ignore_ascii_case("specials") || folder.eq_ignore_ascii_case("sps") {
        return Some(0);
    }
    static SEASON_FOLDER: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\A(?:(?:season[ ._-]*|s)(0[0-9]{2}|[0-9]{1,2})|第([0-9一二三四五六七八九十百两零〇]+)季)\z",
        )
        .ok()
    });
    let captures = SEASON_FOLDER.as_ref()?.captures(folder)?;
    number(captures.get(1).or_else(|| captures.get(2))?.as_str())
}

pub(crate) fn standalone_episodes(stem: &str) -> Option<Vec<u32>> {
    if stem.starts_with(['e', 'E']) {
        numbered_episodes(stem)
    } else {
        None
    }
}

pub(crate) fn numbered_episodes(stem: &str) -> Option<Vec<u32>> {
    parse_numbered_episodes(stem, EpisodeScope::Prefix)
}

pub(crate) fn episode_numbers_only(stem: &str) -> Option<Vec<u32>> {
    parse_numbered_episodes(stem, EpisodeScope::Whole)
}

enum EpisodeScope {
    Prefix,
    Whole,
}

fn parse_numbered_episodes(stem: &str, scope: EpisodeScope) -> Option<Vec<u32>> {
    static EPISODE: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^(?:e(?:p(?:isode)?)?[ ._-]*)?([0-9]{1,3})(?:v[0-9]{1,2})?(?:[ ._]*[-~][ ._]*(?:ep?)?([0-9]{1,3})(?:v[0-9]{1,2})?)?(?:$|[ ._-])",
        )
        .ok()
    });
    let captures = EPISODE.as_ref()?.captures(stem)?;
    if matches!(scope, EpisodeScope::Whole)
        && (captures.get(0)?.end() != stem.len()
            || !stem.ends_with(|character: char| character.is_ascii_digit()))
    {
        return None;
    }
    let first = captures[1].parse::<u32>().ok()?;
    let last = captures
        .get(2)
        .and_then(|value| value.as_str().parse().ok())
        .unwrap_or(first);
    (first > 0 && first <= last && last - first < 500).then(|| (first..=last).collect())
}

pub(crate) fn recognize_in_season_folder(
    path: &Path,
    name: &str,
    words: &words::Words,
) -> crate::Result<ReleaseRecognition> {
    let mut recognized = words.recognize(name)?;
    if recognized.season.is_some() || recognized.season_conflict == Some(true) {
        return Ok(recognized);
    }
    let Some(season) = path
        .ancestors()
        .skip(1)
        .take(2)
        .filter_map(|parent| parent.file_name()?.to_str())
        .find_map(season_folder_number)
    else {
        return Ok(recognized);
    };
    recognized.season = Some(season);
    if recognized.episodes.is_empty() {
        if let Some(episodes) = numbered_episodes(name) {
            recognized.episodes = episodes;
            recognized.title.clear();
        }
    }
    Ok(recognized)
}

fn number(text: &str) -> Option<u32> {
    if text.is_empty() || text.len() > 32 {
        return None;
    }
    if text.bytes().all(|c| c.is_ascii_digit()) {
        return text.parse().ok().filter(|n| *n <= 999);
    }
    let digit = |c| match c {
        '零' | '〇' => Some(0),
        '一' => Some(1),
        '二' | '两' => Some(2),
        '三' => Some(3),
        '四' => Some(4),
        '五' => Some(5),
        '六' => Some(6),
        '七' => Some(7),
        '八' => Some(8),
        '九' => Some(9),
        _ => None,
    };
    if !text.contains(['十', '百']) {
        return text.chars().try_fold(0u32, |n, c| {
            n.checked_mul(10)?
                .checked_add(digit(c)?)
                .filter(|n| *n <= 999)
        });
    }
    let (mut total, mut current, mut previous_unit) = (0, None, 1000);
    for c in text.chars() {
        if let Some(unit) = match c {
            '百' => Some(100),
            '十' => Some(10),
            _ => None,
        } {
            if unit >= previous_unit {
                return None;
            }
            total += current.unwrap_or(1) * unit;
            current = None;
            previous_unit = unit;
        } else {
            if current.is_some_and(|n| n != 0) {
                return None;
            }
            current = Some(digit(c)?);
        }
    }
    Some(total + current.unwrap_or(0)).filter(|n| *n <= 999)
}
fn canonical_video(token: &str) -> String {
    let compact: String = token
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '+')
        .flat_map(char::to_lowercase)
        .collect();
    match compact.as_str() {
        "h264" => "H264",
        "h265" => "H265",
        "x264" => "x264",
        "x265" => "x265",
        "avc" => "AVC",
        "hevc" => "HEVC",
        "av1" => "AV1",
        "xvid" => "XviD",
        "divx" => "DivX",
        "vc1" => "VC1",
        "mpeg2" => "MPEG2",
        "avs" => "AVS",
        "avs2" => "AVS2",
        "avs3" => "AVS3",
        "avs+" => "AVS+",
        _ => "",
    }
    .into()
}
fn video_codec(text: &str) -> Option<(usize, String)> {
    let codec = VIDEO_CODEC.captures(text);
    let depth = VIDEO_BIT.captures(text).and_then(|bit| {
        let token = bit.get(1)?;
        Some((token.start(), format!("{}bit", &bit[2])))
    });
    match (codec, depth) {
        (Some(codec), depth) => {
            let token = codec.get(1)?;
            let label = canonical_video(token.as_str());
            if label.is_empty() {
                return None;
            }
            let mut start = token.start();
            let label = if let Some((at, depth)) = depth {
                start = start.min(at);
                format!("{label} {depth}")
            } else {
                label
            };
            Some((start, label))
        }
        (None, depth) => depth,
    }
}
fn channel_suffix(name: &str, rest: &str) -> String {
    match rest.as_bytes() {
        [] => name.into(),
        [main @ (b'2' | b'5' | b'7'), low @ (b'0' | b'1')] => {
            format!("{name} {}.{}", char::from(*main), char::from(*low))
        }
        _ => format!("{name} {rest}"),
    }
}
fn canonical_audio(token: &str) -> String {
    let compact: String = token
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '+')
        .flat_map(char::to_uppercase)
        .collect();
    match compact.as_str() {
        "DTSHDMA" => "DTS-HD MA".into(),
        "DTSHD" => "DTS-HD".into(),
        "DTSX" => "DTS-X".into(),
        "DTS" => "DTS".into(),
        "TRUEHDATMOS" => "TrueHD Atmos".into(),
        "TRUEHD" => "TrueHD".into(),
        "ATMOS" => "Atmos".into(),
        "EAC3" => "EAC3".into(),
        "AC3" => "AC3".into(),
        "AAC" => "AAC".into(),
        "FLAC" => "FLAC".into(),
        "LPCM" => "LPCM".into(),
        "OPUS" => "Opus".into(),
        "VORBIS" => "Vorbis".into(),
        "HD" => "HD".into(),
        "MA" => "MA".into(),
        "DD+" | "DDP" => "DDP".into(),
        _ if compact.starts_with("DD+") || compact.starts_with("DDP") => {
            let rest = compact
                .strip_prefix("DD+")
                .or_else(|| compact.strip_prefix("DDP"))
                .unwrap_or_default();
            channel_suffix("DDP", rest)
        }
        _ if compact.starts_with("DTSHDMA") => channel_suffix("DTS-HD MA", &compact[7..]),
        _ if compact.starts_with("DTS") => channel_suffix("DTS", &compact[3..]),
        _ if compact.starts_with("AAC") => channel_suffix("AAC", &compact[3..]),
        _ if compact.starts_with("TRUEHD") => channel_suffix("TrueHD", &compact[6..]),
        _ => String::new(),
    }
}
fn push_audio(current: &mut Option<String>, label: &str) -> bool {
    if label.is_empty() {
        return false;
    }
    let Some(existing) = current.clone() else {
        if matches!(label, "HD" | "MA") {
            return false;
        }
        *current = Some(label.to_string());
        return true;
    };
    let next = if existing.eq_ignore_ascii_case("DTS") && matches!(label, "HD" | "MA" | "X") {
        format!("DTS-{label}")
    } else if existing.eq_ignore_ascii_case("DTS-HD") && label == "MA" {
        "DTS-HD MA".into()
    } else if existing.eq_ignore_ascii_case("TrueHD") && label == "Atmos" {
        "TrueHD Atmos".into()
    } else if matches!(label, "HD" | "MA")
        || existing
            .split([' ', '-'])
            .any(|part| part.eq_ignore_ascii_case(label))
    {
        return false;
    } else {
        format!("{existing} {label}")
    };
    *current = Some(next);
    true
}
fn audio_codec(text: &str) -> Option<(usize, String)> {
    let mut offset = 0;
    let mut start = None;
    let mut after = 0;
    let mut value = None;
    while let Some(caps) = AUDIO_CODEC.captures_at(text, offset) {
        let token = caps.get(1)?;
        if token.end() <= offset {
            break;
        }
        let label = canonical_audio(token.as_str());
        if push_audio(&mut value, &label) && start.is_none() {
            start = Some(token.start());
        }
        if value.is_some() {
            after = token.end();
        }
        offset = token.end();
    }
    let mut value = value?;
    if !value.contains('.') {
        if let Some(channels) = AUDIO_CHANNELS.captures_at(text, after) {
            let matched = channels.get(0)?;
            if matched.start() == after {
                value = format!("{value} {}.{}", &channels[1], &channels[2]);
            }
        }
    }
    Some((start?, value))
}
fn technical_group(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "dl" | "rip"
            | "hd"
            | "ma"
            | "hr"
            | "h264"
            | "h265"
            | "x264"
            | "x265"
            | "hevc"
            | "avc"
            | "av1"
            | "aac"
            | "ac3"
            | "eac3"
            | "dts"
            | "ddp"
            | "dd"
            | "flac"
            | "opus"
            | "lpcm"
            | "truehd"
            | "atmos"
            | "web"
            | "bluray"
            | "blu"
            | "ray"
            | "hdr"
            | "hdr10"
            | "dv"
            | "dovi"
            | "hlg"
            | "sdr"
            | "repack"
            | "proper"
            | "remux"
            | "hdtv"
            | "dvd"
            | "cam"
            | "xvid"
            | "divx"
            | "mpeg"
            | "mpeg2"
            | "vc1"
            | "avs"
            | "10bit"
            | "8bit"
            | "12bit"
            | "16bit"
            | "imax"
            | "uncut"
            | "extended"
            | "complete"
            | "multi"
            | "webdl"
            | "webrip"
            | "bdrip"
            | "telesync"
            | "hdcam"
            | "plus"
            | "1080p"
            | "2160p"
            | "720p"
            | "480p"
            | "576p"
            | "4320p"
            | "4k"
            | "8k"
    ) || episode_like(&lower)
        || disc_like(&lower)
}
fn episode_like(lower: &str) -> bool {
    SEASON.is_match(lower)
        || lower
            .strip_prefix("ep")
            .or_else(|| lower.strip_prefix('e'))
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|c| c.is_ascii_digit()))
}
fn disc_like(lower: &str) -> bool {
    ["disc", "disk", "dvd", "cd", "part"].iter().any(|prefix| {
        lower.strip_prefix(prefix).is_some_and(|rest| {
            rest.is_empty()
                || (rest.len() <= 4
                    && rest
                        .chars()
                        .all(|c| c.is_ascii_digit() || matches!(c, 'i' | 'a' | 'b' | 'c')))
        })
    })
}
fn episode_bracket(raw: &str) -> bool {
    let wrapped = format!("[{raw}]");
    BRACKET_EP
        .find(&wrapped)
        .is_some_and(|matched| matched.start() == 0 && matched.end() == wrapped.len())
}
fn category_bracket(raw: &str) -> bool {
    let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    !compact.is_empty()
        && CATEGORY_TAG
            .find(&compact)
            .is_some_and(|matched| matched.start() == 0 && matched.end() == compact.len())
}
fn language_bracket(raw: &str) -> bool {
    let compact: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect();
    matches!(
        compact.as_str(),
        "gb" | "big5"
            | "cht"
            | "chs"
            | "jp"
            | "jpn"
            | "en"
            | "eng"
            | "zh"
            | "chi"
            | "chs&cht"
            | "简中"
            | "繁中"
            | "简体"
            | "繁体"
            | "简体中文"
            | "繁体中文"
            | "简中内封"
            | "简中内嵌"
            | "繁中内封"
            | "中字"
            | "中文字幕"
            | "字幕"
            | "国漫"
            | "日漫"
            | "动漫"
            | "动画"
            | "剧场版"
            | "tv"
            | "tvseries"
            | "ova"
            | "oad"
            | "sp"
    )
}
fn without_season_roman(title: &str, season: u32) -> String {
    let mut words: Vec<&str> = title.split_whitespace().collect();
    if words.len() > 1
        && words
            .last()
            .copied()
            .is_some_and(|word| roman_value(word) == Some(season))
    {
        words.pop();
    }
    words.join(" ")
}
fn latin_title_follows(tail: &str) -> bool {
    let tail = tail.trim_start();
    if tail.starts_with(['/', '／', '[', '(', '（', '-', '–', '~']) {
        return false;
    }
    let end = tail.find(['[', '(', '（']).unwrap_or(tail.len());
    tail[..end].split_whitespace().any(|word| {
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric());
        bare.chars().any(|c| c.is_ascii_alphabetic())
            && roman_value(bare).is_none()
            && !technical_group(&bare.to_ascii_lowercase())
            && !QUALITY.is_match(bare)
            && !RESOLUTION.is_match(bare)
    })
}
fn roman_value(token: &str) -> Option<u32> {
    let token = token.trim_matches(|c: char| !c.is_alphanumeric());
    if token.is_ascii() {
        return match token.to_ascii_lowercase().as_str() {
            "i" => Some(1),
            "ii" => Some(2),
            "iii" => Some(3),
            "iv" => Some(4),
            "v" => Some(5),
            "vi" => Some(6),
            "vii" => Some(7),
            "viii" => Some(8),
            "ix" => Some(9),
            "x" => Some(10),
            "xi" => Some(11),
            "xii" => Some(12),
            _ => None,
        };
    }
    match token {
        "Ⅰ" | "ⅰ" => Some(1),
        "Ⅱ" | "ⅱ" => Some(2),
        "Ⅲ" | "ⅲ" => Some(3),
        "Ⅳ" | "ⅳ" => Some(4),
        "Ⅴ" | "ⅴ" => Some(5),
        "Ⅵ" | "ⅵ" => Some(6),
        "Ⅶ" | "ⅶ" => Some(7),
        "Ⅷ" | "ⅷ" => Some(8),
        "Ⅸ" | "ⅸ" => Some(9),
        "Ⅹ" | "ⅹ" => Some(10),
        "Ⅺ" | "ⅺ" => Some(11),
        "Ⅻ" | "ⅻ" => Some(12),
        _ => None,
    }
}
fn resource_bracket(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().all(|c| c.is_ascii_digit())
        || (trimmed.len() == 8
            && trimmed.bytes().all(|c| c.is_ascii_hexdigit())
            && trimmed.bytes().any(|c| c.is_ascii_digit()))
        || episode_bracket(trimmed)
        || category_bracket(trimmed)
        || language_bracket(trimmed)
        || QUALITY.is_match(trimmed)
        || RESOLUTION.is_match(trimmed)
        || YEAR
            .find(trimmed)
            .is_some_and(|matched| matched.as_str() == trimmed)
    {
        return true;
    }
    let tokens: Vec<String> = trimmed
        .split(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '-'))
        .map(|token| {
            token
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_ascii_lowercase()
        })
        .filter(|token| !token.is_empty())
        .collect();
    !tokens.is_empty()
        && tokens.iter().all(|token| {
            technical_group(token)
                || token.chars().all(|c| c.is_ascii_digit())
                || language_bracket(token)
        })
}
fn clean_show_bracket(raw: &str, season: Option<u32>) -> String {
    let mut title = raw.replace(['.', '_'], " ");
    if let Some(found) = CHINESE.find(&title) {
        title.replace_range(found.range(), " ");
    }
    if let Some(found) = WORD_SEASON.find(&title) {
        title.replace_range(found.range(), " ");
    }
    let mut words: Vec<&str> = title.split_whitespace().collect();
    if let Some(season) = season {
        if words.len() > 1
            && words
                .last()
                .is_some_and(|word| roman_value(word) == Some(season))
        {
            words.pop();
        }
    }
    words.join(" ")
}
fn bracket_only(text: &str) -> bool {
    let mut rest = text.trim();
    if !rest.starts_with('[') {
        return false;
    }
    while let Some(start) = rest.find('[') {
        if rest[..start].chars().any(|c| !c.is_whitespace()) {
            return false;
        }
        let Some(end) = rest[start + 1..].find(']') else {
            return false;
        };
        rest = rest[start + 1 + end + 1..].trim_start();
    }
    if rest.is_empty()
        || (rest.starts_with('.')
            && rest.len() > 1
            && rest[1..].chars().all(|c| c.is_ascii_alphanumeric()))
    {
        return true;
    }
    let token = rest.trim();
    token.chars().all(|c| c.is_ascii_alphanumeric())
        && (RESOLUTION.is_match(token) || QUALITY.is_match(token))
}
fn bracket_show_title(text: &str, season: Option<u32>) -> Option<String> {
    if !bracket_only(text) {
        return None;
    }
    let mut titles = Vec::new();
    for capture in BRACKETS.captures_iter(text) {
        let raw = capture.get(1)?.as_str().trim();
        if resource_bracket(raw) {
            if !titles.is_empty() && !category_bracket(raw) && !language_bracket(raw) {
                break;
            }
            continue;
        }
        let title = clean_show_bracket(raw, season);
        if title.chars().filter(|c| c.is_alphanumeric()).count() < 2 || resource_bracket(&title) {
            continue;
        }
        if titles
            .iter()
            .any(|existing: &String| normalized_title(existing) == normalized_title(&title))
        {
            continue;
        }
        titles.push(title);
    }
    if titles.is_empty() {
        None
    } else {
        Some(titles.join(" / "))
    }
}
fn leading_group(name: &str) -> Option<String> {
    let caps = LEADING_GROUP.captures(name)?;
    let whole = caps.get(0)?;
    let raw = caps.get(1)?.as_str().trim();
    let rest = name[whole.end()..].trim();
    if rest.is_empty()
        || raw.contains('.')
        || raw.contains('/')
        || raw.contains('／')
        || raw.chars().any(char::is_whitespace)
        || raw.chars().all(|c| c.is_ascii_digit())
        || episode_bracket(raw)
        || technical_group(raw)
        || QUALITY.is_match(raw)
        || RESOLUTION.is_match(raw)
        || YEAR.is_match(raw)
    {
        return None;
    }
    if BRACKET_EP
        .find(rest)
        .is_some_and(|episode| episode.start() == 0)
        && bracket_only(rest)
        && groups::known_groups(&name[..whole.end()]).is_empty()
        && bracket_show_title(rest, None).is_none()
    {
        return None;
    }
    Some(raw.to_string())
}
fn trailing_group(text: &str) -> Option<(usize, String)> {
    let caps = TRAILING_GROUP.captures(text)?;
    let token = caps.get(1)?;
    let whole = caps.get(0)?;
    if technical_group(token.as_str()) {
        return None;
    }
    Some((whole.start(), token.as_str().to_string()))
}
fn frame_rate(text: &str) -> Option<(usize, u32)> {
    let caps = FPS.captures(text)?;
    let token = caps.get(1)?;
    let fps = token.as_str().parse().ok()?;
    Some((token.start(), fps))
}
fn merge_groups(parts: impl IntoIterator<Item = String>) -> Option<String> {
    let mut unique = Vec::new();
    for part in parts {
        if !unique.iter().any(|existing: &String| existing == &part) {
            unique.push(part);
        }
    }
    if unique.is_empty() {
        None
    } else {
        Some(unique.join("@"))
    }
}
fn chinese_episodes(text: &str) -> Option<(usize, Vec<u32>)> {
    let mut captures = CHINESE_EPISODE.captures_iter(text);
    let capture = captures.next()?;
    let matched = capture.get(0)?;
    if captures.next().is_some() || text[matched.end()..].trim_start().starts_with(['全', '共']) {
        return None;
    }
    let start = number(capture.get(1)?.as_str()).filter(|n| (1..=999).contains(n))?;
    let end = match capture.get(2) {
        Some(value) => number(value.as_str())?,
        None => start,
    };
    let episodes = range(start, end);
    (!episodes.is_empty()).then_some((matched.start(), episodes))
}
fn absolute_episodes(original: &str, text: &str, season: Option<u32>) -> Option<(usize, Vec<u32>)> {
    if CHINESE_EPISODE.is_match(text) {
        return chinese_episodes(text).filter(|(at, _)| *at > 0);
    }
    let stem = if crate::library::supported(Path::new(text)) {
        text.rsplit_once('.').map_or(text, |(stem, _)| stem)
    } else {
        text
    };
    let ascii = |pattern: &Option<Regex>| {
        let mut matches = pattern.captures_iter(stem);
        let capture = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let start = capture
            .get(1)?
            .as_str()
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=999).contains(n))?;
        let end = capture
            .get(2)
            .and_then(|value| value.as_str().parse::<u32>().ok())
            .unwrap_or(start);
        let episodes = range(start, end);
        let at = capture.get(0)?.start();
        if episodes.is_empty() || at == 0 {
            return None;
        }
        Some((at, episodes))
    };
    if let Some(found) = ascii(&ABSOLUTE_EP) {
        return Some(found);
    }
    if season.is_some() || original.contains(']') {
        if let Some(found) = ascii(&FANSUB_EP) {
            return Some(found);
        }
    }
    if leading_group(original).is_some() {
        if let Some(found) = ascii(&FANSUB_NUMBER_EP) {
            return Some(found);
        }
    }
    bracket_episodes(text)
}
fn bracket_episodes(text: &str) -> Option<(usize, Vec<u32>)> {
    let mut found = Vec::new();
    for capture in BRACKET_EP.captures_iter(text) {
        let whole = capture.get(0)?;
        let start = capture.get(1)?.as_str().parse::<u32>().ok()?;
        let end = capture
            .get(2)
            .and_then(|value| value.as_str().parse::<u32>().ok())
            .unwrap_or(start);
        let ranged = capture.get(2).is_some();
        if !ranged && [480, 720, 1080, 2160].contains(&start) {
            continue;
        }
        let episodes = range(start, end);
        if episodes.is_empty() {
            continue;
        }
        found.push((
            whole.start(),
            episodes,
            ranged || whole.as_str().to_ascii_lowercase().contains("fin"),
        ));
    }
    if found.is_empty() {
        return None;
    }
    if found.len() == 1 {
        let (at, episodes, _) = found.remove(0);
        return Some((at, episodes));
    }
    if let Some(marked) = found.iter().rev().find(|(_, _, marked)| *marked) {
        return Some((marked.0, marked.1.clone()));
    }
    let (at, episodes, _) = found.remove(found.len() - 1);
    Some((at, episodes))
}
fn disc_part(text: &str) -> Option<(usize, String)> {
    for capture in DISC.captures_iter(text) {
        let matched = capture.get(1)?;
        let whole = capture.get(0)?;
        if matched.start() == 0 || title_word_follows(text, whole.end()) {
            continue;
        }
        let part: String = matched
            .as_str()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .flat_map(|c| c.to_uppercase())
            .collect();
        if (3..=8).contains(&part.len()) {
            return Some((whole.start(), part));
        }
    }
    None
}
fn title_word_follows(text: &str, end: usize) -> bool {
    let rest = text[end..].trim_start_matches(|c: char| !c.is_alphanumeric());
    if rest.is_empty() {
        return false;
    }
    let token = rest
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or("");
    if matches!(
        token.to_ascii_lowercase().as_str(),
        "mkv" | "mp4" | "avi" | "m4v" | "ts" | "mov" | "wmv" | "m2ts" | "mpg" | "mpeg" | "webm"
    ) {
        return false;
    }
    let probe = format!(".{token}.");
    !(QUALITY.is_match(&probe)
        || VIDEO_CODEC.is_match(&probe)
        || AUDIO_CODEC.is_match(&probe)
        || EFFECT.is_match(&probe)
        || VIDEO_BIT.is_match(&probe))
}
fn video_effect(text: &str) -> Option<(usize, String)> {
    let mut labels = Vec::new();
    let mut start = None;
    let mut offset = 0;
    while offset < text.len() {
        let Some(capture) = EFFECT.captures_at(text, offset) else {
            break;
        };
        let Some(whole) = capture.get(0) else { break };
        let Some(matched) = capture.get(1) else { break };
        if whole.start() < offset {
            break;
        }
        let label = match matched.as_str().to_ascii_lowercase().as_str() {
            "sdr" => "SDR",
            "repack" => "REPACK",
            "hdr10+" => "HDR10+",
            "hdr10" => "HDR10",
            "hdrvivid" => "HDRVivid",
            "hdr" => "HDR",
            "dovi" | "dv" | "dolby vision" | "dolby.vision" | "dolby_vision" | "dolby-vision" => {
                "DV"
            }
            "hlg" => "HLG",
            "3d" => "3D",
            _ => "",
        };
        if !label.is_empty() && matched.start() > 0 && !labels.contains(&label) {
            labels.push(label);
            start.get_or_insert(whole.start());
        }
        let next = matched.end();
        if next <= offset {
            break;
        }
        offset = next;
    }
    let start = start?;
    Some((start, labels.join(" ")))
}
fn range(start: u32, end: u32) -> Vec<u32> {
    if start <= end && end <= 999 && end - start < 500 {
        (start..=end).collect()
    } else {
        vec![]
    }
}
fn looks_like_anime(name: &str) -> bool {
    if ANIME_CODE_BRACKET.is_match(name) {
        return true;
    }
    if ANIME_DASH_EPISODE.is_match(name) {
        return true;
    }
    if VIDEO_SEASON_EPISODE.is_match(name) {
        return false;
    }
    ANIME_SQUARE_BRACKET.is_match(name)
}
fn prepare_anime_title(title: &str) -> String {
    let mut title = title.replace('【', "[").replace('】', "]");
    if let Some(mark) = ANIME_MARK.find(&title) {
        if mark.end() + 1 < title.len() {
            title = ANIME_PREFIX.replace(&title, "").into_owned();
        } else if let Some(index) = title.rfind('[') {
            title.truncate(index);
        }
    }
    if let Some((label, rest)) = title
        .strip_prefix('[')
        .and_then(|title| title.split_once(']'))
    {
        let bilingual_category = label
            .strip_suffix(')')
            .and_then(|label| label.split_once('('))
            .is_some_and(|(first, second)| category_bracket(first) && category_bracket(second));
        if category_bracket(label) || bilingual_category {
            title = rest.trim().to_owned();
        }
    }
    title = FILE_SIZE.replace_all(&title, "").into_owned();
    title = TV_BRACKET.replace_all(&title, "[$1").into_owned();
    title = FOUR_K_BRACKET.replace_all(&title, " 2160p").into_owned();
    title.trim().to_string()
}
fn conflicting_seasons(text: &str) -> bool {
    let numeric = SEASON.captures_iter(text).filter_map(|capture| {
        let matched = capture.get(0)?;
        if text[matched.end()..].starts_with(|character: char| character.is_ascii_alphanumeric()) {
            return None;
        }
        capture[1].parse::<u32>().ok()
    });
    let mut seasons = numeric
        .chain(
            WORD_SEASON
                .captures_iter(text)
                .filter_map(|capture| capture[1].parse().ok()),
        )
        .chain(
            CHINESE
                .captures_iter(text)
                .filter_map(|capture| number(&capture[1])),
        );
    seasons
        .next()
        .is_some_and(|first| seasons.any(|season| season != first))
}

fn release_year(text: &str) -> Option<(usize, u32)> {
    let first = YEAR.captures_iter(text).find_map(|capture| {
        let matched = capture.get(0)?;
        let digits = capture.get(1)?;
        text[..digits.start()]
            .chars()
            .any(char::is_alphanumeric)
            .then_some((matched.start(), digits))
    })?;
    let chosen = YEAR
        .captures_at(text, first.1.end())
        .and_then(|capture| Some((capture.get(0)?.start(), capture.get(1)?)))
        .filter(|(_, second)| {
            let between = &text[first.1.end()..second.start()];
            let separators = |value: &str| {
                value
                    .chars()
                    .all(|character| character.is_whitespace() || matches!(character, '.' | '_'))
            };
            separators(between)
                || (text[second.end()..].starts_with(')')
                    && between.strip_suffix('(').is_some_and(separators))
        })
        .unwrap_or(first);
    Some((chosen.0, chosen.1.as_str().parse().ok()?))
}

pub fn recognize(name: &str) -> ReleaseRecognition {
    recognize_with_groups(name, None).unwrap_or_default()
}

fn recognize_with_groups(
    name: &str,
    custom_groups: Option<&groups::CustomGroups>,
) -> crate::Result<ReleaseRecognition> {
    let (tags, name) = identity::tmdb_tags(name);
    let original = name.trim();
    let prepared;
    let original = if looks_like_anime(original) {
        prepared = prepare_anime_title(original);
        prepared.as_str()
    } else if original.contains('【') && original.contains('】') {
        prepared = original.replace('【', "[").replace('】', "]");
        prepared.as_str()
    } else {
        original
    };
    let mut text = original;
    let mut release_group = leading_group(original);
    // A leading [Group] is the release group. A leading [01] is the episode.
    if release_group.is_some() && text.starts_with('[') {
        if let Some((_, rest)) = text.split_once(']') {
            if !rest.trim().is_empty() {
                text = rest.trim();
            }
        }
    }
    if let Some((wrapped, _)) = text.strip_prefix('[').and_then(|tail| tail.split_once(']')) {
        if !wrapped.contains('[')
            && release_year(wrapped).is_some_and(|(year, _)| QUALITY.is_match(&wrapped[year..]))
        {
            text = wrapped;
        }
    }
    let lower = text.to_lowercase();
    let mut result = ReleaseRecognition {
        tmdb_ids: (!tags.ids.is_empty()).then_some(tags.ids),
        tmdb_tv: tags.tv,
        ..Default::default()
    };
    let mut end = text.len();
    let mut invalid_episode_range = false;
    if let Some(c) = SEASON.captures(text) {
        let matched = c.get_match();
        if !text[matched.end()..].starts_with(|c: char| c.is_ascii_alphanumeric()) {
            result.season = c[1].parse().ok();
            end = end.min(matched.start());
            if let Some(tail) = c.get(2) {
                for ep in EPISODES.captures_iter(tail.as_str()) {
                    let start = ep[1].parse().unwrap_or(0);
                    let last = ep
                        .get(2)
                        .and_then(|v| v.as_str().parse().ok())
                        .unwrap_or(start);
                    result.episodes.extend(range(start, last));
                }
                if result.episodes.is_empty() {
                    result.season = None;
                    invalid_episode_range = true;
                }
            } else if let Some(episodes) = SEASON_EPISODE_RANGE.captures(&text[matched.end()..]) {
                let first = episodes[1].parse().unwrap_or(1000);
                let last = episodes[2].parse().unwrap_or(1000);
                result.episodes = range(first, last);
                if result.episodes.is_empty() {
                    result.season = None;
                    invalid_episode_range = true;
                }
            }
        }
    } else if let Some(c) = CROSS.captures(text) {
        result.season = c[1].parse().ok();
        end = end.min(c.get_match().start());
        let start = c[2].parse().unwrap_or(0);
        let last = c
            .get(3)
            .and_then(|v| v.as_str().parse().ok())
            .unwrap_or(start);
        result.episodes = range(start, last);
        if result.episodes.is_empty() {
            result.season = None;
            invalid_episode_range = true;
        }
    } else if let Some(c) = CHINESE.captures(text) {
        result.season = number(&c[1]);
        let phrase = c.get_match();
        let tail = &text[phrase.end()..];
        let continues = tail.contains(['/', '／']) || latin_title_follows(tail);
        if !continues {
            end = end.min(phrase.start());
        }
        if let Some(ep) = c.get(2) {
            let start = number(ep.as_str()).unwrap_or(1000);
            let last = c.get(3).and_then(|v| number(v.as_str())).unwrap_or(start);
            result.episodes = range(start, last);
            if result.episodes.is_empty() {
                result.season = None;
                invalid_episode_range = true;
            }
        }
    } else if let Some(c) = WORD_SEASON.captures(text) {
        result.season = c[1].parse().ok();
        end = end.min(c.get_match().start());
    }
    let mut title_start = 0;
    if result.episodes.is_empty() && !invalid_episode_range {
        if let Some((start, episodes)) = absolute_episodes(original, text, result.season) {
            result.episodes = episodes;
            if start == 0 {
                if let Some(matched) = BRACKET_EP.find(text).filter(|matched| matched.start() == 0)
                {
                    title_start = matched.end();
                }
            } else {
                end = end.min(start);
            }
        }
    }
    if conflicting_seasons(text) {
        result.season_conflict = Some(true);
        result.episodes.clear();
        result.season = None;
    } else if SEASON.captures_iter(text).count() > 1 {
        result.season = None;
    }
    if let Some((start, year)) = release_year(text) {
        result.year = Some(year);
        end = end.min(start);
    }
    if let Some(m) = QUALITY.find(text) {
        end = end.min(m.start());
    }
    if let Some((at, part)) = disc_part(text) {
        let identified = result.season.is_some()
            || !result.episodes.is_empty()
            || result.year.is_some()
            || QUALITY.is_match(text);
        if identified && at > 0 {
            result.part = Some(part);
            end = end.min(at);
        }
    }
    if let Some((at, effect)) = video_effect(text) {
        if at > 0 {
            result.effect = Some(effect);
            end = end.min(at);
        }
    }
    let identified = result.season.is_some()
        || !result.episodes.is_empty()
        || result.year.is_some()
        || QUALITY.is_match(text);
    let mut custom_matches = match custom_groups {
        Some(custom) => custom.find(text)?,
        None => Vec::new(),
    };
    if identified {
        if let Some((at, codec)) = video_codec(text) {
            result.video_codec = Some(codec);
            if at > 0 {
                end = end.min(at);
            }
        }
        if let Some((at, codec)) = audio_codec(text) {
            result.audio_codec = Some(codec);
            if at > 0 {
                end = end.min(at);
            }
        }
        let mut names = Vec::new();
        if let Some(existing) = release_group.take() {
            names.extend(existing.split('@').map(str::to_string));
        }
        let mut groups = groups::known_groups(text);
        if !custom_matches.is_empty() {
            groups.append(&mut custom_matches);
            groups.sort_by_key(|(at, _)| *at);
        }
        for (at, name) in groups {
            names.push(name);
            if at > title_start {
                end = end.min(at);
            }
        }
        if let Some((at, group)) = trailing_group(text) {
            names.push(group);
            if at > 0 {
                end = end.min(at);
            }
        }
        release_group = merge_groups(names);
        if let Some((at, source)) = platforms::web_source(text) {
            result.web_source = Some(source);
            if at > 0 {
                end = end.min(at);
            }
        }
        if let Some((at, fps)) = frame_rate(text) {
            result.fps = Some(fps);
            if at > 0 {
                end = end.min(at);
            }
        }
    }
    if !custom_matches.is_empty() {
        let names = release_group
            .as_deref()
            .into_iter()
            .flat_map(|groups| groups.split('@').map(str::to_owned));
        release_group = merge_groups(names.chain(custom_matches.into_iter().map(|(at, name)| {
            if at > title_start {
                end = end.min(at);
            }
            name
        })));
    }
    result.release_group = release_group;
    if let Some(alias) = ALTERNATE_TITLE.find(&text[title_start..end]) {
        let alias_start = title_start + alias.start();
        if text[title_start..alias_start]
            .chars()
            .any(char::is_alphanumeric)
        {
            end = alias_start;
        }
    }
    if identified && result.season.is_none() && result.episodes.is_empty() && tags.tv != Some(true)
    {
        let title = &text[title_start..end];
        if let Some(suffix) = MOVIE_CUT.find_iter(title).find(|suffix| {
            title[suffix.end()..]
                .chars()
                .all(|c| c.is_whitespace() || "._-)]".contains(c))
        }) {
            let cut_start = title_start + suffix.start();
            if text[title_start..cut_start]
                .chars()
                .any(char::is_alphanumeric)
            {
                end = cut_start;
            }
        }
    }
    result.title = text[title_start..end]
        .trim_matches(|c: char| !c.is_alphanumeric())
        .replace(['.', '_'], " ");
    if let Some(season) = result.season {
        if let Some(phrase) = CHINESE.find(&result.title) {
            let before = result.title[..phrase.start()].trim();
            let after = without_season_roman(result.title[phrase.end()..].trim(), season);
            let han = |value: &str| {
                value
                    .chars()
                    .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
            };
            let latin = |value: &str| value.chars().any(|c| c.is_ascii_alphabetic());
            if !before.is_empty()
                && !after.is_empty()
                && han(before)
                && latin(&after)
                && !before.contains(['/', '／'])
                && !after.contains(['/', '／'])
            {
                result.title = format!("{before} / {after}");
            } else {
                result.title = format!("{before} {after}")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
            }
        }
    }
    if let Some(title) = bracket_show_title(text, result.season) {
        result.title = title;
    }
    if tags.conflict {
        result.season_conflict = Some(true);
        result.season = None;
        result.episodes.clear();
    } else if result.season_conflict != Some(true) {
        result.season = tags.season.or(result.season);
        if let Some(episodes) = tags.episodes {
            result.episodes = episodes;
        }
    }
    result.episodes.sort_unstable();
    result.episodes.dedup();
    result.resolution = RESOLUTION
        .captures(text)
        .map(|c| match c[1].to_ascii_lowercase().as_str() {
            "8k" | "4320p" => 4320,
            "4k" | "2160p" => 2160,
            "1080p" | "1080i" => 1080,
            "720p" => 720,
            "576p" => 576,
            "480p" => 480,
            _ => 0,
        })
        .filter(|value| *value > 0)
        .or_else(|| {
            PIXELS
                .captures(text)
                .and_then(|capture| capture[2].parse::<u32>().ok())
                .filter(|height| [480, 576, 720, 1080, 2160, 4320].contains(height))
        })
        .unwrap_or(0);
    result.source = SOURCES
        .iter()
        .find(|(_, pattern)| pattern.is_match(text))
        .map(|(source, _)| *source)
        .unwrap_or_default();
    result.proper = lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|v| ["proper", "repack"].contains(&v));
    Ok(result)
}
pub fn quality_score(value: &ReleaseRecognition) -> u32 {
    value.resolution * 100 + value.source as u32 * 10 + u32::from(value.proper)
}

fn normalize_hash(text: &str) -> Option<String> {
    if text.len() == 40 && text.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Some(text.to_ascii_lowercase());
    }
    if text.len() != 32 {
        return None;
    }
    let mut output = Vec::new();
    let mut bits = 0u32;
    let mut count = 0;
    for c in text.to_ascii_uppercase().bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'2'..=b'7' => c - b'2' + 26,
            _ => return None,
        };
        bits = (bits << 5) | u32::from(value);
        count += 5;
        if count >= 8 {
            count -= 8;
            output.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Some(output.iter().map(|v| format!("{v:02x}")).collect())
}
pub fn info_hash(release: &Release) -> Option<String> {
    let supplied = release.info_hash.as_deref();
    let Ok(url) = url::Url::parse(&release.download_url) else {
        return supplied.and_then(normalize_hash);
    };
    if url.scheme() != "magnet" {
        return supplied.and_then(normalize_hash);
    }
    let advertised = supplied.and_then(normalize_magnet_hash);
    if let Ok(hashes) = MagnetHashes::read(&url) {
        if advertised
            .as_deref()
            .is_none_or(|hash| hashes.contains(hash))
        {
            return hashes.canonical().map(str::to_owned).or(advertised);
        }
    }
    advertised
}

fn normalize_v2_hash(value: &str) -> Option<String> {
    (value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}

fn normalize_magnet_hash(value: &str) -> Option<String> {
    normalize_hash(value).or_else(|| normalize_v2_hash(value))
}

#[derive(Default)]
struct MagnetHashes {
    v1: Option<String>,
    v2: Option<String>,
}

fn magnet_identity_error() -> crate::AppError {
    crate::AppError::new(
        "torrent_identity",
        "The magnet link does not match the selected torrent. Refresh the release and try again.",
    )
}

impl MagnetHashes {
    fn read(url: &url::Url) -> crate::Result<Self> {
        let mut hashes = Self::default();
        for (_, topic) in url.query_pairs().filter(|(key, _)| key == "xt") {
            let (slot, parsed) = if let Some(value) = topic.strip_prefix("urn:btih:") {
                (&mut hashes.v1, normalize_hash(value))
            } else if let Some(value) = topic.strip_prefix("urn:btmh:") {
                (
                    &mut hashes.v2,
                    value.strip_prefix("1220").and_then(normalize_v2_hash),
                )
            } else {
                continue;
            };
            let Some(parsed) = parsed else { continue };
            if slot.as_ref().is_some_and(|known| known != &parsed) {
                return Err(magnet_identity_error());
            }
            *slot = Some(parsed);
        }
        Ok(hashes)
    }

    fn canonical(&self) -> Option<&str> {
        self.v1
            .as_deref()
            .or_else(|| self.v2.as_deref().map(|hash| &hash[..40]))
    }

    fn contains(&self, hash: &str) -> bool {
        self.v1.as_deref() == Some(hash)
            || self
                .v2
                .as_deref()
                .is_some_and(|v2| hash == v2 || hash == &v2[..40])
    }
}

pub(crate) fn check_magnet_identity(release: &Release) -> crate::Result<()> {
    let Ok(url) = url::Url::parse(&release.download_url) else {
        return Ok(());
    };
    if url.scheme() != "magnet" {
        return Ok(());
    }
    let hashes = MagnetHashes::read(&url)?;
    if release
        .info_hash
        .as_deref()
        .and_then(normalize_magnet_hash)
        .is_some_and(|advertised| {
            (hashes.canonical().is_some() || advertised.len() == 64)
                && !hashes.contains(&advertised)
        })
    {
        return Err(magnet_identity_error());
    }
    Ok(())
}

pub(crate) fn magnet_sha256(release: &Release) -> Option<String> {
    let url = url::Url::parse(&release.download_url).ok()?;
    if url.scheme() != "magnet" {
        return None;
    }
    MagnetHashes::read(&url).ok()?.v2
}
#[derive(Clone)]
pub(crate) struct TmdbRecognitionEntry {
    pub title: String,
    pub year: Option<u32>,
    pub kind: &'static str,
    pub media: Option<crate::models::Media>,
}
