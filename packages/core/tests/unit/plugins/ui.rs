use super::VisibilityExpr;
use serde_json::{Map, Value};

fn js_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number
            .as_f64()
            .is_some_and(|value| value != 0.0 && !value.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn eval_visibility(expr: &VisibilityExpr, model: &Map<String, Value>) -> bool {
    match expr {
        VisibilityExpr::Key(key) => model.get(key).is_some_and(js_truthy),
        VisibilityExpr::Not(inner) => !eval_visibility(inner, model),
        VisibilityExpr::And(left, right) => {
            eval_visibility(left, model) && eval_visibility(right, model)
        }
        VisibilityExpr::Or(left, right) => {
            eval_visibility(left, model) || eval_visibility(right, model)
        }
    }
}
use super::{
    declarative_events, declarative_visibility, normalize_plugin_api_path, parse_visibility, visit,
};
use crate::Engine;
use serde_json::json;
use std::{
    collections::BTreeMap,
    collections::BTreeSet,
    future::{poll_fn, Future},
    task::Poll,
    time::Duration,
};

#[test]
fn component_names_normalize_and_style_tokens_are_sanitized() {
    assert_eq!(super::normalize_component("VTextField"), "v-text-field");
    assert_eq!(super::normalize_component("VRadioGroup"), "v-radio-group");
    assert_eq!(super::normalize_component("v-img"), "v-img");
    assert!(super::supported("v-progress-linear"));
    assert!(super::supported(&super::normalize_component("VImg")));
    assert!(super::sanitize_style_prop(
        &json!({"color":"primary","margin-top":"8px"})
    ));
    assert!(super::sanitize_style_prop(&json!(
        "color: #abc; padding: 0.5rem"
    )));
    assert!(!super::sanitize_style_prop(
        &json!({"background":"url(https://evil.example)"})
    ));
    assert!(!super::sanitize_style_prop(&json!(
        "color: expression(alert(1))"
    )));
    assert!(super::sanitize_class_prop(&json!("text-primary mt-2")));
    assert!(!super::sanitize_class_prop(&json!("evil<script>")));

    let mut fields = BTreeMap::new();
    let mut secrets = BTreeSet::new();
    let mut unsupported = BTreeSet::new();
    visit(
        &json!({
            "component": "VProgressLinear",
            "props": {
                "model": "progress",
                "style": {"width": "100%", "color": "var(--accent)"},
                "class": "text-primary pa-2"
            }
        }),
        0,
        &mut 0,
        &mut fields,
        &mut secrets,
        &mut unsupported,
    )
    .unwrap();
    assert_eq!(fields["progress"].kind, "number");
    assert!(!unsupported.contains("style"));
    assert!(!unsupported.contains("class"));
    assert!(!unsupported.contains("VProgressLinear"));

    unsupported.clear();
    visit(
        &json!({
            "component": "v-sheet",
            "props": {"style": {"background":"url(javascript:alert(1))"}, "class": "onclick-hack"}
        }),
        0,
        &mut 0,
        &mut fields,
        &mut secrets,
        &mut unsupported,
    )
    .unwrap();
    assert!(unsupported.contains("style"));
    assert!(unsupported.contains("class"));
}

#[test]
fn page_events_require_literal_api_paths_and_normalize_plugin_prefixes() {
    assert!(declarative_events(&json!({
        "click": {"api":"plugin/dynamic_ui/save","method":"POST","params":{}}
    })));
    assert!(!declarative_events(&json!({
        "click": {"api":"plugin/dynamic_ui/save","method":"POST","params":"nope"}
    })));
    assert!(!declarative_events(&json!({
        "click": {"api":"{{model.path}}","method":"GET"}
    })));
    assert_eq!(
        normalize_plugin_api_path("dynamic_ui", "plugin/dynamic_ui/save").unwrap(),
        "/save"
    );
    assert_eq!(
        normalize_plugin_api_path("dynamic_ui", "/api/v1/plugin/dynamic_ui/history").unwrap(),
        "/history"
    );
    assert_eq!(
        normalize_plugin_api_path("dynamic_ui", "/save").unwrap(),
        "/save"
    );
}

#[test]
fn card_slots_are_visited_for_fields_and_unknown_names_are_reported() {
    let mut fields = BTreeMap::new();
    let mut secrets = BTreeSet::new();
    let mut unsupported = BTreeSet::new();
    visit(
        &json!({
            "component": "v-card",
            "slots": {
                "title": [{"component": "span", "text": "Title"}],
                "text": [{
                    "component": "v-text-field",
                    "props": {"model": "slot_name", "label": "Name", "required": true}
                }],
                "footer": [{"component": "span", "text": "ignored name"}]
            }
        }),
        0,
        &mut 0,
        &mut fields,
        &mut secrets,
        &mut unsupported,
    )
    .unwrap();
    assert!(fields.contains_key("slot_name"));
    assert!(unsupported.contains("slots:footer"));
    assert!(!unsupported.contains("slots:title"));
}

#[test]
fn show_and_v_show_accept_literal_keys_and_bounded_boolean_predicates() {
    assert!(declarative_visibility(&json!("enabled")));
    assert!(declarative_visibility(&json!("enable_detail")));
    assert!(declarative_visibility(&json!("enabled && other")));
    assert!(declarative_visibility(&json!("(a || b) && !c")));
    assert!(!declarative_visibility(&json!("{{enabled}}")));
    assert!(!declarative_visibility(&json!("a.b")));
    assert!(!declarative_visibility(&json!("a == b")));
    assert!(!declarative_visibility(&json!("fn()")));
    assert!(!declarative_visibility(&json!(true)));
    assert!(!declarative_visibility(&json!(null)));

    let expr = parse_visibility("(a || b) && !c").unwrap();
    assert!(eval_visibility(
        &expr,
        json!({"a": false, "b": true, "c": false})
            .as_object()
            .unwrap()
    ));
    assert!(!eval_visibility(
        &expr,
        json!({"a": true, "b": true, "c": true})
            .as_object()
            .unwrap()
    ));
    assert!(!eval_visibility(
        &parse_visibility("enabled").unwrap(),
        json!({"enabled": false}).as_object().unwrap()
    ));

    let mut fields = BTreeMap::new();
    let mut secrets = BTreeSet::new();
    let mut unsupported = BTreeSet::new();
    visit(
        &json!({
            "component": "v-text-field",
            "props": {"model": "detail", "show": "enabled && advanced", "v-show": "!hidden"}
        }),
        0,
        &mut 0,
        &mut fields,
        &mut secrets,
        &mut unsupported,
    )
    .unwrap();
    assert!(!unsupported.contains("show"));
    assert!(!unsupported.contains("v-show"));
    assert_eq!(fields["detail"].kind, "string");

    unsupported.clear();
    fields.clear();
    visit(
        &json!({
            "component": "v-text-field",
            "props": {"model": "detail", "show": "a == b", "v-show": "{{enabled}}"}
        }),
        0,
        &mut 0,
        &mut fields,
        &mut secrets,
        &mut unsupported,
    )
    .unwrap();
    assert!(unsupported.contains("show"));
    assert!(unsupported.contains("v-show"));
}

#[tokio::test]
async fn queued_forms_cannot_exhaust_execution_permits_needed_by_background_initialization() {
    let profile = tempfile::tempdir().unwrap();
    let engine = Engine::open(profile.path()).unwrap();
    // A daemon initializer owns the initialization permit before invoking
    // its plugin. Four UI requests then arrive and wait for initialization.
    let initializing = engine.plugin_initialization_gate.acquire().await.unwrap();
    let mut forms = (0..4)
        .map(|_| Box::pin(engine.plugin_ui("not_installed", super::PluginUiView::Form)))
        .collect::<Vec<_>>();
    for form in &mut forms {
        poll_fn(|context| {
            assert!(form.as_mut().poll(context).is_pending());
            Poll::Ready(())
        })
        .await;
    }
    let execution = tokio::time::timeout(
        Duration::from_secs(1),
        engine.plugin_execution_gate.acquire(),
    )
    .await
    .expect("queued forms deadlocked background initialization")
    .unwrap();
    drop(initializing);
    drop(execution);
    for form in forms {
        assert!(form.await.is_err());
    }
}
