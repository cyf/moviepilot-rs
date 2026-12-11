use super::offset::Offset;
use crate::{models::ReleaseRecognition, AppError, Engine, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub(crate) mod recommendation;

pub(crate) struct EpisodeFormat {
    pattern: Option<Regex>,
    detail: Option<(u32, u32, bool)>,
    part: Option<String>,
    offset: Option<Offset>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct EpisodeRule {
    pub name: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub order: i32,
    pub pattern: String,
    #[serde(default)]
    pub min_file_size_mb: u32,
}

fn enabled() -> bool {
    true
}

impl EpisodeRule {
    pub fn regex(&self) -> Result<Regex> {
        if self.pattern.len() > 1024 || self.name.trim().is_empty() || self.name.len() > 200 {
            return Err(invalid());
        }
        let regex = Regex::new(&self.pattern).map_err(|_| invalid())?;
        if !regex.capture_names().flatten().any(|name| name == "ep") {
            return Err(invalid());
        }
        Ok(regex)
    }
}

impl Engine {
    pub(crate) fn episode_format_rules(&self) -> Result<Vec<EpisodeRule>> {
        Ok(self
            .db
            .get("episode_format_rules", "main")?
            .unwrap_or_default())
    }

    pub(crate) fn save_episode_format_rules(&self, rules: Vec<EpisodeRule>) -> Result<()> {
        validate_rules(&rules)?;
        self.db.put("episode_format_rules", "main", &rules)
    }
}

pub(crate) fn validate_rules(rules: &[EpisodeRule]) -> Result<()> {
    if rules.len() > 64 {
        return Err(invalid());
    }
    for rule in rules {
        rule.regex()?;
    }
    Ok(())
}
fn invalid() -> AppError {
    AppError::new(
        "episode_format",
        "Choose a valid episode format, range, part and offset.",
    )
}

impl EpisodeFormat {
    pub(crate) fn new(
        template: Option<&str>,
        detail: Option<&str>,
        part: Option<&str>,
        offset: Option<&str>,
    ) -> Result<Self> {
        let pattern = template
            .filter(|value| !value.is_empty())
            .map(compile)
            .transpose()?;
        let detail = detail
            .filter(|value| !value.is_empty())
            .map(|value| {
                let (start, end, range) = if let Some((start, end)) = value.split_once(',') {
                    (start, end, true)
                } else if let Some((start, end)) = value.split_once('-') {
                    (start, end, false)
                } else {
                    (value, value, false)
                };
                let start = number(start.trim()).ok_or_else(invalid)?;
                let end = number(end.trim()).ok_or_else(invalid)?;
                Ok::<_, AppError>((start, end.max(start), range))
            })
            .transpose()?;
        let part = part.filter(|part| !part.is_empty()).map(str::to_owned);
        if part.as_ref().is_some_and(|part| {
            part.len() > 40 || !part.chars().all(|c| c.is_alphanumeric() || c == '-')
        }) {
            return Err(invalid());
        }
        let offset = offset
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| {
                if value.contains("EP") {
                    Offset::new(value)
                } else if value.starts_with(['+', '-']) {
                    Offset::new(&format!("EP{value}"))
                } else {
                    Offset::new(&format!("EP+{value}"))
                }
            })
            .transpose()?;
        Ok(Self {
            pattern,
            detail,
            part,
            offset,
        })
    }

    pub(crate) fn apply(&self, name: &str, recognition: &mut ReleaseRecognition) -> Result<bool> {
        let located = self
            .pattern
            .as_ref()
            .and_then(|pattern| episode_match(pattern, name));
        if self.pattern.is_some() && located.is_none() {
            return Ok(false);
        }
        if let (Some((start, _)), Some((first, last, _))) = (located, self.detail) {
            if !(first..=last).contains(&start) {
                return Ok(false);
            }
        }
        let shift = |episode| {
            self.offset
                .as_ref()
                .map_or(Ok(episode), |offset| offset.evaluate(episode))
        };
        let episodes: Vec<u32> = match (self.detail, located) {
            (Some((first, last, false)), _)
            | (Some((first, last, true)), None)
            | (None | Some((_, _, true)), Some((first, last))) => {
                let first = shift(first)?;
                let last = shift(last)?;
                if last < first {
                    return Err(invalid());
                }
                (first..=last).collect()
            }
            (None, None) => recognition
                .episodes
                .iter()
                .copied()
                .map(shift)
                .collect::<Result<_>>()?,
        };
        if !episodes.is_empty() && recognition.season.is_none() {
            recognition.season = Some(1);
        }
        recognition.episodes = episodes;
        if let Some(part) = &self.part {
            recognition.part = Some(part.clone());
        }
        Ok(true)
    }
}

pub(crate) fn episode_match(pattern: &Regex, name: &str) -> Option<(u32, u32)> {
    let captures = pattern.captures(name)?;
    let value = captures.name("ep")?.as_str();
    let (start, end) = value.split_once('-').unwrap_or((value, value));
    let (start, end) = (number(start)?, number(end)?);
    (end >= start).then_some((start, end))
}

pub(crate) fn template_from_captures(pattern: &Regex, name: &str) -> Option<String> {
    let captures = pattern.captures(name)?;
    let mut groups = pattern
        .capture_names()
        .enumerate()
        .filter_map(|(index, group)| {
            let span = captures.get(index)?;
            let group = group?;
            (span.start() < span.end()).then_some((span.start(), span.end(), group))
        })
        .collect::<Vec<_>>();
    groups.sort_by_key(|(start, end, _)| (*start, std::cmp::Reverse(*end)));
    let escape = |value: &str| value.replace('{', "{{").replace('}', "}}");
    let mut template = String::new();
    let mut end = 0;
    for (start, stop, group) in groups {
        if start < end {
            continue;
        }
        template.push_str(&escape(&name[end..start]));
        template.push_str(&format!("{{{group}}}"));
        end = stop;
    }
    template.push_str(&escape(&name[end..]));
    Some(template)
}

fn number(value: &str) -> Option<u32> {
    let value = value.trim_start_matches(['e', 'E', 'p', 'P']);
    value
        .parse::<u32>()
        .ok()
        .filter(|value| (1..=999).contains(value))
}

pub(crate) fn compile(template: &str) -> Result<Regex> {
    if template.len() > 1024 || template.chars().any(char::is_control) {
        return Err(invalid());
    }
    let mut pattern = String::from(r"\A");
    let mut names = HashSet::new();
    let mut literal = String::new();
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' | '}' if chars.next_if_eq(&ch).is_some() => literal.push(ch),
            '}' => return Err(invalid()),
            '{' => {
                pattern.push_str(&regex::escape(&literal));
                literal.clear();
                let mut name = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(ch) if ch.is_ascii_alphanumeric() || ch == '_' => name.push(ch),
                        _ => return Err(invalid()),
                    }
                }
                if name.is_empty()
                    || name.starts_with(|ch: char| ch.is_ascii_digit())
                    || !names.insert(name.clone())
                {
                    return Err(invalid());
                }
                pattern.push_str(if name == "ep" {
                    r"(?P<ep>(?i:ep?)?[0-9]{1,4}(?:-(?i:ep?)?[0-9]{1,4})?)"
                } else {
                    ".*?"
                });
            }
            _ => literal.push(ch),
        }
    }
    if !names.contains("ep") {
        return Err(invalid());
    }
    pattern.push_str(&regex::escape(&literal));
    pattern.push_str(r"\z");
    Regex::new(&pattern).map_err(|_| invalid())
}
