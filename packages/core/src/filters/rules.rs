//! Native release rules. No provider secrets or download addresses enter saved facts.
use super::{expression::Expression, TextMatcher, MAX_INPUT_BYTES};
use crate::{models::*, AppError, Result};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashMap, HashSet},
};

fn invalid() -> AppError {
    AppError::new("rule_catalog", "Check unique IDs/names, media types, category scopes, regex rules, language codes, timestamps, size/age bounds and download factors. A category requires a media type. Limits: 64 rules, 32 groups and 512 KiB.")
}
fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || b"_-".contains(&v))
}

pub use super::builtins::builtins;

/// Increment when built-in predicates or matching semantics change.
const RULE_ENGINE_VERSION: u32 = 3;
pub fn effective_revision(revision: &str) -> String {
    format!("rules-v{RULE_ENGINE_VERSION}:{revision}")
}
pub fn validate_selection(ids: &[String]) -> Result<()> {
    if ids.len() > 16
        || ids.iter().any(|id| !valid_id(id))
        || ids.iter().collect::<HashSet<_>>().len() != ids.len()
    {
        return Err(AppError::new(
            "rule_selection",
            "Select at most 16 unique rule groups in evaluation order.",
        ));
    }
    Ok(())
}
pub struct RuleSet {
    words: crate::recognize::words::Words,
    evaluated_at: chrono::DateTime<chrono::Utc>,
    revision: String,
    fingerprint: String,
    rules: Vec<(ReleaseRule, TextMatcher)>,
    groups: Vec<(ReleaseRuleGroup, Expression)>,
}
impl RuleSet {
    pub fn new(catalog: &ReleaseRuleCatalog, ids: &[String]) -> Result<Self> {
        validate_selection(ids)?;
        let (rules, groups) = validate(catalog)?;
        let mut selected = Vec::new();
        let mut references = BTreeSet::new();
        for id in ids {
            let group = groups.iter().find(|(group, _)| &group.id == id).ok_or_else(|| AppError::new("rule_group_missing", "A selected rule group is unavailable. Review the subscription or workflow policy."))?;
            references.extend(group.1.references.iter().cloned());
            selected.push((group.0.clone(), Expression::parse(&group.0.expression)?));
        }
        let mut compiled = Vec::new();
        for id in references {
            let rule = rules
                .iter()
                .find(|rule| rule.id == id)
                .ok_or_else(invalid)?;
            compiled.push((
                rule.clone(),
                TextMatcher::new(TextMatchMode::Regex, &rule.required, &rule.excluded)?,
            ));
        }
        let definitions = (
            compiled.iter().map(|(rule, _)| rule).collect::<Vec<_>>(),
            selected.iter().map(|(group, _)| group).collect::<Vec<_>>(),
        );
        let fingerprint = hex::encode(Sha256::digest(serde_json::to_vec(&(
            RULE_ENGINE_VERSION,
            definitions,
        ))?));
        Ok(Self {
            words: crate::recognize::words::Words::new(&[])?,
            evaluated_at: chrono::Utc::now(),
            revision: effective_revision(&catalog.revision),
            fingerprint,
            rules: compiled,
            groups: selected,
        })
    }
    pub fn revision(&self) -> Option<&str> {
        (!self.groups.is_empty()).then_some(&self.revision)
    }
    pub(crate) fn needs_classification(&self) -> bool {
        self.groups
            .iter()
            .any(|(group, _)| group.category_id.is_some())
    }
    pub(crate) fn validate_categories(&self, policy: &ClassificationPolicy) -> Result<()> {
        for (group, _) in &self.groups {
            validate_category(group, policy)?;
        }
        Ok(())
    }
    pub(crate) fn with_words(mut self, words: crate::recognize::words::Words) -> Result<Self> {
        let snapshot = words.snapshot();
        if !snapshot.words.is_empty() || !snapshot.release_groups.is_empty() {
            self.fingerprint = hex::encode(Sha256::digest(
                format!("{}:{}", self.fingerprint, words.fingerprint()?).as_bytes(),
            ));
        }
        self.words = words;
        Ok(self)
    }
    pub(crate) fn words(&self) -> &crate::recognize::words::Words {
        &self.words
    }
    pub fn evaluate(
        &self,
        facts: &ReleaseRuleFacts,
        media_kind: Option<&str>,
    ) -> Result<ReleaseRuleDecision> {
        self.evaluate_at(facts, media_kind, self.evaluated_at)
    }
    pub fn evaluate_at(
        &self,
        facts: &ReleaseRuleFacts,
        media_kind: Option<&str>,
        instant: chrono::DateTime<chrono::Utc>,
    ) -> Result<ReleaseRuleDecision> {
        if self.groups.is_empty() {
            return Ok(ReleaseRuleDecision {
                matches: true,
                priority: None,
                groups: vec![],
            });
        }
        if !facts.size.is_finite()
            || facts.size < 0.0
            || media_kind.is_some_and(|kind| !["movie", "tv"].contains(&kind))
            || !super::facts::valid_attributes(&facts.attributes)
            || facts
                .original_language
                .as_ref()
                .is_some_and(|v| !valid_language(v))
            || facts.origin_countries.len() > 32
            || facts.origin_countries.iter().any(|v| !valid_country(v))
            || facts.category_id.as_deref().is_some_and(|id| !valid_id(id))
        {
            return Err(invalid());
        }
        let length = facts.labels.iter().fold(
            facts
                .title
                .len()
                .saturating_add(facts.description.len())
                .saturating_add(2),
            |n, label| n.saturating_add(label.len()).saturating_add(1),
        );
        if length > MAX_INPUT_BYTES {
            return Err(AppError::new(
                "filter_input_limit",
                "Release matching text exceeds 32768 UTF-8 bytes.",
            ));
        }
        let combined = format!(
            "{} {} {}",
            facts.title,
            facts.description,
            facts.labels.join(" ")
        );
        let episodes = self
            .words
            .preview(&facts.title, &facts.description)?
            .recognition
            .episodes
            .len()
            .max(1);
        let size_mib = facts.size / episodes as f64 / 1048576.0;
        let age = facts
            .attributes
            .published_at
            .as_deref()
            .and_then(super::facts::parse_instant)
            .filter(|published| *published <= instant)
            .map(|published| {
                instant
                    .signed_duration_since(published)
                    .num_seconds()
                    .div_euclid(60) as f64
            });
        let factor = super::facts::active_factor(&facts.attributes, instant);
        let mut values = HashMap::new();
        let applicable: BTreeSet<_> = self
            .groups
            .iter()
            .filter(|(group, _)| applies(group, facts, media_kind))
            .flat_map(|(_, expression)| expression.references.iter())
            .collect();
        // Evaluate every referenced predicate before boolean short circuits or priority selection.
        for (rule, matcher) in &self.rules {
            if !applicable.contains(&rule.id) {
                continue;
            }
            let mut fields = Vec::new();
            for field in &rule.fields {
                match field {
                    ReleaseMatchField::Title if !facts.title.is_empty() => {
                        fields.push(facts.title.clone())
                    }
                    ReleaseMatchField::Description if !facts.description.is_empty() => {
                        fields.push(facts.description.clone())
                    }
                    ReleaseMatchField::Labels => {
                        fields.extend(facts.labels.iter().filter(|s| !s.is_empty()).cloned())
                    }
                    _ => {}
                }
            }
            let content = if fields.is_empty() {
                combined.clone()
            } else {
                fields.join(" ")
            };
            let language_match = facts.original_language.as_ref().is_some_and(|language| {
                rule.original_languages
                    .iter()
                    .any(|v| v.eq_ignore_ascii_case(language))
            });
            let country_match = !rule.origin_countries.is_empty()
                && facts.origin_countries.iter().any(|country| {
                    rule.origin_countries
                        .iter()
                        .any(|v| v.eq_ignore_ascii_case(country))
                });
            let metadata_match = language_match || country_match;
            let text = if metadata_match {
                true
            } else {
                matcher.evaluate_content(&content)?.matches
            };
            values.insert(
                rule.id.clone(),
                metadata_match
                    || (text
                        && facts.seeders >= rule.min_seeders
                        && rule.min_size_mib.is_none_or(|min| size_mib >= min)
                        && rule.max_size_mib.is_none_or(|max| size_mib <= max)
                        && rule
                            .min_age_minutes
                            .is_none_or(|min| age.is_some_and(|age| age >= min))
                        && rule
                            .max_age_minutes
                            .is_none_or(|max| age.is_some_and(|age| age <= max))
                        && rule
                            .download_volume_factor
                            .is_none_or(|wanted| factor == Some(wanted))),
            );
        }
        let mut result = ReleaseRuleDecision {
            matches: true,
            priority: None,
            groups: vec![],
        };
        for (group, expression) in &self.groups {
            let applied = applies(group, facts, media_kind);
            let level = applied
                .then(|| {
                    expression
                        .levels
                        .iter()
                        .position(|level| level.evaluate(&values))
                })
                .flatten();
            if applied {
                if let Some(level) = level {
                    result.priority = Some(ReleaseRulePriority {
                        fingerprint: self.fingerprint.clone(),
                        catalog_revision: self.revision.clone(),
                        score: 100 - level as u32,
                    });
                } else {
                    result.matches = false;
                }
            }
            result.groups.push(ReleaseRuleGroupMatch {
                group_id: group.id.clone(),
                level: level.map(|i| i as u32 + 1),
                applied,
            });
        }
        if !result.matches {
            result.priority = None;
        }
        Ok(result)
    }
    pub fn recognize(
        &self,
        release: &Release,
        media: Option<&Media>,
        classification: Option<&ClassificationSnapshot>,
    ) -> Result<Option<ReleaseRecognition>> {
        let mut facts = media_facts(release, media, classification);
        facts.evaluated_at = Some(self.evaluated_at.to_rfc3339());
        let decision = self.evaluate(&facts, media.map(|v| v.kind.as_str()))?;
        if !decision.matches {
            return Ok(None);
        }
        let mut recognition = self.words.recognize_release(release)?;
        recognition.rule_priority = decision.priority;
        if self.revision().is_some() {
            recognition.rule_facts = Some(facts);
        }
        Ok(Some(recognition))
    }
    pub(crate) fn refresh_records(&self, records: &mut [SubscriptionAcquisition]) -> Result<()> {
        if self.revision().is_none() {
            return Ok(());
        }
        for record in records {
            if let Some(facts) = &record.recognition.rule_facts {
                // Transient promotions/age do not retroactively devalue an acquisition.
                let instant = facts.evaluated_at.as_deref().unwrap_or(&record.created_at);
                let Some(instant) = super::facts::parse_instant(instant) else {
                    continue;
                };
                let decision = self.evaluate_at(facts, Some(&record.media_kind), instant)?;
                record.recognition.rule_priority = if !decision.matches {
                    Some(ReleaseRulePriority {
                        fingerprint: self.fingerprint.clone(),
                        catalog_revision: self.revision.clone(),
                        score: 0,
                    })
                } else {
                    decision.priority
                };
            }
        }
        Ok(())
    }
}
fn applies(group: &ReleaseRuleGroup, facts: &ReleaseRuleFacts, kind: Option<&str>) -> bool {
    group.media_kind.as_deref().is_none_or(|v| kind == Some(v))
        && group
            .category_id
            .as_deref()
            .is_none_or(|v| facts.category_id.as_deref() == Some(v))
}
pub(crate) fn validate_category(
    group: &ReleaseRuleGroup,
    policy: &ClassificationPolicy,
) -> Result<()> {
    if let Some(id) = &group.category_id {
        if !policy
            .categories
            .iter()
            .any(|c| c.id == *id && c.enabled && Some(&c.media_kind) == group.media_kind.as_ref())
        {
            return Err(AppError::new("rule_category_missing", "A release-rule group uses a missing, disabled or incompatible category. Review its media type and category in Settings."));
        }
    }
    Ok(())
}
pub(crate) fn media_facts(
    release: &Release,
    media: Option<&Media>,
    classification: Option<&ClassificationSnapshot>,
) -> ReleaseRuleFacts {
    let mut facts = facts(release);
    facts.original_language = media.and_then(|v| v.original_language.clone());
    facts.origin_countries = media
        .and_then(|v| v.facts.countries.clone())
        .unwrap_or_default()
        .into_iter()
        .take(32)
        .filter(|v| valid_country(v))
        .collect();
    facts.category_id = classification
        .and_then(|v| v.effective.as_ref())
        .map(|v| v.category_id.clone());
    facts
}
pub fn facts(release: &Release) -> ReleaseRuleFacts {
    ReleaseRuleFacts {
        title: release.title.clone(),
        description: release.description.clone(),
        labels: release.labels.clone(),
        size: release.size,
        seeders: release.seeders,
        attributes: release.attributes.clone(),
        ..Default::default()
    }
}
pub fn preview(request: &ReleaseRulePreviewRequest) -> Result<ReleaseRuleDecision> {
    RuleSet::new(&request.catalog, &request.group_ids)?
        .evaluate(&request.release, request.media_kind.as_deref())
}
pub fn compare(a: &ReleaseRecognition, b: &ReleaseRecognition) -> Ordering {
    let priority = match (&a.rule_priority, &b.rule_priority) {
        (Some(a), Some(b)) if a.fingerprint == b.fingerprint => a.score.cmp(&b.score),
        _ => Ordering::Equal,
    };
    priority
        .then_with(|| crate::recognize::quality_score(a).cmp(&crate::recognize::quality_score(b)))
}
pub fn rank(value: &ReleaseRecognition) -> (u32, u32) {
    (
        value
            .rule_priority
            .as_ref()
            .map_or(0, |priority| priority.score),
        crate::recognize::quality_score(value),
    )
}
type Definitions = (Vec<ReleaseRule>, Vec<(ReleaseRuleGroup, Expression)>);
fn validate(catalog: &ReleaseRuleCatalog) -> Result<Definitions> {
    if catalog.rules.len() > 64
        || catalog.groups.len() > 32
        || serde_json::to_vec(catalog)?.len() > 512 * 1024
    {
        return Err(invalid());
    }
    // Custom IDs take precedence, including IDs introduced by newer built-ins.
    let mut ids = HashSet::new();
    let mut rules = Vec::new();
    for rule in &catalog.rules {
        if !valid_id(&rule.id)
            || !ids.insert(rule.id.clone())
            || rule.name.trim().is_empty()
            || rule.name.len() > 128
            || rule.fields.len() > 3
            || rule.fields.iter().collect::<HashSet<_>>().len() != rule.fields.len()
            || [
                rule.min_size_mib,
                rule.max_size_mib,
                rule.min_age_minutes,
                rule.max_age_minutes,
            ]
            .into_iter()
            .flatten()
            .any(|v| !v.is_finite() || !(0.0..=1_000_000_000.0).contains(&v))
            || rule
                .min_size_mib
                .zip(rule.max_size_mib)
                .is_some_and(|(min, max)| min > max)
            || rule
                .min_age_minutes
                .zip(rule.max_age_minutes)
                .is_some_and(|(min, max)| min > max)
            || rule
                .download_volume_factor
                .is_some_and(|v| !v.is_finite() || !(0.0..=100.0).contains(&v))
            || rule.original_languages.len() > 32
            || rule.original_languages.iter().any(|v| !valid_language(v))
            || rule.origin_countries.len() > 32
            || rule.origin_countries.iter().any(|v| !valid_country(v))
        {
            return Err(invalid());
        }
        TextMatcher::new(TextMatchMode::Regex, &rule.required, &rule.excluded)?;
        rules.push(rule.clone());
    }
    for rule in builtins() {
        if ids.insert(rule.id.clone()) {
            rules.push(rule);
        }
    }
    let mut groups = Vec::new();
    let mut group_ids = HashSet::new();
    for group in &catalog.groups {
        if !valid_id(&group.id)
            || !group_ids.insert(&group.id)
            || group.name.trim().is_empty()
            || group.name.len() > 128
            || group
                .media_kind
                .as_deref()
                .is_some_and(|kind| !["movie", "tv"].contains(&kind))
            || group
                .category_id
                .as_deref()
                .is_some_and(|id| !valid_id(id) || group.media_kind.is_none())
        {
            return Err(invalid());
        }
        let expression = Expression::parse(&group.expression)?;
        if expression.references.iter().any(|id| !ids.contains(id)) {
            return Err(AppError::new(
                "rule_reference",
                "A group references an unknown rule ID. Update its expression before saving.",
            ));
        }
        groups.push((group.clone(), expression));
    }
    Ok((rules, groups))
}
fn valid_language(value: &str) -> bool {
    (2..=8).contains(&value.len()) && value.bytes().all(|v| v.is_ascii_alphabetic() || v == b'-')
}
fn valid_country(value: &str) -> bool {
    value.len() == 2 && value.bytes().all(|v| v.is_ascii_alphabetic())
}
