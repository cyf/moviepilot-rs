pub mod accounts;
pub mod agent;
pub mod automation;
pub mod backups;
mod cache;
pub mod callbacks;
pub mod catalog;
pub mod classification;
pub mod commands;
pub mod control;
pub mod dashboard;
pub mod db;
pub mod downloads;
pub mod episode_groups;
pub mod error;
pub mod filters;
pub mod intake;
pub mod library;
pub mod mcp;
pub mod media_server;
pub mod messaging;
pub mod metadata;
pub mod models;
pub mod music;
pub mod naming;
pub mod nfo;
pub mod notifications;
pub mod operations;
pub mod organize;
pub mod plugins;
pub mod postprocess;
mod profile;
pub mod providers;
pub mod recognize;
pub mod remote;
pub mod rss;
pub mod scrape;
pub mod search;
pub mod service;
pub mod sites;
pub mod storage_browser;
pub mod subscriptions;
pub mod subtitles;
pub mod tools;
pub mod torrent;
pub mod vault;
pub mod webhooks;
pub mod workflows;
mod xml;

pub use error::{AppError, Result};
pub use service::Engine;

pub fn in_docker_container() -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("DOCKER_CONTAINER").is_some_and(|value| value == "true")
}
