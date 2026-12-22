//! Shared HTTP server settings for REST, MCP and media server callbacks.
mod catalog;
pub mod clients;
mod types;
use crate::{
    service::{id, lock},
    AppError, Engine, Result,
};
pub(crate) use catalog::compact_schema;
pub use catalog::tool_page;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    net::{IpAddr, SocketAddr},
    str::FromStr,
    sync::{Arc, LazyLock},
};
use tokio::{sync::oneshot, task::JoinHandle};
pub use types::*;

pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
#[derive(Default)]
pub(crate) struct Runtime {
    pub(crate) stopped: bool,
    pub(crate) address: Option<SocketAddr>,
    pub(crate) stop: Option<oneshot::Sender<()>>,
    pub(crate) task: Option<JoinHandle<()>>,
    pub(crate) error_code: Option<String>,
}
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Stored {
    pub config: McpConfig,
}
fn changed() -> AppError {
    AppError::new(
        "mcp_changed",
        "MCP configuration changed. Reload it before saving or rotating the token.",
    )
}
pub(crate) fn bind_address(value: &str) -> Result<IpAddr> {
    let address = IpAddr::from_str(value).map_err(|_| {
        AppError::new(
            "mcp_configuration",
            "Use an explicit IPv4 or IPv6 bind address such as 127.0.0.1, 192.0.2.10 or 0.0.0.0.",
        )
    })?;
    Ok(address)
}
fn display_host(address: &str) -> String {
    match address {
        "0.0.0.0" => "127.0.0.1".into(),
        "::" => "[::1]".into(),
        value if value.contains(':') => format!("[{value}]"),
        value => value.into(),
    }
}
impl McpConfig {
    pub(crate) fn socket_address(&self) -> Result<SocketAddr> {
        Ok(SocketAddr::new(
            bind_address(&self.bind_address)?,
            self.port,
        ))
    }

    pub(crate) fn endpoint(&self, path: &str) -> String {
        format!(
            "http://{}:{}{path}",
            display_host(&self.bind_address),
            self.port
        )
    }
}

impl Engine {
    pub(crate) fn stored_mcp(&self) -> Result<Stored> {
        // The default tool list is built from the catalog. Reuse it for each HTTP request.
        static DEFAULT: LazyLock<McpConfig> = LazyLock::new(|| {
            let mut config = McpConfig::default();
            if crate::in_docker_container() {
                config.enabled = true;
                config.bind_address = "0.0.0.0".into();
            }
            config
        });
        Ok(self.db.get("mcp", "server")?.unwrap_or_else(|| Stored {
            config: DEFAULT.clone(),
        }))
    }
    pub fn mcp_state(&self) -> Result<McpState> {
        let stored = self.stored_mcp()?;
        let credential_saved = crate::accounts::Accounts::new(&self.db).initialized()?;
        let runtime = lock(&self.mcp_runtime)?;
        let running = !runtime.stopped
            && stored.config.enabled
            && runtime.address == Some(stored.config.socket_address()?)
            && runtime
                .task
                .as_ref()
                .is_some_and(|task| !task.is_finished());
        let api_endpoint = running.then(|| stored.config.endpoint("/api"));
        let endpoint = running.then(|| stored.config.endpoint("/mcp"));
        Ok(McpState {
            config: stored.config,
            credential_saved,
            running,
            endpoint,
            api_endpoint,
            error_code: runtime.error_code.clone(),
        })
    }
    pub async fn save_mcp_config(self: &Arc<Self>, mut config: McpConfig) -> Result<McpState> {
        let _gate = self.mcp_config_gate.write().await;
        let catalog = crate::tools::catalog();
        let mut unique = HashSet::new();
        bind_address(&config.bind_address)?;
        if config.port < 1024
            || config.tools.len() > catalog.len()
            || config
                .tools
                .iter()
                .any(|name| !unique.insert(name) || !catalog.iter().any(|tool| &tool.name == name))
            || config.enabled && config.tools.is_empty()
        {
            return Err(AppError::new("mcp_configuration","Choose a port from 1024 to 65535 and at least one known, unique tool when enabling MCP."));
        }
        let mut stored = self.stored_mcp()?;
        if stored.config.revision != config.revision {
            return Err(changed());
        }
        if config.enabled && !crate::accounts::Accounts::new(&self.db).initialized()? {
            return Err(AppError::new(
                "mcp_credentials",
                "Create the initial administrator before enabling the server.",
            ));
        }
        config.revision = id();
        stored.config = config;
        self.db.put("mcp", "server", &stored)?;
        crate::remote::server::refresh_listener(self, &stored).await?;
        self.emit("mcp", "MCP configuration saved");
        self.mcp_state()
    }
    pub async fn start_mcp_server(self: &Arc<Self>) -> Result<McpState> {
        let _gate = self.mcp_config_gate.write().await;
        lock(&self.mcp_runtime)?.stopped = false;
        crate::remote::server::refresh_listener(self, &self.stored_mcp()?).await?;
        self.mcp_state()
    }
    /// Stop runtime admission without changing the user's saved configuration.
    pub async fn stop_mcp_server(&self) -> Result<()> {
        crate::remote::server::stop_listener(self).await
    }
    pub async fn test_mcp_server(&self) -> Result<McpTestResult> {
        let state = self.mcp_state()?;
        let endpoint = state.endpoint.ok_or_else(|| {
            AppError::new(
                "mcp_unavailable",
                "Enable the MCP server and resolve any listener error before testing.",
            )
        })?;
        let accounts = crate::accounts::Accounts::new(&self.db);
        let owner = accounts
            .list()?
            .into_iter()
            .find(|account| account.enabled && account.role == crate::accounts::Role::SuperAdmin)
            .ok_or_else(|| AppError::new("mcp_credentials", "Create the initial administrator."))?;
        let token = accounts.issue_token(
            owner.id,
            crate::accounts::Access::Mcp {
                tools: state.config.tools.into_iter().collect(),
            },
            chrono::TimeDelta::minutes(1),
        )?;
        let result = check_listener(&endpoint, &token.token).await;
        accounts.revoke_token(owner.id, token.details.id)?;
        result
    }
}

async fn check_listener(endpoint: &str, token: &str) -> Result<McpTestResult> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .http2_prior_knowledge()
        .timeout(std::time::Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let request = |body| {
        client
            .post(endpoint)
            .bearer_auth(token)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", PROTOCOL_VERSIONS[0])
            .json(&body)
    };
    let response=request(serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":PROTOCOL_VERSIONS[0],"capabilities":{},"clientInfo":{"name":"MoviePilot connection test","version":env!("CARGO_PKG_VERSION")}}})).send().await?;
    let response = crate::providers::checked(response).await?;
    let initialized: serde_json::Value =
        serde_json::from_slice(&crate::metadata::bounded_bytes(response, 65536).await?)?;
    let mut tools = Vec::new();
    let mut cursor = None;
    let mut seen = HashSet::new();
    loop {
        let params = cursor.as_ref().map_or_else(
            || serde_json::json!({}),
            |cursor| serde_json::json!({"cursor":cursor}),
        );
        let response = request(
            serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":params}),
        )
        .send()
        .await?;
        let response = crate::providers::checked(response).await?;
        let listed: serde_json::Value =
            serde_json::from_slice(&crate::metadata::bounded_bytes(response, 1024 * 1024).await?)?;
        let page = listed["result"]["tools"].as_array().ok_or_else(|| {
            AppError::new(
                "mcp_response",
                "The MCP server returned an invalid tool list.",
            )
        })?;
        for tool in page {
            let name = tool["name"]
                .as_str()
                .filter(|name| seen.insert((*name).to_owned()))
                .ok_or_else(|| {
                    AppError::new(
                        "mcp_response",
                        "The MCP server returned an invalid tool list.",
                    )
                })?;
            tools.push(name.to_owned());
        }
        match listed["result"].get("nextCursor") {
            None => break,
            Some(value)
                if value.as_str().is_some()
                    && !page.is_empty()
                    && tools.len() < crate::tools::catalog().len() =>
            {
                cursor = Some(value.clone())
            }
            _ => {
                return Err(AppError::new(
                    "mcp_response",
                    "The MCP server returned an invalid tool cursor.",
                ))
            }
        }
    }
    Ok(McpTestResult {
        protocol_version: initialized["result"]["protocolVersion"]
            .as_str()
            .unwrap_or_default()
            .into(),
        tools,
    })
}
