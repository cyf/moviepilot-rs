//! Privileged service registration for system installers.

use clap::Parser;
use moviepilot_core::{control::Response, AppError, Result};
use moviepilot_runtime::{service, LaunchSpec};
use serde_json::{json, Value};
use std::process::ExitCode;

#[derive(Parser)]
#[command(version)]
enum Command {
    Install,
    PrepareUpgrade,
    Uninstall,
    Status,
}

fn run(command: Command) -> Result<Value> {
    let profile = service::machine_profile()?;
    let init = service::detect_init_system();
    if matches!(command, Command::Status) {
        return Ok(json!({
            "platform": service::detect_platform(),
            "init_system": init,
            "machine_profile": profile,
            "status": service::status(),
        }));
    }
    let mut launch = LaunchSpec::installed()?;
    launch.args.push("--service".into());
    let spec = service::ServiceSpec::from_launch(&launch, profile, false);
    let status = match command {
        Command::Install => {
            if !launch.executable.is_file() {
                return Err(AppError::new(
                    "daemon_executable",
                    "The installer must place mpd beside the service installation helper.",
                ));
            }
            let definition = service::definition(init, &spec)?;
            service::provision_account()?;
            service::install(&definition)?
        }
        Command::Uninstall => service::uninstall(&spec)?,
        Command::PrepareUpgrade => {
            service::prepare_upgrade(&spec)?;
            service::status()
        }
        Command::Status => service::status(),
    };
    Ok(json!({"status":status}))
}

fn main() -> ExitCode {
    let response = Response::from_result(run(Command::parse()));
    match serde_json::to_string(&response) {
        Ok(result) if response.ok => {
            println!("{result}");
            ExitCode::SUCCESS
        }
        Ok(result) => {
            eprintln!("{result}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
