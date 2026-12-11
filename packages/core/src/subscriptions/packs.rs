//! Complete-season upgrades share exact scopes with the acquisition ledger.
use crate::{automation, models::*, AppError, Result};
use chrono::{NaiveDate, Utc};

impl crate::Engine {
    pub(crate) async fn read_subscription_pack(&self, release: &Release) -> Result<Vec<u8>> {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(25))
            .connect_timeout(std::time::Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("MoviePilot-Desktop/0.1")
            .build()?;
        let mut url = url::Url::parse(&release.download_url).map_err(|_| unverified())?;
        for _ in 0..4 {
            if !matches!(url.scheme(), "http" | "https")
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
            {
                return Err(unverified());
            }
            // No provider or vault headers are forwarded to torrent links or redirect targets.
            let mut attempt = 0;
            let response = loop {
                let result = match client.get(url.clone()).send().await {
                    Ok(response) if response.status().is_redirection() => Ok(response),
                    Ok(response) => crate::providers::checked(response).await,
                    Err(error) => Err(AppError::from(error)),
                };
                match result {
                    Err(error) if error.retryable && attempt < 2 => {
                        tokio::time::sleep(std::time::Duration::from_millis(300 * (1 << attempt)))
                            .await;
                        attempt += 1;
                    }
                    result => break result?,
                }
            };
            if response.status().is_redirection() {
                let target = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or_else(unverified)?;
                url = url.join(target).map_err(|_| unverified())?;
                continue;
            }
            return crate::metadata::bounded_bytes(response, crate::torrent::MAX_TORRENT_BYTES)
                .await
                .map_err(|error| {
                    if error.code == "metadata_limit" {
                        AppError::new("torrent_format", "The torrent file exceeds the size limit.")
                    } else {
                        error
                    }
                });
        }
        Err(unverified())
    }
}

pub(super) fn full_scope(
    sub: &Subscription,
    metadata: Option<&SubscriptionMetadata>,
    candidate: &AcquisitionScope,
) -> Option<AcquisitionScope> {
    let season = sub.season?;
    let episodes: Vec<_> = if sub.episode_policy == EpisodePolicy::Metadata {
        let selected: Vec<_> = metadata?
            .episodes
            .iter()
            .filter(|episode| episode.episode >= sub.start_episode)
            .collect();
        // An ongoing season cannot be called a complete pack while known episodes are unaired.
        if selected.iter().any(|episode| {
            episode.air_date.as_deref().is_some_and(|date| {
                NaiveDate::parse_from_str(date, "%Y-%m-%d")
                    .is_ok_and(|date| date > Utc::now().date_naive())
            })
        }) {
            return None;
        }
        selected.iter().map(|episode| episode.episode).collect()
    } else {
        (sub.start_episode..=sub.end_episode?).collect()
    };
    if episodes.is_empty() {
        return None;
    }
    let target = AcquisitionScope::Episodes { season, episodes };
    automation::covers(candidate, &target).then_some(target)
}

pub(crate) fn unverified() -> AppError {
    AppError::new("subscription_pack_unverified", "The season pack has no inspectable torrent file. Choose a torrent file or a release with an explicit complete episode range.")
}
pub(crate) fn incomplete() -> AppError {
    AppError::new("subscription_pack_incomplete", "The torrent's video files do not cover the complete selected season. No download was submitted.")
}

pub(crate) fn verify_contents_with_words(
    data: &[u8],
    scope: &AcquisitionScope,
    words: &crate::recognize::words::Words,
) -> Result<()> {
    let AcquisitionScope::Episodes { season, episodes } = scope else {
        return Err(incomplete());
    };
    let files = crate::downloads::selection::inspect(data, *season, words)?;
    let mut found = std::collections::BTreeSet::new();
    for file in &files {
        found.extend(file.coverage.iter().copied());
    }
    if episodes.is_empty() || !episodes.iter().all(|episode| found.contains(episode)) {
        return Err(incomplete());
    }
    Ok(())
}
