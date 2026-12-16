use clap::{ArgGroup, Subcommand};
use moviepilot_core::{
    backups::offline::{self, RecoveryDecision},
    AppError, Result,
};
use serde_json::Value;
use std::path::Path;

#[derive(Subcommand)]
pub enum Command {
    /// List database snapshots
    List {
        #[arg(default_value_t = 1)]
        page: u32,
    },
    /// Verify a snapshot
    Verify { snapshot: String },
    /// Preview a snapshot restore
    Preview { snapshot: String },
    /// Restore a reviewed snapshot
    Restore {
        review_id: String,
        #[arg(long)]
        confirm_offline: bool,
    },
    /// Inspect an interrupted restore
    Status,
    /// Finish or roll back an interrupted restore
    #[command(group(ArgGroup::new("decision").args(["finish", "rollback"]).required(true)))]
    Recover {
        #[arg(long)]
        finish: bool,
        #[arg(long)]
        rollback: bool,
        #[arg(long)]
        confirm_offline: bool,
    },
}

pub fn run(profile: Option<&Path>, command: Command) -> Result<Value> {
    let docker_profile = if profile.is_none() {
        moviepilot_runtime::docker_profile()
    } else {
        None
    };
    let profile = profile
        .or(docker_profile.as_deref())
        .filter(|path| path.is_absolute())
        .ok_or_else(|| {
            AppError::new(
                "recovery_arguments",
                "Provide the absolute profile path with --profile.",
            )
        })?;
    fn value(result: Result<impl serde::Serialize>) -> Result<Value> {
        Ok(serde_json::to_value(result?)?)
    }
    match command {
        Command::List { page } => value(offline::list(profile, page)),
        Command::Verify { snapshot } => value(offline::verify_backup(profile, &snapshot)),
        Command::Preview { snapshot } => value(offline::preview(profile, &snapshot)),
        Command::Restore {
            review_id,
            confirm_offline,
        } => value(offline::restore(profile, &review_id, confirm_offline)),
        Command::Status => value(offline::status(profile)),
        Command::Recover {
            finish,
            confirm_offline,
            ..
        } => {
            let decision = if finish {
                RecoveryDecision::Finish
            } else {
                RecoveryDecision::Rollback
            };
            value(offline::recover(profile, decision, confirm_offline))
        }
    }
}
