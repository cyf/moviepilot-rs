#[path = "daemon/mcp.rs"]
mod mcp;
mod recovery;
#[path = "daemon/vault.rs"]
mod vault;

use clap::{Parser, Subcommand};
use moviepilot_core::{control::Response, Result};
use moviepilot_runtime::{self as runtime, LaunchSpec};
use serde_json::{json, Value};
use std::{io::Write, path::PathBuf, process::ExitCode, time::Duration};

#[derive(Parser)]
#[command(version, about = "Run the MoviePilot daemon")]
struct Arguments {
    /// Profile directory (defaults to /data in Docker or the local application data directory)
    #[arg(long, global = true, value_name = "PATH")]
    profile: Option<PathBuf>,
    #[arg(long, hide = true)]
    service: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Initialize, migrate, rotate, back up or restore a stopped profile Vault
    Vault {
        #[command(subcommand)]
        command: vault::Command,
    },
    /// Inspect or restore a stopped profile database
    Recovery {
        #[command(subcommand)]
        command: recovery::Command,
    },
    /// Manage the privileged boot service
    Service {
        #[command(subcommand)]
        command: ServiceCommand,
    },
    /// Serve selected MoviePilot tools over MCP stdio
    Mcp {
        /// Operation names to expose, repeated or comma-separated
        #[arg(long, value_delimiter = ',', value_name = "OPERATION")]
        allow: Vec<String>,
    },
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

fn run(arguments: Arguments) -> Result<Value> {
    let service_aware = arguments.profile.is_none();
    match arguments.command {
        Some(Command::Vault { command }) => {
            let profile = arguments
                .profile
                .map_or_else(runtime::default_profile, Ok)?;
            vault::run(&profile, command)
        }
        Some(Command::Recovery { command }) => recovery::run(arguments.profile.as_deref(), command),
        Some(Command::Service { command }) => service_command(command),
        Some(Command::Mcp { allow }) => {
            let profile = arguments
                .profile
                .map_or_else(runtime::default_profile, Ok)?;
            run_async(mcp::run(&profile, &allow, service_aware)).map(|()| Value::Null)
        }
        None => {
            let profile = arguments
                .profile
                .map_or_else(runtime::default_profile, Ok)?;
            if arguments.service {
                runtime::service::run_windows_service(&profile)?;
            } else {
                run_async(runtime::serve(&profile))?;
            }
            Ok(json!({"state":"stopped"}))
        }
    }
}

fn run_async(task: impl std::future::Future<Output = Result<()>>) -> Result<()> {
    let executor = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(4 * 1024 * 1024)
        .build()?;
    let result = executor.block_on(task);
    executor.shutdown_timeout(Duration::from_secs(3));
    result
}

fn main() -> ExitCode {
    let arguments = Arguments::parse();
    let stdio = matches!(&arguments.command, Some(Command::Mcp { .. }));
    let result = run(arguments);
    if stdio {
        return match result {
            Ok(_) => ExitCode::SUCCESS,
            Err(error) => {
                if error.code == "mcp_tool" {
                    eprintln!("mcp_tool: Requested tool is unavailable.");
                    return ExitCode::from(2);
                }
                eprintln!("MoviePilot MCP could not start or complete its request.");
                ExitCode::from(2)
            }
        };
    }
    let response = Response::from_result(result);
    let mut stdout = std::io::stdout().lock();
    if serde_json::to_writer(&mut stdout, &response).is_err()
        || stdout.write_all(b"\n").is_err()
        || !response.ok
    {
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}
