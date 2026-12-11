//! Shared release text matching. Legacy terms keep their title-only semantics;
//! explicit regex rules search available title, description and label text.
use crate::{models::*, AppError, Result};
use fancy_regex::{Regex, RegexBuilder};
mod builtins;
mod catalog;
mod expression;
pub(crate) mod facts;
pub mod rules;

pub const MAX_PATTERN_BYTES: usize = 4000;
pub const MAX_INPUT_BYTES: usize = 32 * 1024;

/// Providers may supply HTML summaries. Match their visible text, never markup.
pub(crate) fn description_text(value: &str) -> String {
    scraper::Html::parse_fragment(value)
        .root_element()
        .text()
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

enum Pattern {
    Empty,
    Terms(Vec<String>),
    Regex(Box<Regex>),
}
impl Pattern {
    fn compile(pattern: &str, mode: TextMatchMode, required: bool) -> Result<Self> {
        if pattern.len() > MAX_PATTERN_BYTES {
            return Err(AppError::new(
                "filter_pattern_limit",
                "Each include/exclude rule must be at most 4000 UTF-8 bytes.",
            ));
        }
        if pattern.is_empty() {
            return Ok(Self::Empty);
        }
        match mode {
            TextMatchMode::Terms => Ok(Self::Terms(
                pattern
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_lowercase)
                    .collect(),
            )),
            TextMatchMode::Regex => RegexBuilder::new(pattern)
                .case_insensitive(true)
                .backtrack_limit(100_000)
                .delegate_size_limit(2 * 1024 * 1024)
                .delegate_dfa_size_limit(2 * 1024 * 1024)
                .build()
                .map(|regex| Self::Regex(Box::new(regex)))
                .map_err(|_| {
                    let code = if required {
                        "filter_required_regex"
                    } else {
                        "filter_excluded_regex"
                    };
                    AppError::new(code, "Invalid or overly complex regular expression. Check the rule syntax and simplify the pattern.")
                }),
        }
    }
    fn test(&self, input: &str, required: bool) -> Result<bool> {
        match self {
            Self::Empty => Ok(required),
            Self::Terms(terms) => {
                let input = input.to_lowercase();
                Ok(if required {
                    terms.iter().all(|term| input.contains(term))
                } else {
                    terms.iter().any(|term| input.contains(term))
                })
            }
            Self::Regex(regex) => regex.is_match(input).map_err(|_| AppError::new("filter_match_limit", "Regular expression evaluation exceeded its limit. Simplify the rule before running again.")),
        }
    }
}

/// Compile once per batch. Errors are propagated before any downloads are submitted.
pub struct TextMatcher {
    mode: TextMatchMode,
    required: Pattern,
    excluded: Pattern,
}
impl TextMatcher {
    pub fn new(mode: TextMatchMode, required: &str, excluded: &str) -> Result<Self> {
        Ok(Self {
            mode,
            required: Pattern::compile(required, mode, true)?,
            excluded: Pattern::compile(excluded, mode, false)?,
        })
    }
    pub fn evaluate(
        &self,
        title: &str,
        description: &str,
        labels: &[String],
    ) -> Result<ReleaseFilterPreview> {
        let size = match self.mode {
            TextMatchMode::Terms => title.len(),
            TextMatchMode::Regex => labels
                .iter()
                .try_fold(
                    title
                        .len()
                        .saturating_add(description.len())
                        .saturating_add(2)
                        .saturating_add(labels.len().saturating_sub(1)),
                    |size, label| size.checked_add(label.len()),
                )
                .unwrap_or(usize::MAX),
        };
        if size > MAX_INPUT_BYTES {
            return Err(AppError::new("filter_input_limit", "Release matching text exceeds 32768 UTF-8 bytes. Narrow the source response or preview text."));
        }
        let content = match self.mode {
            TextMatchMode::Terms => title.to_owned(),
            TextMatchMode::Regex => format!("{title} {description} {}", labels.join(" ")),
        };
        self.evaluate_content(&content)
    }
    pub(crate) fn evaluate_content(&self, content: &str) -> Result<ReleaseFilterPreview> {
        if content.len() > MAX_INPUT_BYTES {
            return Err(AppError::new(
                "filter_input_limit",
                "Release matching text exceeds 32768 UTF-8 bytes.",
            ));
        }
        let required_match = self.required.test(content, true)?;
        // Evaluate both rules even when the include misses, so invalid evaluation
        // cannot be hidden by short-circuiting or mistaken for an empty result.
        let excluded_match = self.excluded.test(content, false)?;
        Ok(ReleaseFilterPreview {
            required_match,
            excluded_match,
            matches: required_match && !excluded_match,
        })
    }
    pub fn matches(&self, release: &Release) -> Result<bool> {
        Ok(self
            .evaluate(&release.title, &release.description, &release.labels)?
            .matches)
    }
}

pub fn preview(request: &ReleaseFilterPreviewRequest) -> Result<ReleaseFilterPreview> {
    TextMatcher::new(
        request.text_match_mode,
        &request.required,
        &request.excluded,
    )?
    .evaluate(&request.title, &request.description, &request.labels)
}
