//! Bounded callback enrichment and restart-safe Jellyfin deletion-path recovery.
//! No callback can request a filesystem mutation.
use super::ServerConnection;
use crate::{
    callbacks::{
        event::{CallbackServer, MediaServerCallback},
        parse, CallbackReceipt, CallbackReceiptState,
    },
    db::write_document,
    providers::{endpoint, media_servers::valid_id},
    service::{lock, now},
    Engine, Result,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, time::Duration};

const PATHS: &str = "callback_item_paths";
const DELETIONS: &str = "callback_deleted_paths";
const ENRICHMENT_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct ObservedPath {
    path: String,
    observed_at: String,
}
#[derive(Serialize, Deserialize)]
struct DeletedPath {
    receipt_id: String,
    path: Option<String>,
    /// Used for retention ordering; empty for legacy rows (pruned first when over cap).
    #[serde(default)]
    created_at: String,
}
fn key(host: &str, item: &str) -> String {
    hex::encode(Sha256::digest(format!("{host}\0{item}")))
}
fn normalized_host(host: &str) -> Result<String> {
    let host = endpoint(host, "")?;
    url::Url::parse(&host)
        .map(|url| url.to_string())
        .map_err(|_| parse::invalid())
}
fn recent(observed_at: &str) -> bool {
    DateTime::parse_from_rfc3339(observed_at)
        .is_ok_and(|date| date > Utc::now() - chrono::Duration::days(30))
}
fn detail_id<'a>(kind: &str, item_id: &'a str) -> Option<&'a str> {
    if kind != "plex" {
        return valid_id(item_id).then_some(item_id);
    }
    let item_id = item_id
        .strip_prefix("/library/metadata/")
        .unwrap_or(item_id);
    let item_id = item_id.strip_suffix("/children").unwrap_or(item_id);
    valid_id(item_id).then_some(item_id)
}
fn safe_image(connection: &ServerConnection, value: &Value, item_id: &str) -> Option<String> {
    if connection.kind == "plex" {
        let art = value.get("art")?.as_str()?;
        if !art.starts_with("/library/metadata/")
            || art.contains('?')
            || art.contains('#')
            || art.contains("..")
        {
            return None;
        }
        endpoint(&connection.host, art).ok()
    } else {
        let parent = value
            .get("ParentBackdropItemId")
            .and_then(Value::as_str)
            .filter(|id| valid_id(id));
        let has_backdrop = value
            .get("BackdropImageTags")
            .and_then(Value::as_array)
            .is_some_and(|tags| !tags.is_empty());
        if !has_backdrop && parent.is_none() {
            return None;
        }
        let id = parent.unwrap_or(item_id);
        // Never append the API credential to a URL persisted in an event.
        endpoint(&connection.host, &format!("Items/{id}/Images/Backdrop")).ok()
    }
}

impl Engine {
    fn remember_callback_path(&self, host: &str, item: &str, path: &str) -> Result<()> {
        let cutoff = (Utc::now() - chrono::Duration::days(30)).to_rfc3339();
        self.db.write_once(|tx| {
            write_document(
                tx,
                PATHS,
                &key(host, item),
                &ObservedPath {
                    path: path.into(),
                    observed_at: now(),
                },
            )?;
            let ids = tx.list_ids(PATHS)?;
            let mut entries = Vec::with_capacity(ids.len());
            for id in ids {
                if let Some(entry) = tx.get::<ObservedPath>(PATHS, &id)? {
                    entries.push((id, entry));
                }
            }
            entries.sort_by(|(_, left), (_, right)| right.observed_at.cmp(&left.observed_at));
            for (index, (id, entry)) in entries.into_iter().enumerate() {
                if entry.observed_at < cutoff || index >= 10_000 {
                    tx.delete(PATHS, &id)?;
                }
            }
            Ok(())
        })
    }
    fn consume_callback_path(
        &self,
        server: &CallbackServer,
        host: &str,
        item: &str,
        event: &mut MediaServerCallback,
    ) -> Result<()> {
        self.db.write_once(|tx| {
            let item_key = key(host, item);
            let receipt_key = server
                .receipt_id
                .as_deref()
                .map(|receipt| key(&item_key, receipt));
            if let Some(receipt_key) = &receipt_key {
                if let Some(saved) = tx.get::<DeletedPath>(DELETIONS, receipt_key)? {
                    event.item_path = saved.path;
                    return event.validate();
                }
            }
            let observed = tx.get::<ObservedPath>(PATHS, &item_key)?;
            event.item_path = event.item_path.clone().or_else(|| {
                observed
                    .filter(|entry| recent(&entry.observed_at))
                    .map(|entry| entry.path)
            });
            // Resolving a cached path can push an otherwise valid event over the
            // snapshot limit. Reject it before consuming the cache or journaling.
            event.validate()?;
            tx.delete(PATHS, &item_key)?;
            if let Some((receipt_key, receipt_id)) = receipt_key.zip(server.receipt_id.as_ref()) {
                write_document(
                    tx,
                    DELETIONS,
                    &receipt_key,
                    &DeletedPath {
                        receipt_id: receipt_id.clone(),
                        path: event.item_path.clone(),
                        created_at: now(),
                    },
                )?;
                // Keep in-progress receipts regardless of age. A replay after a
                // worker interruption must see the same consumed path, even before
                // the parent publishes the normalized event and terminal receipt.
                let pending: HashSet<String> = tx
                    .list::<CallbackReceipt>("callback_receipts")?
                    .into_iter()
                    .filter(|receipt| receipt.state == CallbackReceiptState::Pending)
                    .map(|receipt| receipt.id)
                    .collect();
                let mut entries = Vec::new();
                for id in tx.list_ids(DELETIONS)? {
                    if let Some(entry) = tx.get::<DeletedPath>(DELETIONS, &id)? {
                        entries.push((id, entry));
                    }
                }
                // Prefer recently written rows. Key order is not insertion order under Fjall.
                entries.sort_by(|(_, left), (_, right)| {
                    right
                        .created_at
                        .cmp(&left.created_at)
                        .then_with(|| right.receipt_id.cmp(&left.receipt_id))
                });
                for (index, (id, entry)) in entries.into_iter().enumerate() {
                    if index >= 1000 && !pending.contains(&entry.receipt_id) {
                        tx.delete(DELETIONS, &id)?;
                    }
                }
            }
            Ok(())
        })
    }
    fn callback_connection(&self, server: &CallbackServer) -> Option<ServerConnection> {
        let _gate = lock(&self.server_config_gate).ok()?;
        let connection = self.media_server_connection_on(Some(&server.id)).ok()?;
        (connection.id == server.id
            && connection.kind == server.kind
            && server
                .revision
                .as_deref()
                .is_none_or(|revision| revision == connection.revision)
            && normalized_host(&server.host).ok() == normalized_host(&connection.host).ok())
        .then_some(connection)
    }
    async fn callback_detail(&self, connection: &ServerConnection, item_id: &str) -> Result<Value> {
        let mut request = if connection.kind == "plex" {
            self.http
                .get(endpoint(
                    &connection.host,
                    &format!("library/metadata/{item_id}"),
                )?)
                .header("X-Plex-Token", &connection.credential)
                .header("Accept", "application/json")
        } else {
            self.http
                .get(endpoint(&connection.host, "Items")?)
                .header("X-Emby-Token", &connection.credential)
                .query(&[
                    ("Ids", item_id),
                    ("Limit", "1"),
                    (
                        "Fields",
                        "ProviderIds,Path,BackdropImageTags,ParentBackdropItemId",
                    ),
                ])
        };
        request = request.timeout(ENRICHMENT_TIMEOUT);
        let mut response = request.send().await?;
        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|size| size > MAX_RESPONSE_BYTES as u64)
        {
            return Err(parse::invalid());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return Err(parse::invalid());
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| parse::invalid())?;
        let rows = if connection.kind == "plex" {
            value
                .get("MediaContainer")
                .and_then(|value| value.get("Metadata"))
        } else {
            value.get("Items")
        };
        let rows = rows
            .and_then(Value::as_array)
            .filter(|rows| rows.len() == 1)
            .ok_or_else(parse::invalid)?;
        let detail = rows[0].clone();
        // A server must identify the requested item before its path/identity
        // can enrich the sender's event. Never substitute a different copy.
        let returned = if connection.kind == "plex" {
            detail.get("ratingKey").or_else(|| detail.get("key"))
        } else {
            detail.get("Id")
        };
        let returned = returned
            .and_then(|value| {
                value
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| value.as_u64().map(|id| id.to_string()))
            })
            .ok_or_else(parse::invalid)?;
        if detail_id(&connection.kind, &returned) != Some(item_id) {
            return Err(parse::invalid());
        }
        Ok(detail)
    }

    async fn zspace_callback_image(
        &self,
        connection: &ServerConnection,
        item_id: &str,
    ) -> Result<Option<String>> {
        let host = connection
            .host
            .trim_end_matches('/')
            .trim_end_matches("/emby");
        let response = self
            .http
            .get(endpoint(
                host,
                &format!("emby/Items/{item_id}/RemoteImages"),
            )?)
            .header("X-Emby-Token", &connection.credential)
            .timeout(ENRICHMENT_TIMEOUT)
            .send()
            .await?;
        let response = crate::providers::checked(response).await?;
        let bytes = crate::metadata::bounded_bytes(response, MAX_RESPONSE_BYTES).await?;
        let result: Value = serde_json::from_slice(&bytes).map_err(|_| parse::invalid())?;
        let image = result["Images"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|image| image["ProviderName"] == "TheMovieDb" && image["Type"] == "Backdrop")
            .filter_map(|image| image["Url"].as_str())
            .find_map(|image| {
                let url = url::Url::parse(image).ok()?;
                (url.scheme() == "https"
                    && url.host_str() == Some("image.tmdb.org")
                    && url.port().is_none()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none())
                .then(|| url.to_string())
            });
        Ok(image)
    }

    pub async fn normalize_media_server_callback(
        &self,
        server: &CallbackServer,
        payload: Value,
    ) -> Result<MediaServerCallback> {
        let mut event = parse::parse(server, payload)?;
        let host = normalized_host(&server.host)?;
        if server.kind == "zspace" {
            if let Some(item) = event.item_id.as_deref().filter(|id| valid_id(id)) {
                let host = host.trim_end_matches('/').trim_end_matches("/emby");
                event.image_url =
                    endpoint(host, &format!("emby/Items/{item}/Images/Backdrop")).ok();
                if let Some(connection) = self.callback_connection(server) {
                    if let Ok(Some(image)) = self.zspace_callback_image(&connection, item).await {
                        if self
                            .callback_connection(server)
                            .is_some_and(|current| current.key == connection.key)
                        {
                            event.image_url = Some(image);
                        }
                    }
                }
            }
            event.validate()?;
            return Ok(event);
        }
        if server.kind == "jellyfin" && event.event == "ItemDeleted" {
            if let Some(item) = event.item_id.clone() {
                self.consume_callback_path(server, &host, &item, &mut event)?;
            }
            // No connection lookup, metadata request or image request is valid
            // for an already deleted item, even when its path remains unknown.
            return Ok(event);
        }
        if let Some(connection) = self.callback_connection(server) {
            if let Some(item_id) = event
                .item_id
                .as_deref()
                .and_then(|id| detail_id(&server.kind, id))
            {
                let result = tokio::time::timeout(
                    ENRICHMENT_TIMEOUT,
                    self.callback_detail(&connection, item_id),
                )
                .await;
                if let Ok(Ok(detail)) = result {
                    if self
                        .callback_connection(server)
                        .is_some_and(|current| current.key == connection.key)
                    {
                        if server.kind == "emby"
                            && matches!(event.media_type.as_deref(), Some("Episode" | "Season"))
                            && event.item_isvirtual != Some(true)
                        {
                            if let Ok((source, id)) = parse::provider_identity(
                                detail.get("ProviderIds").unwrap_or(&Value::Null),
                            ) {
                                event.media_source = source;
                                event.media_id = id;
                            }
                        }
                        if server.kind == "jellyfin" && event.item_path.is_none() {
                            event.item_path = parse::path(&detail, "Path").ok().flatten();
                        }
                        event.image_url = safe_image(&connection, &detail, item_id);
                    }
                }
            }
        }
        // Enrichment can expand an event too. Cache only a publishable result.
        event.validate()?;
        if server.kind == "jellyfin" {
            if let Some((item, path)) = event.item_id.as_deref().zip(event.item_path.as_deref()) {
                self.remember_callback_path(&host, item, path)?;
            }
        }
        Ok(event)
    }
}
