//! `mpc` is a client of the profile's persistent daemon.
use clap::{ArgGroup, Parser, Subcommand};
use moviepilot_core::{
    control::{self, Client, Response},
    operations, AppError, Result,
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
    /// Profile directory (defaults to /data in Docker or the local application data directory)
    #[arg(long, global = true, value_name = "PATH")]
    profile: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Interactively create the first administrator on the local daemon
    Init,
    /// Manage local accounts and access tokens
    Accounts {
        /// Read a JSON account request from a protected file or use - for stdin
        #[arg(long, value_name = "PATH")]
        input: PathBuf,
    },
    /// Start, inspect or explicitly stop the background daemon
    Daemon {
        #[command(subcommand)]
        command: DaemonCommand,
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

fn validate_request(request: &Value) -> Result<()> {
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
    operations::deserialize(name, request.get("args").unwrap_or(&json!({})))?;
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

async fn connect_daemon(profile: &Path, service_aware: bool) -> Result<Client> {
    let launch = LaunchSpec::installed()?;
    if service_aware {
        runtime::connect_or_start_default(profile, &launch)
            .await
            .map(|(_, client)| client)
    } else if let Some((machine, status)) = managed_profile(profile, false) {
        runtime::connect_service(&machine, status).await
    } else {
        runtime::connect_or_start(profile, &launch).await
    }
}

fn managed_profile(
    profile: &Path,
    service_aware: bool,
) -> Option<(PathBuf, runtime::service::ServiceStatus)> {
    runtime::installed_service().filter(|(machine, _)| service_aware || machine == profile)
}

async fn daemon_status(profile: &Path, service_aware: bool) -> Result<Value> {
    if let Some((machine, status)) = managed_profile(profile, service_aware) {
        if status == runtime::service::ServiceStatus::InstalledStopped {
            return Ok(json!({"state":"stopped","profile":machine,"mode":"service"}));
        }
        let mut result = serde_json::to_value(
            runtime::connect_service(&machine, status)
                .await?
                .status()
                .await?,
        )?;
        result["mode"] = json!("service");
        return Ok(result);
    }
    match Client::connect(profile) {
        Ok(client) => return Ok(serde_json::to_value(client.status().await?)?),
        Err(error) if error.code == "engine_unavailable" => {
            if control::is_running(profile).unwrap_or(false) {
                return Ok(json!({"state":"starting","profile":profile}));
            }
        }
        Err(error) => return Err(error),
    }
    Ok(json!({"state":"stopped","profile":profile}))
}

async fn daemon_stop(profile: &Path, service_aware: bool) -> Result<Value> {
    if managed_profile(profile, service_aware).is_some() {
        return Err(AppError::new(
            "service_managed",
            "Stop the MoviePilot service with the system service manager.",
        ));
    }
    let client = match Client::connect(profile) {
        Ok(client) => client,
        Err(error) if error.code == "engine_unavailable" => {
            return Ok(json!({"state":"stopped","profile":profile}))
        }
        Err(error) => return Err(error),
    };
    let status = client.stop(true).await?;
    drop(client);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    while control::is_running(profile)? {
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
    match arguments.command {
        Command::Init => {
            let client = connect_daemon(&profile_path(arguments.profile)?, service_aware).await?;
            if client.status().await?.state != "setup_required" {
                return Err(AppError::new(
                    "already_initialized",
                    "The initial administrator already exists or setup is unavailable.",
                ));
            }
            eprint!("Administrator username: ");
            std::io::stderr().flush()?;
            let mut username = String::new();
            std::io::stdin().read_line(&mut username)?;
            let password = zeroize::Zeroizing::new(rpassword::prompt_password("Password: ")?);
            let repeated =
                zeroize::Zeroizing::new(rpassword::prompt_password("Confirm password: ")?);
            if *password != *repeated {
                return Err(AppError::new(
                    "password_mismatch",
                    "The passwords do not match.",
                ));
            }
            let account = client
                .initialize(username.trim().to_owned(), password.to_string())
                .await?;
            Ok(serde_json::to_value(account)?)
        }
        Command::Accounts { input } => {
            let request = account_request(&input)?;
            connect_daemon(&profile_path(arguments.profile)?, service_aware)
                .await?
                .manage_accounts(request)
                .await
        }
        Command::Operations { filter } => {
            let filter = filter
                .map(|value| normalized(&value).to_lowercase())
                .unwrap_or_default();
            let operations: Vec<_> = operations::catalog()
                .iter()
                .filter(|operation| operation.name.contains(&filter))
                .map(|operation| {
                    json!({
                        "name": operation.name,
                        "description": operation.description,
                        "read_only": operation.read_only,
                        "mcp_exposed": operation.mcp_exposed,
                    })
                })
                .collect();
            Ok(json!({"operations":operations,"total":operations.len()}))
        }
        Command::Describe { operation } => {
            let name = normalized(&operation);
            let operation = operations::find(&name).ok_or_else(|| {
                AppError::new(
                    "operation_unknown",
                    "Unknown operation. Run mpc operations to list supported operations.",
                )
            })?;
            Ok(serde_json::to_value(operation)?)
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
            operations::deserialize(&name, &args)?;
            connect_daemon(&profile_path(arguments.profile)?, service_aware)
                .await?
                .execute(&json!({"type":name,"args":args}))
                .await
        }
        Command::Request { input } => {
            let request = input_json(&input)?;
            validate_request(&request)?;
            connect_daemon(&profile_path(arguments.profile)?, service_aware)
                .await?
                .execute(&request)
                .await
        }
        Command::Daemon { command } => {
            let profile = profile_path(arguments.profile)?;
            match command {
                DaemonCommand::Start => {
                    let mut status = serde_json::to_value(
                        connect_daemon(&profile, service_aware)
                            .await?
                            .status()
                            .await?,
                    )?;
                    let mode = if managed_profile(&profile, service_aware).is_some() {
                        "service"
                    } else {
                        "local"
                    };
                    status["mode"] = json!(mode);
                    Ok(status)
                }
                DaemonCommand::Status => daemon_status(&profile, service_aware).await,
                DaemonCommand::Stop => daemon_stop(&profile, service_aware).await,
            }
        }
    }
}

fn account_request(path: &Path) -> Result<moviepilot_core::accounts::AccountRequest> {
    let source: Box<dyn Read> = if path == Path::new("-") {
        Box::new(std::io::stdin())
    } else {
        Box::new(std::fs::File::open(path)?)
    };
    let mut bytes = zeroize::Zeroizing::new(Vec::new());
    source.take(128 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 128 * 1024 {
        return Err(AppError::new(
            "cli_arguments",
            "The account request exceeds 128 KiB.",
        ));
    }
    serde_json::from_slice(&bytes).map_err(|_| {
        AppError::new(
            "cli_arguments",
            "The account request does not match the expected JSON fields.",
        )
    })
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
