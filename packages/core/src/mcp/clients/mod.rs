//! Outbound MCP connections. Discovery is explicit; only reviewed assistant calls execute tools.
mod events;
#[cfg(test)]
#[path = "../../../tests/unit/mcp/clients/mod.rs"]
mod tests;
mod transport;
mod types;
pub use types::*;

use crate::{
    service::{id, lock, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path, sync::Arc, time::Duration};

#[derive(Clone, Serialize, Deserialize)]
struct SavedClient {
    config: McpClientConfig,
    credential_revision: Option<String>,
    credential_names: Vec<String>,
    tools: Vec<McpClientTool>,
    discovered_at: Option<String>,
}
pub(super) fn failure(code: &str) -> AppError {
    AppError::new(
        code,
        "Check the saved external MCP connection and tool history before retrying.",
    )
}
fn text(value: &str, bound: usize, empty: bool) -> Result<()> {
    if (!empty && value.trim().is_empty())
        || value.len() > bound
        || value.chars().any(char::is_control)
    {
        return Err(failure("mcp_client_configuration"));
    }
    Ok(())
}
fn secret_key(id: &str, revision: &str) -> String {
    format!("mcp_client_credential:{id}:{revision}")
}
fn same_target(a: &McpClientConfig, b: &McpClientConfig) -> bool {
    a.transport == b.transport
        && a.url == b.url
        && a.command == b.command
        && a.arguments == b.arguments
        && a.working_directory == b.working_directory
}
fn validate(
    config: &mut McpClientConfig,
    credentials: Option<&McpClientCredentials>,
) -> Result<()> {
    text(&config.name, 100, false)?;
    if !(1..=600).contains(&config.timeout_seconds) {
        return Err(failure("mcp_client_configuration"));
    }
    match config.transport {
        McpClientTransport::Stdio => {
            text(&config.command, 2048, false)?;
            text(&config.working_directory, 4096, true)?;
            if config.arguments.len() > 64
                || config
                    .arguments
                    .iter()
                    .any(|arg| text(arg, 4096, true).is_err())
                || config.arguments.iter().map(String::len).sum::<usize>() > 32768
                || (!config.working_directory.is_empty()
                    && !Path::new(&config.working_directory).is_absolute())
            {
                return Err(failure("mcp_client_configuration"));
            }
            config.url.clear();
        }
        _ => {
            text(&config.url, 2048, false)?;
            crate::providers::endpoint(&config.url, "")
                .map_err(|_| failure("mcp_client_configuration"))?;
            config.command.clear();
            config.arguments.clear();
            config.working_directory.clear();
        }
    }
    if let Some(credentials) = credentials {
        if serde_json::to_vec(credentials)?.len() > 65536
            || credentials.headers.len() + credentials.environment.len() > 32
        {
            return Err(failure("mcp_client_configuration"));
        }
        if (config.transport == McpClientTransport::Stdio && !credentials.headers.is_empty())
            || (config.transport != McpClientTransport::Stdio
                && !credentials.environment.is_empty())
        {
            return Err(failure("mcp_client_configuration"));
        }
        let mut headers = HashSet::new();
        for (key, value) in &credentials.headers {
            let key = key.to_ascii_lowercase();
            if !headers.insert(key.clone())
                || matches!(
                    key.as_str(),
                    "host"
                        | "content-length"
                        | "transfer-encoding"
                        | "connection"
                        | "content-type"
                        | "accept"
                        | "cookie2"
                        | "upgrade"
                )
                || key.starts_with("mcp-")
                || key.starts_with("proxy-")
                || reqwest::header::HeaderName::from_bytes(key.as_bytes()).is_err()
                || reqwest::header::HeaderValue::from_str(value).is_err()
                || value.len() > 8192
            {
                return Err(failure("mcp_client_configuration"));
            }
        }
        for (key, value) in &credentials.environment {
            if key.len() > 100
                || !key
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || value.contains('\0')
                || value.len() > 8192
            {
                return Err(failure("mcp_client_configuration"));
            }
        }
    }
    Ok(())
}

impl Engine {
    fn saved_mcp_client(&self, id: &str) -> Result<SavedClient> {
        self.db
            .get("mcp_clients", id)?
            .ok_or_else(|| failure("mcp_client_missing"))
    }
    fn mcp_client_credentials(&self, saved: &SavedClient) -> Result<McpClientCredentials> {
        let Some(revision) = &saved.credential_revision else {
            return Ok(McpClientCredentials::default());
        };
        let value = self
            .vault
            .get(&secret_key(&saved.config.id, revision))
            .map_err(|error| {
                if error.code == "credentials" {
                    failure("mcp_client_credentials")
                } else {
                    error
                }
            })?;
        serde_json::from_str(&value).map_err(|_| failure("mcp_client_credentials"))
    }
    fn public_mcp_client(&self, saved: SavedClient) -> Result<McpClient> {
        let credential_saved = match self.mcp_client_credentials(&saved) {
            Ok(_) => saved.credential_revision.is_some(),
            Err(error) if error.code == "mcp_client_credentials" => false,
            Err(error) => return Err(error),
        };
        Ok(McpClient {
            config: saved.config,
            credential_saved,
            credential_names: saved.credential_names,
            tools: saved.tools,
            discovered_at: saved.discovered_at,
        })
    }
    pub fn mcp_clients(&self) -> Result<Vec<McpClient>> {
        self.db
            .list::<SavedClient>("mcp_clients")?
            .into_iter()
            .map(|saved| self.public_mcp_client(saved))
            .collect()
    }
    pub fn save_mcp_client(
        &self,
        mut config: McpClientConfig,
        credentials: Option<McpClientCredentials>,
    ) -> Result<McpClient> {
        let _gate = lock(&self.mcp_client_config_gate)?;
        validate(&mut config, credentials.as_ref())?;
        let old = if config.id.is_empty() {
            if !config.revision.is_empty()
                || self.db.list::<SavedClient>("mcp_clients")?.len() >= 20
            {
                return Err(failure("mcp_client_configuration"));
            }
            config.id = id();
            None
        } else {
            let old = self.saved_mcp_client(&config.id)?;
            if old.config.revision != config.revision {
                return Err(failure("mcp_client_changed"));
            }
            if !same_target(&old.config, &config)
                && old.credential_revision.is_some()
                && credentials.is_none()
            {
                return Err(failure("mcp_client_credential_target"));
            }
            Some(old)
        };
        config.revision = id();
        // Any edit requires explicit rediscovery before new conversations can select its tools.
        let mut saved = SavedClient {
            config,
            credential_revision: old.as_ref().and_then(|o| o.credential_revision.clone()),
            credential_names: old
                .as_ref()
                .map(|o| o.credential_names.clone())
                .unwrap_or_default(),
            tools: vec![],
            discovered_at: None,
        };
        let mut new_key = None;
        if let Some(credentials) = credentials {
            saved.credential_names = credentials
                .headers
                .keys()
                .map(|key| format!("header:{key}"))
                .chain(
                    credentials
                        .environment
                        .keys()
                        .map(|key| format!("env:{key}")),
                )
                .collect();
            if saved.credential_names.is_empty() {
                saved.credential_revision = None;
            } else {
                let revision = id();
                let key = secret_key(&saved.config.id, &revision);
                self.vault
                    .set(&key, &serde_json::to_string(&credentials)?)?;
                saved.credential_revision = Some(revision);
                new_key = Some(key);
            }
        }
        if let Err(error) = self.db.put("mcp_clients", &saved.config.id, &saved) {
            if let Some(key) = new_key {
                let _ = self.vault.set(&key, "");
            }
            return Err(error);
        }
        if let Some(old) = old {
            if old.credential_revision != saved.credential_revision {
                if let Some(revision) = old.credential_revision {
                    let _ = self.vault.set(&secret_key(&old.config.id, &revision), "");
                }
            }
        }
        self.emit("mcp_clients", "External MCP connection saved");
        self.public_mcp_client(saved)
    }
    pub fn delete_mcp_client(&self, id: &str, revision: &str) -> Result<()> {
        let _gate = lock(&self.mcp_client_config_gate)?;
        let saved = self.saved_mcp_client(id)?;
        if saved.config.revision != revision {
            return Err(failure("mcp_client_changed"));
        }
        self.db.delete("mcp_clients", id)?;
        if let Some(revision) = saved.credential_revision {
            let _ = self.vault.set(&secret_key(id, &revision), "");
        }
        self.emit("mcp_clients", "External MCP connection removed");
        Ok(())
    }
    pub fn mcp_client_tools(&self) -> Result<Vec<McpClientTool>> {
        Ok(self
            .db
            .list::<SavedClient>("mcp_clients")?
            .into_iter()
            .filter(|saved| saved.config.enabled)
            .flat_map(|saved| saved.tools)
            .collect())
    }
    pub async fn discover_mcp_client(&self, id: &str, revision: &str) -> Result<McpClient> {
        let _permit = self
            .mcp_client_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let saved = self.saved_mcp_client(id)?;
        if saved.config.revision != revision {
            return Err(failure("mcp_client_changed"));
        }
        let credentials = self.mcp_client_credentials(&saved)?;
        let tools = deadline(&saved.config, async {
            let mut session = transport::Session::open(&saved.config, &credentials).await?;
            session.initialize().await?;
            list_tools(&mut session, &saved.config).await
        })
        .await?;
        let _gate = lock(&self.mcp_client_config_gate)?;
        let mut current = self.saved_mcp_client(id)?;
        if current.config.revision != saved.config.revision {
            return Err(failure("mcp_client_changed"));
        }
        current.tools = tools;
        current.discovered_at = Some(now());
        self.db.put("mcp_clients", id, &current)?;
        self.emit("mcp_clients", "External MCP tools discovered");
        self.public_mcp_client(current)
    }
    pub(crate) async fn call_mcp_client_tool(
        self: &Arc<Self>,
        binding: &McpClientTool,
        arguments: &Value,
    ) -> Result<Value> {
        let saved = self.saved_mcp_client(&binding.server_id)?;
        if !saved.config.enabled
            || saved.config.revision != binding.server_revision
            || !saved.tools.contains(binding)
        {
            return Err(failure("mcp_client_changed"));
        }
        if !arguments.is_object() || serde_json::to_vec(arguments)?.len() > 32768 {
            return Err(failure("tool_arguments"));
        }
        let credentials = self.mcp_client_credentials(&saved)?;
        self.journal_service_tool(
            &binding.name,
            Some(binding.label()),
            Duration::from_secs(u64::from(saved.config.timeout_seconds) + 1),
            deadline(&saved.config, async {
                let mut session = transport::Session::open(&saved.config, &credentials).await?;
                session.initialize().await?;
                // A restarted server may advertise a changed schema despite unchanged local settings.
                if !list_tools(&mut session, &saved.config)
                    .await?
                    .contains(binding)
                {
                    return Err(failure("mcp_client_changed"));
                }
                let current = self.saved_mcp_client(&binding.server_id)?;
                if !current.config.enabled
                    || current.config.revision != binding.server_revision
                    || !current.tools.contains(binding)
                {
                    return Err(failure("mcp_client_changed"));
                }
                let result = session
                    .request(
                        "tools/call",
                        json!({"name":binding.original_name,"arguments":arguments}),
                    )
                    .await?;
                if !result.is_object()
                    || (!result["isError"].is_null() && !result["isError"].is_boolean())
                    || !result["content"].is_array()
                    || result["content"].as_array().is_some_and(|c| c.len() > 128)
                {
                    return Err(failure("mcp_client_response"));
                }
                Ok(result)
            }),
        )
        .await
    }
}
async fn deadline<T>(
    config: &McpClientConfig,
    operation: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::time::timeout(
        Duration::from_secs(u64::from(config.timeout_seconds)),
        operation,
    )
    .await
    .map_err(|_| failure("mcp_client_timeout"))?
}
async fn list_tools(
    session: &mut transport::Session,
    config: &McpClientConfig,
) -> Result<Vec<McpClientTool>> {
    let mut tools = Vec::new();
    let mut names = HashSet::new();
    let mut cursors = HashSet::new();
    let mut cursor = None;
    let mut bytes = 0;
    for _ in 0..20 {
        let params = cursor
            .as_ref()
            .map(|cursor| json!({"cursor":cursor}))
            .unwrap_or_else(|| json!({}));
        let page = session.request("tools/list", params).await?;
        bytes += serde_json::to_vec(&page)?.len();
        if bytes > 2 * 1024 * 1024 {
            return Err(failure("mcp_client_response"));
        }
        for item in page["tools"]
            .as_array()
            .ok_or_else(|| failure("mcp_client_response"))?
        {
            let name = item["name"]
                .as_str()
                .ok_or_else(|| failure("mcp_client_response"))?;
            let description = item["description"].as_str().unwrap_or_default();
            let schema = &item["inputSchema"];
            if name.is_empty()
                || name.len() > 128
                || name.chars().any(char::is_control)
                || description.len() > 4096
                || schema["type"] != "object"
                || !schema.is_object()
                || serde_json::to_vec(schema)?.len() > 32768
                || !names.insert(name.to_owned())
                || tools.len() >= 128
            {
                return Err(failure("mcp_client_response"));
            }
            let digest = hex::encode(Sha256::digest(format!("{}:{name}", config.id)));
            tools.push(McpClientTool {
                name: format!("mcp_{}", &digest[..48]),
                original_name: name.into(),
                server_id: config.id.clone(),
                server_revision: config.revision.clone(),
                server_name: config.name.clone(),
                description: description.into(),
                input_schema: schema.clone(),
            });
        }
        cursor = match page.get("nextCursor").filter(|v| !v.is_null()) {
            None => {
                tools.sort_by(|a, b| a.original_name.cmp(&b.original_name));
                return Ok(tools);
            }
            Some(value) => Some(
                value
                    .as_str()
                    .filter(|cursor| {
                        !cursor.is_empty()
                            && cursor.len() <= 2048
                            && !cursor.chars().any(char::is_control)
                    })
                    .ok_or_else(|| failure("mcp_client_response"))?
                    .to_owned(),
            ),
        };
        if !cursors.insert(cursor.clone()) {
            return Err(failure("mcp_client_response"));
        }
    }
    Err(failure("mcp_client_response"))
}
