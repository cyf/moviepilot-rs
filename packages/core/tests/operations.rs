use moviepilot_core::{
    commands::{CommandRequest, CommandResults},
    operations::{catalog, deserialize, find},
};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use ts_rs::TS;

fn example(schema: &Value, root: &Value) -> Value {
    if let Some(reference) = schema["$ref"].as_str() {
        return example(
            &root["$defs"][reference.strip_prefix("#/$defs/").unwrap()],
            root,
        );
    }
    if let Some(choices) = schema["anyOf"].as_array() {
        return example(&choices[0], root);
    }
    if let Some(value) = schema.get("const") {
        return value.clone();
    }
    match schema["type"].as_str() {
        Some("string") => json!(""),
        Some("number") => json!(0),
        Some("boolean") => json!(false),
        Some("array") => json!([]),
        Some("object") => {
            let required = schema["required"].as_array().cloned().unwrap_or_default();
            Value::Object(
                required
                    .iter()
                    .map(|name| {
                        let name = name.as_str().unwrap();
                        (name.into(), example(&schema["properties"][name], root))
                    })
                    .collect::<Map<_, _>>(),
            )
        }
        _ => Value::Null,
    }
}

#[test]
fn generated_catalog_covers_every_typed_command_and_deserializes_its_structural_example() {
    let config = ts_rs::Config::default();
    let declaration = CommandRequest::decl(&config);
    let tags = Regex::new(r#""type": "([a-z][a-z0-9_]*)""#).unwrap();
    let names: HashSet<_> = tags
        .captures_iter(&declaration)
        .map(|capture| capture[1].to_owned())
        .collect();
    assert!(names.len() > 250);
    assert_eq!(names.len(), catalog().len());
    let results = CommandResults::decl(&config);
    let mut previous = "";
    for operation in catalog() {
        assert!(previous < operation.name.as_str(), "sorted unique catalog");
        previous = &operation.name;
        assert!(names.contains(&operation.name), "{}", operation.name);
        assert!(results.contains(&format!(" {}:", operation.name)));
        assert_eq!(operation.input_schema["type"], "object");
        assert_eq!(operation.input_schema["additionalProperties"], false);
        let args = example(&operation.input_schema, &operation.input_schema);
        deserialize(&operation.name, &args)
            .unwrap_or_else(|error| panic!("{}: {}\n{args}", operation.name, error));
    }
}

#[test]
fn unit_and_typed_commands_share_strict_argument_validation() {
    assert!(matches!(
        deserialize("dashboard", &json!({})).unwrap(),
        CommandRequest::Dashboard
    ));
    assert!(matches!(
        deserialize("music_recording_subscription_progress", &json!({"id":"recording"})).unwrap(),
        CommandRequest::MusicRecordingSubscriptionProgress { id } if id == "recording"
    ));
    // Option fields accept missing or explicit null, exactly as serde does.
    for args in [
        json!({"target_id":"target"}),
        json!({"target_id":"target", "query":null, "policy":null}),
    ] {
        assert!(deserialize("search_music_resources", &args).is_ok());
    }
    for (name, args) in [
        ("dashboard", json!({"unexpected":true})),
        ("dashboard", json!(null)),
        ("dashboard", json!([])),
        ("music_processing_tasks", json!({})),
        ("music_processing_tasks", json!({"page":1.5})),
        ("music_processing_tasks", json!({"page":-1})),
        ("music_processing_tasks", json!({"page":4294967296u64})),
        ("music_processing_tasks", json!({"page":"1"})),
        (
            "search_music_resources",
            json!({"target_id":"target", "query":false}),
        ),
    ] {
        let error = deserialize(name, &args).unwrap_err();
        assert_eq!(error.code, "operation_arguments", "{name}: {args}");
    }
    assert_eq!(
        deserialize("not_a_command", &json!({})).unwrap_err().code,
        "operation_unknown"
    );
}

#[test]
fn nested_unknown_fields_tagged_unions_and_map_values_are_validated() {
    let operation = find("save_workflow").unwrap();
    let mut args = example(&operation.input_schema, &operation.input_schema);
    assert!(deserialize(&operation.name, &args).is_ok());
    args["workflow"]["unexpected"] = json!("credential-secret");
    let error = deserialize(&operation.name, &args).unwrap_err();
    assert_eq!(error.code, "operation_arguments");
    assert!(!error.message.contains("credential-secret"));

    let operation = find("save_plugin_configuration").unwrap();
    let mut args = example(&operation.input_schema, &operation.input_schema);
    args["configuration"]["values"] =
        json!({"name":"value", "enabled":true, "count":2, "empty":null});
    assert!(deserialize(&operation.name, &args).is_ok());
    args["configuration"]["values"] = json!({"unexpected_nested_object":{"value":1}});
    assert_eq!(
        deserialize(&operation.name, &args).unwrap_err().code,
        "operation_arguments"
    );

    let workflow = &find("save_workflow").unwrap().input_schema["$defs"]["WorkflowAction"];
    assert!(workflow["anyOf"].as_array().unwrap().len() > 10);
    assert!(workflow["anyOf"].as_array().unwrap().iter().all(|variant| {
        variant["additionalProperties"] == false
            && variant["properties"]["kind"]["const"].is_string()
    }));
}

#[test]
fn new_operations_default_to_actions_and_credential_administration_stays_local() {
    for operation in catalog() {
        if [
            "save_",
            "delete_",
            "run_",
            "start_",
            "execute_",
            "confirm_",
            "reconcile_",
        ]
        .iter()
        .any(|prefix| operation.name.starts_with(prefix))
        {
            assert!(!operation.read_only, "{}", operation.name);
        }
    }
    for name in [
        "rotate_mcp_token",
        "save_mcp_config",
        "test_mcp_server",
        "set_secret",
        "save_settings",
        "reset_plugin_configuration",
        "save_intake_source",
        "delete_intake_source",
        "save_mcp_client",
        "save_model_provider",
        "save_site",
        "create_agent_session",
        "send_agent_message",
        "review_agent_tool",
        "service_tools",
        "call_service_tool",
    ] {
        assert!(!find(name).unwrap().mcp_exposed, "{name}");
    }
    assert!(find("music_recording_subscriptions").unwrap().mcp_exposed);
    assert!(find("submit_recording_resource").unwrap().mcp_exposed);
    assert!(find("dashboard").unwrap().read_only);
    assert!(find("get_settings").unwrap().read_only);
    assert!(!find("search_resources").unwrap().read_only);
}

#[test]
fn serde_defaults_match_gui_requests_at_command_and_nested_model_boundaries() {
    let config = json!({
        "id":"provider", "revision":"revision", "name":"Model", "enabled":true,
        "protocol":"openai_chat", "base_url":"https://example.invalid", "model":"model",
        "credential_required":false, "max_output_tokens":100,
    });
    let mut settings = serde_json::to_value(moviepilot_core::models::Settings::initial()).unwrap();
    settings["naming"] = json!({});
    for name in [
        "recognition_words",
        "hue",
        "musicbrainz_url",
        "downloader_kind",
    ] {
        settings.as_object_mut().unwrap().remove(name);
    }
    for (name, args) in [
        ("preview_music_tagging", json!({"destination_ids":[]})),
        ("save_mcp_config", json!({"config":{"port":44000}})),
        ("save_model_provider", json!({"config":config})),
        ("browse", json!({"request":{"filters":{}}})),
        ("save_release_rule_catalog", json!({"catalog":{}})),
        ("save_settings", json!({"settings":settings})),
    ] {
        let gui: CommandRequest = serde_json::from_value(json!({"type":name,"args":args})).unwrap();
        let cli = deserialize(name, &args).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(format!("{gui:?}"), format!("{cli:?}"), "{name}");
    }
    let CommandRequest::PreviewMusicTagging {
        text_policy,
        cover_policy,
        ..
    } = deserialize("preview_music_tagging", &json!({"destination_ids":[]})).unwrap()
    else {
        panic!("tagging request")
    };
    assert_eq!(format!("{text_policy:?}"), "MissingOnly");
    assert_eq!(format!("{cover_policy:?}"), "MissingOnly");

    let tagging = &find("preview_music_tagging").unwrap().input_schema;
    assert_eq!(tagging["required"], json!(["destination_ids"]));
    let mcp = &find("save_mcp_config").unwrap().input_schema["$defs"]["McpConfig"];
    assert_eq!(mcp["required"], json!([]));
    let filters = &find("browse").unwrap().input_schema["$defs"]["BrowseFilters"];
    assert_eq!(filters["required"], json!([]));
    let naming = &find("save_settings").unwrap().input_schema["$defs"]["NamingRules"];
    assert_eq!(naming["required"], json!([]));
    let model = &find("save_model_provider").unwrap().input_schema["$defs"]["ModelConfig"];
    assert!(!model["required"]
        .as_array()
        .unwrap()
        .contains(&json!("stream")));
}
