use super::failure;
use crate::{models::SiteConfig, Result};
use scraper::Selector;

pub(in crate::sites) fn endpoint(host: &str) -> &'static str {
    match host.trim_start_matches("www.") {
        "totheglory.im" => "rsstools.php?c51=51&c52=52&c53=53&c54=54&c108=108&c109=109&c62=62&c63=63&c67=67&c69=69&c70=70&c73=73&c76=76&c75=75&c74=74&c87=87&c88=88&c99=99&c90=90&c58=58&c103=103&c101=101&c60=60",
        "monikadesign.uk" => "rss",
        _ => "getrss.php",
    }
}

pub(in crate::sites) fn parameters(config: &SiteConfig) -> Vec<(&'static str, &'static str)> {
    let host = url::Url::parse(&config.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default();
    let matches = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    let mut values = vec![
        ("inclbookmarked", "0"),
        ("itemsmalldescr", "1"),
        ("showrows", "50"),
        ("search_mode", "1"),
    ];
    if matches("pttime.org") {
        values.retain(|(key, _)| *key != "search_mode");
        if let Some((_, value)) = values.iter_mut().find(|(key, _)| *key == "showrows") {
            *value = "10";
        }
    }
    if matches("hdchina.org") {
        values.push(("rsscart", "0"));
    }
    if ["audiences.me", "hddolby.com", "hdhome.org", "pthome.net"]
        .iter()
        .any(|domain| matches(domain))
    {
        values.push(("exp", "180"));
    }
    if matches("audiences.me") {
        values.push(("torrent_type", "1"));
    }
    if matches("ptsbao.club") {
        values.push(("size", "0"));
    }
    if matches("u2.dmhy.org") {
        values.extend([("inclautochecked", "1"), ("trackerssl", "1")]);
    }
    if matches("leaves.red") || matches("shadowflow.org") || matches("hdtime.org") {
        if let Some((_, value)) = values.iter_mut().find(|(key, _)| *key == "search_mode") {
            *value = "0";
        }
    }
    if matches("leaves.red") {
        values.push(("paid", "2"));
    }
    if matches("shadowflow.org") {
        values.push(("paid", "0"));
        if let Some((_, value)) = values.iter_mut().find(|(key, _)| *key == "showrows") {
            *value = "30";
        }
    }
    values
}
pub(in crate::sites) fn extract(html: &str, config: &SiteConfig) -> Result<String> {
    let document = super::super::nexus::document(html)?;
    let base = url::Url::parse(&format!("{}/", config.url.trim_end_matches('/')))
        .map_err(|_| failure("site_rss_response"))?;
    let host = base.host_str().unwrap_or_default();
    let matches = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    let selector = Selector::parse(if matches("et8.org") {
        "#outer table a[href]"
    } else if matches("hares.top") {
        "#layui-layer100001 p a[href]"
    } else if matches("monikadesign.uk") {
        "a[href]"
    } else {
        "a.faqlink[href], a.gen_rsslink[href]"
    })
    .map_err(|_| failure("site_rss_response"))?;
    let mut found = None;
    let mut links = document
        .select(&selector)
        .filter_map(|element| element.attr("href").map(str::to_owned))
        .collect::<Vec<_>>();
    if matches("pttime.org") {
        let selector = Selector::parse("#outer table").map_err(|_| failure("site_rss_response"))?;
        if let Some(element) = document.select(&selector).next() {
            for text in element.text() {
                links.extend(
                    text.split_whitespace()
                        .filter(|text| text.starts_with("http://") || text.starts_with("https://"))
                        .map(str::to_owned),
                );
            }
        }
    }
    if matches("totheglory.im") {
        let selector = Selector::parse("textarea").map_err(|_| failure("site_rss_response"))?;
        links.extend(
            document
                .select(&selector)
                .map(|element| element.text().collect::<String>())
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty()),
        );
    }
    for href in links {
        if href.len() > 16384 || href.chars().any(char::is_control) {
            return Err(failure("site_rss_response"));
        }
        let url = base.join(&href).map_err(|_| failure("site_rss_response"))?;
        let unit3d_feed =
            matches("monikadesign.uk") && url.path().contains("/rss/") && url.path() != "/rss/";
        if !url.path().ends_with("rss.php") && !unit3d_feed {
            continue;
        }
        if url.origin() != base.origin()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(failure("site_rss_origin"));
        }
        found = Some(url.to_string());
    }
    found.ok_or_else(|| failure("site_rss_response"))
}

#[cfg(test)]
#[path = "../../../tests/unit/sites/rss/parser.rs"]
mod tests;
