use super::connections::{error, selected};
use crate::{
    models::{
        MediaStatistics, OrganizationDay, ServerMediaCounts, ServerPlaybackItem,
        ServerPlaybackRequest,
    },
    music::organization::MusicOrganizationKind,
    service::lock,
    Engine, Result,
};
use chrono::{DateTime, Datelike, Local, NaiveDate};
use std::collections::{BTreeMap, HashSet};

impl Engine {
    pub async fn server_media_counts(&self, server_id: Option<&str>) -> Result<MediaStatistics> {
        let totals = if let Some(target) = server_id {
            self.count_on(target).await?
        } else {
            use futures_util::{stream, StreamExt};
            let targets = self.server_targets(false)?;
            let mut requests = Vec::new();
            for target in &targets {
                requests.push(self.count_on(target));
            }
            let mut results = stream::iter(requests).buffer_unordered(4);
            let mut totals = ServerMediaCounts::default();
            while let Some(result) = results.next().await {
                let Ok(counts) = result else { continue };
                totals.movies = totals.movies.saturating_add(counts.movies);
                totals.shows = totals.shows.saturating_add(counts.shows);
                totals.music = totals.music.saturating_add(counts.music);
                if let Some(episodes) = counts.episodes {
                    totals.episodes =
                        Some(totals.episodes.unwrap_or_default().saturating_add(episodes));
                }
            }
            totals
        };
        let (monthly, week) = self.organization_statistics(7)?;
        Ok(MediaStatistics {
            totals,
            monthly,
            week,
        })
    }

    pub(crate) fn organization_statistics(
        &self,
        days: u64,
    ) -> Result<(ServerMediaCounts, Vec<OrganizationDay>)> {
        let today = Local::now().date_naive();
        let mut week: BTreeMap<_, u32> = (0..days.clamp(1, 366))
            .map(|days| (today - chrono::Days::new(days), 0))
            .collect();
        let mut movies = HashSet::new();
        let mut shows = HashSet::new();
        let mut episodes = 0u32;
        let hidden = self.hidden_organization_history()?;
        for record in self.db.video_organization_history()? {
            let item = record.item;
            if hidden.contains(&item.id) {
                continue;
            }
            let Some(date) = record_organization_day(&mut week, &item.added_at) else {
                continue;
            };
            if date.year() != today.year() || date.month() != today.month() {
                continue;
            }
            let media = item.media;
            let identity = (media.provider, media.id, media.title, media.year);
            match media.kind.as_str() {
                "movie" => {
                    movies.insert(identity);
                }
                "tv" => {
                    shows.insert(identity);
                    let count = item
                        .recognition
                        .map_or(1, |recognition| recognition.episodes.len().max(1));
                    episodes = episodes.saturating_add(count as u32);
                }
                _ => {}
            }
        }
        let mut tracks = HashSet::new();
        for item in self.music_organization_history()? {
            if !hidden.contains(&item.id)
                && matches!(
                    item.kind,
                    MusicOrganizationKind::Audio | MusicOrganizationKind::CueImage
                )
            {
                if let Some(date) = record_organization_day(&mut week, &item.organized_at) {
                    if date.year() == today.year() && date.month() == today.month() {
                        tracks.insert(item.path);
                    }
                }
            }
        }
        Ok((
            ServerMediaCounts {
                movies: movies.len() as u32,
                shows: shows.len() as u32,
                episodes: Some(episodes),
                music: tracks.len() as u32,
            },
            week.into_iter()
                .map(|(date, count)| OrganizationDay {
                    date: date.to_string(),
                    count,
                })
                .collect(),
        ))
    }

    async fn count_on(&self, target: &str) -> Result<ServerMediaCounts> {
        let connection = {
            let _gate = lock(&self.server_config_gate)?;
            self.media_server_connection_on(Some(target))?
        };
        let counts = connection
            .provider
            .media_counts(&connection.libraries)
            .await?;
        let _gate = lock(&self.server_config_gate)?;
        if self.media_server_connection_on(Some(target))?.key != connection.key {
            return Err(error("server_changed"));
        }
        Ok(counts)
    }
    pub async fn server_continue_watching(
        &self,
        request: ServerPlaybackRequest,
    ) -> Result<Vec<ServerPlaybackItem>> {
        self.playback_list(request, false, None).await
    }

    pub async fn server_recently_added(
        &self,
        request: ServerPlaybackRequest,
    ) -> Result<Vec<ServerPlaybackItem>> {
        self.playback_list(request, true, None).await
    }

    pub async fn server_playback_for_user(
        &self,
        request: ServerPlaybackRequest,
        username: &str,
        latest: bool,
    ) -> Result<Vec<ServerPlaybackItem>> {
        let username = username.trim();
        if username.is_empty() || username.len() > 256 || username.chars().any(char::is_control) {
            return Err(error("server_validation"));
        }
        self.playback_list(request, latest, Some(username)).await
    }

    async fn playback_list(
        &self,
        request: ServerPlaybackRequest,
        latest: bool,
        username: Option<&str>,
    ) -> Result<Vec<ServerPlaybackItem>> {
        if !(1..=100).contains(&request.limit) {
            return Err(error("server_validation"));
        }
        let target = selected(request.server_id.as_deref());
        let connection = {
            let _gate = lock(&self.server_config_gate)?;
            self.media_server_connection_on(Some(target))?
        };
        let items = if let Some(username) = username {
            connection
                .provider
                .dashboard_for_user(&connection.libraries, username, latest)
                .await?
        } else if latest {
            connection
                .provider
                .recently_added(&connection.libraries, request.limit)
                .await?
        } else {
            connection
                .provider
                .continue_watching(&connection.libraries)
                .await?
        };
        let _gate = lock(&self.server_config_gate)?;
        if self.media_server_connection_on(Some(target))?.key != connection.key {
            return Err(error("server_changed"));
        }
        let mut seen = HashSet::new();
        Ok(items
            .into_iter()
            .filter(|item| seen.insert(item.id.clone()))
            .take(request.limit as usize)
            .collect())
    }
}

fn record_organization_day(
    week: &mut BTreeMap<NaiveDate, u32>,
    timestamp: &str,
) -> Option<NaiveDate> {
    let date = DateTime::parse_from_rfc3339(timestamp)
        .ok()?
        .with_timezone(&Local)
        .date_naive();
    if let Some(count) = week.get_mut(&date) {
        *count = count.saturating_add(1);
    }
    Some(date)
}
