use crate::private;
use moviepilot_core::{AppError, Result};
use std::{
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;

struct DailyWriter {
    directory: PathBuf,
    date: String,
    file: File,
}

impl DailyWriter {
    fn new(directory: &Path) -> io::Result<Self> {
        private::directory(directory)?;
        let date = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let file = private::append(&directory.join(format!("daemon.{date}.log")))?;
        Ok(Self {
            directory: directory.into(),
            date,
            file,
        })
    }
    fn rotate(&mut self) -> io::Result<()> {
        let date = chrono::Utc::now().format("%Y-%m-%d").to_string();
        if date != self.date {
            self.file.flush()?;
            self.file = private::append(&self.directory.join(format!("daemon.{date}.log")))?;
            self.date = date;
        }
        Ok(())
    }
}

impl Write for DailyWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.rotate()?;
        self.file.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

pub(crate) fn initialize(profile: &Path) -> Result<WorkerGuard> {
    let error = || {
        AppError::new("daemon_logging", "The daemon could not initialize its private daily log. Check the profile's logs directory and permissions.")
    };
    let writer = DailyWriter::new(&profile.join("logs")).map_err(|_| error())?;
    let (writer, guard) = tracing_appender::non_blocking(writer);
    tracing_subscriber::fmt()
        .with_writer(writer)
        .with_ansi(false)
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "moviepilot_core=info,moviepilot_runtime=info".into()),
        )
        .try_init()
        .map_err(|_| error())?;
    Ok(guard)
}

#[cfg(test)]
#[path = "../tests/unit/logging.rs"]
mod tests;
