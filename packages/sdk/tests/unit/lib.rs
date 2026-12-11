use super::*;
#[test]
fn event_parameters_preserve_identity_unicode_and_snapshots_and_reject_invalid_events() {
    let params = json!({"delivery_id":"delivery-1","event":{"sequence":4,"kind":"files_organized","subject_id":"plan-1","title":"影视","created_at":"2026-10-21T10:00:00Z"},"data":{"organization":{"entries":[{"destination":"媒体/影视.mkv"}]}}});
    let event = PluginEventRequest::from_params(params.clone()).unwrap();
    assert_eq!(event.delivery_id, "delivery-1");
    assert_eq!(event.event.kind, PluginEventKind::FilesOrganized);
    let mut refreshed = params.clone();
    refreshed["event"]["kind"] = json!("site_refreshed");
    refreshed["data"] = json!({"site":{"id":"42","name":"影迷"},"refresh":{"observed_at":"2026-10-24T10:00:00Z","batch":false}});
    let site_event = PluginEventRequest::from_params(refreshed).unwrap();
    assert_eq!(site_event.event.kind, PluginEventKind::SiteRefreshed);
    assert_eq!(site_event.data["site"]["name"], "影迷");
    assert_eq!(
        event.data["organization"]["entries"][0]["destination"],
        "媒体/影视.mkv"
    );
    for change in [
        json!({"delivery_id":""}),
        json!({"event":{"kind":"unknown"}}),
        json!({"data":null}),
    ] {
        let mut invalid = params.clone();
        for (key, value) in change.as_object().unwrap() {
            invalid[key] = value.clone();
        }
        assert_eq!(
            PluginEventRequest::from_params(invalid).unwrap_err().code,
            -32602
        );
    }
}
#[test]
fn configuration_context_is_optional_typed_and_separate_from_parameters() {
    let mut output = Vec::new();
    let request = json!({"jsonrpc":"2.0","id":1,"method":"check","params":{"input":1},"context":{"language":"zh-Hans","configuration":{"token":"private","enabled":true,"count":3}}});
    serve_io_with_context(
        request.to_string().as_bytes(),
        &mut output,
        &["check"],
        |_, params, context| {
            assert_eq!(context.language, "zh-Hans");
            assert_eq!(context.configuration["token"], "private");
            assert!(!format!("{context:?}").contains("private"));
            assert_eq!(context.configuration["count"], 3);
            Ok(params)
        },
    )
    .unwrap();
    let response: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(response["result"], json!({"input":1}));
    assert!(!String::from_utf8(output).unwrap().contains("private"));
    for context in [
        json!(null),
        json!({"configuration":[],"language":"en"}),
        json!({"configuration":{},"language":"invalid"}),
    ] {
        let request = json!({"jsonrpc":"2.0","id":1,"method":"check","context":context});
        let mut output = Vec::new();
        serve_io_with_context(
            request.to_string().as_bytes(),
            &mut output,
            &["check"],
            |_, _, _| panic!("Invalid context reached handler"),
        )
        .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&output).unwrap()["error"]["code"],
            -32600
        );
    }
    let mut output = Vec::new();
    serve_io_with_context(
        br#"{"jsonrpc":"2.0","id":1,"method":"check"}"#.as_slice(),
        &mut output,
        &["check"],
        |_, _, ctx| {
            assert_eq!(ctx.language, "en");
            assert!(ctx.configuration.is_empty());
            Ok(Value::Null)
        },
    )
    .unwrap();
}

#[test]
fn typed_configuration_values_are_optional_and_exact() {
    let context = PluginContext {
        configuration: serde_json::from_value(json!({
            "enabled": true,
            "attempts": 3,
            "greeting": "你好"
        }))
        .unwrap(),
        language: "zh-Hans".into(),
    };
    assert_eq!(
        context.configuration_value::<bool>("enabled").unwrap(),
        Some(true)
    );
    assert_eq!(
        context.configuration_value::<u32>("attempts").unwrap(),
        Some(3)
    );
    assert_eq!(
        context.configuration_value::<String>("missing").unwrap(),
        None
    );
    assert_eq!(
        context
            .configuration_value::<u32>("greeting")
            .unwrap_err()
            .code,
        -32602
    );
}
#[test]
fn real_protocol_preserves_json_values_and_rejects_unknown_or_invalid_calls() {
    for params in [Value::Null, json!({"text":"简体中文","list":[1,true,null]})] {
        let request = json!({"jsonrpc":"2.0","id":1,"method":"example.echo","params":params});
        let mut out = Vec::new();
        serve_io(
            request.to_string().as_bytes(),
            &mut out,
            &["example.echo"],
            |_, value| Ok(value),
        )
        .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&out).unwrap(),
            json!({"jsonrpc":"2.0","id":1,"result":params})
        );
    }
    for input in [
        "{",
        r#"{"jsonrpc":"2.0","id":1,"method":"unknown"}"#,
        r#"{"jsonrpc":"1.0","id":1,"method":"example.echo"}"#,
    ] {
        let mut out = Vec::new();
        serve_io(input.as_bytes(), &mut out, &["example.echo"], |_, _| {
            panic!("Invalid input reached handler")
        })
        .unwrap();
        assert!(serde_json::from_slice::<Value>(&out)
            .unwrap()
            .get("error")
            .is_some());
    }
}
#[test]
fn oversized_input_and_output_are_protocol_errors() {
    let mut out = Vec::new();
    serve_io(
        vec![b' '; 66_561].as_slice(),
        &mut out,
        &[],
        |_, _| panic!(),
    )
    .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&out).unwrap()["error"]["code"],
        -32600
    );
    out.clear();
    serve_io(
        br#"{"jsonrpc":"2.0","id":1,"method":"echo"}"#.as_slice(),
        &mut out,
        &["echo"],
        |_, _| Ok(json!("x".repeat(1_048_576))),
    )
    .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&out).unwrap()["error"]["code"],
        -32000
    );
}
