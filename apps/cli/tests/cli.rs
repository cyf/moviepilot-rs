use serde_json::{json, Value};
use std::{
    io::Write,
    process::{Child, Command, Output, Stdio},
    time::Duration,
};

trait BoundedOutput {
    fn bounded_output(self) -> Output;
}
impl BoundedOutput for Child {
    fn bounded_output(mut self) -> Output {
        fn reader<R: std::io::Read + Send + 'static>(
            pipe: Option<R>,
        ) -> std::sync::mpsc::Receiver<std::io::Result<Vec<u8>>> {
            let (sender, receiver) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let result = match pipe {
                    Some(mut pipe) => pipe.read_to_end(&mut bytes).map(|_| bytes),
                    None => Ok(bytes),
                };
                let _ = sender.send(result);
            });
            receiver
        }
        let stdout = reader(self.stdout.take());
        let stderr = reader(self.stderr.take());
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(status) = self.try_wait().unwrap() {
                break status;
            }
            if std::time::Instant::now() >= deadline {
                let _ = self.kill();
                let _ = self.wait();
                panic!("CLI process {} exceeded its 30-second deadline", self.id());
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let stdout = stdout
            .recv_timeout(Duration::from_secs(5))
            .expect("CLI exited but stdout remained open in another process")
            .unwrap();
        let stderr = stderr
            .recv_timeout(Duration::from_secs(5))
            .expect("CLI exited but stderr remained open in another process")
            .unwrap();
        Output {
            status,
            stdout,
            stderr,
        }
    }
}
trait CapturedOutput {
    fn captured_output(&mut self) -> Output;
}
impl CapturedOutput for Command {
    fn captured_output(&mut self) -> Output {
        self.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
            .bounded_output()
    }
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mpc"))
}

fn daemon() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mpd"))
}

fn output(args: &[&str]) -> Output {
    cli().args(args).captured_output()
}

#[test]
fn cli_and_daemon_accept_only_their_own_commands() {
    for args in [
        &["serve"][..],
        &["daemon", "run"],
        &["daemon", "service"],
        &["mcp"],
    ] {
        assert!(!output(args).status.success(), "{args:?}");
    }
    for command in ["recovery", "call", "daemon"] {
        assert!(!daemon().arg(command).captured_output().status.success());
    }
}

#[test]
fn cli_recovery_requires_an_absolute_profile_and_confirmation() {
    for args in [
        &["recovery", "list"][..],
        &["--profile", "relative", "recovery", "list"],
    ] {
        assert_eq!(
            envelope(output(args))["error"]["code"],
            "recovery_arguments"
        );
    }
    let profile = tempfile::tempdir().unwrap();
    for args in [&["restore", "id"][..], &["recover", "--rollback"]] {
        let result = cli()
            .arg("--profile")
            .arg(profile.path())
            .arg("recovery")
            .args(args)
            .captured_output();
        assert_eq!(envelope(result)["error"]["code"], "restore_confirmation");
    }
    assert!(std::fs::read_dir(profile.path()).unwrap().next().is_none());
}

#[test]
fn cli_restores_a_snapshot_without_starting_the_daemon() {
    let host = Host::start();
    let command = |args: &[&str]| {
        envelope(
            cli()
                .arg("--profile")
                .arg(host.root.path())
                .args(args)
                .captured_output(),
        )
    };
    assert_eq!(host.call("start_database_backup", json!({}))["ok"], true);
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    let name = loop {
        let state = host.call("database_backup_state", json!({}));
        if let Some(name) = state["data"]["last_result"]["artifact"]["name"].as_str() {
            break name.to_owned();
        }
        assert!(std::time::Instant::now() < deadline, "{state}");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(command(&["daemon", "stop"])["data"]["state"], "stopped");
    assert_eq!(
        command(&["recovery", "list"])["data"]["items"][0]["name"],
        name
    );
    let preview = command(&["recovery", "preview", &name]);
    let review = preview["data"]["id"].as_str().expect("snapshot review ID");
    let restore = command(&["recovery", "restore", review, "--confirm-offline"]);
    assert_eq!(restore["data"]["state"], "restored", "{restore}");
    assert_eq!(command(&["daemon", "status"])["data"]["state"], "stopped");
}

fn available_port() -> u16 {
    std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn envelope(output: Output) -> Value {
    let result: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
        panic!(
            "CLI did not return JSON: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    assert_eq!(output.status.success(), result["ok"] == true, "{result}");
    result
}

struct Host {
    child: Child,
    root: tempfile::TempDir,
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = cli()
            .arg("--profile")
            .arg(self.root.path())
            .args(["daemon", "stop"])
            .captured_output();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Host {
    fn start() -> Self {
        let root = tempfile::tempdir().unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_mpd"))
            .arg("--profile")
            .arg(root.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut host = Self { child, root };
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let status = envelope(
                cli()
                    .arg("--profile")
                    .arg(host.root.path())
                    .args(["daemon", "status"])
                    .captured_output(),
            );
            if status["data"]["state"] == "running" {
                assert_eq!(status["data"]["pid"], host.child.id());
                break;
            }
            if host.child.try_wait().unwrap().is_some() || std::time::Instant::now() >= deadline {
                let _ = host.child.kill();
                let failure = host.child.wait_with_output_for_fixture();
                panic!("Headless engine did not start: {failure}");
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        host
    }
    fn call(&self, operation: &str, args: Value) -> Value {
        let mut child = cli()
            .arg("--profile")
            .arg(self.root.path())
            .args(["call", operation, "--input", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(serde_json::to_string(&args).unwrap().as_bytes())
            .unwrap();
        envelope(child.bounded_output())
    }
}

// Capture stderr after termination without moving Child out of its owning guard.
trait FixtureChild {
    fn wait_with_output_for_fixture(&mut self) -> String;
}
impl FixtureChild for Child {
    fn wait_with_output_for_fixture(&mut self) -> String {
        let _ = self.wait();
        let mut text = String::new();
        if let Some(mut stderr) = self.stderr.take() {
            let _ = std::io::Read::read_to_string(&mut stderr, &mut text);
        }
        text
    }
}

#[test]
fn help_version_catalog_and_schema_do_not_start_or_open_a_profile() {
    let root = tempfile::tempdir().unwrap();
    let help = output(&["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("mpc"));
    assert!(output(&["--version"]).status.success());
    let operations = envelope(
        cli()
            .arg("--profile")
            .arg(root.path())
            .args(["operations", "music-recording"])
            .captured_output(),
    );
    assert!(operations["data"]["total"].as_u64().unwrap() > 0);
    let schema = envelope(output(&["describe", "save-settings"]));
    assert_eq!(schema["data"]["name"], "save_settings");
    assert!(schema["data"]["input_schema"]["properties"]["settings"].is_object());
    assert_eq!(
        envelope(output(&["describe", "unknown"]))["error"]["code"],
        "operation_unknown"
    );
    assert!(!root.path().join("moviepilot.db").exists());
}

#[test]
fn cli_connects_to_one_headless_engine_reads_writes_and_preserves_void_success() {
    let host = Host::start();
    let mut settings = host.call("get_settings", json!({}))["data"].clone();
    settings["language"] = json!("zh-Hans");
    let saved = host.call("save-settings", json!({"settings":settings}));
    assert_eq!(saved, json!({"ok":true,"data":null}));
    assert_eq!(
        host.call("get_settings", json!({}))["data"]["language"],
        "zh-Hans"
    );
    let second = envelope(
        daemon()
            .arg("--profile")
            .arg(host.root.path())
            .captured_output(),
    );
    assert_eq!(second["error"]["code"], "engine_running");
    assert_eq!(
        host.call("get_settings", json!({}))["data"]["language"],
        "zh-Hans"
    );
    let request_file = host.root.path().join("request.json");
    std::fs::write(&request_file, r#"{"type":"get_settings"}"#).unwrap();
    let request = envelope(
        cli()
            .arg("--profile")
            .arg(host.root.path())
            .args(["request", "--input"])
            .arg(request_file)
            .captured_output(),
    );
    assert_eq!(request["data"]["language"], "zh-Hans");
    assert_eq!(
        host.call("music_recording_subscriptions", json!({}))["data"],
        json!([])
    );
    assert_eq!(
        host.call("get_settings", json!({"secret":"never-echo-this"}))["error"]["code"],
        "operation_arguments"
    );
}

#[test]
fn media_server_availability_uses_the_shared_read_operation() {
    let host = Host::start();
    let result = host.call(
        "server_media_availability",
        json!({
            "request": {
                "media": {
                    "provider": "tmdb",
                    "id": 42,
                    "kind": "tv",
                    "title": "CLI Show",
                    "original_title": "CLI Show",
                    "year": "2026",
                    "overview": "",
                    "poster": null,
                    "backdrop": null,
                    "rating": 8.0
                },
                "season": 1
            }
        }),
    );
    assert_eq!(result["data"], json!([]));
}

#[test]
fn remote_cli_uses_the_same_api_port_and_token_as_mcp() {
    let host = Host::start();
    let initial = host.call("mcp_state", json!({}))["data"].clone();
    let rotated = host.call(
        "rotate_mcp_token",
        json!({"revision":initial["config"]["revision"]}),
    );
    let token = rotated["data"]["token"].as_str().unwrap().to_owned();
    let mut config = rotated["data"]["state"]["config"].clone();
    config["enabled"] = json!(true);
    config["bind_address"] = json!("127.0.0.1");
    config["port"] = json!(available_port());
    let state = host.call("save_mcp_config", json!({"config":config}))["data"].clone();
    assert_eq!(state["running"], true, "{state}");
    let api = state["api_endpoint"].as_str().unwrap();
    let mcp = state["endpoint"].as_str().unwrap();
    let port = |value: &str| {
        value
            .rsplit(':')
            .next()
            .unwrap()
            .split('/')
            .next()
            .unwrap()
            .to_owned()
    };
    assert_eq!(port(api), port(mcp));

    let status = envelope(
        cli()
            .env("MOVIEPILOT_SERVER_TOKEN", &token)
            .args(["--server", api, "daemon", "status"])
            .captured_output(),
    );
    assert_eq!(status["data"]["mode"], "remote");
    assert_eq!(status["data"]["state"], "running");

    let operations = envelope(
        cli()
            .env("MOVIEPILOT_SERVER_TOKEN", &token)
            .args(["--server", api, "operations", "music-recording"])
            .captured_output(),
    );
    assert!(operations["data"]["total"].as_u64().unwrap() > 0);
    assert!(operations["data"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .all(|operation| {
            operation["name"]
                .as_str()
                .is_some_and(|name| name.contains("music_recording"))
        }));
    let described = envelope(
        cli()
            .env("MOVIEPILOT_SERVER_TOKEN", &token)
            .args(["--server", api, "describe", "save-settings"])
            .captured_output(),
    );
    assert_eq!(described["data"]["name"], "save_settings");
    assert!(described["data"]["input_schema"]["properties"]
        .get("settings")
        .is_some());

    let settings = envelope(
        cli()
            .env("MOVIEPILOT_SERVER_TOKEN", &token)
            .args(["--server", api, "call", "get_settings"])
            .captured_output(),
    );
    assert_eq!(settings["data"]["language"], "en");

    let stop = envelope(
        cli()
            .env("MOVIEPILOT_SERVER_TOKEN", &token)
            .args(["--server", api, "daemon", "stop"])
            .captured_output(),
    );
    assert_eq!(stop["error"]["code"], "remote_managed");
}

#[test]
fn invalid_json_and_unavailable_engine_are_structured_without_leaking_input() {
    let root = tempfile::tempdir().unwrap();
    let unavailable = envelope(
        cli()
            .arg("--profile")
            .arg(root.path())
            .args(["daemon", "status"])
            .captured_output(),
    );
    assert_eq!(unavailable["data"]["state"], "stopped");
    let invalid = envelope(output(&[
        "call",
        "save_settings",
        "--args",
        "{credential-secret",
    ]));
    assert_eq!(invalid["error"]["code"], "cli_json");
    assert!(!invalid.to_string().contains("credential-secret"));
    assert!(!root.path().join("moviepilot.db").exists());
}

#[test]
fn stdio_mcp_initializes_lists_selected_tools_executes_and_recovers_from_bad_json() {
    let mut host = Host::start();
    let subscription: moviepilot_core::models::Subscription = serde_json::from_value(json!({
        "id":"movie:123","media":{"id":123,"kind":"movie","title":"CLI Fixture","original_title":"CLI Fixture","year":"2026","overview":"","poster":null,"backdrop":null,"rating":0.0},
        "query":"CLI Fixture","min_seeders":0,"required":"","excluded":"","enabled":false,"last_run":null
    })).unwrap();
    assert_eq!(
        host.call("save_subscription", json!({"subscription":subscription}))["ok"],
        true
    );
    assert_eq!(
        host.call("subscriptions", json!({}))["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let mut child = daemon()
        .arg("--profile")
        .arg(host.root.path())
        .args(["mcp", "--allow", "subscriptions,delete_subscription,jobs"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let messages = [
        "{invalid-json".to_owned(),
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"mpc fixture","version":"1"}}}).to_string(),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string(),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}).to_string(),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"mpc_delete_subscription","arguments":{"id":"movie:123"}}}).to_string(),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"mpc_subscriptions","arguments":{}}}).to_string(),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"mpc_save_subscription","arguments":{}}}).to_string(),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"mpc_delete_subscription","arguments":{"password":"do-not-echo"}}}).to_string(),
    ];
    {
        let mut stdin = child.stdin.take().unwrap();
        for message in messages {
            writeln!(stdin, "{message}").unwrap();
        }
    }
    let output = child.bounded_output();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let responses: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).expect("stdout must only contain JSON-RPC messages"))
        .collect();
    assert_eq!(responses.len(), 7, "{responses:?}");
    assert_eq!(responses[0]["error"]["code"], -32700);
    assert_eq!(responses[1]["result"]["protocolVersion"], "2025-11-25");
    let tools = responses[2]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 3);
    assert!(tools
        .iter()
        .any(|tool| tool["name"] == "mpc_delete_subscription"));
    if responses[3]["result"]["isError"] != false {
        let status = host.child.try_wait().unwrap();
        let _ = host.child.kill();
        let diagnostics = host.child.wait_with_output_for_fixture();
        panic!(
            "MCP action failed: {}; host status: {status:?}; host stderr: {diagnostics}",
            responses[3]
        );
    }
    assert_eq!(
        responses[3]["result"]["structuredContent"]["data"],
        Value::Null
    );
    assert_eq!(
        responses[4]["result"]["structuredContent"]["data"],
        json!([])
    );
    assert!(responses[5].get("error").is_some());
    assert_eq!(responses[6]["result"]["isError"], true);
    assert!(!responses[6].to_string().contains("do-not-echo"));
    assert_eq!(host.call("subscriptions", json!({}))["data"], json!([]));
    let history = host.call("service_tool_history", json!({}))["data"].clone();
    assert!(history
        .as_array()
        .unwrap()
        .iter()
        .any(|call| call["tool"] == "mpc_delete_subscription"));
    assert!(!history.to_string().contains("do-not-echo"));
}

struct DaemonFixture {
    root: tempfile::TempDir,
}
impl DaemonFixture {
    fn new() -> Self {
        Self {
            root: tempfile::tempdir().unwrap(),
        }
    }
    fn command(&self, args: &[&str]) -> Value {
        envelope(
            cli()
                .arg("--profile")
                .arg(self.root.path())
                .args(args)
                .captured_output(),
        )
    }
}
impl Drop for DaemonFixture {
    fn drop(&mut self) {
        let _ = cli()
            .arg("--profile")
            .arg(self.root.path())
            .args(["daemon", "stop"])
            .captured_output();
    }
}

#[test]
fn on_demand_daemon_survives_cli_and_mcp_exit_and_only_explicit_stop_ends_it() {
    let fixture = DaemonFixture::new();
    assert_eq!(
        fixture.command(&["daemon", "status"])["data"]["state"],
        "stopped"
    );
    assert!(!fixture.root.path().join("moviepilot.db").exists());
    assert_eq!(fixture.command(&["call", "get_settings"])["ok"], true);
    let first = fixture.command(&["daemon", "status"])["data"].clone();
    assert_eq!(first["state"], "running");
    assert_ne!(first["pid"].as_u64().unwrap(), std::process::id() as u64);
    assert_eq!(
        fixture.command(&["daemon", "start"])["data"]["instance"],
        first["instance"]
    );
    let mut child = daemon()
        .arg("--profile")
        .arg(fixture.root.path())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(),"{}",json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"daemon survival","version":"1"}}})).unwrap();
    let completed = child.bounded_output();
    assert!(
        completed.status.success(),
        "{}",
        String::from_utf8_lossy(&completed.stderr)
    );
    let initialized: Value = serde_json::from_slice(&completed.stdout).unwrap();
    assert_eq!(initialized["id"], 1);
    assert_eq!(
        fixture.command(&["daemon", "status"])["data"]["instance"],
        first["instance"]
    );
    let mut settings = fixture.command(&["call", "get_settings"])["data"].clone();
    settings["language"] = json!("zh-Hans");
    let request = fixture.root.path().join("save.json");
    std::fs::write(
        &request,
        serde_json::to_vec(&json!({"type":"save_settings","args":{"settings":settings}})).unwrap(),
    )
    .unwrap();
    assert_eq!(
        envelope(
            cli()
                .arg("--profile")
                .arg(fixture.root.path())
                .args(["request", "--input"])
                .arg(&request)
                .captured_output()
        )["data"],
        Value::Null
    );
    assert_eq!(
        fixture.command(&["daemon", "stop"])["data"]["state"],
        "stopped"
    );
    assert!(!fixture.root.path().join("run/control.json").exists());
    assert_eq!(
        fixture.command(&["daemon", "status"])["data"]["state"],
        "stopped"
    );
    // A new client launches a fresh daemon and reads the same durable profile.
    assert_eq!(
        fixture.command(&["call", "get_settings"])["data"]["language"],
        "zh-Hans"
    );
    let second = fixture.command(&["daemon", "status"])["data"].clone();
    assert_ne!(second["instance"], first["instance"]);
}

#[test]
fn simultaneous_daemon_start_clients_converge_on_one_engine_instance() {
    let fixture = DaemonFixture::new();
    let mut clients: Vec<_> = (0..4)
        .map(|_| {
            cli()
                .arg("--profile")
                .arg(fixture.root.path())
                .args(["daemon", "start"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let mut statuses = Vec::new();
    for client in clients.drain(..) {
        statuses.push(envelope(client.bounded_output())["data"].clone());
    }
    assert!(statuses.iter().all(|status| status["state"] == "running"));
    assert!(statuses
        .iter()
        .all(|status| status["instance"] == statuses[0]["instance"]
            && status["pid"] == statuses[0]["pid"]));
    assert_eq!(fixture.command(&["call", "dashboard"])["ok"], true);
}

#[test]
fn an_mcp_client_can_launch_the_daemon_without_a_gui_or_prior_cli_call() {
    let fixture = DaemonFixture::new();
    let mut child = daemon()
        .arg("--profile")
        .arg(fixture.root.path())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(),"{}",json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"standalone MCP fixture","version":"1"}}})).unwrap();
    let result = child.bounded_output();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        fixture.command(&["daemon", "status"])["data"]["state"],
        "running"
    );
}

#[test]
fn daemon_startup_failure_is_reported_before_dispatch_and_can_be_repaired() {
    let fixture = DaemonFixture::new();
    let logs = fixture.root.path().join("logs");
    std::fs::write(&logs, "fixture-invalid-log-directory").unwrap();
    let failed = fixture.command(&["call", "get_settings"]);
    assert_eq!(failed["error"]["code"], "daemon_logging");
    assert!(!failed.to_string().contains("fixture-invalid-log-directory"));
    assert!(!fixture.root.path().join("moviepilot.db").exists());
    assert_eq!(
        fixture.command(&["daemon", "status"])["data"]["state"],
        "stopped"
    );
    std::fs::remove_file(logs).unwrap();
    assert_eq!(
        fixture.command(&["daemon", "start"])["data"]["state"],
        "running"
    );
    assert_eq!(fixture.command(&["call", "get_settings"])["ok"], true);
}

#[test]
fn service_status_reports_a_typed_state_without_touching_a_profile_or_changing_registration() {
    let root = tempfile::tempdir().unwrap();
    let status = envelope(
        cli()
            .arg("--profile")
            .arg(root.path())
            .args(["service", "status"])
            .captured_output(),
    );
    let state = status["data"]["status"]
        .as_str()
        .unwrap_or_else(|| panic!("{status}"));
    assert!(
        [
            "not_installed",
            "installed_stopped",
            "installed_running",
            "pending_approval",
            "unsupported",
            "unknown",
        ]
        .contains(&state),
        "{status}"
    );
    assert!(["windows", "linux", "macos", "other"]
        .contains(&status["data"]["platform"].as_str().unwrap()));
    assert!(!root.path().join("moviepilot.db").exists());
    let install_help = output(&["service", "install", "--help"]);
    assert!(install_help.status.success());
    assert!(String::from_utf8_lossy(&install_help.stdout).contains("--high-priority"));
    let uninstall_help = output(&["service", "uninstall", "--help"]);
    assert!(uninstall_help.status.success());
}

#[test]
fn stopping_the_daemon_cancels_a_durable_workflow_without_replaying_it_on_restart() {
    use moviepilot_core::models::{Workflow, WorkflowAction, WorkflowJoin, WorkflowNode};
    let fixture = DaemonFixture::new();
    let workflow = Workflow {
        id: "daemon-drain".into(),
        name: "Daemon drain fixture".into(),
        enabled: true,
        max_workers: Some(2),
        nodes: vec![WorkflowNode {
            id: "wait".into(),
            name: "Wait".into(),
            action: WorkflowAction::Wait { seconds: 30 },
            join: WorkflowJoin::All,
            fail_policy: None,
            timing: None,
            max_attempts: 1,
            retry_delay_seconds: 0,
            concurrency_key: Some("serial-waits".into()),
            when: String::new(),
            inputs: Default::default(),
        }],
        ..Default::default()
    };
    let arguments = json!({"workflow":workflow}).to_string();
    assert_eq!(
        fixture.command(&["call", "save_workflow", "--args", &arguments])["ok"],
        true
    );
    let run = fixture.command(&[
        "call",
        "start_workflow",
        "--args",
        r#"{"id":"daemon-drain"}"#,
    ])["data"]
        .clone();
    assert_eq!(run["definition"]["max_workers"], 2);
    assert_eq!(
        run["definition"]["nodes"][0]["concurrency_key"],
        "serial-waits"
    );
    let arguments = json!({"id":run["id"]}).to_string();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let active = fixture.command(&["call", "workflow_run", "--args", &arguments]);
        if active["data"]["nodes"][0]["state"] == "running" {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Workflow did not enter its wait action: {active}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let stopped_at = std::time::Instant::now();
    assert_eq!(
        fixture.command(&["daemon", "stop"])["data"]["state"],
        "stopped"
    );
    assert!(stopped_at.elapsed() < Duration::from_secs(10));
    let recovered =
        fixture.command(&["call", "workflow_run", "--args", &arguments])["data"].clone();
    assert!(
        matches!(
            recovered["state"].as_str(),
            Some("cancelled" | "interrupted")
        ),
        "{recovered}"
    );
    assert_eq!(recovered["nodes"][0]["attempts"], 1);
    assert_eq!(recovered["resumes"], 0);
}
