use crate::{AppError, Result};
use aes_gcm::{
    aead::{Aead, AeadInOut, Payload},
    Aes256Gcm, KeyInit,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use hkdf::Hkdf;
use ml_kem::{
    ml_kem_768::{Ciphertext, DecapsulationKey},
    Decapsulate, Encapsulate, Seed,
};
use rand::{
    rngs::{StdRng, SysRng},
    RngExt, SeedableRng,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};
use zeroize::Zeroizing;

const VAULT_DIRECTORY: &str = "vault";
const LEGACY_KEY: &str = "key";
const VAULT_DATA: &str = "secrets.json";
const MANAGED_KEY: &str = "vault-key";

pub const SECRET_KEYS: [&str; 12] = [
    "tmdb_token",
    "prowlarr_key",
    "qbittorrent_password",
    "transmission_password",
    "rtorrent_password",
    "media_server_key",
    "opensubtitles_key",
    "tvdb_token",
    "fanart_api_key",
    "theaudiodb_api_key",
    "acoustid_api_key",
    "http_proxy_password",
];
pub trait Vault: Send + Sync {
    fn get(&self, key: &str) -> Result<String>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
}
fn configure(key: &str) -> AppError {
    AppError::new("credentials", format!("Configure {key} in Settings."))
}

fn store_error() -> AppError {
    AppError::new(
        "credential_store",
        "The Vault could not be authenticated or read. Check the master key and restore a verified Vault backup if the file is damaged.",
    )
}

const VAULT_VERSION: u8 = 2;
const VAULT_ALGORITHM: &str = "ML-KEM-768/HKDF-SHA256/AES-256-GCM";
const VAULT_CONTEXT: &[u8] = b"MoviePilot vault v2";
const VAULT_FILE_ENV: &str = "MOVIEPILOT_VAULT_KEY_FILE";
pub const VAULT_KEY_ENV: &str = "MOVIEPILOT_VAULT_KEY";
const VAULT_CREDENTIAL: &str = "moviepilot-vault-key";
const DOCKER_KEY: &str = "/run/secrets/moviepilot-vault-key";

type Credentials = BTreeMap<String, String>;
type MasterKey = Zeroizing<[u8; 32]>;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SealedVault {
    version: u8,
    algorithm: String,
    key_id: String,
    salt: String,
    encapsulation: String,
    nonce: String,
    ciphertext: String,
    tag: String,
}

pub struct ProfileVault {
    root: PathBuf,
    gate: Mutex<()>,
}

impl ProfileVault {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            gate: Mutex::new(()),
        }
    }

    pub(crate) fn verify_on_open(&self) -> Result<()> {
        if self.legacy_path().try_exists()? {
            return Err(vault_error(
                "vault_legacy",
                "Stop the daemon and run mpd vault migrate with the new master key configured.",
            ));
        }
        if let Some(bytes) = self.read_bytes()? {
            open_vault(&bytes, &self.master_key(None)?)?;
        }
        Ok(())
    }

    /// Provision the Vault under an exclusive runtime lease. Only a new Vault
    /// may create a master key; an existing Vault must authenticate first.
    pub(crate) fn ensure_initialized(&self) -> Result<()> {
        self.ensure_initialized_with(self.external_key()?)
    }

    fn ensure_initialized_with(&self, supplied_key: Option<MasterKey>) -> Result<()> {
        let vault_directory = match fs::symlink_metadata(self.directory()) {
            Ok(metadata) if metadata.is_dir() && !crate::library::is_link(&metadata) => true,
            Ok(_) => return Err(store_error()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => return Err(store_error()),
        };
        if self.legacy_path().try_exists()? {
            return Err(vault_error(
                "vault_legacy",
                "Stop the daemon and run mpd vault migrate with the new master key configured.",
            ));
        }
        match fs::symlink_metadata(self.data_path()) {
            Ok(metadata) if metadata.is_file() && !crate::library::is_link(&metadata) => {}
            Ok(_) => return Err(store_error()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(store_error()),
        }
        let key = match supplied_key {
            Some(key) => key,
            None => {
                let path = self.root.join(MANAGED_KEY);
                match fs::symlink_metadata(&path) {
                    Ok(_) => self.read_key_file(&path)?,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        if vault_directory {
                            return Err(vault_error("vault_key", "The Vault master key is missing. Restore the original vault-key file or configure the original external key before starting the daemon."));
                        }
                        let key = Zeroizing::new(random_bytes::<32>()?);
                        write_master_key(&path, &key)?;
                        key
                    }
                    Err(_) => return Err(missing_key()),
                }
            }
        };
        match self.read_bytes()? {
            Some(bytes) => {
                open_vault(&bytes, &key)?;
            }
            None => {
                self.publish(&Credentials::new(), &key, None, false)?;
            }
        }
        Ok(())
    }

    /// Offline operations require an exclusive runtime lease held by the caller.
    pub fn initialize(&self) -> Result<String> {
        if self.legacy_path().try_exists()? {
            return Err(vault_error(
                "vault_legacy",
                "Run mpd vault migrate to convert the existing Vault.",
            ));
        }
        let key = self.master_key(None)?;
        self.publish(&Credentials::new(), &key, None, false)
    }

    pub fn migrate(&self) -> Result<String> {
        let key = self.master_key(None)?;
        let path = self.legacy_path();
        let legacy =
            Zeroizing::new(fs::read(&path).map_err(|_| {
                vault_error("vault_legacy", "The legacy Vault key could not be read.")
            })?);
        let id = match self.read_bytes()? {
            Some(bytes) if serde_json::from_slice::<SealedVault>(&bytes).is_ok() => {
                open_vault(&bytes, &key)?;
                key_id(&key)
            }
            Some(bytes) => {
                let records: Credentials =
                    serde_json::from_slice(&bytes).map_err(|_| store_error())?;
                let mut credentials = Credentials::new();
                for (name, encoded) in records {
                    let raw = STANDARD.decode(encoded).map_err(|_| store_error())?;
                    let (nonce, ciphertext) = raw.split_at_checked(12).ok_or_else(store_error)?;
                    let nonce: [u8; 12] = nonce.try_into().map_err(|_| store_error())?;
                    let cipher = Aes256Gcm::new_from_slice(&legacy).map_err(|_| store_error())?;
                    let plain = cipher
                        .decrypt(
                            (&nonce).into(),
                            Payload {
                                msg: ciphertext,
                                aad: name.as_bytes(),
                            },
                        )
                        .map_err(|_| store_error())?;
                    credentials.insert(name, String::from_utf8(plain).map_err(|_| store_error())?);
                }
                self.publish(&credentials, &key, None, true)?
            }
            None => self.publish(&Credentials::new(), &key, None, false)?,
        };
        fs::remove_file(path).map_err(|_| vault_error("vault_legacy", "Encrypted Vault is ready. Remove the legacy key with mpd vault migrate before starting the daemon."))?;
        Ok(id)
    }

    pub fn rotate(&self, next_key: &Path) -> Result<String> {
        let current = self.master_key(None)?;
        let next = self.master_key(Some(next_key))?;
        if key_id(&current) == key_id(&next) {
            return Err(vault_error(
                "vault_key",
                "Provide a new independent master key for rotation.",
            ));
        }
        let (envelope, data) = open_vault(&self.existing_bytes()?, &current)?;
        self.publish(&data, &next, Some(&envelope.nonce), true)
    }

    pub fn backup(&self, destination: &Path) -> Result<String> {
        let bytes = self.existing_bytes()?;
        let (envelope, _) = open_vault(&bytes, &self.master_key(None)?)?;
        write_atomic(destination, &bytes, false)?;
        Ok(envelope.key_id)
    }

    pub fn restore(
        &self,
        source: &Path,
        backup_key: Option<&Path>,
        replace: bool,
    ) -> Result<String> {
        if self.legacy_path().try_exists()? {
            return Err(vault_error(
                "vault_legacy",
                "Migrate the legacy Vault before restoring a backup.",
            ));
        }
        let key = self.master_key(None)?;
        let source_key = backup_key
            .map(|path| self.master_key(Some(path)))
            .transpose()?;
        let (envelope, data) = open_vault(&fs::read(source)?, source_key.as_ref().unwrap_or(&key))?;
        self.publish(&data, &key, Some(&envelope.nonce), replace)
    }

    fn directory(&self) -> PathBuf {
        self.root.join(VAULT_DIRECTORY)
    }

    fn data_path(&self) -> PathBuf {
        self.directory().join(VAULT_DATA)
    }

    fn legacy_path(&self) -> PathBuf {
        self.directory().join(LEGACY_KEY)
    }

    fn read_bytes(&self) -> Result<Option<Vec<u8>>> {
        match fs::read(self.data_path()) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(store_error()),
        }
    }

    fn existing_bytes(&self) -> Result<Vec<u8>> {
        self.read_bytes()?.ok_or_else(|| {
            vault_error(
                "vault_uninitialized",
                "Run mpd vault init with a master key before saving credentials.",
            )
        })
    }

    fn master_key(&self, explicit: Option<&Path>) -> Result<MasterKey> {
        if let Some(path) = explicit {
            return self.read_key_file(path);
        }
        match self.external_key()? {
            Some(key) => Ok(key),
            None => self.read_key_file(&self.root.join(MANAGED_KEY)),
        }
    }

    fn external_key(&self) -> Result<Option<MasterKey>> {
        if let Some(path) = std::env::var_os(VAULT_FILE_ENV) {
            return self.read_key_file(Path::new(&path)).map(Some);
        }
        if let Some(directory) = std::env::var_os("CREDENTIALS_DIRECTORY") {
            let path = PathBuf::from(directory).join(VAULT_CREDENTIAL);
            if path.try_exists()? {
                return self.read_key_file(&path).map(Some);
            }
        }
        if cfg!(unix) && Path::new(DOCKER_KEY).try_exists()? {
            return self.read_key_file(Path::new(DOCKER_KEY)).map(Some);
        }
        let value = match std::env::var(VAULT_KEY_ENV) {
            Ok(value) => Zeroizing::new(value),
            Err(std::env::VarError::NotPresent) => return Ok(None),
            Err(_) => return Err(missing_key()),
        };
        if value.trim().len() != 64 {
            return Err(missing_key());
        }
        parse_master_key(value.trim().as_bytes()).map(Some)
    }

    fn read_key_file(&self, path: &Path) -> Result<MasterKey> {
        let metadata = fs::symlink_metadata(path).map_err(|_| missing_key())?;
        if !metadata.is_file() || crate::library::is_link(&metadata) || metadata.len() > 128 {
            return Err(missing_key());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err(vault_error(
                    "vault_key",
                    "Restrict the Vault key file to owner-only permissions.",
                ));
            }
        }
        let canonical = path.canonicalize().map_err(|_| missing_key())?;
        let root = self.root.canonicalize()?;
        if canonical.starts_with(&root) && canonical != root.join(MANAGED_KEY) {
            return Err(vault_error(
                "vault_key",
                "Keep external master key files outside the MoviePilot profile or use its protected vault-key file.",
            ));
        }
        let bytes = Zeroizing::new(fs::read(canonical).map_err(|_| missing_key())?);
        parse_master_key(&bytes)
    }

    fn publish(
        &self,
        data: &Credentials,
        key: &MasterKey,
        previous: Option<&str>,
        replace: bool,
    ) -> Result<String> {
        let sealed = seal_vault(data, key, previous)?;
        create_private_directory(&self.directory())?;
        write_atomic(&self.data_path(), &serde_json::to_vec(&sealed)?, replace)?;
        Ok(sealed.key_id)
    }
}

impl Vault for ProfileVault {
    fn get(&self, key: &str) -> Result<String> {
        validate(key)?;
        let _guard = self.gate.lock().map_err(|_| store_error())?;
        let Some(bytes) = self.read_bytes()? else {
            return Err(configure(key));
        };
        let (_, mut data) = open_vault(&bytes, &self.master_key(None)?)?;
        data.remove(key).ok_or_else(|| configure(key))
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        validate(key)?;
        let _guard = self.gate.lock().map_err(|_| store_error())?;
        if value.is_empty() && self.read_bytes()?.is_none() {
            return Ok(());
        }
        let master = self.master_key(None)?;
        let (envelope, mut data) = open_vault(&self.existing_bytes()?, &master)?;
        if value.is_empty() {
            if data.remove(key).is_none() {
                return Ok(());
            }
        } else {
            data.insert(key.into(), value.into());
        }
        self.publish(&data, &master, Some(&envelope.nonce), true)?;
        Ok(())
    }
}

fn missing_key() -> AppError {
    vault_error("vault_key", "Restore the profile's vault-key file or supply a 32-byte Vault master key through a protected file, Docker Secret, systemd credential, or MOVIEPILOT_VAULT_KEY.")
}

fn parse_master_key(bytes: &[u8]) -> Result<MasterKey> {
    let mut key = Zeroizing::new([0; 32]);
    if bytes.len() == key.len() {
        key.copy_from_slice(bytes);
    } else {
        let hex = std::str::from_utf8(bytes)
            .map_err(|_| missing_key())?
            .trim();
        hex::decode_to_slice(hex, &mut key[..]).map_err(|_| missing_key())?;
    }
    Ok(key)
}

fn key_id(key: &MasterKey) -> String {
    let mut hash = Sha256::new();
    hash.update(b"MoviePilot vault key identifier v2");
    hash.update(&key[..]);
    hex::encode(hash.finalize())
}

fn kem_key(key: &MasterKey) -> Result<DecapsulationKey> {
    let mut seed = Zeroizing::new(Seed::default());
    Hkdf::<Sha256>::new(None, &key[..])
        .expand(b"MoviePilot Vault v2 ML-KEM-768 seed", &mut seed[..])
        .map_err(|_| store_error())?;
    Ok(DecapsulationKey::from_seed(*seed))
}

fn envelope_cipher(key: &MasterKey, salt: &[u8; 32], shared: &[u8]) -> Result<Aes256Gcm> {
    let hkdf = Hkdf::<Sha256>::new(Some(salt), &key[..]);
    let mut subkey = Zeroizing::new([0; 32]);
    hkdf.expand_multi_info(&[VAULT_CONTEXT, shared], &mut subkey[..])
        .map_err(|_| store_error())?;
    Aes256Gcm::new_from_slice(&subkey[..]).map_err(|_| store_error())
}

fn seal_vault(data: &Credentials, key: &MasterKey, previous: Option<&str>) -> Result<SealedVault> {
    // Each envelope has an independent derived key, including after restoring a backup.
    let salt = random_bytes::<32>()?;
    let nonce = loop {
        let nonce = random_bytes::<12>()?;
        if Some(STANDARD.encode(nonce).as_str()) != previous {
            break nonce;
        }
    };
    let (encapsulation, shared) = kem_key(key)?.encapsulation_key().encapsulate();
    let shared = Zeroizing::new(shared);
    let cipher = envelope_cipher(key, &salt, &shared[..])?;
    let mut payload = Zeroizing::new(serde_json::to_vec(data)?);
    let tag = cipher
        .encrypt_inout_detached((&nonce).into(), VAULT_CONTEXT, (&mut payload[..]).into())
        .map_err(|_| store_error())?;
    Ok(SealedVault {
        version: VAULT_VERSION,
        algorithm: VAULT_ALGORITHM.into(),
        key_id: key_id(key),
        salt: STANDARD.encode(salt),
        encapsulation: STANDARD.encode(encapsulation),
        nonce: STANDARD.encode(nonce),
        ciphertext: STANDARD.encode(&*payload),
        tag: STANDARD.encode(tag),
    })
}

fn open_vault(bytes: &[u8], key: &MasterKey) -> Result<(SealedVault, Credentials)> {
    let envelope: SealedVault = serde_json::from_slice(bytes).map_err(|_| store_error())?;
    if envelope.version != VAULT_VERSION || envelope.algorithm != VAULT_ALGORITHM {
        return Err(store_error());
    }
    if envelope.key_id != key_id(key) {
        return Err(vault_error("vault_key_mismatch", "The Vault was encrypted with a different master key. Supply the key matching the Vault or restore a verified backup with its key."));
    }
    let salt = decode_fixed::<32>(&envelope.salt)?;
    let nonce = decode_fixed::<12>(&envelope.nonce)?;
    let tag = decode_fixed::<16>(&envelope.tag)?;
    let raw = STANDARD
        .decode(&envelope.encapsulation)
        .map_err(|_| store_error())?;
    let encapsulation = Ciphertext::try_from(raw.as_slice()).map_err(|_| store_error())?;
    let shared = Zeroizing::new(kem_key(key)?.decapsulate(&encapsulation));
    let cipher = envelope_cipher(key, &salt, &shared[..])?;
    let mut payload = Zeroizing::new(
        STANDARD
            .decode(&envelope.ciphertext)
            .map_err(|_| store_error())?,
    );
    cipher
        .decrypt_inout_detached(
            (&nonce).into(),
            VAULT_CONTEXT,
            (&mut payload[..]).into(),
            (&tag).into(),
        )
        .map_err(|_| store_error())?;
    let data = serde_json::from_slice(&payload).map_err(|_| store_error())?;
    Ok((envelope, data))
}

fn decode_fixed<const N: usize>(encoded: &str) -> Result<[u8; N]> {
    STANDARD
        .decode(encoded)
        .map_err(|_| store_error())?
        .try_into()
        .map_err(|_| store_error())
}

fn write_atomic(destination: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary = tempfile::NamedTempFile::new_in(parent)?;
    persist_atomic(temporary, destination, bytes, replace)?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

fn write_master_key(destination: &Path, key: &MasterKey) -> Result<()> {
    let parent = destination.parent().ok_or_else(missing_key)?;
    #[cfg(unix)]
    let temporary = {
        use std::os::unix::fs::PermissionsExt;
        tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o600))
            .tempfile_in(parent)?
    };
    #[cfg(windows)]
    let temporary = tempfile::Builder::new().make_in(parent, create_private_key_file)?;
    #[cfg(not(any(unix, windows)))]
    let temporary = tempfile::NamedTempFile::new_in(parent)?;
    persist_atomic(temporary, destination, &key[..], false)?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(windows)]
fn create_private_key_file(path: &Path) -> std::io::Result<fs::File> {
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use windows_sys::Win32::{
        Foundation::{LocalFree, INVALID_HANDLE_VALUE},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{
            CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
            FILE_SHARE_DELETE,
        },
    };
    // The owner (daemon account), SYSTEM and local administrators can access it.
    let sddl: Vec<u16> = "D:P(A;;GA;;;OW)(A;;GA;;;SY)(A;;GA;;;BA)\0"
        .encode_utf16()
        .collect();
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: The input string is terminated, and Windows allocates the descriptor.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: The terminated path and security attributes remain valid for the call.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            FILE_GENERIC_READ | FILE_GENERIC_WRITE,
            FILE_SHARE_DELETE,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    let error = (handle == INVALID_HANDLE_VALUE).then(std::io::Error::last_os_error);
    // SAFETY: Windows transferred ownership of the descriptor to the caller.
    unsafe { LocalFree(descriptor) };
    if let Some(error) = error {
        return Err(error);
    }
    // SAFETY: The successful call returned a file handle owned by the caller.
    Ok(unsafe { fs::File::from_raw_handle(handle) })
}

fn persist_atomic(
    mut temporary: tempfile::NamedTempFile,
    destination: &Path,
    bytes: &[u8],
    replace: bool,
) -> Result<()> {
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    if replace {
        temporary.persist(destination)
    } else {
        temporary.persist_noclobber(destination)
    }.map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            vault_error("vault_exists", "The destination already exists. Choose a new path or confirm replacement during restore.")
        } else { store_error() }
    })?;
    Ok(())
}

fn vault_error(code: &str, message: &str) -> AppError {
    AppError::new(code, message)
}

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    Ok(StdRng::try_from_rng(&mut SysRng)
        .map_err(|_| store_error())?
        .random())
}

fn create_private_directory(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|_| store_error())
}

fn validate(key: &str) -> Result<()> {
    if key.strip_prefix("server_credential:").is_some_and(|rest| {
        rest.split_once(':').is_some_and(|(id, revision)| {
            uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
        })
    }) || key
        .strip_prefix("downloader_credential:")
        .is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
        || SECRET_KEYS.contains(&key)
        || key == "remote_client_token"
        || key
            .strip_prefix("mcp_client_credential:")
            .is_some_and(|rest| {
                rest.split_once(':').is_some_and(|(id, revision)| {
                    uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
                })
            })
        || key.strip_prefix("model_credential:").is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
        || key
            .strip_prefix("storage_webdav_credential:")
            .or_else(|| key.strip_prefix("storage_alipan_credential:"))
            .is_some_and(|rest| {
                rest.split_once(':').is_some_and(|(id, revision)| {
                    uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
                })
            })
        || key
            .strip_prefix("mcp_token:")
            .is_some_and(|revision| uuid::Uuid::parse_str(revision).is_ok())
        || key
            .strip_prefix("media_server_callback_token:")
            .is_some_and(|revision| uuid::Uuid::parse_str(revision).is_ok())
        || key
            .strip_prefix("cookiecloud_credential:")
            .or_else(|| key.strip_prefix("cookiecloud_snapshot:"))
            .is_some_and(|revision| uuid::Uuid::parse_str(revision).is_ok())
        || key
            .strip_prefix("rss_url:")
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
        || key.strip_prefix("rss_credential:").is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
        || key.strip_prefix("site_credential:").is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
        || key
            .strip_prefix("notification_credential:")
            .is_some_and(|rest| {
                rest.split_once(':').is_some_and(|(id, revision)| {
                    uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
                })
            })
        || key
            .strip_prefix("notification_clawbot_context:")
            .or_else(|| key.strip_prefix("notification_clawbot_cursor:"))
            .or_else(|| key.strip_prefix("notification_clawbot_login:"))
            .is_some_and(|revision| uuid::Uuid::parse_str(revision).is_ok())
        || key.strip_prefix("webhook_credential:").is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                uuid::Uuid::parse_str(id).is_ok() && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
        || key.strip_prefix("plugin_credential:").is_some_and(|rest| {
            rest.split_once(':').is_some_and(|(id, revision)| {
                !id.is_empty()
                    && id.len() <= 64
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    && uuid::Uuid::parse_str(revision).is_ok()
            })
        })
    {
        Ok(())
    } else {
        Err(AppError::new("validation", "Unknown credential key."))
    }
}
#[cfg(test)]
#[path = "../tests/unit/vault.rs"]
mod tests;
