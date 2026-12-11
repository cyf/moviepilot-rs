//! Authenticated, opt-in loopback MCP transport. No independent database process is started.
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
use std::{collections::HashSet, net::IpAddr, str::FromStr, sync::Arc};
use tokio::{sync::oneshot, task::JoinHandle};
pub use types::*;

pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
#[derive(Default)]
pub(crate) struct Runtime {
    pub(crate) stopped: bool,
    pub(crate) port: Option<u16>,
    pub(crate) stop: Option<oneshot::Sender<()>>,
    pub(crate) task: Option<JoinHandle<()>>,
    pub(crate) error_code: Option<String>,
}
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Stored {
    pub config: McpConfig,
    pub token_revision: Option<String>,
}
fn secret_key(revision: &str) -> String {
    format!("mcp_token:{revision}")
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
impl Engine {
    pub(crate) fn stored_mcp(&self) -> Result<Stored> {
        Ok(self.db.get("mcp", "server")?.unwrap_or_default())
    }
    pub(crate) fn mcp_secret(&self, stored: &Stored) -> Result<Option<String>> {
        let Some(revision) = &stored.token_revision else {
            return Ok(None);
        };
        match self.vault.get(&secret_key(revision)) {
            Ok(token) if token.len() == 64 && token.bytes().all(|c| c.is_ascii_hexdigit()) => {
                Ok(Some(token))
            }
            Ok(_) => Ok(None),
            Err(error) if error.code == "credentials" => Ok(None),
            Err(error) => Err(error),
        }
    }
    pub fn mcp_state(&self) -> Result<McpState> {
        let stored = self.stored_mcp()?;
        let credential_saved = self.mcp_secret(&stored)?.is_some();
        let runtime = lock(&self.mcp_runtime)?;
        let running = !runtime.stopped
            && stored.config.enabled
            && runtime.port == Some(stored.config.port)
            && runtime
                .task
                .as_ref()
                .is_some_and(|task| !task.is_finished());
        let api_endpoint = running.then(|| {
            format!(
                "http://{}:{}/api",
                display_host(&stored.config.bind_address),
                runtime.port.unwrap_or_default()
            )
        });
        let endpoint = running.then(|| {
            format!(
                "http://{}:{}/mcp",
                display_host(&stored.config.bind_address),
                runtime.port.unwrap_or_default()
            )
        });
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
        if config.enabled && self.mcp_secret(&stored)?.is_none() {
            return Err(AppError::new(
                "mcp_credentials",
                "Generate an MCP access token before enabling the server.",
            ));
        }
        config.revision = id();
        stored.config = config;
        self.db.put("mcp", "server", &stored)?;
        crate::remote::server::refresh_listener(self, &stored).await?;
        self.emit("mcp", "MCP configuration saved");
        self.mcp_state()
    }
    pub async fn rotate_mcp_token(self: &Arc<Self>, revision: &str) -> Result<McpToken> {
        let _gate = self.mcp_config_gate.write().await;
        let mut stored = self.stored_mcp()?;
        if stored.config.revision != revision {
            return Err(changed());
        }
        let old = stored.token_revision.clone();
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let revision = id();
        self.vault.set(&secret_key(&revision), &token)?;
        stored.token_revision = Some(revision.clone());
        stored.config.revision = id();
        if let Err(error) = self.db.put("mcp", "server", &stored) {
            let _ = self.vault.set(&secret_key(&revision), "");
            return Err(error);
        }
        if let Some(old) = old {
            if self.vault.set(&secret_key(&old), "").is_err() {
                tracing::warn!("Could not remove an obsolete MCP token version");
            }
        }
        crate::remote::server::refresh_listener(self, &stored).await?;
        self.emit("mcp", "MCP access token rotated");
        Ok(McpToken {
            token,
            state: self.mcp_state()?,
        })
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
        let token = self
            .mcp_secret(&self.stored_mcp()?)?
            .ok_or_else(|| AppError::new("mcp_credentials", "Generate an MCP access token."))?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .http2_prior_knowledge()
            .timeout(std::time::Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let request = |body| {
            client
                .post(&endpoint)
                .bearer_auth(&token)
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
            let listed: serde_json::Value = serde_json::from_slice(
                &crate::metadata::bounded_bytes(response, 1024 * 1024).await?,
            )?;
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
}
