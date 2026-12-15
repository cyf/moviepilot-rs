use clap::Subcommand;
use moviepilot_core::{control::RuntimeLease, vault::ProfileVault, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Subcommand)]
pub enum Command {
    /// Create an empty Vault using the configured master key
    Init,
    /// Migrate a Vault created by an earlier MoviePilot version
    Migrate,
    /// Rotate the Vault to a new master key
    Rotate {
        #[arg(long, value_name = "PATH")]
        new_key_file: PathBuf,
    },
    /// Verify and copy the encrypted Vault to a new file
    Backup {
        #[arg(value_name = "PATH")]
        destination: PathBuf,
    },
    /// Verify a backup and restore it under the configured master key
    Restore {
        #[arg(value_name = "PATH")]
        source: PathBuf,
        /// Master key file for a backup encrypted before rotation
        #[arg(long, value_name = "PATH")]
        backup_key_file: Option<PathBuf>,
        /// Allow replacement of the existing encrypted Vault
        #[arg(long)]
        replace: bool,
    },
}

pub fn run(profile: &Path, command: Command) -> Result<Value> {
    let lease = RuntimeLease::acquire(profile)?;
    let vault = ProfileVault::new(lease.profile());
    let (state, key_id) = match command {
        Command::Init => ("initialized", vault.initialize()?),
        Command::Migrate => ("migrated", vault.migrate()?),
        Command::Rotate { new_key_file } => ("rotated", vault.rotate(&new_key_file)?),
        Command::Backup { destination } => ("backed_up", vault.backup(&destination)?),
        Command::Restore {
            source,
            backup_key_file,
            replace,
        } => (
            "restored",
            vault.restore(&source, backup_key_file.as_deref(), replace)?,
        ),
    };
    Ok(json!({ "state": state, "key_id": key_id }))
}
