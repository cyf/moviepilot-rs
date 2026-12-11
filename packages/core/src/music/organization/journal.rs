//! Owned staging and file identity prove publication across the filesystem/database gap.
use super::{failure, MusicTransferMethod};
use crate::{library::is_link, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileIdentity {
    volume: u64,
    file: u64,
}

pub(crate) fn identity(path: &Path) -> Result<FileIdentity> {
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(0x02000000)
            .open(path)?
    };
    #[cfg(not(windows))]
    let file = fs::File::open(path)?;
    identity_for_file(&file)
}

pub(crate) fn identity_for_file(file: &fs::File) -> Result<FileIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata()?;
        Ok(FileIdentity {
            volume: meta.dev(),
            file: meta.ino(),
        })
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        #[repr(C)]
        #[derive(Default)]
        struct Info {
            attributes: u32,
            creation: [u32; 2],
            access: [u32; 2],
            write: [u32; 2],
            volume: u32,
            size_high: u32,
            size_low: u32,
            links: u32,
            index_high: u32,
            index_low: u32,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetFileInformationByHandle(handle: *mut std::ffi::c_void, info: *mut Info) -> i32;
        }
        let mut info = Info::default();
        // The handle and correctly laid out output structure remain alive for the call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(FileIdentity {
            volume: u64::from(info.volume),
            file: (u64::from(info.index_high) << 32) | u64::from(info.index_low),
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Err(failure("music_organization_journal"))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Root {
    pub path: String,
    pub identity: FileIdentity,
}

pub(crate) fn root(value: &str) -> Result<Root> {
    let path = Path::new(value);
    if !path.is_absolute() {
        return Err(failure("music_naming_path"));
    }
    let mut current = PathBuf::new();
    for component in path.components() {
        if matches!(component, Component::CurDir | Component::ParentDir) {
            return Err(failure("music_naming_path"));
        }
        current.push(component);
        if !matches!(component, Component::Prefix(_)) && current.is_absolute() {
            let meta = fs::symlink_metadata(&current)?;
            if is_link(&meta) || !meta.is_dir() {
                return Err(failure("unsafe_path"));
            }
        }
    }
    let canonical = fs::canonicalize(path)?;
    Ok(Root {
        path: canonical.to_string_lossy().into_owned(),
        identity: identity(&canonical)?,
    })
}

pub(crate) fn check_root(saved: &Root) -> Result<()> {
    let current = root(&saved.path)?;
    if current.path != saved.path || current.identity != saved.identity {
        return Err(failure("music_organization_changed"));
    }
    Ok(())
}

/// Check case-only collisions even on case-sensitive systems for portable plans.
pub(super) fn collision(root: &Path, relative: &str) -> Result<bool> {
    let mut current = root.to_path_buf();
    let components: Vec<_> = relative.split('/').collect();
    for (index, component) in components.iter().enumerate() {
        let mut exact = None;
        for (visited, item) in fs::read_dir(&current)?.enumerate() {
            if visited >= 4096 {
                return Err(failure("music_organization_selection"));
            }
            let item = item?;
            if item.file_name().to_string_lossy().to_lowercase() == component.to_lowercase() {
                if item.file_name().to_string_lossy() != *component {
                    return Ok(true);
                }
                exact = Some(item.path());
            }
        }
        let Some(path) = exact else {
            return Ok(false);
        };
        let meta = fs::symlink_metadata(&path)?;
        if is_link(&meta) {
            return Err(failure("unsafe_path"));
        }
        if index + 1 == components.len() {
            return Ok(true);
        }
        if !meta.is_dir() {
            return Ok(true);
        }
        current = path;
    }
    Ok(false)
}

pub(crate) fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(failure("cancelled"))
    } else {
        Ok(())
    }
}

pub(crate) fn digest(path: &Path, flag: &AtomicBool) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        cancelled(flag)?;
        let length = file.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        hash.update(&buffer[..length]);
    }
    Ok(hex::encode(hash.finalize()))
}

#[cfg(windows)]
pub(crate) fn publish_noclobber(source: &Path, destination: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    fn native_path(path: &Path) -> std::io::Result<Vec<u16>> {
        let mut encoded: Vec<_> = path.as_os_str().encode_wide().collect();
        if encoded.contains(&0) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "publication path contains a null character",
            ));
        }
        encoded.push(0);
        Ok(encoded)
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(source: *const u16, destination: *const u16, flags: u32) -> i32;
    }
    let source = native_path(source)?;
    let destination = native_path(destination)?;
    // Zero flags forbid replacement and cross-volume copying. Unlike tempfile's
    // persist operation, this never changes attributes shared with a source hardlink.
    // Both null-terminated path buffers remain alive for the call.
    if unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn publish_noclobber(source: &Path, destination: &Path) -> std::io::Result<()> {
    // tempfile uses an exclusive rename on macOS/Linux, with an exclusive-link
    // fallback. Ordinary rename could overwrite an existing destination on Unix.
    tempfile::TempPath::try_from_path(source)?
        .persist_noclobber(destination)
        .map_err(|error| {
            let _ = error.path.keep();
            error.error
        })
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Stage {
    pub directory: String,
    pub token: String,
    pub identity: Option<FileIdentity>,
    pub digest: Option<String>,
    pub method: Option<MusicTransferMethod>,
    pub publishing: bool,
}

impl Stage {
    pub fn new(destination: &Path, entry_id: &str) -> Result<Self> {
        Ok(Self {
            directory: destination
                .parent()
                .ok_or_else(|| failure("unsafe_path"))?
                .join(format!(".moviepilot-{entry_id}"))
                .to_string_lossy()
                .into_owned(),
            token: uuid::Uuid::new_v4().to_string(),
            identity: None,
            digest: None,
            method: None,
            publishing: false,
        })
    }
    pub fn payload(&self) -> PathBuf {
        Path::new(&self.directory).join("payload")
    }

    fn owned(&self) -> Result<()> {
        let directory = Path::new(&self.directory);
        let meta = fs::symlink_metadata(directory)?;
        if is_link(&meta) || !meta.is_dir() {
            return Err(failure("music_organization_journal"));
        }
        let owner = directory.join("owner");
        let meta = fs::symlink_metadata(&owner)?;
        if is_link(&meta)
            || !meta.is_file()
            || meta.len() > 64
            || fs::read_to_string(owner)? != self.token
        {
            return Err(failure("music_organization_journal"));
        }
        Ok(())
    }

    pub fn prepare(&mut self, source: &Path, flag: &AtomicBool) -> Result<()> {
        self.prepare_with(source, flag, |from, to| fs::hard_link(from, to), |_| {})
    }

    pub fn prepare_copy(&mut self, source: &Path, flag: &AtomicBool) -> Result<()> {
        self.prepare_with(
            source,
            flag,
            |_, _| Err(std::io::ErrorKind::Unsupported.into()),
            |_| {},
        )
    }

    fn prepare_with<F, P>(
        &mut self,
        source: &Path,
        flag: &AtomicBool,
        link: F,
        mut copied: P,
    ) -> Result<()>
    where
        F: FnOnce(&Path, &Path) -> std::io::Result<()>,
        P: FnMut(u64),
    {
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
        let payload = self.payload();
        if let Ok(meta) = fs::symlink_metadata(&payload) {
            if is_link(&meta) || !meta.is_file() {
                return Err(failure("music_organization_journal"));
            }
            // Only the exclusive, token-owned staging directory may contain an
            // interrupted copy. Existing library destinations never take this path.
            if digest(&payload, flag)? != digest(source, flag)? {
                fs::remove_file(&payload)?;
            }
        }
        if !payload.exists() {
            cancelled(flag)?;
            if link(source, &payload).is_ok() {
                self.method = Some(MusicTransferMethod::Hardlink);
            } else {
                let mut input = fs::File::open(source)?;
                let mut output = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&payload)?;
                let mut buffer = vec![0; 64 * 1024];
                loop {
                    cancelled(flag)?;
                    let length = input.read(&mut buffer)?;
                    if length == 0 {
                        break;
                    }
                    output.write_all(&buffer[..length])?;
                    copied(length as u64);
                }
                output.flush()?;
                output.sync_all()?;
                self.method = Some(MusicTransferMethod::Copy);
            }
        }
        self.identity = Some(identity(&payload)?);
        self.digest = Some(digest(&payload, flag)?);
        if self.digest.as_ref() != Some(&digest(source, flag)?) {
            return Err(failure("music_organization_changed"));
        }
        if self.method.is_none() {
            self.method = Some(if identity(source)? == identity(&payload)? {
                MusicTransferMethod::Hardlink
            } else {
                MusicTransferMethod::Copy
            });
        }
        Ok(())
    }

    pub fn verify(&self, destination: &Path, flag: &AtomicBool) -> Result<()> {
        let meta = fs::symlink_metadata(destination)?;
        if is_link(&meta)
            || !meta.is_file()
            || self.identity.as_ref() != Some(&identity(destination)?)
            || self.digest.as_ref() != Some(&digest(destination, flag)?)
        {
            return Err(failure("music_organization_collision"));
        }
        Ok(())
    }

    pub fn publish(&self, destination: &Path, flag: &AtomicBool) -> Result<()> {
        self.owned()?;
        self.verify(&self.payload(), flag)?;
        cancelled(flag)?;
        if let Err(error) = publish_noclobber(&self.payload(), destination) {
            let code = if error.kind() == std::io::ErrorKind::AlreadyExists {
                "music_organization_collision"
            } else {
                "music_organization_publish"
            };
            return Err(failure(code));
        }
        self.verify(destination, flag)
    }

    pub fn cleanup(&self) {
        if self.owned().is_ok() {
            let _ = fs::remove_file(self.payload());
            let _ = fs::remove_file(Path::new(&self.directory).join("owner"));
            let _ = fs::remove_dir(&self.directory);
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/music/organization/journal.rs"]
mod tests;
