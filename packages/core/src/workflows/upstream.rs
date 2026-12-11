use super::SharedWorkflow;
use crate::{models::*, AppError, Result};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Deserialize)]
struct Definition {
    name: String,
    trigger_type: Option<String>,
    timer: Option<String>,
    event_type: Option<String>,
    #[serde(default)]
    event_conditions: Value,
    actions: Value,
    flows: Value,
}

#[derive(Deserialize)]
struct Action {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    name: Option<String>,
    description: Option<String>,
    #[serde(default)]
    data: Value,
    join_policy: Option<String>,
    branch_policy: Option<String>,
    fail_policy: Option<String>,
    retry: Option<Retry>,
    timeout: Option<u32>,
    concurrency_key: Option<String>,
}

#[derive(Deserialize)]
struct Retry {
    max_attempts: Option<u32>,
    interval: Option<f64>,
    backoff: Option<f64>,
}

#[derive(Deserialize)]
struct Edge {
    source: String,
    target: String,
    condition: Option<String>,
    join_policy: Option<String>,
    branch_policy: Option<String>,
    #[serde(default)]
    data: Value,
}

fn invalid(message: &str) -> AppError {
    AppError::new("workflow_upstream_share", message)
}

fn list<T: DeserializeOwned>(value: Value) -> Result<Vec<T>> {
    let result = match value {
        Value::String(json) => serde_json::from_str(&json),
        other => serde_json::from_value(other),
    };
    result
        .map_err(|_| invalid("The MoviePilot share contains an invalid action or connection list."))
}

pub(super) fn bind_scan_folders(
    engine: &crate::Engine,
    payload: &Value,
    workflow: &mut Workflow,
) -> Result<()> {
    use crate::storage_browser::{StorageListRequest, StorageRootKind};
    let actions: Vec<Action> = list(payload["actions"].clone())?;
    let mut folders = actions
        .into_iter()
        .filter_map(|action| {
            let directory = action.data["directory"].as_str()?;
            (action.kind == "ScanFileAction" && !directory.trim().is_empty()).then(|| {
                (
                    action.id,
                    directory.to_owned(),
                    action.data["storage"]
                        .as_str()
                        .unwrap_or("local")
                        .to_owned(),
                )
            })
        })
        .peekable();
    if folders.peek().is_none() {
        return Ok(());
    }
    let roots = engine.storage_roots()?;
    for (id, directory, storage) in folders {
        let request = if storage == "local" {
            let path = Path::new(&directory);
            roots
                .iter()
                .filter(|root| root.available && !matches!(root.kind, StorageRootKind::Remote))
                .filter_map(|root| {
                    path.strip_prefix(&root.path)
                        .ok()
                        .map(|relative| (root, relative))
                })
                .min_by_key(|(_, relative)| relative.components().count())
                .map(|(root, relative)| (root, relative.to_string_lossy().replace('\\', "/")))
        } else {
            let mut matches = roots.iter().filter(|root| {
                root.available
                    && matches!(root.kind, StorageRootKind::Remote)
                    && (root.name == storage
                        || root.id == storage
                        || root
                            .id
                            .split_once(':')
                            .is_some_and(|(kind, _)| kind == storage))
            });
            matches
                .next()
                .filter(|_| matches.next().is_none())
                .map(|root| (root, directory.trim_start_matches('/').to_owned()))
        };
        let Some((root, path)) = request else {
            continue;
        };
        crate::storage_browser::filesystem::relative(&path)?;
        if let Some(node) = workflow.nodes.iter_mut().find(|node| node.id == id) {
            node.action = WorkflowAction::ScanStorage {
                request: Some(StorageListRequest {
                    root_id: root.id.clone(),
                    path,
                    show_hidden: false,
                }),
            };
        }
    }
    Ok(())
}

pub(super) fn bind_notification_channels(
    engine: &crate::Engine,
    payload: &Value,
    workflow: &mut Workflow,
) -> Result<()> {
    let actions: Vec<Action> = list(payload["actions"].clone())?;
    let mut channels = None;
    for action in actions
        .into_iter()
        .filter(|action| action.kind == "SendMessageAction")
    {
        let Some(clients) = action.data["client"]
            .as_array()
            .filter(|clients| !clients.is_empty())
        else {
            continue;
        };
        let configured = match &channels {
            Some(configured) => configured,
            None => channels.insert(engine.notification_channels()?),
        };
        let mut ids = Vec::with_capacity(clients.len());
        for client in clients {
            let name = client
                .as_str()
                .ok_or_else(|| invalid("Select configured notification channels."))?;
            let mut matches = configured
                .iter()
                .filter(|channel| channel.config.enabled && channel.config.name == name);
            let channel = matches
                .next()
                .filter(|_| matches.next().is_none())
                .ok_or_else(|| {
                    invalid(
                        "Each workflow channel name must match one enabled notification channel.",
                    )
                })?;
            if !ids.contains(&channel.config.id) {
                ids.push(channel.config.id.clone());
            }
        }
        if let Some(node) = workflow.nodes.iter_mut().find(|node| node.id == action.id) {
            node.action = WorkflowAction::NotifyWorkflowResult { channel_ids: ids };
            super::messages::validate(&node.action)?;
        }
    }
    Ok(())
}

pub(super) fn bind_rss_feeds(
    engine: &crate::Engine,
    payload: &Value,
    workflow: &mut Workflow,
) -> Result<()> {
    let actions: Vec<Action> = list(payload["actions"].clone())?;
    let mut feeds = None;
    for action in actions
        .into_iter()
        .filter(|action| action.kind == "FetchRssAction")
    {
        let Some(node) = workflow.nodes.iter_mut().find(|node| node.id == action.id) else {
            continue;
        };
        let WorkflowAction::FetchRss {
            feed_id, request, ..
        } = &mut node.action
        else {
            continue;
        };
        request.referer = action.data["referer"]
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let id = action.data["feed_id"].as_str().filter(|id| !id.is_empty());
        let url = action.data["url"]
            .as_str()
            .filter(|url| !url.trim().is_empty());
        if id.is_some() || url.is_some() {
            let configured = match &feeds {
                Some(configured) => configured,
                None => feeds.insert(engine.rss_feeds()?),
            };
            let mut matches = configured.iter().filter(|feed| {
                feed.enabled
                    && id.is_none_or(|id| feed.id == id)
                    && url.is_none_or(|url| {
                        engine
                            .rss_url(&feed.id)
                            .is_ok_and(|configured| configured == url.trim())
                    })
            });
            let feed = matches
                .next()
                .filter(|_| matches.next().is_none())
                .ok_or_else(|| invalid("Choose an enabled RSS feed from this profile."))?;
            feed_id.clone_from(&feed.id);
        }
        super::resources::validate(&node.action)?;
    }
    Ok(())
}

pub(super) fn project_rss_feeds(workflow: &Workflow, definition: &mut Value) -> Result<()> {
    let mut actions: Vec<Value> = list(definition["actions"].clone())?;
    for node in &workflow.nodes {
        let WorkflowAction::FetchRss {
            feed_id, request, ..
        } = &node.action
        else {
            continue;
        };
        if let Some(action) = actions
            .iter_mut()
            .find(|action| action["id"].as_str() == Some(&node.id))
        {
            action["data"]["feed_id"] = json!((!feed_id.is_empty()).then_some(feed_id));
            action["data"]["referer"] = json!(request.referer);
        }
    }
    definition["actions"] = json!(serde_json::to_string(&actions)?);
    Ok(())
}

pub(super) fn project_notification_channels(
    engine: &crate::Engine,
    workflow: &Workflow,
    definition: &mut Value,
) -> Result<()> {
    let mut actions: Vec<Value> = list(definition["actions"].clone())?;
    let mut channels = None;
    for node in &workflow.nodes {
        let WorkflowAction::NotifyWorkflowResult { channel_ids } = &node.action else {
            continue;
        };
        if channel_ids.is_empty() {
            continue;
        }
        let configured = match &channels {
            Some(configured) => configured,
            None => channels.insert(engine.notification_channels()?),
        };
        let names: Vec<_> = channel_ids
            .iter()
            .map(|id| {
                configured
                    .iter()
                    .find(|channel| channel.config.id == *id)
                    .map(|channel| channel.config.name.as_str())
                    .ok_or_else(|| {
                        invalid("A workflow notification channel is no longer configured.")
                    })
            })
            .collect::<Result<_>>()?;
        if let Some(action) = actions
            .iter_mut()
            .find(|action| action["id"].as_str() == Some(&node.id))
        {
            action["data"]["client"] = json!(names);
        }
    }
    definition["actions"] = json!(serde_json::to_string(&actions)?);
    Ok(())
}

pub(super) fn project_scan_folders(
    engine: &crate::Engine,
    workflow: &Workflow,
    definition: &mut Value,
) -> Result<()> {
    use crate::storage_browser::StorageRootKind;

    let mut scans = workflow
        .nodes
        .iter()
        .filter_map(|node| match &node.action {
            WorkflowAction::ScanStorage {
                request: Some(request),
            } => Some((&node.id, request)),
            _ => None,
        })
        .peekable();
    if scans.peek().is_none() {
        return Ok(());
    }
    let roots = engine.storage_roots()?;
    let mut actions: Vec<Value> = list(definition["actions"].clone())?;
    for (id, request) in scans {
        let root = roots
            .iter()
            .find(|root| root.id == request.root_id)
            .ok_or_else(|| invalid("The workflow scan root is no longer configured."))?;
        let path = crate::storage_browser::filesystem::relative(&request.path)?;
        let (storage, directory) = if matches!(root.kind, StorageRootKind::Remote) {
            (
                root.id.as_str(),
                format!("/{}", request.path.trim_start_matches('/')),
            )
        } else {
            (
                "local",
                Path::new(&root.path)
                    .join(path)
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        if let Some(action) = actions
            .iter_mut()
            .find(|action| action["id"].as_str() == Some(id))
        {
            action["data"]["storage"] = json!(storage);
            action["data"]["directory"] = json!(directory);
        }
    }
    definition["actions"] = json!(serde_json::to_string(&actions)?);
    Ok(())
}

pub(super) fn bind_download_destinations(
    engine: &crate::Engine,
    payload: &Value,
    workflow: &mut Workflow,
) -> Result<()> {
    let actions: Vec<Action> = list(payload["actions"].clone())?;
    for action in actions
        .into_iter()
        .filter(|action| action.kind == "AddDownloadAction")
    {
        let Some(node) = workflow.nodes.iter_mut().find(|node| node.id == action.id) else {
            continue;
        };
        let WorkflowAction::DownloadResources { policy, .. } = &mut node.action else {
            continue;
        };
        if let Some(name) = action.data["downloader"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
        {
            let connections = engine.downloader_connections()?;
            let mut matches = connections.instances.into_iter().filter(|instance| {
                instance.config.enabled
                    && (instance.config.name == name || instance.config.id == name)
            });
            let settings = engine.settings()?;
            let legacy = match settings.downloader_kind {
                DownloaderKind::Qbittorrent => "Qbittorrent",
                DownloaderKind::Transmission => "Transmission",
                DownloaderKind::Rtorrent => "Rtorrent",
            };
            let legacy = !settings.downloader_url().trim().is_empty()
                && (name == crate::downloads::connections::LEGACY || name == legacy);
            policy.downloader_id = match (matches.next(), matches.next(), legacy) {
                (Some(instance), None, false) => Some(instance.config.id),
                (None, None, true) => Some(crate::downloads::connections::LEGACY.into()),
                _ => {
                    return Err(invalid(
                        "Select a configured workflow downloader by its unique name.",
                    ))
                }
            };
        }
        policy.download_directory = engine.resolve_download_path(
            policy.downloader_id.as_deref(),
            action.data["save_path"].as_str(),
        )?;
        super::resource_downloads::validate_policy(policy)?;
    }
    Ok(())
}

pub(super) fn project_download_destinations(
    engine: &crate::Engine,
    workflow: &Workflow,
    definition: &mut Value,
) -> Result<()> {
    let mut actions: Vec<Value> = list(definition["actions"].clone())?;
    for node in &workflow.nodes {
        let WorkflowAction::DownloadResources { policy, .. } = &node.action else {
            continue;
        };
        let Some(action) = actions
            .iter_mut()
            .find(|action| action["id"].as_str() == Some(&node.id))
        else {
            continue;
        };
        if let Some(id) = policy.downloader_id.as_deref() {
            let name = engine
                .downloader_connections()?
                .instances
                .into_iter()
                .find(|instance| instance.config.id == id)
                .map(|instance| instance.config.name)
                .unwrap_or_else(|| id.to_owned());
            action["data"]["downloader"] = json!(name);
        }
        if let Some(path) = &policy.download_directory {
            action["data"]["save_path"] = json!(path);
        }
    }
    definition["actions"] = json!(serde_json::to_string(&actions)?);
    Ok(())
}

pub(super) fn bind_resource_rule_groups(
    engine: &crate::Engine,
    payload: &Value,
    workflow: &mut Workflow,
) -> Result<()> {
    let actions: Vec<Action> = list(payload["actions"].clone())?;
    let mut groups = None;
    for action in actions
        .into_iter()
        .filter(|action| action.kind == "FilterTorrentsAction")
    {
        let Some(names) = action.data["rule_groups"]
            .as_array()
            .filter(|names| !names.is_empty())
        else {
            continue;
        };
        let Some(node) = workflow.nodes.iter_mut().find(|node| node.id == action.id) else {
            continue;
        };
        let WorkflowAction::FilterResources { filter, .. } = &mut node.action else {
            continue;
        };
        let catalog = match &groups {
            Some(groups) => groups,
            None => groups.insert(engine.release_rule_library()?.catalog.groups),
        };
        for name in names {
            let mut matching = catalog.iter().filter(|group| {
                name.as_str()
                    .is_some_and(|name| name == group.name || name == group.id)
            });
            let group = matching
                .next()
                .filter(|_| matching.next().is_none())
                .ok_or_else(|| {
                    invalid("Each workflow rule group must match one configured rule group.")
                })?;
            if !filter.rule_groups.contains(&group.id) {
                filter.rule_groups.push(group.id.clone());
            }
        }
        engine.release_rules(&filter.rule_groups)?;
    }
    Ok(())
}

pub(super) fn bind_resource_sites(
    engine: &crate::Engine,
    payload: &Value,
    workflow: &mut Workflow,
) -> Result<()> {
    let actions: Vec<Action> = list(payload["actions"].clone())?;
    let mut configured = None;
    for action in actions
        .into_iter()
        .filter(|action| action.kind == "FetchTorrentsAction")
    {
        let Some(sites) = action.data["sites"]
            .as_array()
            .filter(|sites| !sites.is_empty())
        else {
            continue;
        };
        let catalog = match &configured {
            Some(sites) => sites,
            None => configured.insert(engine.sites()?),
        };
        let mut ids = Vec::new();
        for requested in sites {
            let requested = requested.as_str().ok_or_else(|| {
                invalid("Choose workflow sites by their configured names or IDs.")
            })?;
            let mut matching = catalog.iter().filter(|site| {
                site.config.enabled
                    && (site.config.id == requested || site.config.name == requested)
            });
            let site = matching
                .next()
                .filter(|_| matching.next().is_none())
                .ok_or_else(|| invalid("Each workflow site must match one enabled site."))?;
            if !ids.contains(&site.config.id) {
                ids.push(site.config.id.clone());
            }
        }
        if let Some(node) = workflow.nodes.iter_mut().find(|node| node.id == action.id) {
            if let WorkflowAction::SearchResources { request } = &mut node.action {
                request.site_ids = Some(ids);
                request.include_prowlarr = false;
            }
        }
    }
    Ok(())
}

pub(super) fn project_resource_rule_groups(
    engine: &crate::Engine,
    workflow: &Workflow,
    definition: &mut Value,
) -> Result<()> {
    let mut actions: Vec<Value> = list(definition["actions"].clone())?;
    let mut groups = None;
    for node in &workflow.nodes {
        if let WorkflowAction::SearchResources { request } = &node.action {
            if let Some(ids) = &request.site_ids {
                if let Some(action) = actions
                    .iter_mut()
                    .find(|action| action["id"].as_str() == Some(&node.id))
                {
                    action["data"]["sites"] = json!(ids);
                }
            }
            continue;
        }
        let WorkflowAction::FilterResources { filter, .. } = &node.action else {
            continue;
        };
        if filter.rule_groups.is_empty() {
            continue;
        }
        let catalog = match &groups {
            Some(groups) => groups,
            None => groups.insert(engine.release_rule_library()?.catalog.groups),
        };
        let names = filter
            .rule_groups
            .iter()
            .map(|id| {
                catalog
                    .iter()
                    .find(|group| &group.id == id)
                    .map(|group| group.name.as_str())
                    .ok_or_else(|| invalid("A workflow rule group is no longer configured."))
            })
            .collect::<Result<Vec<_>>>()?;
        if let Some(action) = actions
            .iter_mut()
            .find(|action| action["id"].as_str() == Some(&node.id))
        {
            action["data"]["rule_groups"] = json!(names);
        }
    }
    definition["actions"] = json!(serde_json::to_string(&actions)?);
    Ok(())
}

fn differs(value: Option<&str>, expected: &str) -> bool {
    value.is_some_and(|value| !value.trim().is_empty() && value != expected)
}

fn has_text(value: &Value) -> bool {
    !value.is_null() && value.as_str().is_none_or(|text| !text.trim().is_empty())
}

fn branch_policy<'a>(policy: Option<&'a str>, data: &'a Value) -> Result<Option<&'a str>> {
    let policy = policy.filter(|value| !value.trim().is_empty()).or_else(|| {
        data["branch_policy"]
            .as_str()
            .filter(|value| !value.trim().is_empty())
    });
    match policy {
        None | Some("parallel" | "exclusive") => Ok(policy),
        _ => Err(invalid("Choose parallel or exclusive workflow branches.")),
    }
}

fn shared_condition(source: &str) -> Result<String> {
    let source = source.trim();
    if source.len() > 4000 {
        return Err(invalid("This workflow connection condition is too long."));
    }
    let mut output = String::new();
    let mut chars = source.chars().peekable();
    while let Some(token) = chars.next() {
        match token {
            '"' | '\'' => {
                output.push(token);
                while let Some(ch) = chars.next() {
                    output.push(ch);
                    if ch == token {
                        break;
                    }
                    if ch == '\\' {
                        if let Some(escaped) = chars.next() {
                            output.push(escaped);
                        }
                    }
                }
            }
            '&' if chars.next_if_eq(&'&').is_some() => output.push_str(" and "),
            '|' if chars.next_if_eq(&'|').is_some() => output.push_str(" or "),
            ch if ch.is_ascii_alphanumeric() || ch == '_' => {
                let mut word = String::from(ch);
                while let Some(ch) = chars.next_if(|ch| ch.is_ascii_alphanumeric() || *ch == '_') {
                    word.push(ch);
                }
                output.push_str(match word.as_str() {
                    "True" => "true",
                    "False" => "false",
                    "None" | "null" => "none",
                    "node_outputs" => "outputs",
                    _ => &word,
                });
            }
            ch => output.push(ch),
        }
    }
    let condition = format!("({output}) and true or false");
    super::expressions::check_expression(&condition)
        .map_err(|_| invalid("This workflow connection uses an unsupported expression."))?;
    Ok(condition)
}

fn incoming_condition(
    edges: &[WorkflowEdge],
    conditions: &HashMap<(String, String), String>,
    target: &str,
    join: WorkflowJoin,
) -> Result<String> {
    if join == WorkflowJoin::AllDone {
        return Ok(String::new());
    }
    let incoming: Vec<_> = edges
        .iter()
        .filter(|edge| edge.target == target)
        .map(|edge| {
            let condition = conditions.get(&(edge.source.clone(), edge.target.clone()));
            (&edge.source, condition)
        })
        .collect();
    if let [(_, condition)] = incoming.as_slice() {
        return Ok(condition.map_or_else(String::new, |condition| condition.clone()));
    }
    if incoming.iter().all(|(_, condition)| condition.is_none()) {
        return Ok(String::new());
    }
    let any = join == WorkflowJoin::AnySuccess;
    let mut terms = Vec::new();
    for (source, condition) in incoming {
        if any {
            let source = serde_json::to_string(source)?;
            let success = format!("nodes[{source}].state == 'succeeded'");
            terms.push(match condition {
                Some(condition) => format!("({success} and ({condition}))"),
                None => format!("({success})"),
            });
        } else if let Some(condition) = condition {
            terms.push(format!("({condition})"));
        }
    }
    let expression = terms.join(if any { " or " } else { " and " });
    super::expressions::check_expression(&expression)
        .map_err(|_| invalid("This workflow join uses an unsupported expression."))?;
    Ok(expression)
}

const SHARED_EVENTS: [(&str, WorkflowEventKind); 3] = [
    ("site.refreshed", WorkflowEventKind::SiteRefreshed),
    ("transfer.complete", WorkflowEventKind::FilesOrganized),
    (
        "subscribe.complete",
        WorkflowEventKind::SubscriptionCompleted,
    ),
];

pub(super) fn list_output(action: &WorkflowAction) -> Option<&'static str> {
    Some(match action {
        WorkflowAction::FetchMedia { .. }
        | WorkflowAction::FetchMediaCharts { .. }
        | WorkflowAction::FilterMedia { .. } => "medias",
        WorkflowAction::SearchResources { .. }
        | WorkflowAction::FilterResources { .. }
        | WorkflowAction::FetchRss { .. } => "resources",
        WorkflowAction::AwaitDownloads { .. } | WorkflowAction::DownloadResources { .. } => {
            "task_ids"
        }
        WorkflowAction::ScanStorage { .. }
        | WorkflowAction::OrganizeDownloads { .. }
        | WorkflowAction::OrganizeStorage { .. }
        | WorkflowAction::ScrapeWebdav { .. } => "files",
        _ => return None,
    })
}

pub(super) fn list_sources<'a>(
    edges: &'a [WorkflowEdge],
    node_id: &'a str,
    produces: impl Fn(&str) -> bool,
) -> Vec<&'a str> {
    let mut pending = vec![node_id];
    let mut seen = HashSet::from([node_id]);
    let mut producers = Vec::new();
    while let Some(target) = pending.pop() {
        for edge in edges.iter().filter(|edge| edge.target == target) {
            let source = edge.source.as_str();
            if seen.insert(source) {
                if produces(source) {
                    producers.push(source);
                } else {
                    pending.push(source);
                }
            }
        }
    }
    producers
}

pub(super) fn encode(workflow: &SharedWorkflow) -> Result<Value> {
    let unsupported = || {
        invalid("This workflow has settings that the MoviePilot public directory cannot reproduce.")
    };
    if workflow.edges.is_empty()
        || workflow.max_workers.is_some()
        || workflow
            .edges
            .iter()
            .any(|edge| edge.condition != WorkflowCondition::Success)
    {
        return Err(unsupported());
    }
    let (trigger, timer, event_type, conditions) = match &workflow.trigger {
        WorkflowTrigger::Manual => ("manual", None, None, None),
        WorkflowTrigger::Cron { expression } => ("timer", Some(expression), None, None),
        WorkflowTrigger::Event { event } | WorkflowTrigger::FilteredEvent { event, .. } => {
            let (name, _) = SHARED_EVENTS
                .iter()
                .find(|(_, kind)| kind == event)
                .ok_or_else(unsupported)?;
            let conditions = match &workflow.trigger {
                WorkflowTrigger::FilteredEvent { conditions, .. } => json!(conditions),
                _ => json!({}),
            };
            ("event", None, Some(*name), Some(conditions))
        }
        _ => return Err(unsupported()),
    };
    let actions = workflow.nodes.iter().map(|node| {
        let (kind, data, description) = match &node.action {
            WorkflowAction::Note { text } => ("NoteAction", json!({}), Some(text)),
            WorkflowAction::FetchMedia { request, .. } if request.source == BrowseSource::Collection => {
                let collection_id = request.reference_id.ok_or_else(unsupported)?;
                (
                    "FetchMediasAction",
                    json!({"source_type": "api", "api_path": format!("/api/v1/tmdb/collection/{collection_id}")}),
                    None,
                )
            }
            WorkflowAction::FetchMedia { request, .. } => {
                let source = match (request.provider.unwrap_or_default(), request.kind.as_str(), request.source) {
                    (MetadataProviderKind::Tmdb, "all", BrowseSource::Trending) => "recommend/tmdb_trending",
                    (MetadataProviderKind::Tmdb, "movie", BrowseSource::Filtered) => "recommend/tmdb_movies",
                    (MetadataProviderKind::Tmdb, "tv", BrowseSource::Filtered) => "recommend/tmdb_tvs?with_original_language=zh|en|ja|ko",
                    (MetadataProviderKind::Douban, "movie", BrowseSource::NowPlaying) => "recommend/douban_showing",
                    (MetadataProviderKind::Douban, "movie", BrowseSource::Popular) => "recommend/douban_movie_hot",
                    (MetadataProviderKind::Douban, "tv", BrowseSource::Popular) => "recommend/douban_tv_hot",
                    (MetadataProviderKind::Douban, "tv", BrowseSource::DoubanAnimation) => "recommend/douban_tv_animation",
                    (MetadataProviderKind::Douban, "tv", BrowseSource::DoubanWeeklyChinese) => "recommend/douban_tv_weekly_chinese",
                    (MetadataProviderKind::Douban, "tv", BrowseSource::DoubanWeeklyGlobal) => "recommend/douban_tv_weekly_global",
                    (MetadataProviderKind::Douban, "movie", BrowseSource::TopRated) => "recommend/douban_movie_top250",
                    (MetadataProviderKind::Douban, "movie", BrowseSource::Filtered) => "recommend/douban_movies",
                    (MetadataProviderKind::Douban, "tv", BrowseSource::Filtered) => "recommend/douban_tvs",
                    (MetadataProviderKind::Bangumi, "tv", BrowseSource::Trending) => "recommend/bangumi_calendar",
                    _ => return Err(unsupported()),
                };
                ("FetchMediasAction", json!({"source_type": "ranking", "sources": [source]}), None)
            }
            WorkflowAction::FetchMediaCharts { charts } => (
                "FetchMediasAction", json!({"source_type": "ranking", "sources": charts}), None,
            ),
            WorkflowAction::FilterMedia { filter, .. } => {
                let kind = match filter.kind.as_deref() {
                    Some("movie") => Some("电影"),
                    Some("tv") => Some("电视剧"),
                    None => None,
                    _ => return Err(unsupported()),
                };
                ("FilterMediasAction", json!({"type": kind, "vote": filter.min_rating, "year": filter.year.map(|year| year.to_string())}), None)
            }
            WorkflowAction::AddSubscriptions { .. } => ("AddSubscribeAction", json!({}), None),
            WorkflowAction::SearchResources { request } => (
                "FetchTorrentsAction",
                json!({
                    "search_type": if request.query.is_empty() { "media" } else { "keyword" },
                    "name": request.query, "match_media": request.match_keyword_media,
                    "year": request.year.map(|year| year.to_string()),
                    "type": match request.kind.as_deref() {
                        Some("movie") => Some("电影"),
                        Some("tv") => Some("电视剧"),
                        None => None,
                        _ => return Err(unsupported()),
                    },
                    "season": request.season
                }),
                None,
            ),
            WorkflowAction::FilterResources { filter, .. } => {
                let mib = |size: f64| size * 1024.0;
                let size = match (filter.min_size_gib, filter.max_size_gib) {
                    (Some(min), Some(max)) => format!("{}-{}", mib(min), mib(max)),
                    (Some(min), None) => format!(">{}", mib(min)),
                    (None, Some(max)) => format!("<{}", mib(max)),
                    (None, None) => String::new(),
                };
                ("FilterTorrentsAction", json!({
                    "include": filter.required, "exclude": filter.excluded, "size": size,
                    "quality": filter.quality_pattern,
                    "resolution": filter.resolution_pattern,
                    "effect": filter.effect_pattern,
                }), None)
            }
            WorkflowAction::DownloadResources { policy, .. } => (
                "AddDownloadAction",
                json!({"only_lack": policy.only_missing, "labels": policy.labels.join(",")}),
                None,
            ),
            WorkflowAction::AwaitDownloads { wait_seconds, .. } => (
                "FetchDownloadsAction",
                json!({"loop": *wait_seconds != 0, "loop_interval": node.timing.as_ref()
                    .and_then(|timing| timing.poll_interval_seconds).unwrap_or(10.0)}),
                None,
            ),
            WorkflowAction::OrganizeDownloads { .. } => ("TransferFileAction", json!({"source": "downloads"}), None),
            WorkflowAction::OrganizeStorage { files, target: None } if files.is_empty() => ("TransferFileAction", json!({"source": "files"}), None),
            WorkflowAction::ScanStorage { request: None } => ("ScanFileAction", json!({}), None),
            WorkflowAction::ScrapeWebdav { files, artwork: true } if files.is_empty() => ("ScrapeFileAction", json!({}), None),
            WorkflowAction::FetchRss { feed_id, max_items: 100, match_media, request } if feed_id.is_empty() => (
                "FetchRssAction",
                json!({
                    "proxy": request.use_proxy,
                    "timeout": request.timeout_seconds,
                    "content_type": request.content_type,
                    "ua": request.user_agent,
                    "match_media": match_media,
                }),
                None,
            ),
            WorkflowAction::NotifyWorkflowDefault | WorkflowAction::NotifyWorkflowResult { .. } => {
                ("SendMessageAction", json!({}), None)
            }
            _ => return Err(unsupported()),
        };
        Ok(json!({
            "id": node.id, "name": node.name, "type": kind, "data": data, "description": description,
            "retry": {"max_attempts": node.max_attempts, "interval": node.retry_delay_seconds,
                "backoff": node.timing.as_ref().and_then(|timing| timing.retry_backoff).unwrap_or(1.0)},
            "timeout": node.timing.as_ref().and_then(|timing| timing.timeout_seconds),
            "concurrency_key": node.concurrency_key,
            "fail_policy": node.fail_policy.unwrap_or(WorkflowFailPolicy::Continue),
            "join_policy": match node.join {
                WorkflowJoin::All => "all_success",
                WorkflowJoin::AnySuccess => "any_success",
                WorkflowJoin::AllDone => "all_done",
                WorkflowJoin::FailFast => "fail_fast",
                WorkflowJoin::Any => return Err(unsupported()),
            },
        }))
    }).collect::<Result<Vec<_>>>()?;
    let flows = workflow
        .edges
        .iter()
        .map(|edge| {
            let target = workflow
                .nodes
                .iter()
                .find(|node| node.id == edge.target)
                .ok_or_else(unsupported)?;
            let condition = if target.when.is_empty() {
                None
            } else {
                Some(
                    target
                        .when
                        .strip_prefix('(')
                        .and_then(|source| source.strip_suffix(") and true or false"))
                        .ok_or_else(unsupported)?,
                )
            };
            Ok(json!({"source": edge.source, "target": edge.target, "condition": condition}))
        })
        .collect::<Result<Vec<_>>>()?;
    let payload = json!({
        "name": workflow.name, "trigger_type": trigger, "timer": timer, "event_type": event_type,
        "event_conditions": conditions,
        "actions": serde_json::to_string(&actions)?, "flows": serde_json::to_string(&flows)?,
    });
    let decoded = decode(payload.clone())?;
    if serde_json::to_value(decoded)? != serde_json::to_value(workflow)? {
        return Err(unsupported());
    }
    Ok(payload)
}

pub(super) fn decode(value: Value) -> Result<SharedWorkflow> {
    decode_definition(value, false)
}

pub(super) fn decode_definition(value: Value, local: bool) -> Result<SharedWorkflow> {
    let definition: Definition = serde_json::from_value(value)
        .map_err(|_| invalid("Choose a MoviePilot workflow share with actions and connections."))?;
    let trigger = match (definition.trigger_type.as_deref(), definition.timer) {
        (Some("event"), _) => {
            let conditions = match definition.event_conditions {
                Value::String(text) if text.trim().is_empty() => Value::Null,
                Value::String(text) => serde_json::from_str(&text)
                    .map_err(|_| invalid("The workflow event filter is invalid."))?,
                value => value,
            };
            let (_, event) = SHARED_EVENTS
                .iter()
                .find(|(name, _)| Some(*name) == definition.event_type.as_deref())
                .ok_or_else(|| invalid("This shared workflow uses an unsupported event type."))?;
            match conditions {
                Value::Null => WorkflowTrigger::Event { event: *event },
                Value::Object(conditions) if conditions.is_empty() => {
                    WorkflowTrigger::Event { event: *event }
                }
                Value::Object(conditions) => {
                    super::event_filter::EventFilter::new(&conditions)?;
                    WorkflowTrigger::FilteredEvent {
                        event: *event,
                        conditions,
                    }
                }
                _ => return Err(invalid("The workflow event filter must be a JSON object.")),
            }
        }
        (Some("manual"), _) | (None, None) | (Some("timer"), None) => WorkflowTrigger::Manual,
        (None | Some("timer"), Some(expression)) if expression.trim().is_empty() => {
            WorkflowTrigger::Manual
        }
        (None | Some("timer"), Some(expression)) => WorkflowTrigger::Cron { expression },
        _ => return Err(invalid("This share uses an unsupported workflow trigger.")),
    };
    let actions: Vec<Action> = list(definition.actions)?;
    let connections: Vec<Edge> = list(definition.flows)?;
    let mut edges = Vec::new();
    let mut conditions = HashMap::new();
    let mut edge_joins = HashMap::new();
    let action_policies = actions
        .iter()
        .filter_map(|action| {
            branch_policy(action.branch_policy.as_deref(), &action.data)
                .transpose()
                .map(|result| result.map(|policy| (action.id.as_str(), policy)))
        })
        .collect::<Result<HashMap<_, _>>>()?;
    let mut edge_policies = HashMap::new();
    for edge in &connections {
        if let Some(policy) = branch_policy(edge.branch_policy.as_deref(), &edge.data)? {
            edge_policies
                .entry(edge.source.clone())
                .or_insert(policy.to_owned());
        }
    }
    let mut preceding_conditions = HashMap::<_, Vec<String>>::new();
    for edge in connections {
        if let Some(join) = edge
            .join_policy
            .as_deref()
            .filter(|join| !join.is_empty())
            .or_else(|| {
                edge.data["join_policy"]
                    .as_str()
                    .filter(|join| !join.is_empty())
            })
        {
            edge_joins
                .entry(edge.target.clone())
                .or_insert_with(|| join.to_owned());
        }
        let condition = edge
            .condition
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                edge.data["condition"]
                    .as_str()
                    .filter(|value| !value.trim().is_empty())
            });
        let policy = action_policies
            .get(edge.source.as_str())
            .copied()
            .or_else(|| edge_policies.get(&edge.source).map(String::as_str));
        if policy == Some("exclusive") {
            let earlier = preceding_conditions.entry(edge.source.clone()).or_default();
            let condition = condition.unwrap_or("True");
            let expression = if earlier.is_empty() {
                condition.to_owned()
            } else {
                format!("({condition}) and not ({})", earlier.join(" or "))
            };
            conditions.insert(
                (edge.source.clone(), edge.target.clone()),
                shared_condition(&expression)?,
            );
            earlier.push(format!("({condition})"));
        } else if let Some(condition) = condition {
            conditions.insert(
                (edge.source.clone(), edge.target.clone()),
                shared_condition(condition)?,
            );
        }
        edges.push(WorkflowEdge {
            source: edge.source,
            target: edge.target,
            condition: WorkflowCondition::Success,
        });
    }
    let mut nodes = Vec::new();
    let mut bindings = HashMap::new();
    for action in actions {
        let retry = action
            .retry
            .or_else(|| serde_json::from_value(action.data["retry"].clone()).ok());
        let max_attempts = retry
            .as_ref()
            .and_then(|retry| retry.max_attempts)
            .unwrap_or(1);
        let retry_delay = retry
            .as_ref()
            .and_then(|retry| retry.interval)
            .unwrap_or_default();
        let retry_backoff = retry
            .as_ref()
            .and_then(|retry| retry.backoff)
            .unwrap_or(1.0)
            .max(1.0);
        let timeout = action
            .timeout
            .filter(|timeout| *timeout > 0)
            .map(u64::from)
            .or_else(|| {
                action.data["timeout"]
                    .as_u64()
                    .filter(|timeout| *timeout > 0)
            });
        let poll_interval_seconds = (action.kind == "FetchDownloadsAction"
            && action.data["loop"].as_bool() == Some(true))
        .then(|| {
            action.data["loop_interval"]
                .as_f64()
                .filter(|seconds| *seconds > 0.0)
        })
        .flatten();
        if (action.kind != "FetchDownloadsAction" && action.data["loop"].as_bool() == Some(true))
            || timeout.is_some_and(|timeout| timeout > 3600)
            || poll_interval_seconds.is_some_and(|delay| !(0.25..=3600.0).contains(&delay))
            || max_attempts > 3
            || (max_attempts > 1
                && (!(1.0..=30.0).contains(&retry_delay)
                    || retry_delay.fract() != 0.0
                    || !(1.0..=10.0).contains(&retry_backoff)))
        {
            return Err(invalid(
                "This share uses unsupported workflow execution settings.",
            ));
        }
        let fail_policy = match action
            .fail_policy
            .as_deref()
            .filter(|policy| !policy.is_empty())
            .or_else(|| {
                action.data["fail_policy"]
                    .as_str()
                    .filter(|policy| !policy.is_empty())
            }) {
            None | Some("stop") => WorkflowFailPolicy::Stop,
            Some("continue") => WorkflowFailPolicy::Continue,
            Some("ignore") => WorkflowFailPolicy::Ignore,
            Some(_) => return Err(invalid("Choose a supported workflow failure policy.")),
        };
        let join = action
            .join_policy
            .as_deref()
            .filter(|join| !join.is_empty())
            .or_else(|| {
                action.data["join_policy"]
                    .as_str()
                    .filter(|join| !join.is_empty())
            })
            .or_else(|| edge_joins.get(&action.id).map(String::as_str));
        let join = match join {
            None | Some("all_success") => WorkflowJoin::All,
            Some("any_success") => WorkflowJoin::AnySuccess,
            Some("all_done") => WorkflowJoin::AllDone,
            Some("fail_fast") => WorkflowJoin::FailFast,
            _ => {
                return Err(invalid(
                    "This share uses an unsupported workflow join policy.",
                ))
            }
        };
        let translated = match action.kind.as_str() {
            "NoteAction" => WorkflowAction::Note {
                text: action.description.unwrap_or_default(),
            },
            "SendMessageAction" => {
                let client = &action.data["client"];
                if has_text(&action.data["userid"])
                    || (!client.is_null()
                        && client.as_array().is_none_or(|clients| {
                            if local {
                                clients.len() > 16
                                    || clients.iter().any(|client| {
                                        client.as_str().is_none_or(|name| name.trim().is_empty())
                                    })
                            } else {
                                !clients.is_empty()
                            }
                        }))
                {
                    return Err(invalid("Clear the recipient and channel selection before importing this message action."));
                }
                WorkflowAction::NotifyWorkflowDefault
            }
            "FetchMediasAction" => fetch_media(&action.data)?,
            "FilterMediasAction" => filter_media(&action.data)?,
            "FetchRssAction" => fetch_rss(&action.data),
            "ScanFileAction" => WorkflowAction::ScanStorage { request: None },
            "ScrapeFileAction" => {
                bindings.insert(action.id.clone(), "files");
                WorkflowAction::ScrapeWebdav {
                    files: vec![],
                    artwork: true,
                }
            }
            "FetchTorrentsAction" => {
                let request = fetch_torrents(&action.data, local)?;
                if request.query.is_empty() {
                    bindings.insert(action.id.clone(), "medias");
                }
                WorkflowAction::SearchResources { request }
            }
            "AddDownloadAction" => {
                bindings.insert(action.id.clone(), "resources");
                add_download(&action.data, local)?
            }
            "FetchDownloadsAction" => {
                bindings.insert(action.id.clone(), "task_ids");
                WorkflowAction::AwaitDownloads {
                    task_ids: vec![],
                    wait_seconds: if poll_interval_seconds.is_some() {
                        3600
                    } else {
                        0
                    },
                }
            }
            "TransferFileAction" => match action.data["source"].as_str() {
                Some("files") => {
                    bindings.insert(action.id.clone(), "files");
                    WorkflowAction::OrganizeStorage {
                        files: vec![],
                        target: None,
                    }
                }
                None | Some("" | "downloads") => {
                    bindings.insert(action.id.clone(), "task_ids");
                    WorkflowAction::OrganizeDownloads { task_ids: vec![] }
                }
                _ => {
                    return Err(invalid(
                        "Choose downloads or scanned files in the shared Transfer File action.",
                    ))
                }
            },
            "FilterTorrentsAction" => {
                bindings.insert(action.id.clone(), "resources");
                filter_torrents(&action.data, local)?
            }
            "AddSubscribeAction" => WorkflowAction::AddSubscriptions {
                medias: vec![],
                policy: WorkflowSubscriptionPolicy {
                    season: None,
                    ..Default::default()
                },
            },
            _ => {
                return Err(invalid(&format!(
                    "This workflow action cannot be imported yet ({})",
                    action.kind
                )))
            }
        };
        let when = incoming_condition(&edges, &conditions, &action.id, join)?;
        nodes.push(WorkflowNode {
            id: action.id,
            name: action.name.unwrap_or(action.kind),
            action: translated,
            join,
            fail_policy: Some(fail_policy),
            max_attempts,
            retry_delay_seconds: if max_attempts > 1 {
                retry_delay as u32
            } else {
                0
            },
            timing: (timeout.is_some()
                || poll_interval_seconds.is_some()
                || max_attempts > 1 && retry_backoff != 1.0)
                .then_some(WorkflowActionTiming {
                    timeout_seconds: timeout.map(|timeout| timeout as u32),
                    retry_backoff: (max_attempts > 1).then_some(retry_backoff),
                    poll_interval_seconds,
                }),
            concurrency_key: action.concurrency_key,
            when,
            inputs: Default::default(),
        });
    }
    let outputs: HashMap<_, _> = nodes
        .iter()
        .filter_map(|node| {
            let field = list_output(&node.action)?;
            let scrape_field = match node.action {
                WorkflowAction::OrganizeStorage { .. } => "destinations",
                _ => field,
            };
            Some((node.id.clone(), (field, scrape_field)))
        })
        .collect();
    for node in &mut nodes {
        if matches!(
            node.action,
            WorkflowAction::FilterMedia { .. } | WorkflowAction::AddSubscriptions { .. }
        ) {
            bindings.insert(node.id.clone(), "medias");
        }
        let Some(&field) = bindings.get(&node.id) else {
            continue;
        };
        let producers = list_sources(&edges, &node.id, |id| {
            outputs.get(id).is_some_and(|(output, _)| *output == field)
        });
        let scrape = matches!(node.action, WorkflowAction::ScrapeWebdav { .. });
        let producers: Vec<_> = producers
            .into_iter()
            .filter_map(|id| {
                let (output, scrape_output) = outputs.get(id)?;
                Some((id, if scrape { *scrape_output } else { *output }))
            })
            .collect();
        let input = match producers.as_slice() {
            [] => {
                return Err(invalid(
                    "Connect this action downstream of an action that produces its input.",
                ))
            }
            [(producer, output)] => {
                format!("outputs[{}].{output}", serde_json::to_string(producer)?)
            }
            _ if producers
                .iter()
                .any(|(_, output)| *output == "destinations") =>
            {
                "merged.scrape_files".into()
            }
            _ => format!("merged.{field}"),
        };
        node.inputs.insert(field.into(), input);
    }
    Ok(SharedWorkflow {
        name: definition.name,
        trigger,
        max_workers: None,
        nodes,
        edges,
    })
}

fn fetch_rss(data: &Value) -> WorkflowAction {
    let text = |key: &str| {
        data[key]
            .as_str()
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
    };
    WorkflowAction::FetchRss {
        feed_id: String::new(),
        max_items: 100,
        match_media: data["match_media"].as_bool().unwrap_or(false),
        request: WorkflowRssRequest {
            timeout_seconds: data["timeout"]
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .or(Some(15)),
            content_type: text("content_type"),
            referer: None,
            user_agent: text("ua"),
            direct: !data["proxy"].as_bool().unwrap_or(false),
            use_proxy: data["proxy"].as_bool(),
        },
    }
}

fn fetch_torrents(data: &Value, local: bool) -> Result<WorkflowResourceSearch> {
    if !data["sites"].is_null()
        && data["sites"].as_array().is_none_or(|sites| {
            (!local && !sites.is_empty())
                || sites.len() > 64
                || sites
                    .iter()
                    .any(|site| site.as_str().is_none_or(|value| value.trim().is_empty()))
        })
    {
        return Err(invalid(
            "Clear the site selection before importing this resource search.",
        ));
    }
    let query = match data["search_type"].as_str() {
        Some("media") => String::new(),
        None | Some("keyword") => {
            let query = data["name"].as_str().unwrap_or_default().trim();
            if query.is_empty() {
                return Err(invalid("Enter a keyword in the shared resource search."));
            }
            query.into()
        }
        _ => {
            return Err(invalid(
                "Choose keyword or media search in the shared resource search.",
            ))
        }
    };
    let mut request = WorkflowResourceSearch {
        query,
        max_items: 100,
        allow_partial: true,
        ..Default::default()
    };
    if !request.query.is_empty() {
        request.match_keyword_media = data["match_media"].as_bool().unwrap_or(false);
        let filter = |field| invalid(&format!("Invalid {field} in the shared resource search."));
        if has_text(&data["year"]) {
            request.year = Some(
                data["year"]
                    .as_str()
                    .and_then(|year| year.parse().ok())
                    .ok_or_else(|| filter("year"))?,
            );
        }
        if has_text(&data["type"]) {
            request.kind = Some(match data["type"].as_str() {
                Some("电影") => "movie".into(),
                Some("电视剧") => "tv".into(),
                _ => return Err(filter("media type")),
            });
        }
        if !data["season"].is_null() {
            request.season = Some(
                data["season"]
                    .as_u64()
                    .and_then(|season| u32::try_from(season).ok())
                    .ok_or_else(|| filter("season"))?,
            );
        }
    }
    Ok(request)
}

fn add_download(data: &Value, local: bool) -> Result<WorkflowAction> {
    let labels = match &data["labels"] {
        Value::Null => Vec::new(),
        Value::String(labels) => labels
            .split(',')
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => return Err(invalid("Enter the workflow download labels as text.")),
    };
    crate::providers::validate_download_labels(&labels)?;
    if ["downloader", "save_path"]
        .iter()
        .any(|key| has_text(&data[*key]) && (!local || !data[*key].is_string()))
    {
        return Err(invalid(
            "Clear the downloader and save path before importing a shared download action.",
        ));
    }
    Ok(WorkflowAction::DownloadResources {
        resources: vec![],
        policy: WorkflowDownloadPolicy {
            only_missing: data["only_lack"].as_bool().unwrap_or(false),
            labels,
            ..Default::default()
        },
    })
}

fn filter_torrents(data: &Value, local: bool) -> Result<WorkflowAction> {
    if !data["rule_groups"].is_null()
        && data["rule_groups"].as_array().is_none_or(|groups| {
            (!local && !groups.is_empty())
                || groups.len() > 16
                || groups
                    .iter()
                    .any(|group| group.as_str().is_none_or(|name| name.trim().is_empty()))
        })
    {
        return Err(invalid(
            "Clear the rule group selection before importing this resource filter.",
        ));
    }
    let pattern = |key: &str| -> Result<Option<String>> {
        match &data[key] {
            Value::Null => Ok(None),
            Value::String(value) if value.is_empty() => Ok(None),
            Value::String(value) => Ok(Some(value.clone())),
            _ => Err(invalid("Use text patterns in the shared resource filter.")),
        }
    };
    let size = data["size"].as_str().unwrap_or_default().trim();
    let parse = |value: &str| -> Result<f64> {
        value
            .trim()
            .parse::<f64>()
            .map(|mib| mib / 1024.0)
            .map_err(|_| invalid("Use numeric size bounds in the shared resource filter."))
    };
    let (min_size_gib, max_size_gib) = if let Some((min, max)) = size.split_once('-') {
        (Some(parse(min)?), Some(parse(max)?))
    } else if let Some(min) = size.strip_prefix('>') {
        (Some(parse(min)?), None)
    } else if let Some(max) = size.strip_prefix('<') {
        (None, Some(parse(max)?))
    } else {
        (None, None)
    };
    Ok(WorkflowAction::FilterResources {
        resources: vec![],
        filter: WorkflowResourceFilter {
            min_seeders: 0,
            min_size_gib,
            max_size_gib,
            required: data["include"].as_str().unwrap_or_default().into(),
            excluded: data["exclude"].as_str().unwrap_or_default().into(),
            text_match_mode: TextMatchMode::Regex,
            quality_pattern: pattern("quality")?,
            resolution_pattern: pattern("resolution")?,
            effect_pattern: pattern("effect")?,
            limit: 100,
            per_media: false,
            ..Default::default()
        },
    })
}

fn filter_media(data: &Value) -> Result<WorkflowAction> {
    let kind = match data["type"].as_str() {
        None | Some("") => None,
        Some("电影") => Some("movie".into()),
        Some("电视剧") => Some("tv".into()),
        _ => return Err(invalid("This workflow filters an unsupported media type.")),
    };
    let year = data["year"]
        .as_str()
        .filter(|year| !year.is_empty())
        .map(str::parse)
        .transpose()
        .map_err(|_| invalid("Use a four-digit year in the Filter Media action."))?;
    Ok(WorkflowAction::FilterMedia {
        medias: vec![],
        filter: WorkflowMediaFilter {
            kind,
            min_rating: data["vote"].as_f64(),
            year,
        },
    })
}

fn fetch_media(data: &Value) -> Result<WorkflowAction> {
    let unsupported = || invalid("Select supported charts in the MoviePilot Fetch Media action.");
    if differs(data["source_type"].as_str(), "ranking") {
        let path = data["api_path"].as_str().ok_or_else(unsupported)?;
        let chart = path
            .strip_prefix("/api/v1/")
            .or_else(|| path.strip_prefix('/'))
            .unwrap_or(path);
        if let Some(id) = chart.strip_prefix("tmdb/collection/") {
            let id = id
                .parse::<u32>()
                .ok()
                .filter(|id| *id > 0)
                .ok_or_else(unsupported)?;
            return Ok(WorkflowAction::FetchMedia {
                request: BrowseRequest {
                    source: BrowseSource::Collection,
                    kind: "movie".into(),
                    reference_id: Some(id),
                    ..Default::default()
                },
                max_pages: 1,
                max_items: 100,
            });
        }
        return Ok(WorkflowAction::FetchMedia {
            request: chart_request(chart)?,
            max_pages: 1,
            max_items: 100,
        });
    }
    let sources = data["sources"]
        .as_array()
        .filter(|sources| (1..=13).contains(&sources.len()))
        .ok_or_else(unsupported)?;
    let charts = sources
        .iter()
        .map(|source| source.as_str().map(str::to_owned).ok_or_else(unsupported))
        .collect::<Result<Vec<_>>>()?;
    if let [chart] = charts.as_slice() {
        Ok(WorkflowAction::FetchMedia {
            request: chart_request(chart)?,
            max_pages: 1,
            max_items: 100,
        })
    } else {
        for chart in &charts {
            chart_request(chart)?;
        }
        Ok(WorkflowAction::FetchMediaCharts { charts })
    }
}

pub(super) fn chart_request(chart: &str) -> Result<BrowseRequest> {
    let (kind, source, filters, provider) = match Some(chart) {
        Some("recommend/tmdb_trending") => ("all", BrowseSource::Trending, None, None),
        Some("recommend/tmdb_movies") => ("movie", BrowseSource::Filtered, None, None),
        Some("recommend/tmdb_tvs?with_original_language=zh|en|ja|ko") => (
            "tv",
            BrowseSource::Filtered,
            Some(BrowseFilters {
                original_language: Some("zh|en|ja|ko".into()),
                ..Default::default()
            }),
            None,
        ),
        Some("recommend/douban_showing") => (
            "movie",
            BrowseSource::NowPlaying,
            None,
            Some(MetadataProviderKind::Douban),
        ),
        Some("recommend/douban_movie_hot") => (
            "movie",
            BrowseSource::Popular,
            None,
            Some(MetadataProviderKind::Douban),
        ),
        Some("recommend/douban_tv_hot") => (
            "tv",
            BrowseSource::Popular,
            None,
            Some(MetadataProviderKind::Douban),
        ),
        Some("recommend/douban_tv_animation") => (
            "tv",
            BrowseSource::DoubanAnimation,
            None,
            Some(MetadataProviderKind::Douban),
        ),
        Some("recommend/douban_tv_weekly_chinese") => (
            "tv",
            BrowseSource::DoubanWeeklyChinese,
            None,
            Some(MetadataProviderKind::Douban),
        ),
        Some("recommend/douban_tv_weekly_global") => (
            "tv",
            BrowseSource::DoubanWeeklyGlobal,
            None,
            Some(MetadataProviderKind::Douban),
        ),
        Some("recommend/douban_movie_top250") => (
            "movie",
            BrowseSource::TopRated,
            None,
            Some(MetadataProviderKind::Douban),
        ),
        Some("recommend/douban_movies") => (
            "movie",
            BrowseSource::Filtered,
            None,
            Some(MetadataProviderKind::Douban),
        ),
        Some("recommend/douban_tvs") => (
            "tv",
            BrowseSource::Filtered,
            None,
            Some(MetadataProviderKind::Douban),
        ),
        Some("recommend/bangumi_calendar") => (
            "tv",
            BrowseSource::Trending,
            None,
            Some(MetadataProviderKind::Bangumi),
        ),
        _ => return Err(invalid("Choose a built-in MoviePilot chart.")),
    };
    Ok(BrowseRequest {
        kind: kind.into(),
        source,
        filters,
        provider,
        ..Default::default()
    })
}
