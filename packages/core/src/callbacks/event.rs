//! Media-server callback contract.
use crate::{AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

/// Frozen routing information for an accepted delivery. Credentials stay in
/// the OS vault and are deliberately absent from this receipt snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallbackServer {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub host: String,
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub receipt_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct MediaServerCallback {
    pub event: String,
    pub channel: String,
    pub server_name: Option<String>,
    pub item_type: Option<String>,
    pub item_name: Option<String>,
    pub item_id: Option<String>,
    pub item_path: Option<String>,
    pub season_id: Option<String>,
    pub episode_id: Option<String>,
    /// Provider vocabulary, e.g. `themoviedb`, not the desktop provider key.
    pub media_source: Option<String>,
    pub media_id: Option<String>,
    pub overview: Option<String>,
    pub percentage: Option<f64>,
    pub ip: Option<String>,
    pub device_name: Option<String>,
    pub client: Option<String>,
    pub user_name: Option<String>,
    pub image_url: Option<String>,
    pub item_favorite: Option<bool>,
    pub save_reason: Option<String>,
    pub item_isvirtual: Option<bool>,
    pub media_type: Option<String>,
    #[ts(type = "unknown")]
    pub json_object: Value,
}

impl Default for MediaServerCallback {
    fn default() -> Self {
        Self {
            event: String::new(),
            channel: String::new(),
            server_name: None,
            item_type: None,
            item_name: None,
            item_id: None,
            item_path: None,
            season_id: None,
            episode_id: None,
            media_source: None,
            media_id: None,
            overview: None,
            percentage: None,
            ip: None,
            device_name: None,
            client: None,
            user_name: None,
            image_url: None,
            item_favorite: None,
            save_reason: None,
            item_isvirtual: None,
            media_type: None,
            json_object: Value::Null,
        }
    }
}

impl MediaServerCallback {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.event.trim().is_empty()
            || self.event.len() > 256
            || self.event.chars().any(char::is_control)
            || self.channel.trim().is_empty()
            || self.channel.len() > 64
            || self.channel.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "callback_payload",
                "The callback payload does not match its configured media server.",
            ));
        }
        match (&self.media_source, &self.media_id) {
            (None, None) => Ok(()),
            (Some(source), Some(id))
                if !source.is_empty() && !id.trim().is_empty() && id.trim() != "0" =>
            {
                Ok(())
            }
            _ => Err(AppError::new(
                "callback_identity",
                "A media-server callback must have a complete nonzero metadata identity.",
            )),
        }?;
        if serde_json::to_vec(self)?.len() > 48 * 1024 {
            return Err(AppError::new(
                "callback_payload",
                "The normalized callback exceeds the event snapshot limit.",
            ));
        }
        Ok(())
    }
}
