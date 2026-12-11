use super::*;
use crate::sites::{
    nexus,
    statistics::parse::{select, size, text},
};
use chrono::DateTime;
use scraper::ElementRef;
use std::collections::HashSet;

const MOVIES: &[&str] = &[
    "电影DVDRip",
    "电影720p",
    "电影1080i/p",
    "BluRay原盘",
    "影视2160p",
    "UHD原盘",
    "纪录片720p",
    "纪录片1080i/p",
    "纪录片BluRay原盘",
];
const TV: &[&str] = &[
    "欧美剧720p",
    "欧美剧1080i/p",
    "高清日剧",
    "大陆港台剧1080i/p",
    "大陆港台剧720p",
    "高清韩剧",
    "欧美剧包",
    "日剧包",
    "韩剧包",
    "华语剧包",
    "影视2160p",
];

impl DirectSite {
    pub(super) async fn ttg_search(
        &self,
        query: &str,
        kind: Option<ResourceMediaKind>,
        page: u32,
    ) -> Result<SiteSearchPage> {
        if page >= 5 {
            return Err(AppError::new("validation", "Invalid site search page."));
        }
        let categories = match kind {
            Some(ResourceMediaKind::Movie) => MOVIES,
            Some(ResourceMediaKind::Tv) => TV,
            None => &[],
        };
        let mut keyword = crate::search::imdb_title_id(query)
            .map_or_else(|| query.to_owned(), |id| format!("imdb{}", &id[2..]));
        for category in categories {
            keyword.push_str(" 分类:");
            keyword.push_str(category);
        }
        let mut address = self.endpoint("browse.php")?;
        address
            .query_pairs_mut()
            .append_pair("c", "M")
            .append_pair("search_field", keyword.trim_start())
            .append_pair("page", &page.to_string());
        let response = self
            .read(self.request(Method::GET, address.clone(), true)?)
            .await?;
        let html = self.html_document(response).await?;
        parse(&html, &address, &self.config, kind, page)
    }
}

fn parse(
    html: &str,
    address: &url::Url,
    config: &SiteConfig,
    kind: Option<ResourceMediaKind>,
    page: u32,
) -> Result<SiteSearchPage> {
    let document = nexus::document(html)?;
    let table = document
        .select(&select!("table#torrent_table"))
        .next()
        .ok_or_else(invalid)?;
    let rows = select!(":scope > tbody > tr[id]");
    let details = select!(".name_left > a[href]");
    let title_element = select!("b");
    let downloads = select!("a.dl_a[href]");
    let imdb = select!(".imdb_rate a[href]");
    let promotions = select!("img[alt]");
    let mut ids = HashSet::new();
    let mut releases = Vec::new();
    let mut truncated = false;
    for row in table.select(&rows) {
        let (Some(detail), Some(download)) =
            (row.select(&details).next(), row.select(&downloads).next())
        else {
            continue;
        };
        let detail_url = address
            .join(detail.attr("href").ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
        let download = download_url(
            address
                .join(download.attr("href").ok_or_else(invalid)?)
                .map_err(|_| invalid())?
                .as_str(),
        )?;
        if detail_url.origin() != address.origin() || download.origin() != address.origin() {
            return Err(invalid());
        }
        let id = detail_url
            .path()
            .strip_prefix("/t/")
            .and_then(|path| path.split('/').next())
            .and_then(|id| id.parse::<u64>().ok())
            .filter(|id| *id > 0)
            .ok_or_else(invalid)?;
        if !ids.insert(id) {
            continue;
        }
        if releases.len() == 200 {
            truncated = true;
            break;
        }
        let title = detail.select(&title_element).next().unwrap_or(detail);
        let description = title
            .select(&select!("span"))
            .map(text)
            .collect::<Vec<_>>()
            .join(" ");
        let title = title
            .children()
            .filter_map(|node| node.value().as_text())
            .flat_map(|node| node.text.split_whitespace())
            .collect::<Vec<_>>()
            .join(" ");
        if title.is_empty() || title.len() > 4096 {
            return Err(invalid());
        }
        let columns: Vec<_> = row
            .children()
            .filter_map(ElementRef::wrap)
            .filter(|cell| cell.value().name() == "td")
            .collect();
        let column = |index: usize| columns.get(index).copied().map(text).ok_or_else(invalid);
        let seeders = column(8)?
            .split('/')
            .next()
            .unwrap_or_default()
            .trim()
            .replace(',', "")
            .parse::<u32>()
            .map_err(|_| invalid())?;
        let published_at = column(4).ok().and_then(|date| {
            let date: String = date.split_whitespace().collect();
            DateTime::parse_from_str(&format!("{date}+08:00"), "%Y-%m-%d%H:%M:%S%:z")
                .ok()
                .map(|date| date.to_rfc3339())
        });
        let mut factor = 1.0_f64;
        let mut double_upload = false;
        for image in row.select(&promotions) {
            match image.attr("alt") {
                Some("free") => factor = 0.0,
                Some("50%") => factor = factor.min(0.5),
                Some("30%") => factor = factor.min(0.3),
                Some("200%") => double_upload = true,
                _ => {}
            }
        }
        releases.push(Release {
            guid: format!("site:{}:{id}", config.id),
            title,
            description: crate::filters::description_text(&description),
            labels: vec![],
            indexer: config.name.clone(),
            download_url: download.into(),
            size: size(&column(6)?).map_err(|_| invalid())? as f64,
            seeders,
            protocol: "torrent".into(),
            info_hash: None,
            attributes: ReleaseAttributes {
                imdb_id: row
                    .select(&imdb)
                    .find_map(|link| crate::search::imdb_title_id(link.attr("href")?)),
                media_category: kind.map(|_| ReleaseMediaCategory::Video),
                published_at,
                download_volume_factor: Some(factor),
                upload_volume_factor: Some(if double_upload { 2.0 } else { 1.0 }),
                ..Default::default()
            },
        });
    }
    let has_more = document.select(&select!("a[href]")).any(|link| {
        link.attr("href")
            .and_then(|href| address.join(href).ok())
            .is_some_and(|next| {
                next.origin() == address.origin()
                    && next.path() == address.path()
                    && next.query_pairs().any(|(key, value)| {
                        key == "page" && value.parse::<u32>().is_ok_and(|next| next > page)
                    })
            })
    });
    Ok(SiteSearchPage {
        releases,
        has_more,
        truncated,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/sites/totheglory.rs"]
mod tests;
