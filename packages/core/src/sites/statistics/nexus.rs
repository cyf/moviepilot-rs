//! Known NexusPHP account layouts. Page links are suggestions, never unrestricted routes.
use super::{
    failure,
    parse::{capture, clean, decimal, select, size, text},
    SeedingSample, SiteAccount,
};
use crate::{
    models::{NexusAccountTemplate, SiteConfig, SiteKind},
    Result,
};
use scraper::{ElementRef, Html};

pub(in crate::sites) fn rabbit(config: &SiteConfig) -> bool {
    config.kind == SiteKind::NexusPhp
        && url::Url::parse(&config.url)
            .is_ok_and(|url| matches!(url.host_str(), Some("hares.top" | "www.hares.top")))
}

pub(in crate::sites) fn template(config: &SiteConfig) -> NexusAccountTemplate {
    use NexusAccountTemplate::*;
    if config.kind != SiteKind::NexusPhp {
        return Standard;
    }
    if config.account_template != Auto {
        return config.account_template;
    }
    let host = url::Url::parse(&config.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default();
    match host.strip_prefix("www.").unwrap_or(&host) {
        "pterclub.net" | "pterclub.com" => Pterclub,
        "keepfrds.com" => Keepfrds,
        "pt.sjtu.edu.cn" => Sjtu,
        "filelist.io" => FileList,
        _ => Standard,
    }
}

#[derive(Debug, Default, Clone)]
pub(in crate::sites) struct Totals {
    pub count: Option<u32>,
    pub bytes: Option<u64>,
    pub changed: bool,
}
impl Totals {
    pub fn merge(&mut self, next: Self) {
        self.changed |= next.changed
            || self.count.zip(next.count).is_some_and(|(a, b)| a != b)
            || self.bytes.zip(next.bytes).is_some_and(|(a, b)| a != b);
        self.count = next.count.or(self.count);
        self.bytes = next.bytes.or(self.bytes);
    }
    pub fn apply(&self, account: &mut SiteAccount) {
        account.seeding = self.count.or(account.seeding);
        account.seeding_bytes = self.bytes.or(account.seeding_bytes);
        account.seeding_summary |= self.count.is_some() || self.bytes.is_some();
    }
}
pub(in crate::sites) fn count(value: &str) -> Result<u32> {
    value
        .trim()
        .replace(',', "")
        .parse::<u32>()
        .map_err(|_| failure("site_statistics_response"))
}
pub(in crate::sites) fn summary(html: &str) -> Result<Totals> {
    let document = super::super::nexus::document(html)?;
    let body = text(document.root_element());
    let count_text = capture(
        r"(?:当前做种|當前做種|总做种数|總做種數)\s*[:：]?\s*([\d,]+)",
        &body,
    )
    .or_else(|| capture(r"正在做种的种子\s*[（(]\s*共\s*([\d,]+)\s*个", &body));
    let bytes_text = capture(
        r"(?i)(?:做种大小|做種大小|总做种体积|總做種體積|做种体积|做種體積)\s*[:：]?\s*([\d,.]+\s*[KMGTPI]*B)",
        &body,
    );
    Ok(Totals {
        count: count_text.as_deref().map(count).transpose()?,
        bytes: bytes_text.as_deref().map(size).transpose()?,
        changed: false,
    })
}
fn cells(row: ElementRef<'_>) -> Vec<ElementRef<'_>> {
    row.children()
        .filter_map(ElementRef::wrap)
        .filter(|e| matches!(e.value().name(), "td" | "th"))
        .collect()
}
pub(in crate::sites) fn enrich_profile(account: &mut SiteAccount, html: &str) -> Result<Totals> {
    let document = super::super::nexus::document(html)?;
    let body = text(document.root_element());
    let mut totals = summary(html)?;
    if account.seeding_summary {
        totals.count = totals.count.or(account.seeding);
        totals.bytes = totals.bytes.or(account.seeding_bytes);
    }
    totals.apply(account);
    // A level image's title is data; image URLs and scripts are never used.
    for row in document.select(&select!("tr")) {
        let columns = cells(row);
        if columns.len() < 2 {
            continue;
        }
        let label = text(columns[0]);
        if matches!(
            label.trim_end_matches([':', '：']),
            "等级" | "等級" | "用户等级" | "用戶等級"
        ) {
            if let Some(title) = columns[1]
                .select(&select!("img[title]"))
                .next()
                .and_then(|e| e.value().attr("title"))
            {
                if !title.trim().is_empty() {
                    account.level = Some(clean(title.trim())?);
                }
            }
        }
    }
    if account.level.as_ref().is_none_or(|level| level.is_empty()) {
        let pattern = format!(
            r"(?i)\[\s*UID\s*=\s*{}\s*\]\s*\[\s*\([^\)\]]+\)\s*([^\]]+?)\s*\]",
            regex::escape(&account.user_id)
        );
        account.level = capture(&pattern, &body).as_deref().map(clean).transpose()?;
    }
    if account.leeching.is_none() {
        account.leeching = capture(
            r"(?i)(?:Torrents leeching|下载中|下載中)\s*[:：]?\s*([\d,]+)",
            &body,
        )
        .as_deref()
        .map(count)
        .transpose()?;
    }
    let mut coins = None;
    for (css, multiplier) in [
        (".ucoin-symbol.ucoin-gold", 10000.),
        (".ucoin-symbol.ucoin-silver", 100.),
        (".ucoin-symbol.ucoin-copper", 1.),
    ] {
        if let Some(value) = document.select(&select!(css)).next_back().map(text) {
            let value = decimal(&value)? * multiplier;
            let sum = coins.unwrap_or(0.) + value;
            if !sum.is_finite() {
                return Err(failure("site_statistics_response"));
            }
            coins = Some(sum);
        }
    }
    if coins.is_some() {
        account.bonus = coins;
    }
    Ok(totals)
}

pub(in crate::sites) fn profile_samples(html: &str) -> Result<Vec<SeedingSample>> {
    let document = super::super::nexus::document(html)?;
    let mut samples = vec![];
    for row in document.select(&select!("tr")) {
        let columns = cells(row);
        if columns.len() != 2
            || !matches!(
                text(columns[0]).as_str(),
                "当前做种" | "當前做種" | "当前上传" | "當前上傳"
            )
        {
            continue;
        }
        for table in columns[1].select(&select!("table")) {
            // Read only direct rows, so nested presentation tables cannot duplicate a torrent.
            for row in table.select(&select!("tr")) {
                if row
                    .ancestors()
                    .filter_map(ElementRef::wrap)
                    .find(|e| e.value().name() == "table")
                    .is_none_or(|owner| owner.id() != table.id())
                {
                    continue;
                }
                let cells = cells(row);
                if cells.len() < 5 {
                    continue;
                }
                let value = text(cells[3]);
                if let Ok(bytes) = size(&value) {
                    samples.push(SeedingSample {
                        bytes,
                        seeders: count(&text(cells[4]))?,
                    });
                    if samples.len() > 2000 {
                        return Err(failure("site_limit"));
                    }
                }
            }
        }
    }
    Ok(samples)
}

/// Explicit profile links and known AJAX parameters; no JavaScript is executed.
pub(in crate::sites) fn profile_route(html: &str, id: &str) -> Result<Option<Route>> {
    let document = super::super::nexus::document(html)?;
    let csrf = document
        .select(&select!("meta[name='x-csrf']"))
        .next()
        .and_then(|e| e.value().attr("content"))
        .filter(|v| !v.trim().is_empty());
    let mut link = None;
    for anchor in document.select(&select!("a[href]")) {
        let href = anchor.value().attr("href").unwrap_or("");
        if href.contains("getusertorrentlist.php") && href.contains("seeding") {
            link = Some(Route::Link(href.to_owned()));
        }
        if href.trim_start().starts_with("javascript:")
            && href.contains("getusertorrentlistajax")
            && href.contains("seeding")
        {
            let js_id = capture(
                r#"javascript:\s*getusertorrentlistajax\(\s*['"]([^'"]+)['"]"#,
                href,
            )
            .ok_or_else(|| failure("site_statistics_identity"))?;
            if js_id != id {
                return Err(failure("site_statistics_identity"));
            }
            if let Some(csrf) = csrf {
                return Ok(Some(Route::Csrf(clean(csrf)?)));
            }
        }
    }
    Ok(link)
}
pub(in crate::sites) enum Route {
    Link(String),
    Csrf(String),
}

pub(in crate::sites) fn expanded_route(html: &str) -> Result<Option<String>> {
    let document: Html = super::super::nexus::document(html)?;
    Ok(document
        .select(&select!("a[href]"))
        .filter(|element| !super::parse::is_next_link(*element))
        .filter_map(|e| e.value().attr("href"))
        .find(|href| {
            href.contains("torrents.php")
                && !href.contains("getusertorrentlist")
                && href.contains("seeding")
        })
        .map(str::to_owned))
}

#[cfg(test)]
#[path = "../../../tests/unit/sites/statistics/nexus.rs"]
mod tests;
