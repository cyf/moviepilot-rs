//! `mpc` is a client of the profile's persistent daemon.
mod recovery;

use clap::{ArgGroup, Parser, Subcommand};
use moviepilot_core::{
    control::{self, Client, Response},
    operations,
    remote::{RemoteClient, RemoteStatus},
    AppError, Result,
};
use moviepilot_runtime::{self as runtime, LaunchSpec};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(
    name = "mpc",
    version,
    about = "Control MoviePilot from the command line",
    long_about = "Control the same persistent daemon used by MoviePilot Desktop and MCP. Commands start the daemon on demand; it keeps running when clients close. Discover commands with `mpc operations` and `mpc describe NAME`. External actions are never automatically replayed."
)]
struct Arguments {
    /// Profile directory (defaults to MoviePilot Desktop's application data directory)
    #[arg(long, global = true, value_name = "PATH")]
    profile: Option<PathBuf>,
    /// Remote MoviePilot server base URL or /api endpoint
    #[arg(long, global = true, value_name = "URL")]
    server: Option<String>,
    /// Remote API bearer token; defaults to MOVIEPILOT_SERVER_TOKEN
    #[arg(long, global = true, value_name = "TOKEN")]
    token: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start, inspect or explicitly stop the background daemon
    Daemon {
        #[command(subcommand)]
        command: DaemonCommand,
    },
    /// Register, inspect or remove the privileged boot service for the machine profile
    Service {
        #[command(subcommand)]
        command: ServiceCommand,
    },
    /// List shared GUI/CLI/MCP operations, optionally matching part of a name
    Operations { filter: Option<String> },
    /// Print the argument schema and metadata for an operation
    Describe { operation: String },
    /// Execute an operation against the running engine
    #[command(group(ArgGroup::new("arguments").args(["args", "input"]).multiple(false)))]
    Call {
        operation: String,
        /// JSON object of operation arguments (prefer --input - for credentials)
        #[arg(long, value_name = "JSON")]
        args: Option<String>,
        /// Read operation arguments from a UTF-8 JSON file; - reads stdin
        #[arg(long, value_name = "PATH")]
        input: Option<PathBuf>,
    },
    /// Execute a full typed command object {"type":"...","args":{...}}
    Request {
        /// UTF-8 JSON file containing the command; - reads stdin
        #[arg(long, value_name = "PATH")]
        input: PathBuf,
    },
    /// Inspect or restore a stopped profile's database
    Recovery {
        #[command(subcommand)]
        command: recovery::Command,
    },
}

#[derive(Subcommand)]
enum DaemonCommand {
    /// Start the detached daemon, or connect to an already running instance
    Start,
    /// Show daemon status without starting it
    Status,
    /// Stop the daemon and its automation (clients never stop it implicitly)
    Stop,
}

#[derive(Subcommand)]
enum ServiceCommand {
    /// Show boot service registration without starting anything or changing the machine
    Status,
    /// Register and start the boot service for the machine profile (elevates through the operating system when required)
    Install {
        /// Give the service high scheduler and I/O priority where the platform supports it
        #[arg(long)]
        high_priority: bool,
    },
    /// Stop and remove the boot service registration (elevates through the operating system when required)
    Uninstall,
}

fn profile_path(explicit: Option<PathBuf>) -> Result<PathBuf> {
    match explicit {
        Some(path) => Ok(path),
        None => runtime::default_profile(),
    }
}

fn normalized(name: &str) -> String {
    name.replace('-', "_")
}

fn input_json(path: &Path) -> Result<Value> {
    let mut bytes = Vec::new();
    if path == Path::new("-") {
        std::io::stdin()
            .take(control::MAX_REQUEST_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
    } else {
        std::fs::File::open(path)?
            .take(control::MAX_REQUEST_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
    }
    parse_json(&bytes)
}

fn parse_json(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > control::MAX_REQUEST_BYTES {
        return Err(AppError::new(
            "control_input_limit",
            "The command exceeds the 16 MiB input limit.",
        ));
    }
    serde_json::from_slice(bytes).map_err(|_| AppError::new("cli_json", "Input must contain one valid UTF-8 JSON value. Use mpc describe NAME for the argument schema."))
}

fn validate_request(request: &Value, local_catalog: bool) -> Result<()> {
    let object = request.as_object().ok_or_else(|| {
        AppError::new(
            "cli_arguments",
            "A command must be an object with type and optional args.",
        )
    })?;
    if object.keys().any(|key| key != "type" && key != "args") {
        return Err(AppError::new(
            "cli_arguments",
            "A command accepts only type and args.",
        ));
    }
    let name = request["type"]
        .as_str()
        .ok_or_else(|| AppError::new("cli_arguments", "A command type is required."))?;
    if local_catalog {
        operations::deserialize(name, request.get("args").unwrap_or(&json!({})))?;
    }
    Ok(())
}

fn print_result(result: Result<Value>) -> i32 {
    let failed = result.is_err();
    let mut out = std::io::stdout().lock();
    if serde_json::to_writer(&mut out, &Response::from_result(result)).is_err()
        || out.write_all(b"\n").is_err()
    {
        return 2;
    }
    if failed {
        2
    } else {
        0
    }
}

fn service_command(command: ServiceCommand) -> Result<Value> {
    use moviepilot_runtime::service;
    let mut report = json!({
        "platform": service::detect_platform(),
        "init_system": service::detect_init_system(),
        "machine_profile": service::machine_profile().ok(),
    });
    match command {
        ServiceCommand::Status => report["status"] = json!(service::status()),
        ServiceCommand::Install { high_priority } => {
            let mut launch = LaunchSpec::installed()?;
            if cfg!(windows) {
                launch.args.push("--service".into());
            }
            let spec = service::ServiceSpec::from_launch(
                &launch,
                service::machine_profile()?,
                high_priority,
            );
            let definition = service::definition(service::detect_init_system(), &spec)?;
            let elevated = service::is_elevated();
            let status = service::install(&definition, elevated)?;
            report["elevated"] = json!(elevated);
            report["high_priority"] = json!(high_priority);
            report["definition"] = json!(definition);
            report["status"] = json!(status);
        }
        ServiceCommand::Uninstall => {
            let elevated = service::is_elevated();
            let status = service::uninstall(elevated)?;
            report["elevated"] = json!(elevated);
            report["status"] = json!(status);
        }
    }
    Ok(report)
}

async fn connect_daemon(profile: &Path, service_aware: bool) -> Result<Client> {
    let launch = LaunchSpec::installed()?;
    if service_aware {
        runtime::connect_or_start_default(profile, &launch)
            .await
            .map(|(_, client)| client)
    } else {
        runtime::connect_or_start(profile, &launch).await
    }
}

fn remote_options(
    server: Option<String>,
    token: Option<String>,
) -> Result<Option<(String, String)>> {
    let Some(server) = server else {
        if token.is_some() {
            return Err(AppError::new(
                "cli_arguments",
                "Use --server with --token, or set MOVIEPILOT_SERVER_TOKEN.",
            ));
        }
        return Ok(None);
    };
    let token = token
        .or_else(|| std::env::var("MOVIEPILOT_SERVER_TOKEN").ok())
        .ok_or_else(|| {
            AppError::new(
                "remote_credentials",
                "Provide the remote API/MCP token with --token or MOVIEPILOT_SERVER_TOKEN.",
            )
        })?;
    Ok(Some((server, token)))
}

async fn connect_client(
    profile: &Path,
    service_aware: bool,
    remote: Option<&(String, String)>,
) -> Result<ClientConnection> {
    match remote {
        Some((endpoint, token)) => Ok(ClientConnection::Remote(
            RemoteClient::connect(endpoint, token).await?,
        )),
        None => Ok(ClientConnection::Local(
            connect_daemon(profile, service_aware).await?,
        )),
    }
}

enum ClientConnection {
    Local(Client),
    Remote(RemoteClient),
}

impl ClientConnection {
    async fn execute(&self, command: &Value) -> Result<Value> {
        match self {
            Self::Local(client) => client.execute(command).await,
            Self::Remote(client) => client.execute(command).await,
        }
    }
}

async fn remote_status(remote: &(String, String)) -> Result<Value> {
    let client = RemoteClient::connect(&remote.0, &remote.1).await?;
    let RemoteStatus {
        state,
        version,
        instance,
    } = client.status().await?;
    Ok(json!({
        "state": state,
        "version": version,
        "instance": instance,
        "mode": "remote",
        "endpoint": client.endpoint(),
    }))
}

async fn remote_operations(remote: &(String, String)) -> Result<Value> {
    let client = RemoteClient::connect(&remote.0, &remote.1).await?;
    let catalog = client.operations().await?;
    Ok(json!({
        "operations": catalog.operations,
        "total": catalog.total,
    }))
}

fn client_profiles(profile: &Path, service_aware: bool) -> Vec<PathBuf> {
    let mut profiles = Vec::new();
    if service_aware {
        if let Some(machine) = runtime::running_service_profile() {
            if machine != profile {
                profiles.push(machine);
            }
        }
    }
    profiles.push(profile.to_path_buf());
    profiles
}

async fn daemon_status(profile: &Path, service_aware: bool) -> Result<Value> {
    for candidate in client_profiles(profile, service_aware) {
        match Client::connect(&candidate) {
            Ok(client) => return Ok(serde_json::to_value(client.status().await?)?),
            Err(error) if error.code == "engine_unavailable" => {
                if control::is_running(&candidate).unwrap_or(false) {
                    return Ok(json!({"state":"starting","profile":candidate}));
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(json!({"state":"stopped","profile":profile}))
}

async fn daemon_stop(profile: &Path, service_aware: bool) -> Result<Value> {
    let mut selected = None;
    for candidate in client_profiles(profile, service_aware) {
        match Client::connect(&candidate) {
            Ok(client) => {
                selected = Some((candidate, client));
                break;
            }
            Err(error) if error.code == "engine_unavailable" => {}
            Err(error) => return Err(error),
        }
    }
    let Some((profile, client)) = selected else {
        return Ok(json!({"state":"stopped","profile":profile}));
    };
    let status = client.stop(true).await?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    while control::is_running(&profile)? {
        if tokio::time::Instant::now() >= deadline {
            return Err(AppError::new("daemon_stopping","The daemon accepted the stop request and is still draining work. Inspect daemon status before starting it again."));
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    Ok(
        json!({"state":"stopped","pid":status.pid,"version":status.version,"instance":status.instance}),
    )
}

async fn run(arguments: Arguments) -> Result<Value> {
    let service_aware = arguments.profile.is_none();
    let remote = remote_options(arguments.server, arguments.token)?;
    let local_only = || {
        if remote.is_some() {
            Err(AppError::new(
                "remote_server_mode",
                "Run boot service and recovery commands on the host that owns the profile.",
            ))
        } else {
            Ok(())
        }
    };
    match arguments.command {
        Command::Operations { filter } => {
            let filter = filter
                .map(|value| normalized(&value).to_lowercase())
                .unwrap_or_default();
            let catalog = if let Some(remote) = remote.as_ref() {
                remote_operations(remote).await?["operations"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            } else {
                operations::catalog().iter().map(|operation| json!({"name":operation.name,"description":operation.description,"read_only":operation.read_only,"mcp_exposed":operation.mcp_exposed})).collect()
            };
            let operations: Vec<_> = catalog
                .into_iter()
                .filter(|operation| {
                    operation["name"]
                        .as_str()
                        .is_some_and(|name| name.contains(&filter))
                })
                .map(|operation| {
                    json!({
                        "name": operation["name"],
                        "description": operation["description"],
                        "read_only": operation["read_only"],
                        "mcp_exposed": operation["mcp_exposed"],
                    })
                })
                .collect();
            Ok(json!({"operations":operations,"total":operations.len()}))
        }
        Command::Describe { operation } => {
            let name = normalized(&operation);
            if let Some(remote) = remote.as_ref() {
                let catalog = remote_operations(remote).await?;
                catalog["operations"]
                    .as_array()
                    .and_then(|operations| {
                        operations
                            .iter()
                            .find(|operation| operation["name"] == name)
                    })
                    .cloned()
                    .ok_or_else(|| {
                        AppError::new(
                            "operation_unknown",
                            "Unknown operation. Run mpc operations to list supported operations.",
                        )
                    })
            } else {
                let operation = operations::find(&name).ok_or_else(|| {
                    AppError::new(
                        "operation_unknown",
                        "Unknown operation. Run mpc operations to list supported operations.",
                    )
                })?;
                Ok(serde_json::to_value(operation)?)
            }
        }
        Command::Call {
            operation,
            args,
            input,
        } => {
            let name = normalized(&operation);
            let args = match (args, input) {
                (Some(args), None) => parse_json(args.as_bytes())?,
                (None, Some(path)) => input_json(&path)?,
                (None, None) => json!({}),
                _ => return Err(AppError::new("cli_arguments", "Choose --args or --input.")),
            };
            if remote.is_none() {
                operations::deserialize(&name, &args)?;
            }
            connect_client(
                &profile_path(arguments.profile)?,
                service_aware,
                remote.as_ref(),
            )
            .await?
            .execute(&json!({"type":name,"args":args}))
            .await
        }
        Command::Request { input } => {
            let request = input_json(&input)?;
            validate_request(&request, remote.is_none())?;
            connect_client(
                &profile_path(arguments.profile)?,
                service_aware,
                remote.as_ref(),
            )
            .await?
            .execute(&request)
            .await
        }
        Command::Recovery { command } => {
            local_only()?;
            recovery::run(arguments.profile.as_deref(), command)
        }
        Command::Service {
            command: ServiceCommand::Status,
        } if remote.is_some() => Ok(json!({
            "mode": "remote",
            "status": remote_status(remote.as_ref().expect("remote options")).await?,
        })),
        Command::Service { command } => {
            local_only()?;
            service_command(command)
        }
        Command::Daemon { command } => {
            let profile = profile_path(arguments.profile)?;
            match command {
                DaemonCommand::Start if remote.is_some() => {
                    remote_status(remote.as_ref().expect("remote options")).await
                }
                DaemonCommand::Start => {
                    let mut status = serde_json::to_value(
                        connect_daemon(&profile, service_aware)
                            .await?
                            .status()
                            .await?,
                    )?;
                    status["mode"] = json!("local");
                    Ok(status)
                }
                DaemonCommand::Status if remote.is_some() => {
                    remote_status(remote.as_ref().expect("remote options")).await
                }
                DaemonCommand::Status => daemon_status(&profile, service_aware).await,
                DaemonCommand::Stop if remote.is_some() => Err(AppError::new(
                    "remote_managed",
                    "A remote server manages its own daemon lifecycle. Stop it on the remote host.",
                )),
                DaemonCommand::Stop => daemon_stop(&profile, service_aware).await,
            }
        }
    }
}

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(4 * 1024 * 1024)
        .build()
        .expect("MoviePilot CLI runtime");
    runtime.block_on(run_main());
    runtime.shutdown_timeout(std::time::Duration::from_secs(3));
}

async fn run_main() {
    let arguments = Arguments::parse();
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();
    std::process::exit(print_result(run(arguments).await));
}
