use crate::{
    storage_browser::{StorageEntry, StorageEntryKind},
    AppError, Engine, Result,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

#[derive(Serialize)]
pub(crate) struct Recommendation {
    pub episode_format: String,
    sample_file: String,
    #[serde(flatten)]
    source: Source,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Source {
    Rule {
        rule_name: String,
        rule_index: usize,
        pattern: String,
        min_file_size_mb: u32,
    },
    Recognized {
        rule_name: &'static str,
        sample_count: usize,
        majority_count: usize,
        confidence: &'static str,
        size_filter_relaxed: bool,
        native_fallback_count: usize,
    },
}

pub(crate) fn recommend(
    engine: &Engine,
    entries: Vec<StorageEntry>,
    names: &HashSet<String>,
) -> Result<Recommendation> {
    let mut entries: Vec<_> = entries
        .into_iter()
        .filter(|entry| {
            matches!(entry.kind, StorageEntryKind::File)
                && (names.is_empty() || names.contains(&entry.name))
                && (crate::library::supported(Path::new(&entry.name))
                    || crate::music::library::candidate(Path::new(&entry.name))
                    || crate::subtitles::subtitle_extension(&entry.name).is_some())
        })
        .collect();
    entries.sort_by_key(|entry| {
        (
            !crate::library::supported(Path::new(&entry.name)),
            entry.name.clone(),
        )
    });
    entries.truncate(100);
    if let Some(recommendation) = recommend_episode_rule(engine, &entries)? {
        return Ok(recommendation);
    }
    let large = entries.iter().any(|entry| {
        crate::library::supported(Path::new(&entry.name)) && entry.size >= 100.0 * 1024.0 * 1024.0
    });
    let words = engine.recognition_words(&[])?;
    let mut proposals = BTreeMap::<String, (usize, String)>::new();
    let mut sample_count = 0;
    for entry in entries {
        if large
            && crate::library::supported(Path::new(&entry.name))
            && entry.size < 100.0 * 1024.0 * 1024.0
        {
            continue;
        }
        let stem = Path::new(&entry.name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        let episodes = words.recognize(stem)?.episodes;
        if let Some((start, end)) = episode_span(&entry.name, &episodes) {
            let escape = |value: &str| value.replace('{', "{{").replace('}', "}}");
            let template = format!(
                "{}{{ep}}{}",
                escape(&entry.name[..start]),
                escape(&entry.name[end..])
            );
            let proposal = proposals.entry(template).or_insert((0, entry.name));
            proposal.0 += 1;
            sample_count += 1;
        }
    }
    let (episode_format, (majority_count, sample_file)) = proposals
        .into_iter()
        .max_by_key(|(_, (count, _))| *count)
        .filter(|(_, (count, _))| count * 5 >= sample_count * 3)
        .ok_or_else(format_error)?;
    Ok(Recommendation {
        episode_format,
        sample_file,
        source: Source::Recognized {
            rule_name: "智能分析",
            sample_count,
            majority_count,
            confidence: if majority_count > 1 && large {
                "high"
            } else {
                "low"
            },
            size_filter_relaxed: !large,
            native_fallback_count: sample_count,
        },
    })
}

fn recommend_episode_rule(
    engine: &Engine,
    entries: &[StorageEntry],
) -> Result<Option<Recommendation>> {
    use crate::recognize::episode_format::{compile, episode_match, template_from_captures};
    let mut rules = engine.episode_format_rules()?;
    rules.retain(|rule| rule.enabled);
    rules.sort_by_key(|rule| rule.order);
    for (index, rule) in rules.into_iter().enumerate() {
        let pattern = rule.regex()?;
        let eligible = entries.iter().filter(|entry| {
            !crate::library::supported(Path::new(&entry.name))
                || entry.size >= f64::from(rule.min_file_size_mb) * 1024.0 * 1024.0
        });
        let matched = eligible
            .filter_map(|entry| {
                episode_match(&pattern, &entry.name).map(|episodes| (&entry.name, episodes))
            })
            .collect::<Vec<_>>();
        let Some((sample, _)) = matched.first() else {
            continue;
        };
        let Some(template) = template_from_captures(&pattern, sample) else {
            continue;
        };
        let Ok(compiled) = compile(&template) else {
            continue;
        };
        if matched
            .iter()
            .all(|(name, expected)| episode_match(&compiled, name) == Some(*expected))
        {
            return Ok(Some(Recommendation {
                episode_format: template,
                sample_file: sample.to_string(),
                source: Source::Rule {
                    rule_name: rule.name,
                    rule_index: index,
                    pattern: rule.pattern,
                    min_file_size_mb: rule.min_file_size_mb,
                },
            }));
        }
    }
    Ok(None)
}

pub(crate) fn format_error() -> AppError {
    AppError::new(
        "episode_pattern_unavailable",
        "Choose episode files in one folder with a consistent naming pattern.",
    )
}

fn episode_span(name: &str, episodes: &[u32]) -> Option<(usize, usize)> {
    let first = *episodes.first()?;
    let last = *episodes.last()?;
    use std::sync::LazyLock;
    static MARKED: LazyLock<Option<regex::Regex>> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(?:s[0-9]{1,4}e[p]?|\be[p]?|#|\[|【|第)([0-9]{1,4}(?:-[eE]?[pP]?[0-9]{1,4})?)",
        )
        .ok()
    });
    static NUMBERS: LazyLock<Option<regex::Regex>> =
        LazyLock::new(|| regex::Regex::new(r"[0-9]{1,4}(?:-[eE]?[pP]?[0-9]{1,4})?").ok());
    let bounds = |span: regex::Match<'_>| {
        let value = span.as_str();
        let (begin, end) = value.split_once('-').unwrap_or((value, value));
        (begin.parse::<u32>() == Ok(first)
            && end.trim_start_matches(['e', 'E', 'p', 'P']).parse::<u32>() == Ok(last))
        .then(|| (span.start(), span.end()))
    };
    MARKED
        .as_ref()?
        .captures_iter(name)
        .filter_map(|row| row.get(1))
        .find_map(bounds)
        .or_else(|| {
            let valid = |value: char| value.is_whitespace() || "._-[]【】()".contains(value);
            NUMBERS
                .as_ref()?
                .find_iter(name)
                .filter(|span| {
                    name[..span.start()].chars().next_back().is_none_or(valid)
                        && name[span.end()..].chars().next().is_none_or(valid)
                })
                .filter_map(bounds)
                .last()
        })
}
