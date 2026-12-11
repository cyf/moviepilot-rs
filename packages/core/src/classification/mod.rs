//! Native media classification.
pub mod analysis;
mod conditions;
pub(crate) mod facts;
pub(crate) mod presets;
pub mod types;
use crate::{db::write_document, models::*, AppError, Engine, Result};
use std::collections::{BTreeSet, HashSet};

/// A batch resolves all metadata before making any downloader writes.
#[derive(Clone)]
pub(crate) struct PreparedClassification {
    pub media: Option<Media>,
    pub snapshot: Option<ClassificationSnapshot>,
    pub revision: String,
    pub accepted_revision: Option<String>,
}

fn invalid() -> AppError {
    AppError::new("classification_policy", "Check classification categories, portable paths, rule references, field operators and bounded conditions (64 categories, 128 rules, 512 condition nodes, depth 12).")
}
fn category_error() -> AppError {
    AppError::new("classification_category", "The selected category is missing, disabled or belongs to another media type. Review the category selection.")
}
fn changed() -> AppError {
    AppError::new("classification_changed", "Classification policy changed. Preview again or start a new search/workflow run before submission.")
}
pub(crate) fn revision_number(revision: &str) -> u64 {
    if let Some((number, id)) = revision.split_once(':') {
        if uuid::Uuid::parse_str(id).is_ok() {
            return number.parse().unwrap_or_default();
        }
    }
    // Keep revision numbers already exposed for policies saved before sequencing.
    uuid::Uuid::parse_str(revision)
        .map(|id| (id.as_u128() >> 76) as u64)
        .unwrap_or_default()
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
fn short(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 200 && !s.chars().any(char::is_control)
}
fn labels(v: &[String]) -> bool {
    v.len() <= 32 && v.iter().all(|v| short(v))
}
pub(crate) fn validate_snapshot(snapshot: &ClassificationSnapshot, media: &Media) -> Result<()> {
    if snapshot.version != 1
        || snapshot.facts.media_id != media.id
        || snapshot.facts.media_kind != media.kind
    {
        return Err(changed());
    }
    for selected in [&snapshot.effective, &snapshot.recommended]
        .into_iter()
        .flatten()
    {
        if selected.path.len() > 6
            || selected
                .path
                .iter()
                .any(|p| p.len() > 100 || !short(p) || crate::naming::safe_name(p) != *p)
        {
            return Err(invalid());
        }
    }
    if !labels(&snapshot.labels) {
        return Err(invalid());
    }
    Ok(())
}
pub fn validate(policy: &ClassificationPolicy) -> Result<()> {
    if policy.version != 1
        || policy.categories.len() > 64
        || policy.rules.len() > 128
        || policy.aliases.len() > conditions::fields().len()
        || serde_json::to_vec(policy)?.len() > 262144
    {
        return Err(invalid());
    }
    let mut ids = HashSet::new();
    let mut paths = HashSet::new();
    for category in &policy.categories {
        if !identifier(&category.id)
            || !ids.insert(&category.id)
            || !short(&category.name)
            || !["movie", "tv", "music"].contains(&category.media_kind.as_str())
            || category.path.len() > 6
            || category
                .path
                .iter()
                .any(|p| !short(p) || p.len() > 100 || crate::naming::safe_name(p) != *p)
            || !labels(&category.labels)
            || !paths.insert((
                category.media_kind.clone(),
                category.path.join("/").to_lowercase(),
            ))
        {
            return Err(invalid());
        }
    }
    let mut ids = HashSet::new();
    let mut nodes = 0;
    for rule in &policy.rules {
        if !identifier(&rule.id)
            || !ids.insert(&rule.id)
            || !short(&rule.name)
            || !labels(&rule.labels)
            || rule.media_kinds.is_empty()
            || rule.media_kinds.len() > 3
            || rule
                .media_kinds
                .iter()
                .any(|k| !["movie", "tv", "music"].contains(&k.as_str()))
            || rule.media_kinds.iter().collect::<HashSet<_>>().len() != rule.media_kinds.len()
            || rule.sources.iter().collect::<HashSet<_>>().len() != rule.sources.len()
            || rule.sources.iter().any(|source| {
                ![
                    "tmdb",
                    "douban",
                    "bangumi",
                    "anilist",
                    "imdb",
                    "tvdb",
                    "musicbrainz",
                ]
                .contains(&source.as_str())
            })
            || rule.sources.iter().any(|source| {
                source != "musicbrainz" && rule.media_kinds.iter().any(|kind| kind == "music")
                    || source == "musicbrainz" && rule.media_kinds.iter().any(|k| k != "music")
            })
        {
            return Err(invalid());
        }
        conditions::validate(&rule.when, 0, &mut nodes)?;
        match rule.kind {
            ClassificationRuleKind::Category => {
                let category = policy
                    .categories
                    .iter()
                    .find(|c| Some(&c.id) == rule.category_id.as_ref())
                    .ok_or_else(invalid)?;
                if rule.media_kinds.iter().any(|k| k != &category.media_kind)
                    || rule.enabled && !category.enabled
                {
                    return Err(invalid());
                }
            }
            ClassificationRuleKind::Label
                if rule.category_id.is_some() || rule.labels.is_empty() =>
            {
                return Err(invalid())
            }
            _ => {}
        }
    }
    for (kind, id) in &policy.fallbacks {
        category(policy, id, kind)?;
    }
    let mut alias_count = 0;
    for (field, values) in &policy.aliases {
        let definition = conditions::fields()
            .into_iter()
            .find(|f| f.id == *field)
            .ok_or_else(invalid)?;
        if !matches!(
            definition.value_type,
            ClassificationValueType::String | ClassificationValueType::StringList
        ) || values.iter().any(|(a, b)| !short(a) || !short(b))
        {
            return Err(invalid());
        }
        alias_count += values.len();
    }
    if alias_count > 256 {
        return Err(invalid());
    }
    Ok(())
}
fn category<'a>(
    policy: &'a ClassificationPolicy,
    id: &str,
    kind: &str,
) -> Result<&'a ClassificationCategory> {
    policy
        .categories
        .iter()
        .find(|c| c.id == id && c.enabled && c.media_kind == kind)
        .ok_or_else(category_error)
}
fn selection(
    category: &ClassificationCategory,
    rule_id: Option<String>,
    origin: ClassificationOrigin,
) -> ClassificationSelection {
    ClassificationSelection {
        category_id: category.id.clone(),
        name: category.name.clone(),
        path: category.path.clone(),
        rule_id,
        origin,
    }
}
pub fn evaluate(
    policy: &ClassificationPolicy,
    media: &Media,
    manual: Option<&str>,
) -> Result<ClassificationEvaluation> {
    validate(policy)?;
    let facts = facts::from_media(media)?;
    evaluate_facts(policy, &facts, manual)
}
pub fn evaluate_music(
    policy: &ClassificationPolicy,
    music: &MusicClassificationSubject,
    manual: Option<&str>,
) -> Result<ClassificationEvaluation> {
    validate(policy)?;
    let facts = facts::from_music(music)?;
    evaluate_facts(policy, &facts, manual)
}
pub(crate) fn refresh_library_classification(
    policy: &ClassificationPolicy,
    item: &mut LibraryItem,
) -> Result<()> {
    let previous = item.classification.as_ref();
    if previous.is_some_and(|snapshot| {
        snapshot.policy_revision == policy.revision
            || snapshot
                .effective
                .as_ref()
                .is_some_and(|selection| selection.origin == ClassificationOrigin::Manual)
    }) {
        return Ok(());
    }

    let mut facts = facts::from_media(&item.media)?;
    if let Some(saved) = previous.filter(|snapshot| {
        snapshot.version == 1
            && snapshot.facts.media_id == facts.media_id
            && snapshot.facts.media_kind == facts.media_kind
            && snapshot.facts.source == facts.source
    }) {
        for (field, value) in &saved.facts.values {
            if !value.is_null()
                && facts
                    .values
                    .get(field)
                    .is_none_or(serde_json::Value::is_null)
            {
                facts.values.insert(*field, value.clone());
            }
        }
    }
    item.classification = Some(evaluate_facts(policy, &facts, None)?.snapshot);
    Ok(())
}

pub(crate) fn evaluate_facts(
    policy: &ClassificationPolicy,
    facts: &ClassificationFacts,
    manual: Option<&str>,
) -> Result<ClassificationEvaluation> {
    let kind = facts.media_kind.as_str();
    let mut chosen = None;
    let mut labels = Vec::new();
    let mut trace = Vec::new();
    let mut missing = BTreeSet::new();
    if policy.enabled {
        for rule in &policy.rules {
            if !rule.enabled
                || !rule.media_kinds.iter().any(|candidate| candidate == kind)
                || !rule.sources.is_empty() && !rule.sources.contains(&facts.source)
                || rule.kind == ClassificationRuleKind::Category && chosen.is_some()
            {
                continue;
            }
            let outcome = conditions::evaluate(&rule.when, facts, policy);
            missing.extend(outcome.missing);
            if outcome.matched {
                labels.extend(rule.labels.clone());
                if rule.kind == ClassificationRuleKind::Category {
                    let category_id = rule.category_id.as_deref().ok_or_else(invalid)?;
                    chosen = Some(selection(
                        category(policy, category_id, kind)?,
                        Some(rule.id.clone()),
                        ClassificationOrigin::Automatic,
                    ));
                }
            }
            trace.push(ClassificationRuleTrace {
                rule_id: rule.id.clone(),
                matched: outcome.matched,
                conditions: outcome.trace,
            });
        }
        if chosen.is_none() {
            if let Some(id) = policy.fallbacks.get(kind) {
                chosen = Some(selection(
                    category(policy, id, kind)?,
                    None,
                    ClassificationOrigin::Fallback,
                ));
            }
        }
    }
    let effective = if let Some(id) = manual {
        Some(selection(
            category(policy, id, kind)?,
            None,
            ClassificationOrigin::Manual,
        ))
    } else {
        chosen.clone()
    };
    if let Some(selected) = &effective {
        let mut defaults = category(policy, &selected.category_id, kind)?
            .labels
            .clone();
        defaults.extend(labels);
        labels = defaults;
    }
    let mut seen = HashSet::new();
    labels.retain(|l| seen.insert(l.clone()));
    if !self::labels(&labels) {
        return Err(invalid());
    }
    Ok(ClassificationEvaluation {
        trace,
        snapshot: ClassificationSnapshot {
            version: 1,
            policy_revision: policy.revision.clone(),
            facts: facts.clone(),
            recommended: chosen,
            effective,
            labels,
            missing_fields: missing.into_iter().collect(),
            category_folders: policy.category_folders,
        },
    })
}

impl Engine {
    pub fn classification_library(&self) -> Result<ClassificationLibrary> {
        Ok(ClassificationLibrary {
            state: self.db.get("classification", "state")?.unwrap_or_default(),
            fields: conditions::fields(),
        })
    }
    pub fn save_classification_policy(
        &self,
        mut policy: ClassificationPolicy,
    ) -> Result<ClassificationState> {
        let _intake = crate::service::lock(&self.intake_config_gate)?;
        validate(&policy)?;
        let state = self.db.write_once(|tx| {
            let mut state: ClassificationState =
                tx.get("classification", "state")?.unwrap_or_default();
            if state.policy.revision != policy.revision {
                return Err(changed());
            }
            let revision = revision_number(&state.policy.revision) + 1;
            policy.revision = format!("{revision}:{}", crate::service::id());
            if !state.policy.revision.is_empty() {
                state.history.insert(0, state.policy);
            }
            state.history.truncate(10);
            state.policy = policy;
            // Accepted unidentified downloads may outlive the ten-version editor history.
            for policy in state.history.iter().chain(std::iter::once(&state.policy)) {
                write_document(tx, "classification_policies", &policy.revision, policy)?;
            }
            write_document(tx, "classification", "state", &state)?;
            Ok(state)
        })?;
        self.emit("classification", "Classification policy saved");
        Ok(state)
    }
    pub(crate) fn validate_category(&self, id: Option<&str>, kind: &str) -> Result<()> {
        if let Some(id) = id {
            category(&self.classification_library()?.state.policy, id, kind)?;
        }
        Ok(())
    }
    pub(crate) fn check_classification_revision(&self, revision: &str) -> Result<()> {
        if self.classification_library()?.state.policy.revision != revision {
            return Err(changed());
        }
        Ok(())
    }
    pub(crate) fn accepted_classification_policy(
        &self,
        revision: &str,
    ) -> Result<ClassificationPolicy> {
        let policy: ClassificationPolicy = self
            .db
            .get("classification_policies", revision)?
            .ok_or_else(changed)?;
        if policy.revision != revision {
            return Err(changed());
        }
        validate(&policy)?;
        Ok(policy)
    }
    pub(crate) async fn prepare_classification(
        &self,
        media: Option<&Media>,
        policy: &ClassificationPolicy,
        manual: Option<&str>,
    ) -> Result<PreparedClassification> {
        let (media, snapshot) = if let Some(media) = media {
            if let Some(id) = manual {
                category(policy, id, &media.kind)?;
            }
            let (media, snapshot) = self.classify_media(media, policy, manual).await?;
            (Some(media), snapshot)
        } else {
            if manual.is_some() {
                return Err(AppError::new(
                    "classification_category",
                    "Choose a movie/TV identity before selecting a category.",
                ));
            }
            (None, None)
        };
        Ok(PreparedClassification {
            accepted_revision: (policy.enabled || snapshot.is_some())
                .then(|| policy.revision.clone()),
            revision: policy.revision.clone(),
            media,
            snapshot,
        })
    }
    pub(crate) async fn classify_media(
        &self,
        media: &Media,
        policy: &ClassificationPolicy,
        manual: Option<&str>,
    ) -> Result<(Media, Option<ClassificationSnapshot>)> {
        if !policy.enabled && manual.is_none() {
            return Ok((media.clone(), None));
        }
        let media = self.classification_media(media, policy).await?;
        let snapshot = evaluate(policy, &media, manual)?.snapshot;
        Ok((media, Some(snapshot)))
    }
    pub(crate) fn classify_music(
        &self,
        music: &MusicClassificationSubject,
        policy: &ClassificationPolicy,
        manual: Option<&str>,
    ) -> Result<Option<ClassificationSnapshot>> {
        if !policy.enabled && manual.is_none() {
            return Ok(None);
        }
        Ok(Some(evaluate_music(policy, music, manual)?.snapshot))
    }
    pub(crate) fn pin_workflow_classification(&self, run: &str, batch: &str) -> Result<String> {
        let policy = self.classification_library()?.state.policy;
        let previous: Option<String> = self.db.get("workflow_classification", run)?;
        if previous.as_ref().is_some_and(|v| v != &policy.revision)
            || previous.is_none()
                && policy.enabled
                && self
                    .db
                    .get::<String>("workflow_download_connections", batch)?
                    .is_some()
        {
            return Err(changed());
        }
        self.db
            .put("workflow_classification", run, &policy.revision)?;
        Ok(policy.revision)
    }
    pub(crate) async fn classification_media(
        &self,
        media: &Media,
        policy: &ClassificationPolicy,
    ) -> Result<Media> {
        let facts = facts::from_media(media)?;
        let mut required = BTreeSet::new();
        for rule in policy
            .rules
            .iter()
            .filter(|r| policy.enabled && r.enabled && r.media_kinds.contains(&media.kind))
        {
            conditions::required(&rule.when, &mut required);
        }
        let missing = |facts: &ClassificationFacts| {
            required.iter().any(|field| {
                facts
                    .values
                    .get(field)
                    .is_none_or(serde_json::Value::is_null)
            })
        };
        if !policy.fetch_missing_metadata || !missing(&facts) {
            return Ok(media.clone());
        }
        let (provider, language) = self.metadata_provider_snapshot(Some(media.provider))?;
        let mut enriched = self
            .classification_metadata(media, provider.as_ref(), &language)
            .await?;
        enriched.imdb_id = media.imdb_id.clone().or(enriched.imdb_id);
        let media = facts::merge(media, enriched.clone())?;
        if policy.enrich_missing != Some(true) || !missing(&facts::from_media(&media)?) {
            return Ok(media);
        }
        let Some(imdb_id) = enriched.imdb_id.as_deref() else {
            return Ok(media);
        };
        let sources: &[_] = if media.provider == MetadataProviderKind::Tmdb {
            &[MetadataProviderKind::Imdb, MetadataProviderKind::Tvdb]
        } else {
            &[MetadataProviderKind::Tmdb]
        };
        let mut media = media;
        for &source in sources {
            let lookup = async {
                let provider = self.metadata_provider_for(source)?;
                let mut matches = provider
                    .find_by_imdb(imdb_id, &media.kind, &language)
                    .await?;
                matches.retain(|value| {
                    value.kind == media.kind && value.provider == source && value.id > 0
                });
                let [matched] = matches.as_slice() else {
                    return Ok(None);
                };
                let details = self
                    .classification_metadata(matched, provider.as_ref(), &language)
                    .await?;
                if details.id != matched.id
                    || details.kind != media.kind
                    || details.provider != source
                    || details.imdb_id.as_deref().is_some_and(|id| id != imdb_id)
                {
                    return Ok(None);
                }
                Ok::<_, AppError>(Some(details))
            };
            if let Ok(Ok(Some(details))) =
                tokio::time::timeout(std::time::Duration::from_secs(5), lookup).await
            {
                media = facts::merge_missing(&media, details)?;
                if !missing(&facts::from_media(&media)?) {
                    break;
                }
            }
        }
        Ok(media)
    }

    async fn classification_metadata(
        &self,
        media: &Media,
        provider: &dyn crate::providers::MetadataProvider,
        language: &str,
    ) -> Result<Media> {
        let details = provider
            .rich_details(media.id, &media.kind, language)
            .await?;
        let mut enriched = details.media;
        if enriched.facts.genre_names.is_none() && !details.genres.is_empty() {
            enriched.facts.genre_names = Some(details.genres);
        }
        if enriched.facts.countries.is_none() && !details.countries.is_empty() {
            enriched.facts.countries = Some(details.countries);
        }
        if enriched.facts.companies.is_none() && !details.studios.is_empty() {
            enriched.facts.companies = Some(details.studios);
        }
        enriched.facts.runtime = enriched.facts.runtime.or(details.runtime_minutes);
        Ok(enriched)
    }
    pub async fn preview_classification(
        &self,
        request: &ClassificationPreviewRequest,
    ) -> Result<ClassificationEvaluation> {
        validate(&request.policy)?;
        match (&request.media, &request.music) {
            (Some(media), None) => {
                let media = if request.fetch_metadata {
                    let mut policy = request.policy.clone();
                    policy.fetch_missing_metadata = true;
                    self.classification_media(media, &policy).await?
                } else {
                    media.clone()
                };
                evaluate(&request.policy, &media, request.category_id.as_deref())
            }
            (None, Some(music)) => {
                evaluate_music(&request.policy, music, request.category_id.as_deref())
            }
            _ => Err(AppError::new(
                "classification_facts",
                "Choose exactly one movie/TV or music identity for classification preview.",
            )),
        }
    }
}
