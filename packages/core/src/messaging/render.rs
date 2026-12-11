//! Plain-text conversation views. Only immutable display facts and opaque choice
//! indices cross the transport boundary; rendering never executes an action.
use super::{
    session::{Intent, Session, View},
    telegram::TelegramButton,
};
use crate::models::{Media, Subscription};
use std::ops::Range;

const PAGE_SIZE: usize = 8;
const SUBSCRIPTION_PAGE_SIZE: usize = 6;
const MAX_TEXT: usize = 3500;

fn translated<'a>(zh: bool, english: &'a str, chinese: &'a str) -> &'a str {
    if zh {
        chinese
    } else {
        english
    }
}

fn truncate(value: &str, limit: usize) -> String {
    if value.encode_utf16().count() <= limit {
        return value.into();
    }
    let mut used = 0;
    let mut text = String::new();
    for character in value.chars() {
        let width = character.len_utf16();
        if used + width >= limit {
            break;
        }
        used += width;
        text.push(character);
    }
    text.push('…');
    text
}

fn public_text(value: &str, limit: usize) -> String {
    let words: Vec<String> = value
        .split_whitespace()
        .filter_map(|word| {
            let word: String = word
                .chars()
                .filter(|character| {
                    !character.is_control()
                        && !matches!(
                            *character,
                            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                        )
                })
                .collect();
            let token = word.trim_matches(|character: char| !character.is_alphanumeric() && character != '-');
            let lower = word.to_ascii_lowercase();
            if word.is_empty()
                || lower.contains("://")
                || lower.contains("magnet:")
                || lower.contains("www.")
                || ["token=", "passkey=", "apikey=", "api_key=", "secret="]
                    .iter()
                    .any(|marker| lower.contains(marker))
                || uuid::Uuid::parse_str(token).is_ok()
            {
                None
            } else {
                Some(word)
            }
        })
        .collect();
    let text = truncate(&words.join(" "), limit);
    if text.is_empty() {
        "?".into()
    } else {
        text
    }
}

fn button(session: &Session, text: &str, verb: &str, index: usize) -> Option<TelegramButton> {
    let data = format!("mp:{}:{}:{verb}:{index}", session.id, session.view_id);
    (data.len() <= 64 && !data.chars().any(char::is_control)).then(|| TelegramButton {
        text: public_text(text, 96),
        data,
    })
}

fn add_button(
    keyboard: &mut Vec<Vec<TelegramButton>>,
    session: &Session,
    text: &str,
    verb: &str,
    index: usize,
) {
    if let Some(button) = button(session, text, verb, index) {
        keyboard.push(vec![button]);
    }
}

fn page_range(total: usize, page: usize, size: usize) -> Range<usize> {
    let start = page.min(total.saturating_sub(1) / size) * size;
    start..start.saturating_add(size).min(total)
}

fn add_pages(
    keyboard: &mut Vec<Vec<TelegramButton>>,
    session: &Session,
    total: usize,
    page: usize,
    size: usize,
    zh: bool,
) {
    let last = total.saturating_sub(1) / size;
    let page = page.min(last);
    let mut row = Vec::new();
    if page > 0 {
        row.extend(button(
            session,
            translated(zh, "Previous", "上一页"),
            "prev",
            page - 1,
        ));
    }
    if page < last {
        row.extend(button(
            session,
            translated(zh, "Next", "下一页"),
            "next",
            page + 1,
        ));
    }
    if !row.is_empty() {
        keyboard.push(row);
    }
}

fn media_name(media: &Media, zh: bool) -> String {
    let title = public_text(&media.title, 120);
    let year = public_text(&media.year, 12);
    let kind = match media.kind.as_str() {
        "movie" => translated(zh, "Movie", "电影"),
        "tv" => translated(zh, "TV series", "剧集"),
        _ => translated(zh, "Media", "媒体"),
    };
    format!("{title} ({year}) · {kind}")
}

fn media_context(lines: &mut Vec<String>, media: &Media, season: Option<u32>, zh: bool) {
    lines.push(media_name(media, zh));
    if let Some(season) = season {
        lines.push(format!("{}: {season}", translated(zh, "Season", "季")));
    }
}

fn size(bytes: f64, zh: bool) -> String {
    if !bytes.is_finite() || bytes < 0.0 {
        return translated(zh, "Unknown size", "大小未知").into();
    }
    for (power, unit) in [(4, "TiB"), (3, "GiB"), (2, "MiB"), (1, "KiB")] {
        let divisor = 1024_f64.powi(power);
        if bytes >= divisor {
            return format!("{:.2} {unit}", bytes / divisor);
        }
    }
    format!("{bytes:.0} B")
}

fn subscription(lines: &mut Vec<String>, entry: &Subscription, zh: bool) {
    media_context(lines, &entry.media, entry.season, zh);
    lines.push(
        translated(
            zh,
            if entry.enabled { "Enabled" } else { "Paused" },
            if entry.enabled {
                "已启用"
            } else {
                "已暂停"
            },
        )
        .into(),
    );
    lines.push(format!(
        "{}: {}",
        translated(zh, "Minimum seeders", "最少做种数"),
        entry.min_seeders
    ));
}

pub(super) fn render(session: &Session) -> (String, Vec<Vec<TelegramButton>>) {
    let zh = session.language == "zh-Hans";
    let mut lines = Vec::new();
    let mut keyboard = Vec::new();
    match &session.view {
        View::Media {
            intent,
            query,
            candidates,
            page,
            season_hint,
        } => {
            let prompt = if matches!(intent, Intent::Subscribe | Intent::Upgrade) {
                translated(zh, "Choose media to subscribe", "选择要订阅的媒体")
            } else {
                translated(zh, "Choose media to search", "选择要搜索的媒体")
            };
            lines.push(format!("{prompt}: {}", public_text(query, 200)));
            if let Some(season) = season_hint {
                lines.push(format!(
                    "{}: {season}",
                    translated(zh, "Requested season", "指定季")
                ));
            }
            for (position, index) in page_range(candidates.len(), *page, PAGE_SIZE).enumerate() {
                let media = &candidates[index];
                let name = media_name(media, zh);
                let rating = if media.rating.is_finite() && media.rating > 0.0 {
                    format!(" · {:.1}/10", media.rating)
                } else {
                    String::new()
                };
                lines.push(format!("{}. {name}{rating}", position + 1));
                add_button(
                    &mut keyboard,
                    session,
                    &format!("{}. {}", position + 1, public_text(&media.title, 72)),
                    "select",
                    index,
                );
            }
            if candidates.is_empty() {
                lines.push(
                    translated(
                        zh,
                        "No matching media. Send another title to search again.",
                        "没有匹配的媒体，请发送其他片名重新搜索。",
                    )
                    .into(),
                );
            }
            add_pages(
                &mut keyboard,
                session,
                candidates.len(),
                *page,
                PAGE_SIZE,
                zh,
            );
        }
        View::Seasons {
            media,
            seasons,
            page,
            ..
        } => {
            lines.push(translated(zh, "Choose a season", "选择季").into());
            media_context(&mut lines, media, None, zh);
            for (position, index) in page_range(seasons.len(), *page, PAGE_SIZE).enumerate() {
                let label = format!(
                    "{}. {} {}",
                    position + 1,
                    translated(zh, "Season", "季"),
                    seasons[index]
                );
                lines.push(label.clone());
                add_button(&mut keyboard, session, &label, "select", index);
            }
            if seasons.is_empty() {
                lines.push(translated(zh, "No seasons available.", "暂无可用季信息。").into());
            }
            add_pages(&mut keyboard, session, seasons.len(), *page, PAGE_SIZE, zh);
        }
        View::Resources {
            media,
            season,
            resources,
            page,
        } => {
            lines.push(translated(zh, "Choose a resource", "选择资源").into());
            media_context(&mut lines, media, *season, zh);
            for (position, index) in page_range(resources.len(), *page, PAGE_SIZE).enumerate() {
                let resource = &resources[index];
                let title = public_text(&resource.title, 140);
                lines.push(format!("{}. {title}", position + 1));
                lines.push(format!(
                    "{} · {}: {} · {}",
                    size(resource.size, zh),
                    translated(zh, "Seeders", "做种数"),
                    resource.seeders,
                    public_text(&resource.indexer, 40)
                ));
                add_button(
                    &mut keyboard,
                    session,
                    &format!("{}. {title}", position + 1),
                    "select",
                    index,
                );
            }
            if resources.is_empty() {
                lines.push(
                    translated(
                        zh,
                        "No matching resources. Send another title or try again later.",
                        "没有匹配的资源，请更换片名或稍后重试。",
                    )
                    .into(),
                );
            } else {
                lines.push(
                    translated(
                        zh,
                        "0. Auto-select best match (may subscribe for remaining coverage)",
                        "0. 自动选择最优匹配（可能为剩余缺口创建订阅）",
                    )
                    .into(),
                );
                add_button(
                    &mut keyboard,
                    session,
                    translated(zh, "0. Auto-select", "0. 自动选择"),
                    "auto",
                    0,
                );
            }
            add_pages(
                &mut keyboard,
                session,
                resources.len(),
                *page,
                PAGE_SIZE,
                zh,
            );
        }
        View::Destinations {
            media,
            season,
            release,
            choices,
            page,
            automatic,
        } => {
            lines.push(translated(zh, "Choose a download destination", "选择下载位置").into());
            if *automatic {
                lines.push(
                    translated(
                        zh,
                        "Automatic selection uses the best matching resource. Remaining coverage may be saved as a subscription after confirmation.",
                        "自动选择使用最优匹配资源。确认后可能为剩余缺口保存订阅。",
                    )
                    .into(),
                );
            }
            media_context(&mut lines, media, *season, zh);
            lines.push(public_text(&release.title, 140));
            for (position, index) in page_range(choices.len(), *page, PAGE_SIZE).enumerate() {
                let choice = &choices[index];
                let name = public_text(&choice.name, 80);
                let directory = choice
                    .directory
                    .as_deref()
                    .or(choice.destination.requested_directory.as_deref())
                    .map(|path| public_text(path, 160))
                    .unwrap_or_else(|| {
                        translated(zh, "Downloader default directory", "下载器默认目录").into()
                    });
                lines.push(format!("{}. {name} · {directory}", position + 1));
                add_button(
                    &mut keyboard,
                    session,
                    &format!("{}. {name} · {directory}", position + 1),
                    "select",
                    index,
                );
            }
            if choices.is_empty() {
                lines.push(translated(zh, "No download destinations are configured. Review downloader settings in the app.", "尚未配置下载位置，请在应用中检查下载器设置。").into());
            }
            add_pages(&mut keyboard, session, choices.len(), *page, PAGE_SIZE, zh);
        }
        View::Download {
            media,
            season,
            release,
            destination,
            automatic,
        } => {
            lines.push(
                translated(
                    zh,
                    if *automatic {
                        "Confirm this automatic download"
                    } else {
                        "Confirm this download"
                    },
                    if *automatic {
                        "确认此次自动下载"
                    } else {
                        "确认此次下载"
                    },
                )
                .into(),
            );
            if *automatic {
                lines.push(
                    translated(
                        zh,
                        "If coverage remains incomplete after this download, a subscription is saved for the remainder.",
                        "若此次下载后仍有缺口，将为剩余部分保存订阅。",
                    )
                    .into(),
                );
            }
            media_context(&mut lines, media, *season, zh);
            lines.push(public_text(&release.title, 160));
            lines.push(format!(
                "{} · {}: {}",
                size(release.size, zh),
                translated(zh, "Seeders", "做种数"),
                release.seeders
            ));
            lines.push(format!(
                "{}: {}",
                translated(zh, "Downloader", "下载器"),
                public_text(&destination.name, 100)
            ));
            lines.push(format!(
                "{}: {}",
                translated(zh, "Directory", "目录"),
                destination
                    .directory
                    .as_deref()
                    .or(destination.destination.requested_directory.as_deref())
                    .map(|path| public_text(path, 220))
                    .unwrap_or_else(|| translated(
                        zh,
                        "Downloader default directory",
                        "下载器默认目录"
                    )
                    .into())
            ));
            add_button(
                &mut keyboard,
                session,
                translated(
                    zh,
                    if *automatic {
                        "Confirm automatic download"
                    } else {
                        "Confirm download"
                    },
                    if *automatic {
                        "确认自动下载"
                    } else {
                        "确认下载"
                    },
                ),
                "confirm",
                0,
            );
        }
        View::Subscribe {
            subscription: entry,
        } => {
            lines.push(translated(zh, "Confirm this subscription", "确认此次订阅").into());
            subscription(&mut lines, entry, zh);
            add_button(
                &mut keyboard,
                session,
                translated(zh, "Confirm subscription", "确认订阅"),
                "confirm",
                0,
            );
        }
        View::Subscriptions { entries, page } => {
            lines.push(translated(zh, "Choose a subscription", "选择订阅").into());
            for (position, index) in
                page_range(entries.len(), *page, SUBSCRIPTION_PAGE_SIZE).enumerate()
            {
                let entry = &entries[index];
                let mut label = format!("{}. {}", position + 1, media_name(&entry.media, zh));
                if let Some(season) = entry.season {
                    label.push_str(&format!(" · {} {season}", translated(zh, "Season", "季")));
                }
                label.push_str(if entry.enabled {
                    translated(zh, " · Enabled", " · 已启用")
                } else {
                    translated(zh, " · Paused", " · 已暂停")
                });
                lines.push(label.clone());
                add_button(&mut keyboard, session, &label, "select", index);
            }
            if entries.is_empty() {
                lines.push(translated(zh, "No subscriptions yet.", "暂无订阅。").into());
            }
            add_pages(
                &mut keyboard,
                session,
                entries.len(),
                *page,
                SUBSCRIPTION_PAGE_SIZE,
                zh,
            );
            add_button(
                &mut keyboard,
                session,
                translated(zh, "Refresh", "刷新"),
                "refresh",
                0,
            );
        }
        View::Subscription { entry } => {
            subscription(&mut lines, entry, zh);
            add_button(
                &mut keyboard,
                session,
                translated(zh, "Search now", "立即搜索"),
                "search",
                0,
            );
            add_button(
                &mut keyboard,
                session,
                translated(zh, "Delete subscription", "删除订阅"),
                "delete",
                0,
            );
            add_button(
                &mut keyboard,
                session,
                translated(zh, "Subscriptions", "订阅列表"),
                "list",
                0,
            );
            add_button(
                &mut keyboard,
                session,
                translated(zh, "Refresh", "刷新"),
                "refresh",
                0,
            );
        }
        View::Delete { entry } => {
            lines.push(
                translated(
                    zh,
                    "Confirm deletion of this subscription",
                    "确认删除此订阅",
                )
                .into(),
            );
            subscription(&mut lines, entry, zh);
            add_button(
                &mut keyboard,
                session,
                translated(zh, "Confirm deletion", "确认删除"),
                "confirm",
                0,
            );
            add_button(
                &mut keyboard,
                session,
                translated(zh, "Subscriptions", "订阅列表"),
                "list",
                0,
            );
        }
        View::Done { message } => {
            lines.extend(
                message
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .take(32)
                    .map(|line| public_text(line, 3000)),
            );
            add_button(
                &mut keyboard,
                session,
                translated(zh, "Subscriptions", "订阅列表"),
                "list",
                0,
            );
            add_button(
                &mut keyboard,
                session,
                translated(zh, "Downloads", "下载列表"),
                "downloads",
                0,
            );
        }
    }
    add_button(
        &mut keyboard,
        session,
        translated(zh, "Cancel", "取消"),
        "cancel",
        0,
    );
    (truncate(&lines.join("\n"), MAX_TEXT), keyboard)
}

#[cfg(test)]
#[path = "../../tests/unit/messaging/render.rs"]
mod tests;
