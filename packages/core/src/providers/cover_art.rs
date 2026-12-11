//! Bounded Cover Art Archive access for reviewed local metadata writes.

use crate::{providers::endpoint, AppError, Result};
use reqwest::{redirect::Policy, Client};
use std::time::Duration;

pub const DEFAULT_COVERART_URL: &str = "https://coverartarchive.org";
const MAX_REDIRECTS: usize = 3;

pub struct CoverArtArchive {
    client: Client,
    base: String,
}

impl CoverArtArchive {
    pub fn new(base: &str) -> Result<Self> {
        let base_url = url::Url::parse(base.trim())
            .map_err(|_| AppError::new("configuration", "Enter a valid Cover Art Archive URL."))?;
        let origin = base_url.origin().ascii_serialization();
        let archive_redirects = base_url.host_str() == Some("coverartarchive.org");
        let client = Client::builder()
            .timeout(Duration::from_secs(25))
            .connect_timeout(Duration::from_secs(8))
            .user_agent("MoviePilot-Desktop/0.1")
            .redirect(Policy::custom(move |attempt| {
                if attempt.previous().len() >= MAX_REDIRECTS {
                    return attempt.stop();
                }
                let url = attempt.url();
                let same_origin = url.origin().ascii_serialization() == origin;
                let archive_host = url
                    .host_str()
                    .is_some_and(|host| host == "archive.org" || host.ends_with(".archive.org"));
                if url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
                    && (same_origin || archive_redirects && archive_host)
                {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .build()?;
        Ok(Self {
            client,
            base: base.trim().to_owned(),
        })
    }

    pub async fn release_front(&self, release_id: &str) -> Result<Vec<u8>> {
        uuid::Uuid::parse_str(release_id).map_err(|_| {
            AppError::new("music_tagging_artwork", "Invalid release cover identity.")
        })?;
        let url = endpoint(&self.base, &format!("release/{release_id}/front-500"))?;
        let response = self
            .client
            .get(url)
            .header("Accept", "image/jpeg, image/png")
            .send()
            .await?;
        let status = response.status();
        if status.as_u16() == 404 {
            return Err(AppError::new(
                "music_tagging_cover_missing",
                "Cover Art Archive has no front cover for this exact release.",
            ));
        }
        if status.as_u16() == 429 || status.is_server_error() {
            return Err(AppError::retryable(
                "music_tagging_cover_unavailable",
                "Cover Art Archive is temporarily unavailable. Try the preview again later.",
            ));
        }
        if !status.is_success() {
            return Err(AppError::new(
                "music_tagging_cover_missing",
                "Cover Art Archive could not provide this release cover.",
            ));
        }
        crate::metadata::bounded_bytes(response, 16 * 1024 * 1024).await
    }
}
