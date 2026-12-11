use super::{
    api_error, history_kind_name, parse_media_id, parse_media_provider, route_api_context,
    Transport,
};
use crate::classification::types::{
    ClassificationCondition, ClassificationFacts, ClassificationField, ClassificationOperator,
    ClassificationPolicy, ClassificationPreviewRequest, ClassificationSnapshot,
};
use crate::{AppError, Result};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

#[derive(Deserialize)]
pub(super) struct PolicyQuery {
    template: Option<String>,
}

pub(super) async fn policy(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<PolicyQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let policy = match query.template.as_deref() {
        Some("default") => crate::classification::presets::builtin(),
        Some(_) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "validation",
                "Choose the default classification template.",
            )
        }
        None => match crate::db::run_blocking(move || engine.classification_library()).await {
            Ok(library) => library.state.policy,
            Err(error) => {
                return api_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &error.code,
                    &error.message,
                )
            }
        },
    };
    Json(project(&policy)).into_response()
}

fn revision(policy: &ClassificationPolicy) -> u64 {
    crate::classification::revision_number(&policy.revision)
}

pub(super) async fn category_config(
    State(state): State<Transport>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match crate::db::run_blocking(move || engine.classification_library()).await {
        Ok(library) => {
            let policy = library.state.policy;
            let mut groups = BTreeMap::from([
                ("movie", serde_json::Map::new()),
                ("tv", serde_json::Map::new()),
            ]);
            for category in policy.categories.iter().filter(|category| category.enabled) {
                let Some(group) = groups.get_mut(category.media_kind.as_str()) else {
                    continue;
                };
                let mut fields = serde_json::Map::new();
                let fallback = policy.fallbacks.get(&category.media_kind) == Some(&category.id);
                let rule = policy.rules.iter().find(|rule| {
                    rule.enabled
                        && rule.category_id.as_ref() == Some(&category.id)
                        && (rule.sources.is_empty()
                            || rule
                                .sources
                                .iter()
                                .any(|source| matches!(source.as_str(), "tmdb" | "themoviedb")))
                });
                let config = if fallback {
                    Value::Null
                } else if rule.is_some_and(|rule| {
                    category_fields(&rule.when, &category.media_kind, &mut fields).is_some()
                }) {
                    Value::Object(fields)
                } else {
                    continue;
                };
                group.insert(category.name.clone(), config);
            }
            Json(json!({"success": true, "data": groups})).into_response()
        }
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

fn category_fields(
    condition: &ClassificationCondition,
    kind: &str,
    fields: &mut serde_json::Map<String, Value>,
) -> Option<()> {
    use ClassificationField::*;
    use ClassificationOperator::*;
    if let ClassificationCondition::All { conditions } = condition {
        for condition in conditions {
            category_fields(condition, kind, fields)?;
        }
        return Some(());
    }
    let ClassificationCondition::Compare {
        field,
        operator,
        value,
    } = condition
    else {
        return None;
    };
    let key = match field {
        GenreKeys => "genre_ids",
        Language => "original_language",
        Countries if kind == "movie" => "production_countries",
        Countries => "origin_country",
        Year => "release_year",
        Runtime => "runtime",
        _ => return None,
    };
    if fields.contains_key(key) {
        return None;
    }
    let negative = match operator {
        In | ContainsAny => false,
        NotIn | ContainsNone => true,
        _ => return None,
    };
    let values = value
        .as_array()?
        .iter()
        .map(|value| {
            let value = if *field == GenreKeys {
                crate::classification::facts::legacy_tmdb_genre_id(value.as_str()?)?.to_string()
            } else if let Some(value) = value.as_str() {
                if value.contains([',', '!']) {
                    return None;
                }
                value.to_owned()
            } else {
                value.as_u64()?.to_string()
            };
            Some(if negative { format!("!{value}") } else { value })
        })
        .collect::<Option<Vec<_>>>()?;
    fields.insert(key.into(), json!(values.join(",")));
    Some(())
}

fn project(policy: &ClassificationPolicy) -> Value {
    let categories: Vec<_> = policy
        .categories
        .iter()
        .map(|category| {
            json!({
                "id": category.id, "media_type": history_kind_name(&category.media_kind),
                "name": category.name, "path": category.path, "enabled": category.enabled,
                "labels": category.labels,
            })
        })
        .collect();
    let rules: Vec<_> = policy
        .rules
        .iter()
        .enumerate()
        .map(|(priority, rule)| {
            let media_types: Vec<_> = rule
                .media_kinds
                .iter()
                .filter_map(|kind| history_kind_name(kind))
                .collect();
            json!({
                "id": rule.id, "name": rule.name, "kind": rule.kind, "enabled": rule.enabled,
                "priority": priority, "media_types": media_types, "sources": rule.sources.iter()
                    .map(|source| if source == "tmdb" { "themoviedb" } else { source })
                    .collect::<Vec<_>>(),
                "when": condition(&rule.when),
                "target": {"category_id": rule.category_id, "labels": rule.labels},
            })
        })
        .collect();
    let fallbacks: serde_json::Map<_, _> = policy
        .fallbacks
        .iter()
        .filter_map(|(kind, id)| Some((history_kind_name(kind)?.to_owned(), json!(id))))
        .collect();
    json!({
        "schema_version": 2, "revision": revision(policy), "mode": "first_match",
        "enrichment_mode": if policy.enrich_missing == Some(true) { "enrich_missing" } else { "primary_only" },
        "categories": categories, "rules": rules,
        "fallbacks": fallbacks, "field_aliases": policy.aliases, "updated_at": null,
    })
}

#[derive(Deserialize)]
pub(super) struct Draft {
    expected_revision: Option<u64>,
    policy: Value,
}

pub(super) async fn fields(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match crate::db::run_blocking(move || engine.classification_library()).await {
        Ok(library) => {
            let fields: Vec<_> = library
                .fields
                .into_iter()
                .map(|field| {
                    let id = json!(field.id);
                    let key = id.as_str().unwrap_or_default();
                    let media_types = if key.starts_with("music.") {
                        json!(["音乐"])
                    } else {
                        json!(["电影", "电视剧", "音乐"])
                    };
                    json!({
                        "id": id, "label": key, "group": key.split('.').next().unwrap_or_default(),
                        "value_type": field.value_type, "operators": field.operators,
                        "media_types": media_types, "allow_custom_values": true, "selectable": true,
                    })
                })
                .collect();
            Json(json!({
                "fields": fields, "retired_fields": [],
                "limits": {"max_category_depth": 6, "max_category_segment_length": 100,
                    "max_category_path_length": 605, "max_condition_depth": 12,
                    "max_conditions_per_rule": 512, "max_rules": 128, "max_total_conditions": 512},
            }))
            .into_response()
        }
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

#[derive(Deserialize)]
pub(super) struct Preview {
    input: Value,
    policy: Option<Value>,
}

pub(super) async fn preview(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<Preview>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let active = engine.classification_library()?.state.policy;
        let policy = match request.policy {
            Some(draft) => decode(draft, active)?,
            None => active,
        };
        let invalid = || {
            AppError::new(
                "classification_facts",
                "Choose a supported media identity or provide classification facts.",
            )
        };
        let evaluated = match request.input["kind"].as_str() {
            Some("media") => {
                let media = &request.input["media"];
                let provider = media["media_source"]
                    .as_str()
                    .and_then(parse_media_provider)
                    .ok_or_else(invalid)?;
                let id = media["media_id"]
                    .as_str()
                    .and_then(|id| parse_media_id(provider, id))
                    .or_else(|| {
                        media["media_id"]
                            .as_u64()
                            .and_then(|id| u32::try_from(id).ok())
                            .filter(|id| *id > 0)
                    })
                    .ok_or_else(invalid)?;
                let kind = local_media_kind(media["type"].as_str().ok_or_else(invalid)?)
                    .filter(|kind| *kind != "music")
                    .ok_or_else(invalid)?;
                let (catalog, language) = engine.metadata_provider_snapshot(Some(provider))?;
                let media = catalog.details(id, kind, &language).await?;
                if media.id != id || media.kind != kind || media.provider != provider {
                    return Err(invalid());
                }
                engine
                    .preview_classification(&ClassificationPreviewRequest {
                        policy: policy.clone(),
                        media: Some(media),
                        music: None,
                        category_id: None,
                        fetch_metadata: policy.enrich_missing == Some(true),
                    })
                    .await?
            }
            Some("facts") => {
                crate::classification::validate(&policy)?;
                let facts = decode_facts(&request.input["facts"])?;
                crate::classification::evaluate_facts(&policy, &facts, None)?
            }
            _ => return Err(invalid()),
        };
        Ok(project_evaluation(evaluated, &policy))
    }
    .await;
    match result {
        Ok(result) => Json(result).into_response(),
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(
                json!({"success": false, "message": error.message, "data": validation(Err(error))}),
            ),
        )
            .into_response(),
    }
}

fn decode_facts(input: &Value) -> Result<ClassificationFacts> {
    let invalid = || {
        AppError::new(
            "classification_facts",
            "Provide a stable identity and supported media type.",
        )
    };
    let identity = &input["identity"];
    let source = identity["media_source"]
        .as_str()
        .map(str::trim)
        .filter(|source| !source.is_empty())
        .ok_or_else(invalid)?;
    let source = if source == "themoviedb" {
        "tmdb"
    } else {
        source
    };
    let id = identity["media_id"]
        .as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(invalid)?;
    let kind = input["media"]["type"]
        .as_str()
        .and_then(local_media_kind)
        .ok_or_else(invalid)?;
    let mut values = serde_json::Map::new();
    for group in ["media", "music"] {
        if let Some(fields) = input[group].as_object() {
            for (key, value) in fields {
                let field = format!("{group}.{key}");
                values.insert(field.clone(), condition_value(&field, value, false));
            }
        }
    }
    values.insert("identity.media_source".into(), json!(source));
    Ok(ClassificationFacts {
        entity_id: id.into(),
        source: source.into(),
        media_id: id.parse().unwrap_or_default(),
        media_kind: kind.into(),
        values: serde_json::from_value(Value::Object(values)).map_err(|_| invalid())?,
    })
}

fn project_evaluation(
    evaluation: crate::classification::types::ClassificationEvaluation,
    policy: &ClassificationPolicy,
) -> Value {
    use crate::classification::types::ClassificationSelection;
    let snapshot = evaluation.snapshot;
    let source = if snapshot.facts.source == "tmdb" {
        "themoviedb"
    } else {
        &snapshot.facts.source
    };
    let mut facts = json!({
        "identity": {"media_source": source, "media_id": snapshot.facts.entity_id},
        "media": {}, "music": null, "extensions": {}, "field_sources": {},
    });
    for (field, value) in snapshot.facts.values {
        let field = json!(field);
        let key = field.as_str().unwrap_or_default();
        if let Some((group @ ("media" | "music"), field)) = key.split_once('.') {
            facts[group][field] = condition_value(key, &value, true);
        }
    }
    let selection = |selected: ClassificationSelection| {
        json!({
            "category_id": selected.category_id, "category_path": selected.path,
            "rule_id": selected.rule_id, "source": selected.origin,
        })
    };
    let state = if !policy.enabled {
        "not_evaluated"
    } else if snapshot.missing_fields.is_empty() {
        "complete"
    } else {
        "partial"
    };
    json!({
        "facts": facts, "trace": evaluation.trace, "warnings": [],
        "result": {"recommended": snapshot.recommended.map(selection),
            "effective": snapshot.effective.map(selection), "policy_revision": revision(policy),
            "labels": snapshot.labels, "state": state},
    })
}

#[derive(Deserialize)]
pub(super) struct Impact {
    expected_revision: u64,
    policy: Value,
    sample_limit: Option<u32>,
    example_limit: Option<usize>,
    #[serde(default)]
    samples: Vec<Value>,
}

struct ImpactSample {
    kind: String,
    source: String,
    id: String,
    title: Option<String>,
    previous: Option<ClassificationSnapshot>,
    proposed: Option<ClassificationSnapshot>,
}

fn request_impact_samples(
    inputs: Vec<Value>,
    active: &ClassificationPolicy,
    candidate: &ClassificationPolicy,
    limit: usize,
) -> Result<Vec<ImpactSample>> {
    let mut seen = HashSet::new();
    let mut samples = Vec::new();
    for input in inputs {
        if samples.len() == limit {
            break;
        }
        let Ok(facts) = decode_facts(&input) else {
            continue;
        };
        if !seen.insert((
            facts.source.clone(),
            facts.entity_id.clone(),
            facts.media_kind.clone(),
            input["music"]["entity_type"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        )) {
            continue;
        }
        let previous = crate::classification::evaluate_facts(active, &facts, None)?.snapshot;
        let proposed = crate::classification::evaluate_facts(candidate, &facts, None)?.snapshot;
        let kind = history_kind_name(&facts.media_kind)
            .unwrap_or(&facts.media_kind)
            .to_owned();
        let source = if facts.source == "tmdb" {
            "themoviedb".into()
        } else {
            facts.source
        };
        samples.push(ImpactSample {
            kind,
            source,
            id: facts.entity_id,
            title: input["media"]["title"].as_str().map(str::to_owned),
            previous: Some(previous),
            proposed: Some(proposed),
        });
    }
    Ok(samples)
}

pub(super) async fn impact(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<Impact>,
) -> Response {
    use crate::classification::{
        analysis::{
            changes as changed_fields, ClassificationChangeField as Field,
            ClassificationImpactRequest,
        },
        types::ClassificationOrigin,
    };
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let limit = request.sample_limit.unwrap_or(100);
    let examples = request.example_limit.unwrap_or(20);
    if !(1..=200).contains(&limit) || examples > 50 || request.samples.len() > 200 {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "classification_impact_limit",
            "Choose up to 200 samples and up to 50 examples.",
        );
    }
    let active = match engine.classification_library() {
        Ok(library) => library.state.policy,
        Err(error) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &error.code,
                &error.message,
            )
        }
    };
    let baseline = revision(&active);
    if request.expected_revision != baseline {
        return conflict(request.expected_revision, baseline);
    }
    let candidate = match decode(request.policy, active.clone()) {
        Ok(policy) => policy,
        Err(error) => return Json(validation(Err(error))).into_response(),
    };
    let result = async {
        if request.samples.is_empty() {
            let report = engine
                .analyze_classification_impact(ClassificationImpactRequest {
                    policy: candidate.clone(),
                    limit,
                    fetch_metadata: active.enrich_missing == Some(true)
                        || candidate.enrich_missing == Some(true),
                })
                .await?;
            let unresolved = report
                .entries
                .iter()
                .filter(|entry| entry.error.is_some())
                .count();
            let samples: Vec<_> = report
                .entries
                .into_iter()
                .filter(|entry| entry.error.is_none())
                .map(|entry| ImpactSample {
                    kind: history_kind_name(&entry.media.kind)
                        .unwrap_or(&entry.media.kind)
                        .to_owned(),
                    source: super::media_provider_name(entry.media.provider).to_owned(),
                    id: entry.media.id.to_string(),
                    title: Some(entry.media.title),
                    previous: entry.previous,
                    proposed: entry.proposed,
                })
                .collect();
            Ok::<_, AppError>((
                "recent_history",
                report.sampled_at,
                report.scanned as usize,
                report.skipped as usize,
                unresolved,
                report.truncated,
                samples,
            ))
        } else {
            let scanned = request.samples.len();
            let samples =
                request_impact_samples(request.samples, &active, &candidate, limit as usize)?;
            engine.check_classification_revision(&active.revision)?;
            let skipped = scanned.saturating_sub(samples.len());
            Ok((
                "request",
                crate::service::now(),
                scanned,
                skipped,
                0,
                skipped > 0,
                samples,
            ))
        }
    }
    .await;
    let (sample_source, sampled_at, scanned, skipped, unresolved, truncated, samples) = match result
    {
        Ok(batch) => batch,
        Err(error) if error.code == "classification_changed" => {
            return match engine.classification_library() {
                Ok(library) => conflict(baseline, revision(&library.state.policy)),
                Err(error) => api_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &error.code,
                    &error.message,
                ),
            };
        }
        Err(error) => {
            return api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                &error.code,
                &error.message,
            )
        }
    };
    let mut groups = BTreeMap::new();
    let mut changes = Vec::new();
    let mut category_changed = 0;
    let mut path_changed = 0;
    let mut rule_changed = 0;
    let mut fallback = 0;
    let compared = samples.len();
    let mut changed = 0;
    let mut partial_count = 0;
    let mut degraded_count = 0;
    let mut previous_categories = BTreeMap::new();
    let mut proposed_categories = BTreeMap::new();
    let category = |snapshot: Option<&ClassificationSnapshot>| {
        snapshot
            .and_then(|snapshot| snapshot.effective.as_ref())
            .map(|selection| selection.category_id.clone())
            .unwrap_or_else(|| "__unclassified__".into())
    };
    for entry in samples {
        let ImpactSample {
            kind,
            source,
            id,
            title,
            previous,
            proposed,
        } = entry;
        let group = groups
            .entry((kind.clone(), source.clone()))
            .or_insert([0_u32; 3]);
        group[0] += 1;
        let partial = |snapshot: Option<&crate::classification::types::ClassificationSnapshot>| {
            snapshot.is_some_and(|snapshot| !snapshot.missing_fields.is_empty())
        };
        let was_partial = partial(previous.as_ref());
        let is_partial = partial(proposed.as_ref());
        partial_count += u32::from(was_partial || is_partial);
        let degraded = u32::from(!was_partial && is_partial);
        degraded_count += degraded;
        group[2] += degraded;
        *previous_categories
            .entry(category(previous.as_ref()))
            .or_insert(0) += 1;
        *proposed_categories
            .entry(category(proposed.as_ref()))
            .or_insert(0) += 1;
        let fields = changed_fields(previous.as_ref(), proposed.as_ref());
        if fields.is_empty() {
            continue;
        }
        changed += 1;
        group[1] += 1;
        if fields.contains(&Field::Category) {
            category_changed += 1;
        } else if fields.contains(&Field::Path) {
            path_changed += 1;
        } else if fields == [Field::Rule] {
            rule_changed += 1;
        }
        let is_fallback =
            |snapshot: Option<&crate::classification::types::ClassificationSnapshot>| {
                snapshot
                    .and_then(|snapshot| snapshot.effective.as_ref())
                    .is_some_and(|selected| selected.origin == ClassificationOrigin::Fallback)
            };
        fallback += u32::from(!is_fallback(previous.as_ref()) && is_fallback(proposed.as_ref()));
        if changes.len() < examples {
            let result = |snapshot, policy: &ClassificationPolicy| match snapshot {
                Some(snapshot) => project_evaluation(
                    crate::classification::types::ClassificationEvaluation {
                        snapshot,
                        trace: Vec::new(),
                    },
                    policy,
                )["result"]
                    .clone(),
                None => json!({"state": "not_evaluated", "policy_revision": revision(policy)}),
            };
            let mut candidate_result = result(proposed, &candidate);
            candidate_result["policy_revision"] = json!(baseline + 1);
            changes.push(json!({
                "identity": {"media_source": source, "media_id": id},
                "media_type": kind, "title": title, "changed_fields": fields,
                "previous": result(previous, &active), "candidate": candidate_result,
            }));
        }
    }
    let groups: Vec<_> = groups.into_iter().map(|((kind, source), [sampled, changed, degraded])| {
        json!({"media_type": kind, "media_source": source, "sampled": sampled, "changed": changed, "degraded": degraded})
    }).collect();
    Json(json!({
        "estimated": true, "sample_source": sample_source, "sampled_at": sampled_at,
        "baseline_revision": baseline, "candidate_revision": baseline + 1,
        "requested_limit": limit, "scanned_count": scanned, "skipped_count": skipped,
        "unresolved_count": unresolved, "truncated": truncated || changed > changes.len(),
        "sample_count": compared, "changed_count": changed,
        "unchanged_count": compared.saturating_sub(changed),
        "category_changed_count": category_changed, "path_only_changed_count": path_changed,
        "rule_changed_only_count": rule_changed, "became_fallback_count": fallback,
        "partial_count": partial_count, "degraded_count": degraded_count,
        "previous_categories": previous_categories, "candidate_categories": proposed_categories,
        "groups": groups, "changes": changes, "warnings": [],
    }))
    .into_response()
}

fn local_media_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "电影" => Some("movie"),
        "电视剧" => Some("tv"),
        "音乐" => Some("music"),
        _ => None,
    }
}

#[derive(Deserialize)]
pub(super) struct Rollback {
    expected_revision: u64,
}

pub(super) async fn rollback(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(previous): Path<u64>,
    Json(request): Json<Rollback>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match crate::db::run_blocking(move || {
        let state = engine.classification_library()?.state;
        let current = revision(&state.policy);
        if current != request.expected_revision {
            return Ok(conflict(request.expected_revision, current));
        }
        let Some(mut policy) = state
            .history
            .into_iter()
            .find(|policy| revision(policy) == previous)
        else {
            return Ok(api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                "Classification revision not found.",
            ));
        };
        policy.revision = state.policy.revision;
        match engine.save_classification_policy(policy) {
            Ok(state) => Ok(Json(json!({
                "restored_from_revision": previous, "policy": project(&state.policy),
            }))
            .into_response()),
            Err(error) if error.code == "classification_changed" => {
                let current = revision(&engine.classification_library()?.state.policy);
                Ok(conflict(request.expected_revision, current))
            }
            Err(error) => Err(error),
        }
    })
    .await
    {
        Ok(response) => response,
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

pub(super) async fn validate(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(draft): Json<Draft>,
) -> Response {
    if let Err(response) = route_api_context(&state, &headers) {
        return *response;
    }
    let result = decode(draft.policy, ClassificationPolicy::default())
        .and_then(|policy| crate::classification::validate(&policy));
    Json(validation(result)).into_response()
}

pub(super) async fn publish(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(draft): Json<Draft>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Some(expected) = draft.expected_revision else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Send the active policy revision.",
        );
    };
    match crate::db::run_blocking(move || {
        let active = engine.classification_library()?.state.policy;
        let current = revision(&active);
        if current != expected {
            return Ok(conflict(expected, current));
        }
        let result = decode(draft.policy, active)
            .and_then(|policy| engine.save_classification_policy(policy));
        Ok(match result {
            Ok(state) => Json(project(&state.policy)).into_response(),
            Err(error) if error.code == "classification_changed" => {
                conflict(expected, revision(&engine.classification_library()?.state.policy))
            }
            Err(error) if error.code == "classification_policy" => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"success": false, "message": error.message, "data": validation(Err(error))})),
            ).into_response(),
            Err(error) => api_error(StatusCode::INTERNAL_SERVER_ERROR, &error.code, &error.message),
        })
    }).await {
        Ok(response) => response,
        Err(error) => api_error(StatusCode::INTERNAL_SERVER_ERROR, &error.code, &error.message),
    }
}

pub(super) async fn history(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match crate::db::run_blocking(move || engine.classification_library()).await {
        Ok(library) => Json(json!({
            "active_revision": revision(&library.state.policy),
            "items": library.state.history.iter().map(project).collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

fn conflict(expected: u64, current: u64) -> Response {
    (
        StatusCode::CONFLICT,
        [("X-Classification-Current-Revision", current.to_string())],
        Json(json!({
            "success": false, "message": "Reload the classification policy before publishing.",
            "data": {"code": "classification_revision_conflict", "expected_revision": expected, "current_revision": current},
        })),
    ).into_response()
}

fn validation(result: Result<()>) -> Value {
    match result {
        Ok(()) => json!({"valid": true, "issues": []}),
        Err(error) => json!({"valid": false, "issues": [{
            "severity": "error", "code": error.code, "message": error.message, "path": [],
        }]}),
    }
}

fn decode(value: Value, active: ClassificationPolicy) -> Result<ClassificationPolicy> {
    let invalid = || {
        AppError::new(
            "classification_policy",
            "Check the policy schema, conditions and media types.",
        )
    };
    if value["schema_version"].as_u64() != Some(2)
        || value["mode"]
            .as_str()
            .is_some_and(|mode| mode != "first_match")
        || value["enrichment_mode"]
            .as_str()
            .is_some_and(|mode| !matches!(mode, "primary_only" | "enrich_missing"))
    {
        return Err(invalid());
    }
    let media_kind = |value: &Value| match value.as_str() {
        Some("电影") => Ok("movie"),
        Some("电视剧") => Ok("tv"),
        Some("音乐") => Ok("music"),
        _ => Err(invalid()),
    };
    let mut categories = value["categories"]
        .as_array()
        .cloned()
        .ok_or_else(invalid)?;
    for category in &mut categories {
        let kind = media_kind(&category["media_type"])?;
        let fields = category.as_object_mut().ok_or_else(invalid)?;
        fields.remove("media_type");
        fields.insert("media_kind".into(), json!(kind));
    }
    let mut rules = Vec::new();
    for rule in value["rules"].as_array().ok_or_else(invalid)? {
        let kinds = rule["media_types"]
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .map(media_kind)
            .collect::<Result<Vec<_>>>()?;
        let when = decode_condition(&rule["when"], 0).ok_or_else(invalid)?;
        let sources = rule["sources"]
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .map(|source| {
                if source == "themoviedb" {
                    json!("tmdb")
                } else {
                    source.clone()
                }
            })
            .collect::<Vec<_>>();
        rules.push(json!({
            "id": rule["id"], "name": rule["name"], "enabled": rule["enabled"],
            "kind": rule["kind"], "media_kinds": kinds, "sources": sources,
            "when": when, "category_id": rule["target"]["category_id"], "labels": rule["target"]["labels"],
        }));
    }
    let mut fallbacks = serde_json::Map::new();
    for (kind, id) in value["fallbacks"].as_object().ok_or_else(invalid)? {
        fallbacks.insert(media_kind(&json!(kind))?.into(), id.clone());
    }
    serde_json::from_value(json!({
        "version": 1, "revision": active.revision, "enabled": true,
        "category_folders": active.category_folders,
        "fetch_missing_metadata": active.fetch_missing_metadata || value["enrichment_mode"] == "enrich_missing",
        "enrich_missing": (value["enrichment_mode"] == "enrich_missing").then_some(true),
        "categories": categories, "rules": rules, "fallbacks": fallbacks, "aliases": value["field_aliases"],
    })).map_err(|_| invalid())
}

fn decode_condition(node: &Value, depth: u8) -> Option<Value> {
    if depth > 12 {
        return None;
    }
    for kind in ["all", "any"] {
        if let Some(conditions) = node[kind].as_array() {
            let conditions = conditions
                .iter()
                .map(|condition| decode_condition(condition, depth + 1))
                .collect::<Option<Vec<_>>>()?;
            return Some(json!({"kind": kind, "conditions": conditions}));
        }
    }
    if !node["not"].is_null() {
        return Some(
            json!({"kind": "not", "condition": decode_condition(&node["not"], depth + 1)?}),
        );
    }
    let field = node["field"].as_str()?;
    let value = condition_value(field, &node["value"], false);
    Some(json!({"kind": "compare", "field": field, "operator": node["operator"], "value": value}))
}

fn condition_value(field: &str, value: &Value, upstream: bool) -> Value {
    let mappings: &[(&str, &str)] = match field {
        "media.type" => &[("movie", "电影"), ("tv", "电视剧"), ("music", "音乐")],
        "identity.media_source" => &[("tmdb", "themoviedb")],
        _ => return value.clone(),
    };
    let convert = |value: &Value| {
        mappings
            .iter()
            .find_map(|&(local, remote)| {
                let (from, to) = if upstream {
                    (local, remote)
                } else {
                    (remote, local)
                };
                (value == from).then(|| json!(to))
            })
            .unwrap_or_else(|| value.clone())
    };
    match value {
        Value::Array(values) => Value::Array(values.iter().map(convert).collect()),
        value => convert(value),
    }
}

fn condition(node: &ClassificationCondition) -> Value {
    match node {
        ClassificationCondition::All { conditions } => {
            json!({"all": conditions.iter().map(condition).collect::<Vec<_>>()})
        }
        ClassificationCondition::Any { conditions } => {
            json!({"any": conditions.iter().map(condition).collect::<Vec<_>>()})
        }
        ClassificationCondition::Not { condition: child } => json!({"not": condition(child)}),
        ClassificationCondition::Compare {
            field,
            operator,
            value,
        } => {
            let field = json!(field);
            let value = condition_value(field.as_str().unwrap_or_default(), value, true);
            json!({"field": field, "operator": operator, "value": value})
        }
    }
}
