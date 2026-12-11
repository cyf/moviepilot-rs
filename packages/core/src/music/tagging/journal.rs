use super::{failure, io::MAX_FILE_BYTES};
use crate::{
    library::is_link,
    music::organization::journal::{self, FileIdentity},
    Result,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Proof {
    pub identity: FileIdentity,
    pub digest: String,
    pub attributes: u32,
}
impl Proof {
    pub fn capture(path: &Path, flag: &AtomicBool) -> Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        if is_link(&meta) || !meta.is_file() {
            return Err(failure("music_tagging_changed"));
        }
        if meta.len() > MAX_FILE_BYTES {
            return Err(failure("music_tagging_limit"));
        }
        #[cfg(windows)]
        let attributes = {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes()
        };
        #[cfg(unix)]
        let attributes = {
            use std::os::unix::fs::PermissionsExt;
            meta.permissions().mode()
        };
        #[cfg(not(any(windows, unix)))]
        let attributes = u32::from(meta.permissions().readonly());
        Ok(Self {
            identity: journal::identity(path)?,
            digest: journal::digest(path, flag)?,
            attributes,
        })
    }
    pub fn check(&self, path: &Path, flag: &AtomicBool) -> Result<()> {
        let current = Self::capture(path, flag)?;
        if self.identity != current.identity
            || self.digest != current.digest
            || self.attributes != current.attributes
        {
            return Err(failure("music_tagging_changed"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Phase {
    Intent,
    Staged,
    BackupIntent,
    BackedUp,
    PublishIntent,
    Published,
    Committed,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Replacement {
    pub directory: String,
    pub token: String,
    pub old: Proof,
    pub new: Option<Proof>,
    pub phase: Phase,
}
impl Replacement {
    pub fn new(path: &Path, entry_id: &str, old: Proof) -> Result<Self> {
        let parent = path.parent().ok_or_else(|| failure("unsafe_path"))?;
        Ok(Self {
            directory: parent
                .join(format!(".moviepilot-tags-{entry_id}"))
                .to_string_lossy()
                .into_owned(),
            token: uuid::Uuid::new_v4().to_string(),
            old,
            new: None,
            phase: Phase::Intent,
        })
    }
    pub fn payload(&self) -> PathBuf {
        Path::new(&self.directory).join("payload")
    }
    pub fn backup(&self) -> PathBuf {
        Path::new(&self.directory).join("original")
    }
    pub fn owned(&self) -> Result<()> {
        let directory = Path::new(&self.directory);
        let meta = fs::symlink_metadata(directory)?;
        let owner = directory.join("owner");
        let owner_meta = fs::symlink_metadata(&owner)?;
        if is_link(&meta)
            || !meta.is_dir()
            || is_link(&owner_meta)
            || !owner_meta.is_file()
            || owner_meta.len() > 64
            || fs::read_to_string(owner)? != self.token
        {
            return Err(failure("music_tagging_journal"));
        }
        Ok(())
    }
    pub fn prepare(&self, path: &Path, flag: &AtomicBool) -> Result<FileIdentity> {
        self.old.check(path, flag)?;
        match fs::create_dir(&self.directory) {
            Ok(()) => {
                let mut owner = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(Path::new(&self.directory).join("owner"))?;
                owner.write_all(self.token.as_bytes())?;
                owner.sync_all()?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => self.owned()?,
            Err(error) => return Err(error.into()),
        }
        self.owned()?;
        if self.payload().exists() {
            let meta = fs::symlink_metadata(self.payload())?;
            if is_link(&meta)
                || !meta.is_file()
                || journal::identity(&self.payload())? == self.old.identity
            {
                return Err(failure("music_tagging_journal"));
            }
            fs::remove_file(self.payload())?;
        }
        // Explicit independent copy: fs::copy may preserve readonly attributes;
        // a new writable file avoids any attribute mutation of source hardlinks.
        let mut source = fs::File::open(path)?;
        let mut target = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.payload())?;
        let created_identity = journal::identity_for_file(&target)?;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            journal::cancelled(flag)?;
            let count = source.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            target.write_all(&buffer[..count])?;
        }
        target.sync_all()?;
        self.old.check(path, flag)?;
        if journal::identity(&self.payload())? == self.old.identity
            || journal::digest(&self.payload(), flag)? != self.old.digest
        {
            return Err(failure("music_tagging_journal"));
        }
        if journal::identity(&self.payload())? != created_identity {
            return Err(failure("music_tagging_journal"));
        }
        Ok(created_identity)
    }
    pub fn can_discard(&self) -> bool {
        matches!(self.phase, Phase::Intent | Phase::Staged)
    }
    pub fn discard(&self) -> Result<()> {
        if !self.can_discard() {
            return Err(failure("music_tagging_recovery"));
        }
        if !Path::new(&self.directory).exists() {
            return Ok(());
        }
        self.owned()?;
        if self.backup().exists() {
            return Err(failure("music_tagging_recovery"));
        }
        if self.payload().exists() {
            let meta = fs::symlink_metadata(self.payload())?;
            if is_link(&meta)
                || !meta.is_file()
                || journal::identity(&self.payload())? == self.old.identity
            {
                return Err(failure("music_tagging_journal"));
            }
            fs::remove_file(self.payload())?;
        }
        fs::remove_file(Path::new(&self.directory).join("owner"))?;
        fs::remove_dir(&self.directory)?;
        Ok(())
    }
}
