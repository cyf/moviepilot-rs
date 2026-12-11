//! Desktop client of the persistent Rust daemon. No engine lives in the desktop host.
use moviepilot_core::{
    commands::CommandRequest,
    control::{Client, EventPage},
    models::Settings,
    remote::{RemoteClient, RemoteConnectionStatus},
    vault::{SystemVault, Vault},
    AppError, Result,
};
use moviepilot_runtime::LaunchSpec;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::RwLock;

const REMOTE_FILE: &str = "remote-client.json";
const REMOTE_TOKEN: &str = "remote_client_token";

#[derive(Clone)]
enum Connection {
    Local(Client),
    Remote(RemoteClient),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedRemote {
    endpoint: String,
}

pub struct Backend {
    root: PathBuf,
    profile: RwLock<PathBuf>,
    fallback_profile: PathBuf,
    launch: LaunchSpec,
    local: RwLock<Option<Client>>,
    connection: RwLock<Connection>,
    remote_error: RwLock<Option<String>>,
}

impl Backend {
    pub async fn connect(profile: PathBuf) -> Result<Arc<Self>> {
        let launch = LaunchSpec::installed()?;
        let fallback_profile = profile.clone();
        let saved = load_remote(&fallback_profile)?;
        let remote = if let Some(saved) = &saved {
            Some(match remote_token() {
                Ok(token) => RemoteClient::connect(&saved.endpoint, &token).await,
                Err(error) => Err(error),
            })
        } else {
            None
        };
        if let Some(Ok(client)) = &remote {
            return Ok(Arc::new(Self {
                root: fallback_profile.clone(),
                profile: RwLock::new(profile),
                fallback_profile,
                launch,
                local: RwLock::new(None),
                connection: RwLock::new(Connection::Remote(client.clone())),
                remote_error: RwLock::new(None),
            }));
        }
        let remote_error = remote
            .as_ref()
            .and_then(|result| result.as_ref().err())
            .map(|error| error.code.clone());
        let (profile, client) = if std::env::var_os("MOVIEPILOT_TEST_DATA_DIR").is_none() {
            moviepilot_runtime::connect_or_start_default(&profile, &launch).await?
        } else {
            let client = moviepilot_runtime::connect_or_start(&profile, &launch).await?;
            (profile, client)
        };
        Ok(Arc::new(Self {
            root: fallback_profile.clone(),
            profile: RwLock::new(profile),
            fallback_profile,
            launch,
            local: RwLock::new(Some(client.clone())),
            connection: RwLock::new(Connection::Local(client)),
            remote_error: RwLock::new(remote_error),
        }))
    }

    pub async fn execute(&self, command: CommandRequest) -> Result<serde_json::Value> {
        // Never replay a possibly accepted command after a transport failure.
        match self.connection.read().await.clone() {
            Connection::Local(client) => client.execute(&serde_json::to_value(command)?).await,
            Connection::Remote(client) => client.execute(&serde_json::to_value(command)?).await,
        }
    }

    pub async fn remote_connected(&self) -> bool {
        matches!(&*self.connection.read().await, Connection::Remote(_))
    }

    pub async fn settings(&self) -> Result<Settings> {
        Ok(serde_json::from_value(
            self.execute(CommandRequest::GetSettings).await?,
        )?)
    }

    pub async fn events(&self, cursor: Option<&str>) -> Result<EventPage> {
        match self.connection.read().await.clone() {
            Connection::Local(client) => client.events(cursor, 25).await,
            Connection::Remote(client) => client.events(cursor, 25).await,
        }
    }

    pub async fn reconnect(&self) -> Result<()> {
        if let Connection::Remote(current) = self.connection.read().await.clone() {
            let endpoint = current.endpoint().to_owned();
            match remote_token().map(|token| (token, endpoint)) {
                Ok((token, endpoint)) => match RemoteClient::connect(&endpoint, &token).await {
                    Ok(client) => {
                        *self.connection.write().await = Connection::Remote(client);
                        *self.remote_error.write().await = None;
                        return Ok(());
                    }
                    Err(error) => {
                        *self.remote_error.write().await = Some(error.code.clone());
                        return Err(error);
                    }
                },
                Err(error) => {
                    *self.remote_error.write().await = Some(error.code.clone());
                    return Err(error);
                }
            }
        }
        // A background reconnect only attaches. An explicit stop must remain
        // stopped while the desktop is idle; opening it or choosing Start daemon
        // is the deliberate action that can launch a replacement.
        let profile = self.profile.read().await.clone();
        let (profile, client) = match Client::connect(&profile) {
            Ok(client) => (profile, client),
            Err(error) if profile != self.fallback_profile => (
                self.fallback_profile.clone(),
                Client::connect(&self.fallback_profile).map_err(|_| error)?,
            ),
            Err(error) => return Err(error),
        };
        let status = client.status().await?;
        if status.version != env!("CARGO_PKG_VERSION") {
            return Err(AppError::new("daemon_version", "The running daemon belongs to another application version. Stop it with the matching mpc client before restarting this version."));
        }
        if status.state != "running" {
            return Err(AppError::retryable(
                "daemon_stopping",
                "The daemon is stopping. Wait for it to finish before starting it again.",
            ));
        }
        *self.profile.write().await = profile;
        *self.local.write().await = Some(client.clone());
        *self.connection.write().await = Connection::Local(client);
        Ok(())
    }

    pub async fn start(&self) -> Result<()> {
        if matches!(&*self.connection.read().await, Connection::Remote(_)) {
            return self.reconnect().await;
        }
        let current = self.profile.read().await.clone();
        let (profile, client) = if current != self.fallback_profile {
            match moviepilot_runtime::connect_or_start(&current, &self.launch).await {
                Ok(client) => (current, client),
                Err(_) => {
                    let profile = self.fallback_profile.clone();
                    let client =
                        moviepilot_runtime::connect_or_start(&profile, &self.launch).await?;
                    (profile, client)
                }
            }
        } else {
            let client = moviepilot_runtime::connect_or_start(&current, &self.launch).await?;
            (current, client)
        };
        *self.profile.write().await = profile;
        *self.local.write().await = Some(client.clone());
        *self.connection.write().await = Connection::Local(client);
        Ok(())
    }

    pub async fn stop(&self) -> Result<()> {
        let Connection::Local(client) = self.connection.read().await.clone() else {
            return Err(AppError::new(
                "remote_managed",
                "The remote MoviePilot server manages its own daemon lifecycle.",
            ));
        };
        match client.stop(true).await {
            Ok(_) => Ok(()),
            Err(error) if error.code == "engine_unavailable" => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn remote_path(&self) -> PathBuf {
        self.root.join(REMOTE_FILE)
    }

    pub async fn remote_status(&self) -> RemoteConnectionStatus {
        let saved = load_remote(&self.root).ok().flatten();
        let configured = saved.is_some();
        let endpoint = saved.as_ref().map(|saved| saved.endpoint.clone());
        match self.connection.read().await.clone() {
            Connection::Remote(client) => match client.status().await {
                Ok(status) => RemoteConnectionStatus {
                    configured,
                    connected: true,
                    endpoint: Some(client.endpoint().into()),
                    server_version: Some(status.version),
                    error_code: None,
                },
                Err(error) => RemoteConnectionStatus {
                    configured,
                    connected: false,
                    endpoint: Some(client.endpoint().into()),
                    server_version: None,
                    error_code: Some(error.code),
                },
            },
            Connection::Local(_) => RemoteConnectionStatus {
                configured,
                connected: false,
                endpoint,
                server_version: None,
                error_code: self.remote_error.read().await.clone(),
            },
        }
    }

    pub async fn connect_remote(
        &self,
        endpoint: &str,
        token: &str,
    ) -> Result<RemoteConnectionStatus> {
        let client = RemoteClient::connect(endpoint, token).await?;
        let endpoint = client.endpoint().to_owned();
        remote_token_set(token)?;
        if let Err(error) = save_remote(&self.remote_path(), &endpoint) {
            let _ = remote_token_clear();
            return Err(error);
        }
        *self.connection.write().await = Connection::Remote(client);
        *self.remote_error.write().await = None;
        Ok(self.remote_status().await)
    }

    pub async fn disconnect_remote(&self) -> Result<RemoteConnectionStatus> {
        let _ = std::fs::remove_file(self.remote_path());
        let _ = remote_token_clear();
        if let Some(client) = self.local.read().await.clone() {
            *self.connection.write().await = Connection::Local(client);
        } else {
            let current = self.profile.read().await.clone();
            let client = moviepilot_runtime::connect_or_start(&current, &self.launch).await?;
            *self.local.write().await = Some(client.clone());
            *self.connection.write().await = Connection::Local(client);
        }
        *self.remote_error.write().await = None;
        Ok(self.remote_status().await)
    }
}

fn load_remote(root: &Path) -> Result<Option<SavedRemote>> {
    let path = root.join(REMOTE_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) if bytes.len() <= 4096 => bytes,
        Ok(_) => {
            return Err(AppError::new(
                "remote_configuration",
                "The saved remote server configuration is too large.",
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let saved: SavedRemote = serde_json::from_slice(&bytes).map_err(|_| {
        AppError::new(
            "remote_configuration",
            "The saved remote server configuration is invalid.",
        )
    })?;
    moviepilot_core::remote::normalize_endpoint(&saved.endpoint)?;
    Ok(Some(saved))
}

fn save_remote(path: &Path, endpoint: &str) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        AppError::new(
            "remote_configuration",
            "The remote configuration path is invalid.",
        )
    })?;
    std::fs::create_dir_all(parent)?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(
        &temporary,
        serde_json::to_vec(&SavedRemote {
            endpoint: endpoint.into(),
        })?,
    )?;
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(temporary, path)?;
    Ok(())
}

fn remote_token() -> Result<String> {
    match SystemVault.get(REMOTE_TOKEN) {
        Ok(token) if token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
            Ok(token)
        }
        Ok(_) => Err(AppError::new(
            "remote_credentials",
            "The saved remote access token is invalid. Reconnect with a new token.",
        )),
        Err(error) if error.code == "credentials" => Err(AppError::new(
            "remote_credentials",
            "The saved remote access token is unavailable. Reconnect with a new token.",
        )),
        Err(error) => Err(error),
    }
}

fn remote_token_set(token: &str) -> Result<()> {
    SystemVault.set(REMOTE_TOKEN, token)
}

fn remote_token_clear() -> Result<()> {
    SystemVault.set(REMOTE_TOKEN, "")
}
