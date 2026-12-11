use super::*;
use crate::sites::statistics::{
    parse::{clean, decimal, is_next_link, select, size, text},
    SiteAccount,
};
use scraper::ElementRef;
use std::collections::HashSet;

fn cells(row: ElementRef<'_>) -> Vec<ElementRef<'_>> {
    row.children()
        .filter_map(ElementRef::wrap)
        .filter(|element| matches!(element.value().name(), "td" | "th"))
        .collect()
}

fn count(value: &str) -> Option<u32> {
    value.trim().replace(',', "").parse().ok()
}

impl DirectSite {
    async fn ipt_html(&self, url: url::Url) -> Result<String> {
        self.html_document(self.read(self.request(Method::GET, url, true)?).await?)
            .await
    }

    pub(super) async fn ipt_search(
        &self,
        query: &str,
        kind: Option<ResourceMediaKind>,
        page: u32,
    ) -> Result<SiteSearchPage> {
        if page >= 5 {
            return Err(AppError::new("validation", "Invalid site search page."));
        }
        let mut url = self.endpoint(match kind {
            Some(ResourceMediaKind::Movie) => "t?72",
            Some(ResourceMediaKind::Tv) => "t?73",
            None => "t",
        })?;
        url.query_pairs_mut().append_pair("q", query);
        if page > 0 {
            url.query_pairs_mut()
                .append_pair("p", &(page + 1).to_string());
        }
        let html = self.ipt_html(url.clone()).await?;
        let document = crate::sites::nexus::document(&html)?;
        let table = document
            .select(&select!("table#torrents"))
            .next()
            .ok_or_else(invalid)?;
        let title_selector = select!("[title]");
        let headers: Vec<_> = table
            .select(&select!("thead th"))
            .map(|cell| {
                cell.select(&title_selector)
                    .next()
                    .or(Some(cell))
                    .and_then(|element| element.value().attr("title"))
                    .map(str::to_owned)
                    .unwrap_or_else(|| text(cell))
            })
            .collect();
        let mut releases = Vec::new();
        let mut seen = HashSet::new();
        let mut truncated = false;
        for row in table.select(&select!("tr")) {
            let Some(title) = row
                .select(&select!("a.hv, a[href^='/t/']"))
                .next()
                .map(text)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let Some(href) = row
                .select(&select!(
                    "a[href^='/download.php/'], a[href^='download.php/']",
                ))
                .next()
                .and_then(|element| element.value().attr("href"))
            else {
                continue;
            };
            let address = download_url(url.join(href).map_err(|_| invalid())?.as_str())?;
            let Some(id) = address
                .path()
                .rsplit('/')
                .next()
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|value| *value > 0)
            else {
                continue;
            };
            if address.origin() != self.base.origin() || !seen.insert(id) {
                continue;
            }
            if releases.len() == 200 {
                truncated = true;
                break;
            }
            let columns = cells(row);
            let at = |label: &str, default| {
                columns
                    .get(
                        headers
                            .iter()
                            .position(|header| header.eq_ignore_ascii_case(label))
                            .unwrap_or(default),
                    )
                    .map(|cell| text(*cell))
            };
            let size = at("Sort by size", 5)
                .as_deref()
                .and_then(|value| size(value).ok())
                .unwrap_or_default();
            let seeders = at("Sort by seeders", if columns.len() == 10 { 8 } else { 7 })
                .as_deref()
                .and_then(count)
                .unwrap_or_default();
            let promotion = if row.select(&select!("span.free")).next().is_some() {
                0.0
            } else {
                1.0
            };
            let description = row
                .select(&select!("div.sub"))
                .next()
                .map(text)
                .unwrap_or_default();
            let published_at = description
                .rsplit('|')
                .next()
                .and_then(|date| publication_time(date.split(" by ").next()?.trim()));
            releases.push(Release {
                guid: format!("site:{}:{id}", self.config.id),
                title,
                description,
                labels: vec![],
                indexer: self.config.name.clone(),
                download_url: address.into(),
                size: size as f64,
                seeders,
                protocol: "torrent".into(),
                info_hash: None,
                attributes: ReleaseAttributes {
                    imdb_id: crate::sites::nexus::row_imdb_id(row),
                    published_at,
                    download_volume_factor: Some(promotion),
                    media_category: kind.map(|_| ReleaseMediaCategory::Video),
                    ..Default::default()
                },
            });
        }
        let has_more = document.select(&select!("a[href]")).any(|element| {
            is_next_link(element)
                && element
                    .value()
                    .attr("href")
                    .and_then(|href| url.join(href).ok())
                    .is_some_and(|next| {
                        next.origin() == url.origin()
                            && next.path() == url.path()
                            && next
                                .query_pairs()
                                .any(|(key, value)| key == "p" && value.parse() == Ok(page + 2))
                    })
        });
        Ok(SiteSearchPage {
            releases,
            has_more,
            truncated,
        })
    }

    pub(super) async fn ipt_statistics(&self) -> Result<SiteAccount> {
        let html = self.ipt_html(self.endpoint("t")?).await?;
        let mut account = self.ipt_overview(&html)?;
        let id = account.user_id.clone();
        let mut profile = self.endpoint("user.php")?;
        profile.query_pairs_mut().append_pair("u", &id);
        if let Ok(html) = self.ipt_html(profile).await {
            let document = crate::sites::nexus::document(&html)?;
            for row in document.select(&select!("tr")) {
                let columns = cells(row);
                if let [label, value, ..] = columns.as_slice() {
                    let value = text(*value);
                    match text(*label).as_str() {
                        "Class" => account.level = clean(&value).ok(),
                        "Join date" => {
                            account.joined_at =
                                clean(value.split(" (").next().unwrap_or_default()).ok()
                        }
                        _ => {}
                    }
                }
            }
        }
        let mut peers_url = self.endpoint("peers")?;
        peers_url.query_pairs_mut().append_pair("u", &id);
        match self.ipt_seeding(peers_url).await {
            Ok((count, bytes)) => {
                account.seeding_bytes = Some(bytes);
                account.seeding = account.seeding.or(Some(count));
                account.seeding_summary = true;
            }
            Err(error) => account.seeding_error = Some(error.code),
        }
        Ok(account)
    }

    fn ipt_overview(&self, html: &str) -> Result<SiteAccount> {
        let document = crate::sites::nexus::document(html)?;
        let stats = document
            .select(&select!(".stats > div > div"))
            .next()
            .ok_or_else(invalid)?;
        let (id, username) = document
            .select(&select!("a[href*='/u/']"))
            .find_map(|link| {
                let href = link.value().attr("href")?;
                let url = self.base.join(href).ok()?;
                let id = url.path().strip_prefix("/u/")?.parse::<u64>().ok()?;
                let username = text(link);
                (url.origin() == self.base.origin() && id > 0 && !username.is_empty())
                    .then_some((id.to_string(), username))
            })
            .ok_or_else(invalid)?;
        let stats_text: Vec<_> = stats.select(&select!("span")).map(text).collect();
        let bytes: Vec<_> = stats_text
            .iter()
            .filter_map(|value| size(value).ok())
            .collect();
        let [uploaded, downloaded, ..] = bytes.as_slice() else {
            return Err(invalid());
        };
        let links: Vec<_> = stats.select(&select!("a")).collect();
        let peers: Vec<_> = links
            .get(2)
            .into_iter()
            .flat_map(|link| link.text())
            .filter_map(count)
            .collect();
        Ok(SiteAccount {
            user_id: id,
            username: clean(&username)?,
            uploaded: Some(*uploaded),
            downloaded: Some(*downloaded),
            ratio: stats_text
                .first()
                .and_then(|value| decimal(value).ok())
                .or_else(|| (*downloaded > 0).then(|| *uploaded as f64 / *downloaded as f64)),
            ratio_infinite: *downloaded == 0 && *uploaded > 0,
            bonus: links.get(3).and_then(|link| decimal(&text(*link)).ok()),
            seeding: peers.first().copied(),
            leeching: peers.get(1).copied(),
            seeding_summary: !peers.is_empty(),
            ..Default::default()
        })
    }

    async fn ipt_seeding(&self, url: url::Url) -> Result<(u32, u64)> {
        let html = self.ipt_html(url).await?;
        let document = crate::sites::nexus::document(&html)?;
        let mut active = false;
        let (mut count, mut total) = (0, 0_u64);
        for row in document.select(&select!("tr")) {
            let columns = cells(row);
            if columns.iter().any(|cell| text(*cell) == "Seeders") {
                active = true;
                continue;
            }
            if active && columns.iter().any(|cell| text(*cell) == "Leechers") {
                return Ok((count, total));
            }
            if active {
                if let Some(cell) = columns.get(5) {
                    let raw = text(*cell);
                    let value = raw
                        .rsplit_once('(')
                        .map_or(raw.as_str(), |(_, text)| text.trim_end_matches(')'));
                    if let Ok(bytes) = size(value) {
                        count += 1;
                        total = total.checked_add(bytes).ok_or_else(invalid)?;
                        if count > 2000 {
                            return Err(invalid());
                        }
                    }
                }
            }
        }
        if active {
            Ok((count, total))
        } else {
            Err(invalid())
        }
    }
}

fn publication_time(date: &str) -> Option<String> {
    if let Some(instant) = crate::filters::facts::timestamp(date) {
        return Some(instant);
    }
    let mut elapsed = date.strip_suffix(" ago")?.split_whitespace();
    let amount: i64 = elapsed.next()?.parse::<u32>().ok()?.into();
    let unit = match elapsed.next()?.trim_end_matches('s') {
        "second" => 1,
        "minute" => 60,
        "hour" => 3600,
        "day" => 86400,
        "week" => 604800,
        _ => return None,
    };
    let duration = chrono::Duration::try_seconds(amount.checked_mul(unit)?)?;
    Some(
        chrono::Utc::now()
            .checked_sub_signed(duration)?
            .to_rfc3339(),
    )
}
