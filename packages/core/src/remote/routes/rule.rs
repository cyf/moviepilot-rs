use super::{api_error, history_kind_name, route_api_context, Transport};
use crate::{
    db::run_blocking,
    models::{ReleaseRule, ReleaseRuleGroup, ReleaseRuleLibrary, Workflow, WorkflowAction},
    AppError, Engine, Result,
};
use axum::{
    body::to_bytes,
    extract::{Path, Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::{collections::HashMap, time::Duration};

const ROOT: &str = "/api/v1/rule/";

fn reply(result: Result<Value>) -> Response {
    match result {
        Ok(data) => Json(json!({"success": true, "message": null, "data": data})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

fn invalid(message: &str) -> AppError {
    AppError::new("rule_validation", message)
}

fn tokens(expression: &str) -> impl Iterator<Item = &str> {
    rule_token()
        .into_iter()
        .flat_map(move |token| token.find_iter(expression).map(|token| token.as_str()))
}

fn rule_token() -> Option<&'static regex::Regex> {
    static TOKEN: std::sync::LazyLock<Option<regex::Regex>> =
        std::sync::LazyLock::new(|| regex::Regex::new("[A-Za-z0-9_-]+").ok());
    TOKEN.as_ref()
}

fn syntax() -> Value {
    json!({"level_separator": ">", "and_operator": "&", "or_operator": "|", "not_operator": "!",
        "supported_grouping": "Parentheses group rules within a priority level.",
        "match_order": "Levels are evaluated from left to right. The first match wins."})
}

pub(super) async fn read(State(state): State<Transport>, request: Request) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let uri = request.uri().clone();
    reply(run_blocking(move || {
        let library = engine.release_rule_library()?;
        let query: Vec<_> = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).collect();
        let requested = |key: &str, value: &str| {
            !query.iter().any(|(name, _)| name == key) || query.iter().any(|(name, id)| name == key && id == value)
        };
        let path = uri.path().strip_prefix(ROOT).unwrap_or_default();
        if path == "groups" {
            let categories = engine.classification_library()?.state.policy.categories;
            let subscriptions = if query.iter().any(|(name, value)| name == "include_usage" && value == "false") {
                Vec::new()
            } else {
                engine.subscriptions()?
            };
            let groups: Vec<_> = library.catalog.groups.iter().filter(|group| requested("group_names", &group.name)).map(|group| {
                let category = group.category_id.as_deref().and_then(|id| categories.iter().find(|category| category.id == id));
                let references: std::collections::BTreeSet<_> = tokens(&group.expression).collect();
                let levels: Vec<_> = group.expression.split('>').map(str::trim).enumerate().map(|(index, expression)| {
                    let references: std::collections::BTreeSet<_> = tokens(expression).collect();
                    json!({"priority": index + 1, "expression": expression, "referenced_rules": references})
                }).collect();
                let used_by: Vec<_> = subscriptions.iter().filter(|subscription| subscription.quality.rule_groups.contains(&group.id))
                    .map(|subscription| json!({"subscribe_id": subscription.id, "name": subscription.media.title,
                        "season": subscription.season, "type": history_kind_name(&subscription.media.kind),
                        "best_version": subscription.quality.allow_upgrades})).collect();
                json!({"name": group.name, "rule_string": group.expression,
                    "media_type": group.media_kind.as_deref().and_then(history_kind_name),
                    "category": category.map(|category| category.name.as_str()),
                    "syntax_valid": true, "levels": levels, "referenced_rules": references,
                    "usage": {"used_in_global_search": false, "used_in_global_subscribe": false,
                        "used_in_global_best_version": false, "subscribes": used_by}})
            }).collect();
            return Ok(json!({"count": groups.len(), "rule_string_syntax": syntax(), "rule_groups": groups}));
        }
        let builtin = path == "builtin";
        let groups = &library.catalog.groups;
        let include_refs = !query.iter().any(|(name, value)| name == "include_group_refs" && value == "false");
        let rules: Vec<_> = (if builtin { &library.builtins } else { &library.catalog.rules }).iter()
            .filter(|rule| requested("rule_ids", &rule.id))
            .map(|rule| {
                let refs: Vec<_> = groups.iter().filter(|group| !builtin && include_refs && tokens(&group.expression).any(|id| id == rule.id))
                    .map(|group| &group.name).collect();
                json!({"id": rule.id, "name": rule.name, "include": rule.required, "exclude": rule.excluded,
                    "size_range": range_text(rule.min_size_mib, rule.max_size_mib), "seeders": rule.min_seeders.to_string(),
                    "publish_time": range_text(rule.min_age_minutes, rule.max_age_minutes),
                    "source": if builtin {"builtin"} else {"custom"}, "referenced_by_rule_groups": refs})
            }).collect();
        Ok(json!({"count": rules.len(), "rules": rules, "rule_string_syntax": syntax()}))
    }).await)
}

fn range_text(min: Option<f64>, max: Option<f64>) -> Option<String> {
    match (min, max) {
        (Some(min), Some(max)) => Some(format!("{min}-{max}")),
        (Some(min), None) => Some(min.to_string()),
        (None, Some(max)) => Some(format!("<{max}")),
        _ => None,
    }
}

fn range(value: &str) -> Result<(Option<f64>, Option<f64>)> {
    let number = |text: &str| {
        text.trim()
            .parse::<f64>()
            .map_err(|_| invalid("Enter a numeric range."))
    };
    let value = value.trim();
    if value.is_empty() {
        Ok((None, None))
    } else if let Some(max) = value.strip_prefix('<') {
        Ok((None, Some(number(max)?)))
    } else if let Some((min, max)) = value.split_once('-') {
        Ok((Some(number(min)?), Some(number(max)?)))
    } else {
        Ok((Some(number(value.trim_start_matches('>'))?), None))
    }
}

pub(super) async fn create(State(state): State<Transport>, request: Request) -> Response {
    write(state, None, request).await
}

pub(super) async fn mutate(
    State(state): State<Transport>,
    Path(path): Path<String>,
    request: Request,
) -> Response {
    write(state, Some(path), request).await
}

async fn write(state: Transport, path: Option<String>, request: Request) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let groups = request
        .uri()
        .path()
        .strip_prefix(ROOT)
        .is_some_and(|path| path.starts_with("groups"));
    let method = request.method().clone();
    let value = if method == Method::DELETE {
        Value::Null
    } else {
        let bytes = match tokio::time::timeout(
            Duration::from_secs(5),
            to_bytes(request.into_body(), 64 * 1024),
        )
        .await
        {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
            Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) if value.is_object() => value,
            _ => {
                return api_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "rule_validation",
                    "Send a release rule or rule group.",
                )
            }
        }
    };
    reply(
        run_blocking(move || {
            let mut library = engine.release_rule_library()?;
            if groups {
                change_groups(&engine, &mut library, path.as_deref(), &method, &value)?;
            } else {
                change_rules(&mut library, path.as_deref(), &method, &value)?;
            }
            let saved = engine.save_release_rule_catalog(library.catalog)?;
            Ok(
                json!({"rule_ids": saved.rules.iter().map(|rule| &rule.id).collect::<Vec<_>>(),
            "group_names": saved.groups.iter().map(|group| &group.name).collect::<Vec<_>>() }),
            )
        })
        .await,
    )
}

fn reorder<T: Clone>(
    items: &mut Vec<T>,
    input: &Value,
    key: &str,
    expected: &str,
    name: impl Fn(&T) -> &str,
) -> Result<()> {
    let ids: Vec<String> = serde_json::from_value(input[key].clone())
        .map_err(|_| invalid("Provide the complete order."))?;
    let expected: Option<Vec<String>> = serde_json::from_value(input[expected].clone())
        .map_err(|_| invalid("Provide the expected order."))?;
    if expected.is_some_and(|ids| !items.iter().map(&name).eq(ids.iter().map(String::as_str))) {
        return Err(invalid("The rule order changed. Refresh and try again."));
    }
    let mut current: HashMap<_, _> = items.iter().map(|item| (name(item), item)).collect();
    let ordered = ids
        .iter()
        .map(|id| {
            current
                .remove(id.as_str())
                .cloned()
                .ok_or_else(|| invalid("Provide every existing name exactly once."))
        })
        .collect::<Result<Vec<_>>>()?;
    if !current.is_empty() || ordered.len() != items.len() {
        return Err(invalid("Provide every existing name exactly once."));
    }
    *items = ordered;
    Ok(())
}

fn change_rules(
    library: &mut ReleaseRuleLibrary,
    id: Option<&str>,
    method: &Method,
    input: &Value,
) -> Result<()> {
    let rules = &mut library.catalog.rules;
    if id == Some("reorder") && method == Method::PUT {
        return reorder(rules, input, "rule_ids", "expected_rule_ids", |rule| {
            &rule.id
        });
    }
    let index = id
        .map(|id| {
            rules
                .iter()
                .position(|rule| rule.id == id)
                .ok_or_else(|| invalid("The custom rule no longer exists."))
        })
        .transpose()?;
    if method == Method::DELETE {
        let index = index.ok_or_else(|| invalid("Choose a rule."))?;
        if library
            .catalog
            .groups
            .iter()
            .any(|group| tokens(&group.expression).any(|id| id == rules[index].id))
        {
            return Err(invalid("Remove this rule from its rule groups first."));
        }
        rules.remove(index);
        return Ok(());
    }
    let mut rule = index
        .map(|index| rules[index].clone())
        .unwrap_or_else(ReleaseRule::default);
    let id_key = if index.is_some() {
        "new_rule_id"
    } else {
        "rule_id"
    };
    let new_id = input[id_key]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(new_id) = new_id.filter(|new_id| *new_id != rule.id) {
        if rules.iter().any(|rule| rule.id == new_id)
            || library.builtins.iter().any(|rule| rule.id == new_id)
        {
            return Err(invalid("That rule ID is already in use."));
        }
        if !rule.id.is_empty() {
            for group in &mut library.catalog.groups {
                group.expression = rule_token()
                    .ok_or_else(|| invalid("The rule expression parser is unavailable."))?
                    .replace_all(&group.expression, |captures: &regex::Captures<'_>| {
                        let token = &captures[0];
                        if token == rule.id {
                            new_id.to_owned()
                        } else {
                            token.to_owned()
                        }
                    })
                    .into_owned();
            }
        }
        rule.id = new_id.into();
    }
    if let Some(name) = input["name"].as_str() {
        rule.name = name.trim().into();
    }
    for (key, output) in [
        ("include", &mut rule.required),
        ("exclude", &mut rule.excluded),
    ] {
        if let Some(value) = input[key].as_str() {
            *output = value.trim().into();
        }
    }
    if let Some(value) = input["size_range"].as_str() {
        (rule.min_size_mib, rule.max_size_mib) = range(value)?;
    }
    if let Some(value) = input["publish_time"].as_str() {
        (rule.min_age_minutes, rule.max_age_minutes) = range(value)?;
    }
    if let Some(value) = input["seeders"].as_str() {
        let value = value.trim();
        rule.min_seeders = if value.is_empty() {
            0
        } else {
            value
                .parse()
                .map_err(|_| invalid("Enter a minimum seeder count."))?
        };
    }
    if let Some(index) = index {
        rules[index] = rule;
    } else {
        rules.push(rule);
    }
    Ok(())
}

fn change_groups(
    engine: &Engine,
    library: &mut ReleaseRuleLibrary,
    name: Option<&str>,
    method: &Method,
    input: &Value,
) -> Result<()> {
    let groups = &mut library.catalog.groups;
    if name == Some("reorder") && method == Method::PUT {
        return reorder(
            groups,
            input,
            "group_names",
            "expected_group_names",
            |group| &group.name,
        );
    }
    let index = name
        .map(|name| {
            groups
                .iter()
                .position(|group| group.name == name)
                .ok_or_else(|| invalid("The rule group no longer exists."))
        })
        .transpose()?;
    if method == Method::DELETE {
        let index = index.ok_or_else(|| invalid("Choose a rule group."))?;
        let id = &groups[index].id;
        if engine
            .subscriptions()?
            .iter()
            .any(|subscription| subscription.quality.rule_groups.contains(id))
        {
            return Err(invalid(
                "Remove this rule group from its subscriptions first.",
            ));
        }
        if engine
            .db
            .list::<Workflow>("workflows")?
            .iter()
            .flat_map(|workflow| &workflow.nodes)
            .any(|node| match &node.action {
                WorkflowAction::FilterResources { filter, .. } => filter.rule_groups.contains(id),
                WorkflowAction::DownloadResources { policy, .. } => policy.rule_groups.contains(id),
                WorkflowAction::AddSubscriptions { policy, .. } => {
                    policy.quality.rule_groups.contains(id)
                }
                _ => false,
            })
        {
            return Err(invalid("Remove this rule group from its workflows first."));
        }
        groups.remove(index);
        return Ok(());
    }
    let mut group = index
        .map(|index| groups[index].clone())
        .unwrap_or_else(|| ReleaseRuleGroup {
            id: crate::service::id(),
            ..ReleaseRuleGroup::default()
        });
    if let Some(name) = input[if index.is_some() { "new_name" } else { "name" }].as_str() {
        if groups
            .iter()
            .any(|other| other.name == name.trim() && other.id != group.id)
        {
            return Err(invalid("That rule group name is already in use."));
        }
        group.name = name.trim().into();
    }
    if let Some(expression) = input["rule_string"].as_str() {
        group.expression = expression.trim().into();
    }
    if let Some(kind) = input["media_type"].as_str() {
        group.media_kind = match kind.trim() {
            "" => None,
            "movie" | "film" | "电影" => Some("movie".into()),
            "tv" | "series" | "show" | "电视剧" => Some("tv".into()),
            _ => return Err(invalid("Choose a movie or TV rule group.")),
        };
        if group.media_kind.is_none() {
            group.category_id = None;
        }
    }
    if let Some(category) = input["category"].as_str() {
        group.category_id = if category.trim().is_empty() {
            None
        } else {
            let policy = engine.classification_library()?.state.policy;
            let mut categories = policy.categories.iter().filter(|value| {
                Some(&value.media_kind) == group.media_kind.as_ref()
                    && (value.id == category || value.name == category)
            });
            Some(
                categories
                    .next()
                    .filter(|_| categories.next().is_none())
                    .ok_or_else(|| invalid("Choose an existing media category."))?
                    .id
                    .clone(),
            )
        };
    }
    if let Some(index) = index {
        groups[index] = group;
    } else {
        groups.push(group);
    }
    Ok(())
}
