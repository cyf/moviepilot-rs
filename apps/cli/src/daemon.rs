#[path = "daemon/mcp.rs"]
mod mcp;

use clap::{Parser, Subcommand};
use moviepilot_core::{control::Response, Result};
use moviepilot_runtime as runtime;
use serde_json::json;
use std::{io::Write, path::PathBuf, process::ExitCode, time::Duration};

#[derive(Parser)]
#[command(version, about = "Run the MoviePilot daemon")]
struct Arguments {
    #[arg(long, global = true, value_name = "PATH")]
    profile: Option<PathBuf>,
    #[arg(long, hide = true)]
    service: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Serve selected MoviePilot tools over MCP stdio
    Mcp {
        /// Operation names to expose, repeated or comma-separated
        #[arg(long, value_delimiter = ',', value_name = "OPERATION")]
        allow: Vec<String>,
    },
}

fn run(arguments: Arguments) -> Result<()> {
    let service_aware = arguments.profile.is_none();
    let profile = arguments
        .profile
        .map_or_else(runtime::default_profile, Ok)?;
    if arguments.service && arguments.command.is_none() {
        return runtime::service::run_windows_service(&profile);
    }
    let executor = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(4 * 1024 * 1024)
        .build()?;
    let result = match arguments.command {
        Some(Command::Mcp { allow }) => {
            executor.block_on(mcp::run(&profile, &allow, service_aware))
        }
        None => executor.block_on(runtime::serve(&profile)),
    };
    executor.shutdown_timeout(Duration::from_secs(3));
    result
}

fn main() -> ExitCode {
    let arguments = Arguments::parse();
    let stdio = arguments.command.is_some();
    let result = run(arguments);
    if stdio {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{}: {}", error.code, error.message);
                ExitCode::from(2)
            }
        };
    }
    let response = Response::from_result(result.map(|()| json!({"state":"stopped"})));
    let mut stdout = std::io::stdout().lock();
    if serde_json::to_writer(&mut stdout, &response).is_err()
        || stdout.write_all(b"\n").is_err()
        || !response.ok
    {
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}
