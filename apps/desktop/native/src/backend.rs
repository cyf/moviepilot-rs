//! Desktop client of the persistent Rust daemon.
use moviepilot_core::{
    commands::CommandRequest,
    control::{Client, DesktopNotification, EventPage},
    models::Settings,
    remote::RemoteClient,
    AppError, Result,
};
use moviepilot_runtime::{self as runtime, LaunchSpec};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::sync::{watch, Mutex, Semaphore};

const REMOTE_FILE: &str = "remote-client.json";
const REMOTE_TOKEN: &str = "remote_client_token";
const KEYRING_SERVICE: &str = "rs.moviepilot";

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Local,
    Remote,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Preference {
    endpoint: Option<String>,
    target: Option<Target>,
}

#[derive(Clone, Serialize)]
pub struct Session {
    pub generation: u64,
    pub target: Target,
    endpoint: Option<String>,
    pub settings: Settings,
}

#[derive(Serialize)]
pub struct Selection {
    target: Target,
    local_available: bool,
    endpoint: Option<String>,
    session: Option<Session>,
}

#[derive(Clone)]
pub enum Connection {
    Local(Client),
    Remote(RemoteClient),
}

impl Connection {
    pub async fn next_desktop_notification(&self) -> Result<Option<DesktopNotification>> {
        match self {
            Self::Local(client) => client.next_desktop_notification().await,
            Self::Remote(client) => client.next_desktop_notification().await,
        }
    }

    pub async fn confirm_desktop_notification(&self, id: String, shown: bool) -> Result<()> {
        match self {
            Self::Local(client) => client.confirm_desktop_notification(id, shown).await,
            Self::Remote(client) => client.confirm_desktop_notification(id, shown).await,
        }
    }

    pub async fn execute(&self, command: CommandRequest) -> Result<serde_json::Value> {
        let request = serde_json::to_value(command)?;
        match self {
            Self::Local(client) => client.execute(&request).await,
            Self::Remote(client) => client.execute(&request).await,
        }
    }

    pub async fn settings(&self) -> Result<Settings> {
        Ok(serde_json::from_value(
            self.execute(CommandRequest::GetSettings).await?,
        )?)
    }

    pub async fn events(&self, cursor: Option<&str>) -> Result<EventPage> {
        match self {
            Self::Local(client) => client.events(cursor, 25).await,
            Self::Remote(client) => client.events(cursor, 25).await,
        }
    }
}

#[derive(Clone)]
pub struct Active {
    pub session: Session,
    pub connection: Connection,
}

pub struct Backend {
    root: PathBuf,
    pub gate: Mutex<()>,
    pub commands: Semaphore,
    active: watch::Sender<Option<Active>>,
}

impl Backend {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            gate: Mutex::new(()),
            // Leave four of the daemon's 16 command slots for settings, accounts and other clients.
            commands: Semaphore::new(12),
            active: watch::channel(None).0,
        }
    }

    fn preference(&self) -> Preference {
        match load_preference(&self.root) {
            Ok(saved) => saved,
            Err(error) => {
                tracing::warn!(code = %error.code, "Could not read the saved server selection");
                Preference::default()
            }
        }
    }

    async fn local_available(&self) -> bool {
        let isolated = std::env::var_os("MOVIEPILOT_TEST_DATA_DIR").is_some();
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let profile = if isolated {
                Ok(root)
            } else {
                runtime::default_profile()
            };
            profile.is_ok_and(|profile| {
                LaunchSpec::installed().is_ok_and(|launch| launch.available(&profile))
            }) || (!isolated && runtime::installed_service().is_some())
        })
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "Could not check for a local daemon");
            false
        })
    }

    pub async fn selection(&self, switching: bool) -> Selection {
        let local_available = self.local_available().await;
        let active = self.active.borrow().clone();
        let refreshed = if let Some(active) = active.filter(|_| !switching) {
            let settings = active.connection.settings().await;
            settings
                .ok()
                .map(|settings| (active.session.generation, settings))
        } else {
            None
        };
        let saved = self.preference();
        let mut session = self
            .active
            .borrow()
            .as_ref()
            .map(|active| active.session.clone());
        if let (Some(session), Some((generation, settings))) = (&mut session, refreshed) {
            if session.generation == generation {
                session.settings = settings;
            }
        }
        Selection {
            local_available,
            target: if !local_available {
                Target::Remote
            } else {
                saved.target.unwrap_or(if saved.endpoint.is_some() {
                    Target::Remote
                } else {
                    Target::Local
                })
            },
            endpoint: saved.endpoint,
            session,
        }
    }

    pub fn connected(&self) -> bool {
        self.active.borrow().is_some()
    }

    pub fn subscribe(&self) -> watch::Receiver<Option<Active>> {
        self.active.subscribe()
    }

    pub fn current(&self, generation: u64) -> Result<Active> {
        self.active
            .borrow()
            .as_ref()
            .filter(|active| active.session.generation == generation)
            .cloned()
            .ok_or_else(|| {
                AppError::new(
                    "desktop_server_changed",
                    "Choose a MoviePilot server or reload the current workspace.",
                )
            })
    }

    async fn start_local(&self) -> Result<Client> {
        let launch = LaunchSpec::installed()?;
        if std::env::var_os("MOVIEPILOT_TEST_DATA_DIR").is_some() {
            runtime::connect_or_start(&self.root, &launch).await
        } else {
            runtime::connect_or_start_default(&runtime::default_profile()?, &launch)
                .await
                .map(|(_, client)| client)
        }
    }

    pub async fn select(
        &self,
        target: Target,
        endpoint: Option<String>,
        username: Option<String>,
        password: Option<String>,
    ) -> Result<Session> {
        let _guard = self.gate.lock().await;
        let mut saved = self.preference();
        let password = password
            .filter(|password| !password.is_empty())
            .map(zeroize::Zeroizing::new);
        let mut session_token = None;
        let connection = match target {
            Target::Local => Connection::Local(self.start_local().await?),
            Target::Remote => {
                let endpoint = moviepilot_core::remote::normalize_endpoint(
                    endpoint.as_deref().unwrap_or_default(),
                )?;
                let client = match (
                    username.as_deref().filter(|username| !username.is_empty()),
                    password.as_ref(),
                ) {
                    (Some(username), Some(password)) => {
                        let client = RemoteClient::login(&endpoint, username, password).await?;
                        session_token =
                            Some(zeroize::Zeroizing::new(client.session_token().to_owned()));
                        client
                    }
                    (None, None) if saved.endpoint.as_deref() == Some(endpoint.as_str()) => {
                        let token = zeroize::Zeroizing::new(remote_token()?);
                        RemoteClient::connect(&endpoint, &token).await?
                    }
                    _ => {
                        return Err(AppError::new(
                            "remote_credentials",
                            "Enter the username and password for this server.",
                        ))
                    }
                };
                saved.endpoint = Some(client.endpoint().into());
                Connection::Remote(client)
            }
        };
        let settings = connection.settings().await?;
        saved.target = Some(target);

        let previous = if let Some(token) = session_token {
            let previous = match get_remote_token() {
                Ok(token) => token,
                Err(error) if error.code == "credentials" => String::new(),
                Err(error) => return Err(error),
            };
            set_remote_token(&token)?;
            Some(zeroize::Zeroizing::new(previous))
        } else {
            None
        };
        if let Err(error) = save_preference(&self.root, &saved) {
            if let Some(previous) = previous {
                if let Err(restore) = set_remote_token(&previous) {
                    tracing::error!(code = %restore.code, "Could not restore the previous server credential");
                }
            }
            return Err(error);
        }

        let generation = self
            .active
            .borrow()
            .as_ref()
            .map_or(1, |active| active.session.generation + 1);
        let session = Session {
            generation,
            target,
            endpoint: match &connection {
                Connection::Local(_) => None,
                Connection::Remote(client) => Some(client.endpoint().into()),
            },
            settings,
        };
        self.active.send_replace(Some(Active {
            session: session.clone(),
            connection,
        }));
        Ok(session)
    }

    pub async fn initialize_local(&self, username: String, password: String) -> Result<()> {
        self.start_local()
            .await?
            .initialize(username, password)
            .await?;
        Ok(())
    }

    pub async fn reconnect_local(&self, generation: u64) -> Result<()> {
        // The watcher may be interrupted by another selection. Attach only to
        // the selected profile and never launch a daemon in the background.
        let _guard = self.gate.lock().await;
        let mut active = self.current(generation)?;
        let Connection::Local(current) = &active.connection else {
            return Ok(());
        };
        let client = current.reconnect()?;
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
        active.connection = Connection::Local(client);
        self.active.send_replace(Some(active));
        Ok(())
    }

    pub async fn control_daemon(&self, stop: bool) -> Result<()> {
        let _guard = self.gate.lock().await;
        let mut active =
            self.active.borrow().clone().ok_or_else(|| {
                AppError::new("daemon_start", "Choose a MoviePilot server first.")
            })?;
        match &active.connection {
            Connection::Remote(client) if !stop => {
                client.status().await?;
            }
            Connection::Remote(_) => {}
            Connection::Local(client) if stop => match client.stop(true).await {
                Ok(_) => {}
                Err(error) if error.code == "engine_unavailable" => {}
                Err(error) => return Err(error),
            },
            Connection::Local(_) => {
                let client = self.start_local().await?;
                active.connection = Connection::Local(client);
                self.active.send_replace(Some(active));
            }
        }
        Ok(())
    }
}

fn load_preference(root: &Path) -> Result<Preference> {
    let bytes = match std::fs::read(root.join(REMOTE_FILE)) {
        Ok(bytes) if bytes.len() <= 4096 => bytes,
        Ok(_) => {
            return Err(AppError::new(
                "remote_configuration",
                "The saved remote server configuration is too large.",
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Preference::default())
        }
        Err(error) => return Err(error.into()),
    };
    let mut saved: Preference = serde_json::from_slice(&bytes).map_err(|_| {
        AppError::new(
            "remote_configuration",
            "The saved remote server configuration is invalid.",
        )
    })?;
    if let Some(endpoint) = saved.endpoint.as_mut() {
        *endpoint = moviepilot_core::remote::normalize_endpoint(endpoint)?;
    }
    Ok(saved)
}

fn save_preference(root: &Path, saved: &Preference) -> Result<()> {
    let path = root.join(REMOTE_FILE);
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, serde_json::to_vec(saved)?)?;
    std::fs::rename(temporary, path)?;
    Ok(())
}

fn remote_token() -> Result<String> {
    let token = get_remote_token().map_err(|error| {
        if error.code == "credentials" {
            AppError::new(
                "remote_credentials",
                "Sign in to this server with your username and password.",
            )
        } else {
            error
        }
    })?;
    if token.starts_with("mp_") && token.len() == 67 {
        Ok(token)
    } else {
        Err(AppError::new(
            "remote_credentials",
            "Sign in to this server with your username and password.",
        ))
    }
}

fn get_remote_token() -> Result<String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, REMOTE_TOKEN).map_err(remote_vault_error)?;
    entry.get_password().map_err(|error| match error {
        keyring::Error::NoEntry => {
            AppError::new("credentials", "Enter the access token for this server.")
        }
        error => remote_vault_error(error),
    })
}

fn set_remote_token(token: &str) -> Result<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, REMOTE_TOKEN).map_err(remote_vault_error)?;
    if token.is_empty() {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(remote_vault_error(error)),
        }
    } else {
        entry.set_password(token).map_err(remote_vault_error)
    }
}

fn remote_vault_error(_: keyring::Error) -> AppError {
    AppError::new(
        "credential_store",
        "Unlock the desktop credential store to use a saved access token.",
    )
}
