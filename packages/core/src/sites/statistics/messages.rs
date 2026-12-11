//! Plain-text tracker messages. Site HTML and executable links never cross the command boundary.
use super::{
    failure,
    parse::{capture, select, text},
    SiteMessage,
};
use crate::Result;
use scraper::{ElementRef, Html};

pub(in crate::sites) const MAX_MESSAGES: usize = 100;
pub(in crate::sites) const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

pub(in crate::sites) fn unread(html: &str) -> Result<Option<u32>> {
    let doc = super::super::nexus::document(html)?;
    let pair = r"(?:收件箱\s*)?(\d[\d,]*\s*/\s*\d[\d,]*)";
    for inbox in doc.select(&select!(
        "a.site-userbar__compact-tool[href*='messages.php'], a[href*='messages.php'][title*='收件箱'], a[href*='messages.php'][aria-label*='收件箱']",
    )) {
        let badge = inbox.select(&select!(".site-userbar__compact-tool-badge--unread")).next().map(text);
        let count = ["title", "aria-label"]
            .into_iter()
            .filter_map(|key| inbox.value().attr(key))
            .chain(badge.as_deref())
            .find_map(|value| capture(pair, value))
            .and_then(|value| value.split_once('/').map(|(_, unread)| unread.trim().to_owned()))
            .or_else(|| badge.as_deref().and_then(|value| capture(r"^(\d[\d,]*)$", value)));
        if let Some(count) = count {
            return super::nexus::count(&count).map(Some);
        }
        if badge.is_some() || inbox.value().classes().any(|class| class == "site-userbar__compact-tool--has-unread") {
            return Ok(None);
        }
    }
    for anchor in doc.select(&select!("a[href*='messages.php']")) {
        let parent = anchor.parent().and_then(ElementRef::wrap).unwrap_or(anchor);
        let label = text(parent);
        let count = capture(
            r"(?i)(?:unread|未读|未讀|新消息|新訊息|信息箱|你有)\s*[:：(（]?\s*([\d,]+)",
            &label,
        )
        .or_else(|| capture(r"[（(]\s*([\d,]+)\s*[)）]", &label));
        if let Some(count) = count {
            return super::nexus::count(&count).map(Some);
        }
        let label = text(anchor);
        if !label.is_empty() && label.chars().all(|c| c.is_ascii_digit()) {
            return super::nexus::count(&label).map(Some);
        }
    }
    Ok(None)
}
#[derive(Default)]
pub(in crate::sites) struct MessagePreview {
    title: String,
    date: String,
    body: String,
}

pub(in crate::sites) struct InboxEntry {
    pub href: String,
    pub preview: MessagePreview,
}

pub(in crate::sites) fn links(
    html: &str,
    audiences: bool,
) -> Result<(Vec<InboxEntry>, Option<String>)> {
    let doc = super::super::nexus::document(html)?;
    let mut links = vec![];
    for row in doc.select(&select!("tr")) {
        if audiences
            && row
                .select(&select!(
                    "img.unreadpm, img[alt='Unread'], img[title='未读']",
                ))
                .next()
                .is_none()
        {
            continue;
        }
        if row.select(&select!("td img[alt]")).any(|img| {
            img.value()
                .attr("alt")
                .is_some_and(|alt| alt.trim().eq_ignore_ascii_case("read"))
        }) {
            continue;
        }
        for anchor in row.select(&select!("td a[href*='viewmessage']")) {
            let href = anchor.value().attr("href").unwrap_or_default().to_owned();
            if !links.iter().any(|entry: &InboxEntry| entry.href == href) {
                links.push(InboxEntry {
                    href,
                    preview: MessagePreview::default(),
                });
            }
            if links.len() > MAX_MESSAGES {
                return Err(failure("site_limit"));
            }
        }
    }
    for row in doc.select(&select!(".pm-item-row")) {
        if !row.value().classes().any(|class| class == "is-unread")
            && row
                .select(&select!(".pm-item__status--unread, [title='未读']"))
                .next()
                .is_none()
        {
            continue;
        }
        if let Some(href) = row
            .select(&select!("a[href*='viewmessage']"))
            .next()
            .and_then(|link| link.value().attr("href"))
        {
            if !links.iter().any(|entry| entry.href == href) {
                let field = |class| {
                    let Some(selector) = scraper::Selector::parse(class).ok() else {
                        return String::new();
                    };
                    row.select(&selector).next().map(text).unwrap_or_default()
                };
                links.push(InboxEntry {
                    href: href.to_owned(),
                    preview: MessagePreview {
                        title: field(".pm-item__subject"),
                        date: field(".pm-item__time"),
                        body: field(".pm-item__preview"),
                    },
                });
            }
            if links.len() > MAX_MESSAGES {
                return Err(failure("site_limit"));
            }
        }
    }
    let next = doc
        .select(&select!("a[href]"))
        .find(|a| super::parse::is_next_link(*a))
        .and_then(|a| a.value().attr("href"))
        .map(str::to_owned);
    let label = text(doc.root_element()).to_ascii_lowercase();
    if links.is_empty()
        && doc.select(&select!(".pm-item-row")).next().is_none()
        && ![
            "subject",
            "主题",
            "主題",
            "标题",
            "標題",
            "no messages",
            "没有消息",
            "沒有訊息",
            "没有未读",
            "沒有未讀",
        ]
        .iter()
        .any(|marker| label.contains(marker))
    {
        return Err(failure("site_messages_response"));
    }
    Ok((links, next))
}
fn field(value: String, limit: usize) -> Result<String> {
    if value.is_empty()
        || value.len() > limit
        || value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
    {
        return Err(failure("site_messages_response"));
    }
    Ok(value)
}
pub(in crate::sites) fn message(
    source_id: String,
    title: String,
    date: String,
    body: String,
) -> Result<SiteMessage> {
    Ok(SiteMessage {
        source_id,
        title: field(title, 1024)?,
        date: field(date, 256)?,
        body: field(body, 64 * 1024)?,
    })
}
pub(in crate::sites) fn content(
    html: &str,
    source: String,
    preview: MessagePreview,
) -> Result<SiteMessage> {
    let doc: Html = super::super::nexus::document(html)?;
    let modern_title = doc.select(&select!(".pm-hero__title")).next().map(text);
    let modern_body = doc.select(&select!(".pm-view__body")).next().map(text);
    let modern_label_selector = select!(".pm-view__label");
    let modern_value_selector = select!(".pm-view__value");
    let modern_date = doc
        .select(&select!(".pm-view__meta"))
        .find(|item| {
            item.select(&modern_label_selector)
                .any(|label| matches!(text(label).as_str(), "日期" | "Date"))
        })
        .and_then(|item| item.select(&modern_value_selector).next())
        .map(text);
    let fill = |value: Option<String>, fallback: String| {
        value.filter(|text| !text.is_empty()).unwrap_or(fallback)
    };
    if modern_title.is_some() || modern_body.is_some() || modern_date.is_some() {
        return message(
            source,
            fill(modern_title, preview.title),
            fill(modern_date, preview.date),
            fill(modern_body, preview.body),
        );
    }
    let title = doc
        .select(&select!("h1, .layui-card-header > span:first-child"))
        .next_back()
        .map(text)
        .unwrap_or_default();
    let custom_date = doc
        .select(&select!(
            ".layui-card-header > span:nth-child(2) > span:nth-child(2)",
        ))
        .next()
        .map(text);
    let custom_body = doc.select(&select!(".layui-card-body")).next().map(text);
    let table_header_selector = select!("td.colhead, th.colhead");
    let row_selector = select!("tr");
    let cell_selector = select!("td");
    let table = doc
        .select(&select!("h1 ~ table"))
        .find(|table| table.select(&table_header_selector).next().is_some());
    let rows = table
        .map(|table| table.select(&row_selector).collect::<Vec<_>>())
        .unwrap_or_default();
    let date = custom_date
        .or_else(|| {
            rows.get(1)
                .and_then(|row| row.select(&cell_selector).nth(1))
                .map(text)
        })
        .unwrap_or_default();
    let body = custom_body
        .or_else(|| {
            rows.get(2)
                .and_then(|row| row.select(&cell_selector).next())
                .map(text)
        })
        .unwrap_or_default();
    message(
        source,
        fill(Some(title), preview.title),
        fill(Some(date), preview.date),
        fill(Some(body), preview.body),
    )
}
pub(in crate::sites) fn source_id(value: &str) -> Result<String> {
    value
        .parse::<u64>()
        .ok()
        .filter(|id| *id > 0)
        .map(|id| id.to_string())
        .ok_or_else(|| failure("site_messages_response"))
}
