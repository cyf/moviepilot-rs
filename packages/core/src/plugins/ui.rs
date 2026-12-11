//! Bounded declarative legacy plugin forms/pages. Plugin code stays in its
//! session process; the desktop renders data through its own native controls.
use super::configuration::{read_secrets, Saved};
use crate::{
    models::*,
    service::{id, now, PluginSessionCall},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use ts_rs::TS;

const MAX_DOCUMENT: usize = 256 * 1024;
const MAX_MODEL: usize = 16 * 1024;
const MAX_DEPTH: usize = 16;
const MAX_NODES: usize = 512;
const MAX_FIELDS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PluginUiView {
    Form,
    Page,
    Dashboard,
}

#[cfg(test)]
#[path = "../../tests/unit/plugins/ui.rs"]
mod tests;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginUiSnapshot {
    pub plugin_id: String,
    pub installation_revision: String,
    pub revision: String,
    pub schema_revision: String,
    pub view: PluginUiView,
    pub render_mode: String,
    #[ts(type = "unknown")]
    pub elements: Value,
    #[ts(type = "unknown")]
    pub model: Value,
    /// Upstream dashboard `cols` breakpoints (`cols` / `sm` / `md` / `lg` / `xl` / `xxl`), 1–12.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub cols: Option<BTreeMap<String, u32>>,
    pub secrets: BTreeMap<String, bool>,
    pub unsupported: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginDashboardMeta {
    pub key: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginSidebarEntry {
    pub plugin_id: String,
    pub menu: PluginMenuEntry,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PluginUiUpdate {
    pub plugin_id: String,
    pub installation_revision: String,
    pub revision: String,
    pub schema_revision: String,
    #[ts(type = "unknown")]
    pub model: Value,
    pub secrets: BTreeMap<String, Option<String>>,
}

/// Declarative PageRender-style plugin API call (`events.*.api` / `method` / `params`).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PluginApiInvoke {
    pub id: String,
    pub api: String,
    pub method: String,
    #[serde(default)]
    #[ts(type = "unknown")]
    pub params: Value,
}

#[derive(Clone, Serialize, Deserialize)]
struct FormSchema {
    installation_revision: String,
    revision: String,
    created_at: String,
    #[serde(default)]
    render_mode: String,
    defaults: BTreeMap<String, Value>,
    fields: BTreeMap<String, Field>,
    secrets: BTreeSet<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Field {
    kind: String,
    required: bool,
    multiple: bool,
    min: Option<f64>,
    max: Option<f64>,
    choices: Vec<Value>,
}

fn invalid() -> AppError {
    AppError::new(
        "plugin_ui",
        "The plugin returned an invalid or oversized declarative contribution.",
    )
}
fn changed() -> AppError {
    AppError::new(
        "plugin_configuration_changed",
        "The plugin installation, form or settings changed. Reload the form before saving.",
    )
}
pub(super) fn dynamic_configuration(manifest: &PluginManifest) -> bool {
    manifest.uses_session()
        && manifest
            .runtime
            .as_ref()
            .is_some_and(|runtime| runtime.kind == PluginRuntimeKind::Python)
}
fn valid_key(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.chars().any(char::is_control)
        && !["__proto__", "prototype", "constructor"].contains(&value)
}
fn json_bound(value: &Value, depth: usize) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(invalid());
    }
    match value {
        Value::Object(values) => {
            if values.len() > MAX_NODES || values.keys().any(|key| !valid_key(key)) {
                return Err(invalid());
            }
            for item in values.values() {
                json_bound(item, depth + 1)?;
            }
        }
        Value::Array(values) => {
            if values.len() > 1024 {
                return Err(invalid());
            }
            for item in values {
                json_bound(item, depth + 1)?;
            }
        }
        Value::String(value) if value.len() > MAX_MODEL => return Err(invalid()),
        _ => {}
    }
    Ok(())
}
fn model(value: &Value) -> Result<BTreeMap<String, Value>> {
    if serde_json::to_vec(value)?.len() > MAX_MODEL {
        return Err(invalid());
    }
    json_bound(value, 0)?;
    let values = value.as_object().ok_or_else(invalid)?;
    if values.len() > MAX_FIELDS {
        return Err(invalid());
    }
    Ok(values
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect())
}
fn properties(node: &Map<String, Value>) -> Map<String, Value> {
    let mut props = node
        .get("props")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (key, value) in node {
        if ![
            "props",
            "component",
            "content",
            "element",
            "children",
            "slots",
            "events",
        ]
        .contains(&key.as_str())
        {
            props.insert(key.clone(), value.clone());
        }
    }
    props
}

/// Named FormRender/DashboardRender slots rendered as static nested trees (no scoped props).
fn known_slot(name: &str) -> bool {
    matches!(
        name,
        "default" | "title" | "subtitle" | "text" | "actions" | "append" | "prepend"
    )
}
fn model_key(props: &Map<String, Value>) -> Option<&str> {
    ["model", "v-model", "modelvalue", "id"]
        .into_iter()
        .find_map(|key| props.get(key).and_then(Value::as_str))
}
fn literal_model_key(key: &str) -> bool {
    valid_key(key)
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}
/// Normalize PascalCase Vuetify names (`VTextField`) to kebab-case (`v-text-field`).
fn normalize_component(name: &str) -> String {
    if name.is_empty() || !name.chars().any(|c| c.is_ascii_uppercase()) {
        return name.to_owned();
    }
    let mut out = String::with_capacity(name.len() + 8);
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_uppercase() {
            if !out.is_empty() {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
            while chars.peek().is_some_and(|next| next.is_ascii_uppercase()) {
                let upper = chars.next().unwrap();
                if chars.peek().is_some_and(|next| next.is_ascii_lowercase()) {
                    out.push('-');
                    out.push(upper.to_ascii_lowercase());
                    break;
                }
                out.push(upper.to_ascii_lowercase());
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn supported(name: &str) -> bool {
    matches!(
        name,
        "div"
            | "span"
            | "p"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "a"
            | "br"
            | "hr"
            | "v-container"
            | "v-row"
            | "v-col"
            | "v-card"
            | "v-card-title"
            | "v-card-subtitle"
            | "v-card-text"
            | "v-card-actions"
            | "v-card-item"
            | "v-sheet"
            | "v-alert"
            | "v-banner"
            | "v-divider"
            | "v-spacer"
            | "v-chip"
            | "v-chip-group"
            | "v-icon"
            | "v-img"
            | "v-list"
            | "v-list-item"
            | "v-list-item-title"
            | "v-list-item-subtitle"
            | "v-list-item-action"
            | "v-table"
            | "v-data-table"
            | "thead"
            | "tbody"
            | "tr"
            | "th"
            | "td"
            | "v-form"
            | "v-label"
            | "v-switch"
            | "v-checkbox"
            | "v-radio"
            | "v-radio-group"
            | "v-text-field"
            | "v-textarea"
            | "v-select"
            | "v-autocomplete"
            | "v-combobox"
            | "v-slider"
            | "v-btn"
            | "v-btn-toggle"
            | "v-progress-linear"
            | "v-progress-circular"
            | "v-tabs"
            | "v-tab"
            | "v-window"
            | "v-window-item"
            | "v-expansion-panels"
            | "v-expansion-panel"
            | "v-expansion-panel-title"
            | "v-expansion-panel-text"
            | "v-toolbar"
            | "v-toolbar-title"
            | "v-tooltip"
            | "v-skeleton-loader"
    )
}

const STYLE_PROPERTIES: &[&str] = &[
    "color",
    "background",
    "background-color",
    "opacity",
    "width",
    "height",
    "max-width",
    "max-height",
    "min-width",
    "min-height",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "gap",
    "row-gap",
    "column-gap",
    "font-size",
    "font-weight",
    "text-align",
    "display",
    "flex",
    "flex-direction",
    "flex-wrap",
    "align-items",
    "justify-content",
    "border",
    "border-radius",
    "border-color",
    "border-width",
    "overflow",
    "overflow-x",
    "overflow-y",
    "grid-column",
    "grid-row",
];

fn dangerous_css(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("url(")
        || lower.contains("expression")
        || lower.contains("javascript:")
        || lower.contains("behavior")
        || lower.contains('@')
        || lower.contains('\\')
        || lower.contains('<')
        || lower.contains('>')
}

fn sanitize_css_value(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value.len() > 64 || dangerous_css(value) {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    const KEYWORDS: &[&str] = &[
        "auto",
        "none",
        "block",
        "flex",
        "grid",
        "inline",
        "inline-block",
        "inline-flex",
        "hidden",
        "visible",
        "scroll",
        "left",
        "center",
        "right",
        "start",
        "end",
        "stretch",
        "space-between",
        "space-around",
        "bold",
        "normal",
        "solid",
        "dashed",
        "dotted",
        "transparent",
        "inherit",
        "initial",
        "row",
        "column",
        "wrap",
        "nowrap",
        "primary",
        "secondary",
        "success",
        "info",
        "warning",
        "error",
        "surface",
    ];
    if KEYWORDS.contains(&lower.as_str()) {
        return true;
    }
    if value
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return value.len() <= 8;
    }
    if (value.starts_with('#')
        && (value.len() == 4 || value.len() == 7)
        && value.bytes().skip(1).all(|b| b.is_ascii_hexdigit()))
        || (value.starts_with("var(--")
            && value.ends_with(')')
            && value[6..value.len() - 1]
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
    {
        return true;
    }
    let (number, unit) = value
        .char_indices()
        .find(|(_, c)| c.is_ascii_alphabetic() || *c == '%')
        .map(|(index, _)| value.split_at(index))
        .unwrap_or((value, ""));
    !number.is_empty()
        && number.len() <= 8
        && number
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
        && matches!(
            unit.to_ascii_lowercase().as_str(),
            "px" | "em" | "rem" | "%" | "vh" | "vw" | ""
        )
}

fn sanitize_style_prop(value: &Value) -> bool {
    match value {
        Value::Object(map) if !map.is_empty() && map.len() <= 32 => {
            map.iter().all(|(key, entry)| {
                STYLE_PROPERTIES.contains(&key.to_ascii_lowercase().as_str())
                    && match entry {
                        Value::String(text) => sanitize_css_value(text),
                        Value::Number(number) => sanitize_css_value(&number.to_string()),
                        _ => false,
                    }
            })
        }
        Value::String(text) if text.len() <= 512 => {
            let mut count = 0;
            for part in text.split(';') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let Some((property, raw)) = part.split_once(':') else {
                    return false;
                };
                if !STYLE_PROPERTIES.contains(&property.trim().to_ascii_lowercase().as_str())
                    || !sanitize_css_value(raw)
                {
                    return false;
                }
                count += 1;
                if count > 32 {
                    return false;
                }
            }
            count > 0
        }
        _ => false,
    }
}

fn sanitize_class_prop(value: &Value) -> bool {
    let Some(text) = value.as_str() else {
        return false;
    };
    if text.len() > 256 {
        return false;
    }
    let tokens = text.split_whitespace().collect::<Vec<_>>();
    if tokens.is_empty() || tokens.len() > 16 {
        return false;
    }
    tokens.iter().all(|token| {
        token.len() <= 32
            && token
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && token.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
            && (token.starts_with("text-")
                || token.starts_with("bg-")
                || token.starts_with("border-")
                || token.starts_with("ma-")
                || token.starts_with("pa-")
                || token.starts_with("mt-")
                || token.starts_with("mr-")
                || token.starts_with("mb-")
                || token.starts_with("ml-")
                || token.starts_with("pt-")
                || token.starts_with("pr-")
                || token.starts_with("pb-")
                || token.starts_with("pl-")
                || token.starts_with("d-"))
    })
}
fn literal_api_path(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && !value.contains("..")
        && value.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.' | '?' | '=' | '&')
        })
}

const MAX_VISIBILITY: usize = 256;
const MAX_VISIBILITY_TOKENS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
enum VisibilityExpr {
    Key(String),
    Not(Box<VisibilityExpr>),
    And(Box<VisibilityExpr>, Box<VisibilityExpr>),
    Or(Box<VisibilityExpr>, Box<VisibilityExpr>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VisibilityToken {
    Key(String),
    And,
    Or,
    Not,
    LParen,
    RParen,
}

fn tokenize_visibility(input: &str) -> Option<Vec<VisibilityToken>> {
    if input.is_empty() || input.len() > MAX_VISIBILITY {
        return None;
    }
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b' ' | b'\t' | b'\n' | b'\r' => index += 1,
            b'(' => {
                tokens.push(VisibilityToken::LParen);
                index += 1;
            }
            b')' => {
                tokens.push(VisibilityToken::RParen);
                index += 1;
            }
            b'!' => {
                tokens.push(VisibilityToken::Not);
                index += 1;
            }
            b'&' if bytes.get(index + 1) == Some(&b'&') => {
                tokens.push(VisibilityToken::And);
                index += 2;
            }
            b'|' if bytes.get(index + 1) == Some(&b'|') => {
                tokens.push(VisibilityToken::Or);
                index += 2;
            }
            b if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' => {
                let start = index;
                index += 1;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric()
                        || bytes[index] == b'_'
                        || bytes[index] == b'-')
                {
                    index += 1;
                }
                let key = std::str::from_utf8(&bytes[start..index]).ok()?;
                if !literal_model_key(key) {
                    return None;
                }
                tokens.push(VisibilityToken::Key(key.to_owned()));
            }
            _ => return None,
        }
        if tokens.len() > MAX_VISIBILITY_TOKENS {
            return None;
        }
    }
    (!tokens.is_empty()).then_some(tokens)
}

struct VisibilityParser<'a> {
    tokens: &'a [VisibilityToken],
    index: usize,
}

impl<'a> VisibilityParser<'a> {
    fn peek(&self) -> Option<&'a VisibilityToken> {
        self.tokens.get(self.index)
    }
    fn bump(&mut self) -> Option<&'a VisibilityToken> {
        let token = self.peek()?;
        self.index += 1;
        Some(token)
    }
    fn parse(mut self) -> Option<VisibilityExpr> {
        let expr = self.parse_or()?;
        self.peek().is_none().then_some(expr)
    }
    fn parse_or(&mut self) -> Option<VisibilityExpr> {
        let mut left = self.parse_and()?;
        while matches!(self.peek(), Some(VisibilityToken::Or)) {
            self.bump();
            let right = self.parse_and()?;
            left = VisibilityExpr::Or(Box::new(left), Box::new(right));
        }
        Some(left)
    }
    fn parse_and(&mut self) -> Option<VisibilityExpr> {
        let mut left = self.parse_unary()?;
        while matches!(self.peek(), Some(VisibilityToken::And)) {
            self.bump();
            let right = self.parse_unary()?;
            left = VisibilityExpr::And(Box::new(left), Box::new(right));
        }
        Some(left)
    }
    fn parse_unary(&mut self) -> Option<VisibilityExpr> {
        if matches!(self.peek(), Some(VisibilityToken::Not)) {
            self.bump();
            return Some(VisibilityExpr::Not(Box::new(self.parse_unary()?)));
        }
        self.parse_primary()
    }
    fn parse_primary(&mut self) -> Option<VisibilityExpr> {
        match self.bump()? {
            VisibilityToken::Key(key) => Some(VisibilityExpr::Key(key.clone())),
            VisibilityToken::LParen => {
                let expr = self.parse_or()?;
                matches!(self.bump(), Some(VisibilityToken::RParen)).then_some(expr)
            }
            _ => None,
        }
    }
}

fn parse_visibility(expression: &str) -> Option<VisibilityExpr> {
    let tokens = tokenize_visibility(expression)?;
    VisibilityParser {
        tokens: &tokens,
        index: 0,
    }
    .parse()
}

/// Visibility props accept a literal model key or a bounded `!` / `&&` / `||` / `()` predicate.
fn declarative_visibility(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|expression| parse_visibility(expression).is_some())
}

fn declarative_events(events: &Value) -> bool {
    let Some(object) = events.as_object() else {
        return false;
    };
    if object.is_empty() || object.len() > 8 {
        return false;
    }
    for (name, action) in object {
        if name.is_empty()
            || name.len() > 32
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return false;
        }
        let Some(action) = action.as_object() else {
            return false;
        };
        if action.len() > 4 {
            return false;
        }
        for key in action.keys() {
            if !matches!(key.as_str(), "api" | "method" | "params") {
                return false;
            }
        }
        let Some(api) = action.get("api").and_then(Value::as_str) else {
            return false;
        };
        if !literal_api_path(api) {
            return false;
        }
        let Some(method) = action.get("method").and_then(Value::as_str) else {
            return false;
        };
        if !matches!(
            method.to_ascii_uppercase().as_str(),
            "GET" | "POST" | "PUT" | "DELETE" | "PATCH"
        ) {
            return false;
        }
        match action.get("params") {
            None => {}
            Some(Value::Object(params)) if params.len() <= 32 => {
                if serde_json::to_vec(params)
                    .ok()
                    .is_none_or(|bytes| bytes.len() > 4096)
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

fn normalize_plugin_api_path(plugin_id: &str, api: &str) -> Result<String> {
    if !literal_api_path(api) {
        return Err(AppError::new(
            "plugin_api",
            "Choose a literal plugin API path from the page events.",
        ));
    }
    let mut path = api.trim().trim_start_matches('/');
    for prefix in ["api/v1/", "api/v1"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            path = rest.trim_start_matches('/');
            break;
        }
    }
    if let Some(rest) = path.strip_prefix("plugin/") {
        path = rest;
        let id_prefix = format!("{plugin_id}/");
        path = path
            .strip_prefix(&id_prefix)
            .or_else(|| path.strip_prefix(plugin_id).filter(|rest| rest.is_empty()))
            .unwrap_or(path);
    } else if let Some(rest) = path.strip_prefix(&format!("{plugin_id}/")) {
        path = rest;
    }
    let path = path.trim_start_matches('/');
    if path.is_empty() || path.contains("..") {
        return Err(AppError::new(
            "plugin_api",
            "The plugin API path is missing or outside the plugin.",
        ));
    }
    Ok(format!("/{path}"))
}

fn route_methods(value: &Value) -> Vec<String> {
    match value {
        Value::String(method) => vec![method.to_ascii_uppercase()],
        Value::Array(methods) => methods
            .iter()
            .filter_map(Value::as_str)
            .map(|method| method.to_ascii_uppercase())
            .collect(),
        _ => Vec::new(),
    }
}

fn visit(
    elements: &Value,
    depth: usize,
    count: &mut usize,
    fields: &mut BTreeMap<String, Field>,
    secrets: &mut BTreeSet<String>,
    unsupported: &mut BTreeSet<String>,
) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(invalid());
    }
    if elements.is_null() {
        return Ok(());
    }
    if let Some(elements) = elements.as_array() {
        for element in elements {
            visit(element, depth + 1, count, fields, secrets, unsupported)?;
        }
        return Ok(());
    }
    let node = elements.as_object().ok_or_else(invalid)?;
    *count += 1;
    if *count > MAX_NODES {
        return Err(invalid());
    }
    let raw_component = node.get("component").and_then(Value::as_str).unwrap_or("");
    let component = normalize_component(raw_component);
    if !component.is_empty() && !supported(&component) {
        unsupported.insert(if raw_component == component {
            component.clone()
        } else {
            raw_component.to_owned()
        });
    }
    let props = properties(node);
    for key in props.keys() {
        if matches!(key.as_str(), "show" | "v-show") {
            if !props.get(key).is_some_and(declarative_visibility) {
                unsupported.insert(key.clone());
            }
            continue;
        }
        if key == "style" {
            if !props.get(key).is_some_and(sanitize_style_prop) {
                unsupported.insert(key.clone());
            }
            continue;
        }
        if key == "class" {
            if !props.get(key).is_some_and(sanitize_class_prop) {
                unsupported.insert(key.clone());
            }
            continue;
        }
        if key.starts_with('@')
            || key.starts_with("on")
            || (key.starts_with("v-") && key != "v-model")
            || key == "innerHTML"
            || key == "html"
        {
            unsupported.insert(key.clone());
        }
    }
    // PageRender binds `config.events` declaratively; reject free-form handlers.
    if let Some(events) = node.get("events") {
        if !declarative_events(events) {
            unsupported.insert("events".into());
        }
    }
    if let Some(key) = model_key(&props) {
        if !literal_model_key(key) {
            return Err(AppError::new("plugin_ui", "Plugin model bindings must name literal configuration keys; expressions are unsupported."));
        }
        let kind = match component.as_str() {
            "v-checkbox" | "v-switch" => "boolean",
            "v-slider" | "v-progress-linear" | "v-progress-circular" => "number",
            "v-select" | "v-autocomplete" | "v-btn-toggle" | "v-radio-group" | "v-radio" => {
                "select"
            }
            "v-combobox" => "combobox",
            "v-text-field" if props.get("type").and_then(Value::as_str) == Some("number") => {
                "number"
            }
            "v-text-field" | "v-textarea" => "string",
            _ => "",
        };
        if !kind.is_empty() {
            let secret = props.get("type").and_then(Value::as_str) == Some("password");
            if secret {
                secrets.insert(key.to_owned());
            }
            let choices = props
                .get("items")
                .and_then(Value::as_array)
                .map(|items| {
                    let key = props
                        .get("item-value")
                        .or_else(|| props.get("itemValue"))
                        .and_then(Value::as_str)
                        .unwrap_or("value");
                    items
                        .iter()
                        .map(|item| {
                            item.as_object()
                                .and_then(|value| value.get(key))
                                .unwrap_or(item)
                                .clone()
                        })
                        .collect()
                })
                .unwrap_or_default();
            let field = Field {
                kind: kind.into(),
                required: props
                    .get("required")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                multiple: props
                    .get("multiple")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                min: props.get("min").and_then(Value::as_f64),
                max: props.get("max").and_then(Value::as_f64),
                choices,
            };
            if let Some(previous) = fields.insert(key.to_owned(), field.clone()) {
                if serde_json::to_value(previous)? != serde_json::to_value(field)? {
                    return Err(invalid());
                }
            }
        }
    }
    for key in ["content", "element", "children"] {
        if let Some(children) = node.get(key) {
            if !children.is_string() {
                visit(children, depth + 1, count, fields, secrets, unsupported)?;
            }
        }
    }
    if let Some(slots) = node.get("slots") {
        let Some(slots) = slots.as_object() else {
            unsupported.insert("slots".into());
            return Ok(());
        };
        if slots.len() > 16 {
            return Err(invalid());
        }
        for (name, children) in slots {
            if !known_slot(name) {
                unsupported.insert(format!("slots:{name}"));
            }
            if !children.is_string() {
                visit(children, depth + 1, count, fields, secrets, unsupported)?;
            }
        }
    }
    Ok(())
}
fn validate_value(field: &Field, value: &Value) -> bool {
    if value.is_null() {
        return !field.required;
    }
    if field.multiple {
        return value.as_array().is_some_and(|items| {
            items.len() <= 128
                && (!field.required || !items.is_empty())
                && items.iter().all(|item| {
                    field.kind == "combobox"
                        || field.choices.is_empty()
                        || field.choices.contains(item)
                })
        });
    }
    match field.kind.as_str() {
        "boolean" => value.is_boolean(),
        "number" => value.as_f64().is_some_and(|number| {
            number.is_finite()
                && field.min.is_none_or(|min| number >= min)
                && field.max.is_none_or(|max| number <= max)
        }),
        "select" => {
            (!field.required || value != "")
                && (field.choices.is_empty() || field.choices.contains(value))
        }
        "string" | "combobox" => value
            .as_str()
            .is_some_and(|text| text.len() <= 4096 && (!field.required || !text.trim().is_empty())),
        _ => false,
    }
}

fn parse_sidebar_nav(result: &Value) -> Result<Vec<PluginMenuEntry>> {
    if result.is_null() {
        return Ok(vec![]);
    }
    let items = result.as_array().ok_or_else(invalid)?;
    if items.len() > 32 || serde_json::to_vec(result)?.len() > MAX_DOCUMENT {
        return Err(invalid());
    }
    let mut menus = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let object = item.as_object().ok_or_else(invalid)?;
        let title = object
            .get("title")
            .or_else(|| object.get("name"))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty() && value.len() <= 128)
            .ok_or_else(invalid)?
            .to_owned();
        let path = object
            .get("path")
            .or_else(|| object.get("to"))
            .or_else(|| object.get("route"))
            .or_else(|| object.get("nav_key"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .trim_start_matches('/')
            .to_owned();
        if path.is_empty()
            || path.len() > 256
            || path.contains("://")
            || path.contains("..")
            || path.chars().any(|c| c.is_control())
        {
            return Err(invalid());
        }
        let id = object
            .get("id")
            .or_else(|| object.get("nav_key"))
            .or_else(|| object.get("key"))
            .and_then(Value::as_str)
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= 64
                    && value
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            })
            .map(str::to_owned)
            .unwrap_or_else(|| format!("nav-{index}"));
        let section = object
            .get("section")
            .and_then(Value::as_str)
            .unwrap_or("extensions")
            .to_owned();
        if section.len() > 64 {
            return Err(invalid());
        }
        let order = object
            .get("order")
            .and_then(Value::as_i64)
            .and_then(|value| i32::try_from(value).ok())
            .unwrap_or(index as i32);
        let permission = object
            .get("permission")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty() && value.len() <= 64)
            .map(str::to_owned);
        let icon = object
            .get("icon")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let description = object
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if icon.len() > 128 || description.len() > 256 {
            return Err(invalid());
        }
        menus.push(PluginMenuEntry {
            id,
            title,
            description,
            icon,
            path,
            section,
            order,
            permission,
        });
    }
    Ok(menus)
}

/// Upstream `get_dashboard` returns `(cols, attrs, elements)` or null.
type ParsedDashboard = (
    Value,
    BTreeMap<String, Value>,
    Option<BTreeMap<String, u32>>,
    bool,
);

fn parse_dashboard(result: &Value) -> Result<ParsedDashboard> {
    if result.is_null() {
        return Ok((json!([]), BTreeMap::new(), None, false));
    }
    let items = result
        .as_array()
        .filter(|items| items.len() == 3)
        .ok_or_else(invalid)?;
    let (cols, cols_unsupported) = parse_dashboard_cols(&items[0])?;
    let attrs = model(&items[1])?;
    let elements = if items[2].is_null() {
        json!([])
    } else {
        items[2].clone()
    };
    Ok((elements, attrs, cols, cols_unsupported))
}

fn parse_dashboard_cols(value: &Value) -> Result<(Option<BTreeMap<String, u32>>, bool)> {
    if value.is_null() {
        return Ok((None, false));
    }
    let Some(object) = value.as_object() else {
        return Ok((None, true));
    };
    if object.is_empty() {
        return Ok((None, false));
    }
    let mut cols = BTreeMap::new();
    for (key, entry) in object {
        if !matches!(key.as_str(), "cols" | "sm" | "md" | "lg" | "xl" | "xxl") {
            return Ok((None, true));
        }
        let Some(span) = entry.as_u64().or_else(|| {
            entry
                .as_i64()
                .and_then(|value| u64::try_from(value).ok())
                .or_else(|| entry.as_str()?.parse().ok())
        }) else {
            return Ok((None, true));
        };
        if !(1..=12).contains(&span) {
            return Ok((None, true));
        }
        cols.insert(key.clone(), span as u32);
    }
    Ok((Some(cols), false))
}

fn redact_inputs(value: &mut Value, secrets: &BTreeSet<String>) {
    match value {
        Value::Array(values) => {
            for value in values {
                redact_inputs(value, secrets);
            }
        }
        Value::Object(node) => {
            let props = properties(node);
            let secret = props.get("type").and_then(Value::as_str) == Some("password")
                || model_key(&props).is_some_and(|key| secrets.contains(key));
            if secret {
                for key in [
                    "value",
                    "modelValue",
                    "model-value",
                    "default",
                    "placeholder",
                ] {
                    node.remove(key);
                }
                if let Some(props) = node.get_mut("props").and_then(Value::as_object_mut) {
                    for key in [
                        "value",
                        "modelValue",
                        "model-value",
                        "default",
                        "placeholder",
                    ] {
                        props.remove(key);
                    }
                }
            }
            for key in ["content", "element", "children"] {
                if let Some(children) = node.get_mut(key) {
                    redact_inputs(children, secrets);
                }
            }
            if let Some(slots) = node.get_mut("slots").and_then(Value::as_object_mut) {
                for children in slots.values_mut() {
                    redact_inputs(children, secrets);
                }
            }
        }
        _ => {}
    }
}

impl Engine {
    async fn plugin_ui_hook(
        self: &Arc<Self>,
        plugin_id: &str,
        method: &str,
        params: Value,
    ) -> Result<(Value, String)> {
        let (root, plugin) = self.resolve_plugin(plugin_id)?;
        if !dynamic_configuration(&plugin) {
            return Err(AppError::new(
                "plugin_ui",
                "Declarative contributions require a Python session plugin.",
            ));
        }
        let data = self.root.join("plugin-data").join(plugin_id);
        std::fs::create_dir_all(&data)?;
        let context = self.plugin_form_context(&plugin)?;
        if !self.plugin_initialized.lock().await.contains(plugin_id) {
            self.invoke_plugin_session(PluginSessionCall {
                root: &root,
                plugin: &plugin,
                method: "plugin.init",
                params: json!({"config":context["configuration"]}),
                data: &data,
                context: context.clone(),
            })
            .await?;
        }
        let revision = self.saved_plugin_configuration(plugin_id)?.revision;
        let value = self
            .invoke_plugin_session(PluginSessionCall {
                root: &root,
                plugin: &plugin,
                method,
                params,
                data: &data,
                context,
            })
            .await?;
        Ok((value, revision))
    }

    pub async fn plugin_ui(
        self: &Arc<Self>,
        plugin_id: &str,
        view: PluginUiView,
    ) -> Result<PluginUiSnapshot> {
        self.plugin_ui_keyed(plugin_id, view, "").await
    }

    pub async fn plugin_dashboard_meta(
        self: &Arc<Self>,
        plugin_id: &str,
    ) -> Result<Vec<PluginDashboardMeta>> {
        let _initialization = self
            .plugin_initialization_gate
            .acquire()
            .await
            .map_err(|_| invalid())?;
        let _permit = self
            .plugin_execution_gate
            .acquire()
            .await
            .map_err(|_| invalid())?;
        let _guard = self.plugin_gate.read().await;
        let before = self.plugin_info(plugin_id)?;
        let manifest = before.manifest.as_ref().ok_or_else(invalid)?;
        if !before.enabled {
            return Err(AppError::new(
                "plugin_disabled",
                "Enable the plugin before opening its contributions.",
            ));
        }
        if !dynamic_configuration(manifest) {
            return Err(invalid());
        }
        let (result, _) = match self
            .plugin_ui_hook(plugin_id, "plugin.dashboard_meta", json!({}))
            .await
        {
            Ok(value) => value,
            Err(error)
                if error.code == "plugin_method"
                    || error.code == "plugin_protocol"
                    || error.code == "plugin_invoke" =>
            {
                return Ok(vec![]);
            }
            Err(error) => return Err(error),
        };
        if result.is_null() {
            return Ok(vec![]);
        }
        let items = result.as_array().ok_or_else(invalid)?;
        if items.len() > 32 || serde_json::to_vec(&result)?.len() > MAX_DOCUMENT {
            return Err(invalid());
        }
        let mut metas = Vec::new();
        for item in items {
            let object = item.as_object().ok_or_else(invalid)?;
            let key = object
                .get("key")
                .and_then(Value::as_str)
                .or_else(|| object.get("id").and_then(Value::as_str))
                .unwrap_or("")
                .to_owned();
            if key.len() > 64
                || key
                    .chars()
                    .any(|c| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
            {
                return Err(invalid());
            }
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty() && value.len() <= 128)
                .unwrap_or(if key.is_empty() { "Dashboard" } else { &key })
                .to_owned();
            metas.push(PluginDashboardMeta { key, name });
        }
        Ok(metas)
    }

    pub async fn plugin_sidebar_nav(
        self: &Arc<Self>,
        plugin_id: &str,
    ) -> Result<Vec<PluginMenuEntry>> {
        let _initialization = self
            .plugin_initialization_gate
            .acquire()
            .await
            .map_err(|_| invalid())?;
        let _permit = self
            .plugin_execution_gate
            .acquire()
            .await
            .map_err(|_| invalid())?;
        let _guard = self.plugin_gate.read().await;
        let before = self.plugin_info(plugin_id)?;
        let manifest = before.manifest.as_ref().ok_or_else(invalid)?;
        if !before.enabled || !dynamic_configuration(manifest) {
            return Ok(vec![]);
        }
        let (result, _) = match self
            .plugin_ui_hook(plugin_id, "plugin.sidebar_nav", json!({}))
            .await
        {
            Ok(value) => value,
            Err(error)
                if error.code == "plugin_method"
                    || error.code == "plugin_protocol"
                    || error.code == "plugin_invoke" =>
            {
                return Ok(vec![]);
            }
            Err(error) => return Err(error),
        };
        parse_sidebar_nav(&result)
    }

    pub async fn plugin_sidebar_entries(self: &Arc<Self>) -> Result<Vec<PluginSidebarEntry>> {
        let catalog = self.plugin_catalog()?;
        let mut entries = Vec::new();
        for plugin in catalog {
            if !plugin.enabled
                || plugin.error_code.is_some()
                || !plugin.manifest.as_ref().is_some_and(|manifest| {
                    dynamic_configuration(manifest) && manifest.contributions.sidebar_nav
                })
            {
                continue;
            }
            for menu in self.plugin_sidebar_nav(&plugin.id).await? {
                entries.push(PluginSidebarEntry {
                    plugin_id: plugin.id.clone(),
                    menu,
                });
            }
        }
        Ok(entries)
    }

    pub async fn plugin_ui_keyed(
        self: &Arc<Self>,
        plugin_id: &str,
        view: PluginUiView,
        key: &str,
    ) -> Result<PluginUiSnapshot> {
        let _initialization = self
            .plugin_initialization_gate
            .acquire()
            .await
            .map_err(|_| invalid())?;
        let _permit = self
            .plugin_execution_gate
            .acquire()
            .await
            .map_err(|_| invalid())?;
        let _guard = self.plugin_gate.read().await;
        let before = self.plugin_info(plugin_id)?;
        let manifest = before.manifest.as_ref().ok_or_else(invalid)?;
        if !before.enabled {
            return Err(AppError::new(
                "plugin_disabled",
                "Enable the plugin before opening its contributions.",
            ));
        }
        if !dynamic_configuration(manifest) {
            return Err(invalid());
        }
        if key.len() > 64
            || key
                .chars()
                .any(|c| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        {
            return Err(invalid());
        }
        let (method, params) = match view {
            PluginUiView::Form => ("plugin.form", json!({})),
            PluginUiView::Page => ("plugin.page", json!({})),
            PluginUiView::Dashboard => ("plugin.dashboard", json!({ "key": key })),
        };
        let (result, configuration_revision) =
            self.plugin_ui_hook(plugin_id, method, params).await?;
        let render_mode = {
            let session = self.plugin_sessions.lock().await.get(plugin_id).cloned();
            if session.as_ref().is_some_and(|session| {
                session
                    .methods()
                    .iter()
                    .any(|name| name == "plugin.render_mode")
            }) {
                let (rendered, _) = self
                    .plugin_ui_hook(plugin_id, "plugin.render_mode", json!({}))
                    .await?;
                rendered
                    .as_array()
                    .and_then(|items| items.first())
                    .and_then(Value::as_str)
                    .ok_or_else(invalid)?
                    .to_owned()
            } else {
                "vuetify".into()
            }
        };
        if serde_json::to_vec(&result)?.len() > MAX_DOCUMENT || render_mode.len() > 64 {
            return Err(invalid());
        }
        json_bound(&result, 0)?;
        let mut fields = BTreeMap::new();
        let mut secrets = BTreeSet::new();
        let mut unsupported = BTreeSet::new();
        let mut dashboard_cols = None;
        let (elements, mut defaults) = match view {
            PluginUiView::Form => {
                let pair = result
                    .as_array()
                    .filter(|items| items.len() == 2)
                    .ok_or_else(invalid)?;
                (pair[0].clone(), model(&pair[1])?)
            }
            PluginUiView::Page => (
                if result.is_null() { json!([]) } else { result },
                BTreeMap::new(),
            ),
            PluginUiView::Dashboard => {
                let (elements, defaults, cols, cols_unsupported) = parse_dashboard(&result)?;
                if cols_unsupported {
                    unsupported.insert("dashboard:cols".into());
                }
                dashboard_cols = cols;
                (elements, defaults)
            }
        };
        let mut elements = if elements.is_null() {
            json!([])
        } else {
            elements
        };
        visit(
            &elements,
            0,
            &mut 0,
            &mut fields,
            &mut secrets,
            &mut unsupported,
        )?;
        if render_mode != "vuetify" {
            unsupported.insert(format!("render_mode:{render_mode}"));
        }
        for field in &manifest.configuration {
            if field.kind == PluginConfigKind::Secret {
                secrets.insert(field.key.clone());
            }
        }
        let current = self.plugin_info(plugin_id)?;
        if current.revision != before.revision || !current.enabled {
            return Err(changed());
        }
        let saved = self.saved_plugin_configuration(plugin_id)?;
        if saved.revision != configuration_revision {
            return Err(changed());
        }
        secrets.extend(saved.secret_keys.iter().cloned());
        for key in &secrets {
            defaults.remove(key);
        }
        redact_inputs(&mut elements, &secrets);
        let schema_revision = hex::encode(Sha256::digest(serde_json::to_vec(&json!([
            before.revision,
            render_mode,
            elements,
            defaults,
            secrets
        ]))?));
        let schema = FormSchema {
            installation_revision: before.revision.clone(),
            revision: schema_revision.clone(),
            created_at: now(),
            render_mode: render_mode.clone(),
            defaults: defaults.clone(),
            fields,
            secrets: secrets.clone(),
        };
        let mut values = defaults;
        for (key, value) in &saved.values {
            values.insert(key.clone(), value.clone());
        }
        let present = secrets
            .iter()
            .map(|key| {
                (
                    key.clone(),
                    saved.credential.is_some() && saved.secret_keys.contains(key),
                )
            })
            .collect();
        for key in &secrets {
            values.remove(key);
        }
        if view == PluginUiView::Form {
            self.db.write_once(|tx| {
                let current = tx
                    .get::<Saved>("plugin_configurations", plugin_id)?
                    .unwrap_or_default();
                if current.revision != configuration_revision {
                    return Err(changed());
                }
                crate::db::write_document(tx, "plugin_ui_schemas", plugin_id, &schema)?;
                Ok(())
            })?;
        }
        Ok(PluginUiSnapshot {
            plugin_id: plugin_id.into(),
            installation_revision: before.revision,
            revision: saved.revision,
            schema_revision,
            view,
            render_mode,
            elements,
            model: serde_json::to_value(values)?,
            cols: dashboard_cols,
            secrets: present,
            unsupported: unsupported.into_iter().collect(),
        })
    }

    pub async fn save_plugin_ui(
        self: &Arc<Self>,
        update: PluginUiUpdate,
    ) -> Result<PluginUiSnapshot> {
        {
            let _guard = self.plugin_gate.write().await;
            let info = self.plugin_info(&update.plugin_id)?;
            let manifest = info.manifest.as_ref().ok_or_else(invalid)?;
            if !info.enabled
                || !dynamic_configuration(manifest)
                || info.revision != update.installation_revision
            {
                return Err(changed());
            }
            let schema: FormSchema = self
                .db
                .get("plugin_ui_schemas", &update.plugin_id)?
                .ok_or_else(changed)?;
            if schema.installation_revision != update.installation_revision
                || schema.revision != update.schema_revision
                || !chrono::DateTime::parse_from_rfc3339(&schema.created_at).is_ok_and(|created| {
                    chrono::Utc::now()
                        .signed_duration_since(created)
                        .num_minutes()
                        < 30
                })
            {
                return Err(changed());
            }
            let old = self.saved_plugin_configuration(&update.plugin_id)?;
            if schema.render_mode != "vuetify" {
                return Err(invalid());
            }
            if old.revision != update.revision {
                return Err(changed());
            }
            let values = model(&update.model)?;
            if values.keys().any(|key| {
                schema.secrets.contains(key)
                    || (!schema.defaults.contains_key(key)
                        && !schema.fields.contains_key(key)
                        && !old.values.contains_key(key))
            }) {
                return Err(invalid());
            }
            for (key, field) in &schema.fields {
                if !schema.secrets.contains(key)
                    && !validate_value(field, values.get(key).unwrap_or(&Value::Null))
                {
                    return Err(invalid());
                }
            }
            if update
                .secrets
                .keys()
                .any(|key| !schema.secrets.contains(key))
            {
                return Err(invalid());
            }
            let mut secrets = read_secrets(self, &old)?;
            secrets.retain(|key, _| schema.secrets.contains(key));
            for (key, value) in update.secrets {
                match value {
                    Some(value) if value.len() <= 1024 && !value.trim().is_empty() => {
                        secrets.insert(key, value);
                    }
                    None => {
                        secrets.remove(&key);
                    }
                    _ => return Err(invalid()),
                }
            }
            for (key, field) in &schema.fields {
                if schema.secrets.contains(key) && field.required && !secrets.contains_key(key) {
                    return Err(invalid());
                }
            }
            self.store_dynamic_plugin_configuration(
                &update.plugin_id,
                &update.revision,
                values,
                secrets,
            )?;
            self.close_plugin_session(&update.plugin_id).await;
        }
        self.plugin_ui(&update.plugin_id, PluginUiView::Form).await
    }

    fn store_dynamic_plugin_configuration(
        &self,
        plugin_id: &str,
        expected_revision: &str,
        values: BTreeMap<String, Value>,
        secrets: BTreeMap<String, String>,
    ) -> Result<Saved> {
        model(&serde_json::to_value(&values)?)?;
        let old = self.saved_plugin_configuration(plugin_id)?;
        if old.revision != expected_revision {
            return Err(changed());
        }
        let secret_json = serde_json::to_string(&secrets)?;
        if secret_json.len() > 2048 || secret_json.encode_utf16().count() > 1280 {
            return Err(invalid());
        }
        let revision = id();
        let credential =
            (!secrets.is_empty()).then(|| format!("plugin_credential:{plugin_id}:{revision}"));
        if let Some(key) = &credential {
            self.vault.set(key, &secret_json)?;
        }
        let saved = Saved {
            revision,
            values,
            secret_keys: secrets.keys().cloned().collect(),
            credential,
        };
        if let Err(error) = self.commit_plugin_configuration(plugin_id, expected_revision, &saved) {
            if let Some(key) = &saved.credential {
                let _ = self.vault.set(key, "");
            }
            return Err(error);
        }
        if let Some(key) = old.credential {
            let _ = self.vault.set(&key, "");
        }
        self.emit("plugins", "Plugin settings saved");
        Ok(saved)
    }

    /// Active session calls already hold a lifecycle lease. Do not reacquire
    /// its read lock here: a queued lifecycle writer would otherwise deadlock.
    pub(crate) fn plugin_configuration_from_session(&self, plugin_id: &str) -> Result<Value> {
        let info = self.plugin_info(plugin_id)?;
        let manifest = info.manifest.as_ref().ok_or_else(invalid)?;
        if !dynamic_configuration(manifest) {
            return serde_json::to_value(self.plugin_configuration_snapshot(plugin_id)?)
                .map_err(Into::into);
        }
        let saved = self.saved_plugin_configuration(plugin_id)?;
        let mut values = saved.values.clone();
        for field in &manifest.configuration {
            if field.kind != PluginConfigKind::Secret {
                if let Some(default) = &field.default_value {
                    values
                        .entry(field.key.clone())
                        .or_insert_with(|| default.clone());
                }
            }
        }
        let secret_keys: BTreeSet<_> = saved
            .secret_keys
            .iter()
            .cloned()
            .chain(
                manifest
                    .configuration
                    .iter()
                    .filter(|field| field.kind == PluginConfigKind::Secret)
                    .map(|field| field.key.clone()),
            )
            .collect();
        for key in &secret_keys {
            values.remove(key);
        }
        Ok(
            json!({"plugin_id":plugin_id,"installation_revision":info.revision,"revision":saved.revision,"values":values,"secret_fields":secret_keys,"secrets":saved.secret_keys.iter().map(|key| (key.clone(),true)).collect::<BTreeMap<_,_>>()}),
        )
    }

    pub(crate) fn save_plugin_configuration_from_session(
        &self,
        plugin_id: &str,
        arguments: &Value,
    ) -> Result<Value> {
        let info = self.plugin_info(plugin_id)?;
        let manifest = info.manifest.as_ref().ok_or_else(invalid)?;
        if !info.enabled {
            return Err(invalid());
        }
        let update = arguments.get("configuration").unwrap_or(arguments);
        if !dynamic_configuration(manifest) {
            let mut update: PluginConfigurationUpdate = serde_json::from_value(update.clone())?;
            update.plugin_id = plugin_id.into();
            return serde_json::to_value(self.save_plugin_configuration_inner(update)?)
                .map_err(Into::into);
        }
        if update.get("installation_revision").and_then(Value::as_str)
            != Some(info.revision.as_str())
        {
            return Err(changed());
        }
        let revision = update
            .get("revision")
            .and_then(Value::as_str)
            .ok_or_else(changed)?;
        let mut values = model(update.get("values").ok_or_else(invalid)?)?;
        let old = self.saved_plugin_configuration(plugin_id)?;
        if old.revision != revision {
            return Err(changed());
        }
        let schema: Option<FormSchema> = self.db.get("plugin_ui_schemas", plugin_id)?;
        let known_schema = schema
            .as_ref()
            .is_some_and(|schema| schema.installation_revision == info.revision);
        let mut secret_keys: BTreeSet<_> = old
            .secret_keys
            .iter()
            .cloned()
            .chain(
                manifest
                    .configuration
                    .iter()
                    .filter(|field| field.kind == PluginConfigKind::Secret)
                    .map(|field| field.key.clone()),
            )
            .chain(
                schema
                    .filter(|schema| schema.installation_revision == info.revision)
                    .into_iter()
                    .flat_map(|schema| schema.secrets),
            )
            .collect();
        if let Some(elements) = update.get("configuration_schema") {
            if serde_json::to_vec(elements)?.len() > MAX_DOCUMENT {
                return Err(invalid());
            }
            json_bound(elements, 0)?;
            visit(
                elements,
                0,
                &mut 0,
                &mut BTreeMap::new(),
                &mut secret_keys,
                &mut BTreeSet::new(),
            )?;
        } else if values
            .keys()
            .any(|key| !manifest.configuration.iter().any(|field| field.key == *key))
            && !known_schema
        {
            return Err(AppError::new("plugin_ui", "Call update_config through the compatibility base class or open this plugin's form before saving dynamic settings."));
        }
        let edits: BTreeMap<String, Option<String>> =
            serde_json::from_value(update.get("secrets").cloned().unwrap_or_else(|| json!({})))?;
        if edits.keys().any(|key| !secret_keys.contains(key)) {
            return Err(invalid());
        }
        let mut secrets = read_secrets(self, &old)?;
        for key in &secret_keys {
            if let Some(value) = values.remove(key) {
                match value {
                    Value::String(value) if !value.is_empty() && value.len() <= 1024 => {
                        secrets.insert(key.clone(), value);
                    }
                    Value::String(_) | Value::Null => {
                        secrets.remove(key);
                    }
                    _ => return Err(invalid()),
                }
            }
        }
        for (key, value) in edits {
            match value {
                Some(value) if !value.trim().is_empty() && value.len() <= 1024 => {
                    secrets.insert(key, value);
                }
                None => {
                    secrets.remove(&key);
                }
                _ => return Err(invalid()),
            }
        }
        self.store_dynamic_plugin_configuration(plugin_id, revision, values, secrets)?;
        self.plugin_configuration_from_session(plugin_id)
    }

    fn plugin_form_context(&self, manifest: &PluginManifest) -> Result<Value> {
        let saved = self.saved_plugin_configuration(&manifest.id)?;
        let mut values = saved.values.clone();
        for field in &manifest.configuration {
            if field.kind != PluginConfigKind::Secret {
                if let Some(value) = &field.default_value {
                    values
                        .entry(field.key.clone())
                        .or_insert_with(|| value.clone());
                }
            }
        }
        for (key, value) in read_secrets(self, &saved)? {
            values.insert(key, json!(value));
        }
        Ok(json!({"configuration":values,"language":self.settings()?.language}))
    }

    /// Invoke a `get_api()` route advertised by the live plugin session.
    /// PageRender events use `api`, `method`, and `params`.
    pub async fn invoke_plugin_api(self: &Arc<Self>, request: PluginApiInvoke) -> Result<Value> {
        let info = self.plugin_info(&request.id)?;
        if !info.enabled {
            return Err(AppError::new(
                "plugin_disabled",
                "Enable the plugin before calling its API.",
            ));
        }
        if !info
            .manifest
            .as_ref()
            .is_some_and(PluginManifest::uses_session)
        {
            return Err(AppError::new(
                "plugin_api",
                "Only session-hosted plugins expose declarative API routes.",
            ));
        }
        let path = normalize_plugin_api_path(&request.id, &request.api)?;
        let method = request.method.to_ascii_uppercase();
        if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "DELETE" | "PATCH") {
            return Err(AppError::new(
                "plugin_api",
                "Choose a supported plugin API method.",
            ));
        }
        let params = match request.params {
            Value::Null => json!({}),
            Value::Object(map) if map.len() <= 32 => {
                if serde_json::to_vec(&map)?.len() > 4096 {
                    return Err(AppError::new(
                        "plugin_api",
                        "Plugin API parameters exceed the size limit.",
                    ));
                }
                Value::Object(map)
            }
            _ => {
                return Err(AppError::new(
                    "plugin_api",
                    "Plugin API parameters must be a JSON object.",
                ))
            }
        };
        let routes = self
            .invoke_plugin(&request.id, "plugin.routes", json!({}))
            .await?;
        let routes = routes.as_array().ok_or_else(|| {
            AppError::new("plugin_api", "The plugin did not advertise API routes.")
        })?;
        let route = routes
            .iter()
            .find(|route| {
                route.get("path").and_then(Value::as_str) == Some(path.as_str())
                    && route_methods(route.get("methods").unwrap_or(&Value::Null))
                        .iter()
                        .any(|allowed| allowed == &method)
            })
            .ok_or_else(|| {
                AppError::new(
                    "plugin_api",
                    "The plugin API path or method is not advertised.",
                )
            })?;
        let handle = route
            .get("endpoint")
            .and_then(Value::as_str)
            .filter(|handle| !handle.is_empty() && handle.len() <= 256)
            .ok_or_else(|| {
                AppError::new(
                    "plugin_api",
                    "The plugin API route is missing a callable handle.",
                )
            })?;
        self.invoke_plugin(
            &request.id,
            "plugin.call",
            json!({"handle": handle, "args": [], "kwargs": params}),
        )
        .await
    }
}
