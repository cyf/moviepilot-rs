use super::{download_url, DirectSite};
use crate::{
    metadata::bounded_bytes,
    subtitles::{subtitle_extension, SubtitleResult, MAX_SITE_SUBTITLE_BYTES},
    AppError, Result,
};
use reqwest::{
    header::{CONTENT_DISPOSITION, CONTENT_TYPE},
    Method,
};
use scraper::{ElementRef, Selector};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::LazyLock};
use url::Url;

fn select(css: &str) -> Result<Selector> {
    Selector::parse(css)
        .map_err(|_| AppError::new("subtitle_provider", "Invalid subtitle selector."))
}

fn invalid_selection() -> AppError {
    AppError::new(
        "subtitle_selection",
        "Refresh the release subtitles and select a file.",
    )
}

impl DirectSite {
    pub(in crate::sites) async fn release_subtitle_links(
        &self,
        release_guid: &str,
    ) -> Result<Vec<(SubtitleResult, Url)>> {
        let id = release_guid
            .strip_prefix(&format!("site:{}:", self.config.id))
            .and_then(|id| id.parse::<u64>().ok())
            .filter(|id| *id > 0)
            .ok_or_else(invalid_selection)?;
        let mut details = self.endpoint("details.php")?;
        details.query_pairs_mut().append_pair("id", &id.to_string());
        let request = self.request(Method::GET, details.clone(), true)?;
        let html = self.html_document(self.read(request).await?).await?;
        let document = crate::sites::nexus::document(&html)?;
        let subtitle_anchors = SUBTITLE_ANCHORS
            .as_ref()
            .ok_or_else(|| AppError::new("subtitle_provider", "Invalid subtitle selector."))?;
        let mut table_cells = Vec::new();
        for label in document.select(&select("td.rowhead")?) {
            if label.text().collect::<String>().trim() != "字幕" {
                continue;
            }
            table_cells.extend(
                label
                    .next_siblings()
                    .filter_map(ElementRef::wrap)
                    .filter(|element| element.value().name() == "td"),
            );
        }
        let div_sections: Vec<_> = document
            .select(&select("div.font-bold")?)
            .filter(|label| label.text().collect::<String>().trim() == "字幕")
            .filter_map(|label| {
                label
                    .next_siblings()
                    .filter_map(ElementRef::wrap)
                    .find(|element| element.value().name() == "div")
            })
            .collect();
        for (areas, classless) in [
            (&table_cells, true),
            (&table_cells, false),
            (&div_sections, true),
        ] {
            let mut links = Vec::new();
            let mut seen = HashSet::new();
            for anchor in areas.iter().flat_map(|area| {
                area.select(subtitle_anchors)
                    .filter(|anchor| !classless || anchor.value().attr("class").is_none())
            }) {
                let attributes = [
                    "href",
                    "data-url",
                    "data-href",
                    "data-link",
                    "data-download",
                    "data-download-url",
                ];
                let script = anchor.value().attr("onclick").unwrap_or_default();
                let candidates = attributes
                    .into_iter()
                    .filter_map(|key| anchor.value().attr(key))
                    .chain(SUBTITLE_SCRIPT_LINK.as_ref().into_iter().flat_map(|regex| {
                        regex
                            .captures_iter(script)
                            .filter_map(|capture| capture.get(1).map(|value| value.as_str()))
                    }));
                let title = anchor.text().collect::<String>();
                for candidate in candidates.map(str::trim).filter(|candidate| {
                    !candidate.is_empty() && candidate.len() <= 2048 && !candidate.starts_with('#')
                }) {
                    let Ok(url) = details.join(candidate) else {
                        continue;
                    };
                    let Ok(url) = download_url(url.as_str()) else {
                        continue;
                    };
                    if url.origin() != details.origin()
                        || url == details
                        || !seen.insert(url.clone())
                    {
                        continue;
                    }
                    let hash = Sha256::digest(url.as_str().as_bytes());
                    let id = hash[..8]
                        .iter()
                        .fold(0u64, |value, byte| (value << 8) | u64::from(*byte));
                    let name = title.trim();
                    links.push((
                        SubtitleResult {
                            file_id: (id & ((1 << 52) - 1)) + 1,
                            file_name: if name.is_empty() {
                                "subtitle".into()
                            } else {
                                name.chars().take(240).collect()
                            },
                            language: String::new(),
                            downloads: 0,
                        },
                        url,
                    ));
                    if links.len() == 50 {
                        return Ok(links);
                    }
                }
            }
            if !links.is_empty() {
                return Ok(links);
            }
        }
        Ok(Vec::new())
    }

    pub(in crate::sites) async fn fetch_release_subtitle(
        &self,
        release_guid: &str,
        file_id: u64,
    ) -> Result<(String, Vec<u8>)> {
        let (item, url) = self
            .release_subtitle_links(release_guid)
            .await?
            .into_iter()
            .find(|(item, _)| item.file_id == file_id)
            .ok_or_else(invalid_selection)?;
        let path_name = url
            .path_segments()
            .and_then(Iterator::last)
            .and_then(|name| {
                percent_encoding::percent_decode_str(name)
                    .decode_utf8()
                    .ok()
            })
            .filter(|name| subtitle_extension(name).is_some())
            .map(|name| name.into_owned());
        let request = self.request(Method::GET, url, true)?;
        let response = self.read(request).await?;
        if response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|header| header.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().starts_with("text/html"))
        {
            return Err(AppError::new(
                "subtitle_provider",
                "The site returned a page instead of a subtitle.",
            ));
        }
        let name = response
            .headers()
            .get(CONTENT_DISPOSITION)
            .and_then(|header| header.to_str().ok())
            .and_then(|header| {
                let parameters = header
                    .split(';')
                    .skip(1)
                    .filter_map(|parameter| parameter.trim().split_once('='));
                let extended = parameters.clone().find_map(|(key, value)| {
                    if !key.eq_ignore_ascii_case("filename*") {
                        return None;
                    }
                    let (encoding, value) = value.split_once('\'')?;
                    let (_, name) = value.split_once('\'')?;
                    if !encoding.eq_ignore_ascii_case("utf-8") {
                        return None;
                    }
                    percent_encoding::percent_decode_str(name)
                        .decode_utf8()
                        .ok()
                        .map(|name| name.into_owned())
                });
                extended.or_else(|| {
                    parameters
                        .filter_map(|(key, value)| {
                            key.eq_ignore_ascii_case("filename")
                                .then(|| value.trim_matches('"').to_owned())
                        })
                        .next()
                })
            })
            .or(path_name)
            .unwrap_or(item.file_name);
        let bytes = bounded_bytes(response, MAX_SITE_SUBTITLE_BYTES).await?;
        Ok((name, bytes))
    }
}

static SUBTITLE_ANCHORS: LazyLock<Option<Selector>> = LazyLock::new(|| select("a").ok());
static SUBTITLE_SCRIPT_LINK: LazyLock<Option<regex::Regex>> = LazyLock::new(|| {
    regex::Regex::new(
        r#"(?i)["']((?:https?:)?//[^"']+|/[^"']+|[^"']*(?:download|subtitle|subs?)[^"']*)["']"#,
    )
    .ok()
});
