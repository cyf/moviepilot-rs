//! Cooperative lifetime leases keep offline recovery separate from open engine databases.
use crate::{library::is_link, AppError, Result};
use std::{
    fs::{self, File, OpenOptions},
    path::Path,
};

pub(crate) struct Lease(File);
impl Lease {
    fn open(database: &Path) -> Result<Self> {
        let parent = database
            .parent()
            .ok_or_else(lock_error)?
            .canonicalize()
            .map_err(|_| lock_error())?;
        let mut name = database.file_name().ok_or_else(lock_error)?.to_os_string();
        name.push(".lock");
        let path = parent.join(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if !meta.is_file() || is_link(&meta) => return Err(lock_error()),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(lock_error()),
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&path).map_err(|_| lock_error())?;
        let meta = fs::symlink_metadata(&path).map_err(|_| lock_error())?;
        if !meta.is_file() || is_link(&meta) {
            return Err(lock_error());
        }
        Ok(Self(file))
    }
    pub(crate) fn shared(database: &Path) -> Result<Self> {
        let lease = Self::open(database)?;
        lease.0.try_lock_shared().map_err(|_| busy())?;
        Ok(lease)
    }
    pub(crate) fn exclusive(database: &Path) -> Result<Self> {
        let lease = Self::open(database)?;
        lease.0.try_lock().map_err(|_| busy())?;
        Ok(lease)
    }
}
fn lock_error() -> AppError {
    AppError::new("profile_lock", "The profile lease could not be opened safely. Check the profile directory and permissions; do not remove lease files while an application is running.")
}
fn busy() -> AppError {
    AppError::new("restore_busy", "This profile is open in an engine or recovery process. Quit every instance, including the tray, and try again.")
}
