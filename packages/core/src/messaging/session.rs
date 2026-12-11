use crate::{downloads::connections::DownloadDestination, models::*};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Intent {
    Search,
    Research,
    Subscribe,
    Upgrade,
}

/// Public immutable facts only. Tracker URLs and original provider GUIDs never
/// enter a conversation document, including after a daemon restart.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ResourceChoice {
    pub id: String,
    pub title: String,
    pub indexer: String,
    pub size: f64,
    pub seeders: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct DestinationChoice {
    pub name: String,
    pub directory: Option<String>,
    pub policy_revision: Option<String>,
    pub choice_id: Option<String>,
    pub destination: DownloadDestination,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub(super) enum View {
    Media {
        intent: Intent,
        query: String,
        candidates: Vec<Media>,
        page: usize,
        season_hint: Option<u32>,
    },
    Seasons {
        intent: Intent,
        media: Media,
        seasons: Vec<u32>,
        page: usize,
    },
    Resources {
        media: Media,
        season: Option<u32>,
        resources: Vec<ResourceChoice>,
        page: usize,
    },
    Destinations {
        media: Media,
        season: Option<u32>,
        release: ResourceChoice,
        choices: Vec<DestinationChoice>,
        page: usize,
        /// True when the user chose automatic resource selection (`0` / Auto).
        #[serde(default)]
        automatic: bool,
    },
    Download {
        media: Media,
        season: Option<u32>,
        release: ResourceChoice,
        destination: DestinationChoice,
        /// True when confirming an automatic selection that may create a fallback subscription.
        #[serde(default)]
        automatic: bool,
    },
    Subscribe {
        subscription: Subscription,
    },
    Subscriptions {
        entries: Vec<Subscription>,
        page: usize,
    },
    Subscription {
        entry: Subscription,
    },
    Delete {
        entry: Subscription,
    },
    Done {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Session {
    pub id: String,
    pub view_id: String,
    pub receiver_revision: String,
    pub channel_revision: String,
    pub chat_id: String,
    pub user_id: String,
    pub language: String,
    pub created_at: String,
    pub expires_at: String,
    pub message_id: Option<String>,
    pub view: View,
}

impl Session {
    pub fn fresh_view(&mut self, view: View) {
        self.view_id = uuid::Uuid::new_v4().simple().to_string()[..8].into();
        self.view = view;
    }
}
