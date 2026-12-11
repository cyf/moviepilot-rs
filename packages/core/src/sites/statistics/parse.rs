use super::{failure, SeedingSample, SiteAccount};
use crate::{AppError, Result};
use scraper::ElementRef;
use serde_json::Value;
use std::collections::HashSet;

macro_rules! select {
    ($css:expr $(,)?) => {
        ::scraper::Selector::parse($css)
            .map_err(|_| $crate::sites::statistics::failure("site_statistics_response"))?
    };
}
pub(crate) use select;

macro_rules! select_optional {
    ($css:expr $(,)?) => {
        ::scraper::Selector::parse($css).ok()
    };
}
pub(in crate::sites) fn text(element: ElementRef<'_>) -> String {
    element
        .descendants()
        .filter_map(|node| {
            let value = node.value().as_text()?;
            (!node
                .ancestors()
                .filter_map(ElementRef::wrap)
                .any(|parent| matches!(parent.value().name(), "script" | "style")))
            .then_some(value.text.as_ref())
        })
        .collect::<Vec<&str>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
pub(in crate::sites) fn capture(pattern: &str, value: &str) -> Option<String> {
    regex::Regex::new(pattern)
        .ok()?
        .captures(value)?
        .get(1)
        .map(|m| m.as_str().trim().to_owned())
}
pub(in crate::sites) fn clean(value: &str) -> Result<String> {
    if value.len() > 256 || value.is_empty() || value.chars().any(char::is_control) {
        return Err(failure("site_statistics_response"));
    }
    Ok(value.to_owned())
}
pub(in crate::sites) fn number(value: &Value) -> Result<Option<u64>> {
    if value.is_null() || value.as_str() == Some("") {
        return Ok(None);
    }
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .map(Some)
        .ok_or_else(|| failure("site_statistics_response"))
}
pub(in crate::sites) fn decimal(value: &str) -> Result<f64> {
    value
        .replace(',', "")
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n >= 0.)
        .ok_or_else(|| failure("site_statistics_response"))
}
pub(in crate::sites) fn size(value: &str) -> Result<u64> {
    let value = value
        .replace(',', "")
        .split_whitespace()
        .collect::<String>()
        .to_ascii_uppercase();
    for (unit, exponent) in [
        ("PIB", 5),
        ("TIB", 4),
        ("GIB", 3),
        ("MIB", 2),
        ("KIB", 1),
        ("PB", 5),
        ("TB", 4),
        ("GB", 3),
        ("MB", 2),
        ("KB", 1),
        ("B", 0),
    ] {
        if let Some(n) = value.strip_suffix(unit) {
            let n = decimal(n)? * 1024f64.powi(exponent);
            if n <= u64::MAX as f64 {
                return Ok(n.round() as u64);
            }
        }
    }
    Err(failure("site_statistics_response"))
}
fn ratio(account: &mut SiteAccount, value: Option<String>) -> Result<()> {
    if let Some(value) = value.filter(|v| !v.is_empty() && v != "---" && v != "N/A") {
        if matches!(
            value.to_ascii_lowercase().as_str(),
            "∞" | "inf" | "infinite" | "infinity"
        ) {
            account.ratio_infinite = true;
        } else {
            account.ratio = Some(decimal(&value)?);
        }
    } else if let (Some(up), Some(down)) = (account.uploaded, account.downloaded) {
        if down > 0 {
            account.ratio = Some(up as f64 / down as f64);
        } else if up > 0 {
            account.ratio_infinite = true;
        }
    }
    Ok(())
}
pub(in crate::sites) fn unit3d(value: &Value) -> Result<SiteAccount> {
    let username = clean(value["username"].as_str().unwrap_or_default().trim())?;
    let seeding = number(&value["seeding"])?.and_then(|count| count.try_into().ok());
    let mut account = SiteAccount {
        user_id: username.clone(),
        username,
        level: value["group"].as_str().map(str::to_owned),
        uploaded: value["uploaded"]
            .as_str()
            .and_then(|value| size(value).ok()),
        downloaded: value["downloaded"]
            .as_str()
            .and_then(|value| size(value).ok()),
        bonus: value["seedbonus"]
            .as_f64()
            .or_else(|| decimal(value["seedbonus"].as_str()?).ok())
            .filter(|value| value.is_finite() && *value >= 0.0),
        seeding,
        leeching: number(&value["leeching"])?.and_then(|count| count.try_into().ok()),
        seeding_summary: seeding.is_some(),
        ..Default::default()
    };
    ratio(&mut account, value["ratio"].as_str().map(str::to_owned))?;
    Ok(account)
}
pub(in crate::sites) fn mteam(value: &Value) -> Result<SiteAccount> {
    let id = value["id"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| value["id"].as_u64().map(|n| n.to_string()))
        .ok_or_else(|| failure("site_statistics_response"))?;
    let mut account = SiteAccount {
        user_id: clean(&id)?,
        username: clean(
            value["username"]
                .as_str()
                .ok_or_else(|| failure("site_statistics_response"))?,
        )?,
        level: value["roleName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(clean)
            .transpose()?,
        joined_at: value["memberStatus"]["createdDate"]
            .as_str()
            .map(clean)
            .transpose()?,
        uploaded: number(&value["memberCount"]["uploaded"])?,
        downloaded: number(&value["memberCount"]["downloaded"])?,
        bonus: match &value["memberCount"]["bonus"] {
            Value::Null => None,
            v => Some(decimal(
                &v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string()),
            )?),
        },
        ..Default::default()
    };
    // An explicitly null M-Team shareRate means unknown, not a computed ratio.
    let rate = &value["memberCount"]["shareRate"];
    if !rate.is_null() && rate.as_str() != Some("") {
        ratio(
            &mut account,
            Some(
                rate.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| rate.to_string()),
            ),
        )?;
    }
    if account.level.is_none() {
        let roles = [
            "User",
            "Power User",
            "Elite User",
            "Crazy User",
            "Insane User",
            "Veteran User",
            "Extreme User",
            "Ultimate User",
            "Nexus Master",
            "VIP",
            "Retiree",
            "Uploader",
            "Moderator",
            "Administrator",
            "Sysop",
            "Staff",
            "Offer memberStaff",
            "Bet memberStaff",
        ];
        account.level = number(&value["role"])?
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| roles.get(n as usize))
            .map(|s| (*s).into());
    }
    require_traffic(&account)?;
    Ok(account)
}

const HDDOLBY_LEVELS: &[&str] = &[
    "Peasant",
    "User",
    "Power User",
    "Elite User",
    "Crazy User",
    "Insane User",
    "Veteran User",
    "Extreme User",
    "Ultimate User",
    "Nexus Master",
    "VIP",
    "Retiree",
    "Helper",
    "Seeder",
    "Transferrer",
    "Uploader",
    "Torrent Manager",
    "Forum Moderator",
    "Coder",
    "Moderator",
    "Administrator",
    "Sysop",
    "Staff Leader",
];

fn account_id(value: &Value) -> Result<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|n| n.to_string()))
        .or_else(|| value.as_i64().filter(|n| *n >= 0).map(|n| n.to_string()))
        .ok_or_else(|| failure("site_statistics_response"))
        .and_then(|id| clean(&id))
}

fn optional_decimal(value: &Value) -> Result<Option<f64>> {
    if value.is_null() || value.as_str() == Some("") {
        return Ok(None);
    }
    Ok(Some(decimal(
        &value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| value.to_string()),
    )?))
}

fn optional_u32(value: &Value) -> Result<Option<u32>> {
    number(value)?
        .map(u32::try_from)
        .transpose()
        .map_err(|_| failure("site_statistics_response"))
}

/// HDDolby `api/v1/user/data` row (status 0 wrapper stripped by caller).
pub(in crate::sites) fn hddolby(value: &Value) -> Result<SiteAccount> {
    let mut account = SiteAccount {
        user_id: account_id(&value["id"])?,
        username: clean(
            value["username"]
                .as_str()
                .ok_or_else(|| failure("site_statistics_response"))?,
        )?,
        level: number(&value["class"])?
            .and_then(|n| HDDOLBY_LEVELS.get(n as usize).copied())
            .map(str::to_owned),
        joined_at: value["added"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(clean)
            .transpose()?,
        uploaded: number(&value["uploaded"])?,
        downloaded: number(&value["downloaded"])?,
        bonus: optional_decimal(&value["seedbonus"])?,
        unread_messages: optional_u32(&value["unread_messages"])?,
        ..Default::default()
    };
    ratio(&mut account, None)?;
    require_traffic(&account)?;
    Ok(account)
}

/// YemaPT `openApi/user/fetchBasicInfo.json` data object.
pub(in crate::sites) fn yema(value: &Value) -> Result<SiteAccount> {
    let mut account = SiteAccount {
        user_id: account_id(&value["id"])?,
        username: clean(
            value["name"]
                .as_str()
                .ok_or_else(|| failure("site_statistics_response"))?,
        )?,
        level: value["level"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| value["level"].as_u64().map(|n| n.to_string()))
            .or_else(|| value["level"].as_i64().map(|n| n.to_string()))
            .filter(|s| !s.is_empty())
            .map(|s| clean(&s))
            .transpose()?,
        joined_at: value["registerTime"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(clean)
            .transpose()?,
        uploaded: number(&value["promotionUploadSize"])?,
        downloaded: number(&value["promotionDownloadSize"])?,
        bonus: optional_decimal(&value["bonus"])?,
        ..Default::default()
    };
    ratio(&mut account, None)?;
    require_traffic(&account)?;
    Ok(account)
}

/// Rousi PeerGo `api/v1/profile` data object.
pub(in crate::sites) fn rousi(value: &Value) -> Result<SiteAccount> {
    let sl = &value["seeding_leeching_data"];
    let mut account = SiteAccount {
        user_id: account_id(&value["id"])?,
        username: clean(
            value["username"]
                .as_str()
                .ok_or_else(|| failure("site_statistics_response"))?,
        )?,
        level: value["level_text"]
            .as_str()
            .or_else(|| value["role_text"].as_str())
            .filter(|s| !s.is_empty())
            .map(clean)
            .transpose()?,
        joined_at: value["registered_at"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(clean)
            .transpose()?,
        uploaded: number(&value["uploaded"])?,
        downloaded: number(&value["downloaded"])?,
        bonus: optional_decimal(&value["karma"])?,
        seeding: optional_u32(&sl["seeding_count"])?,
        leeching: optional_u32(&sl["leeching_count"])?,
        seeding_bytes: number(&sl["seeding_size"])?,
        seeding_summary: sl.get("seeding_count").is_some(),
        seeding_complete: true,
        ..Default::default()
    };
    if let Some(rate) = optional_decimal(&value["ratio"])? {
        account.ratio = Some(rate);
    } else {
        ratio(&mut account, None)?;
    }
    require_traffic(&account)?;
    Ok(account)
}

/// SunnyPT `profile` data object.
pub(in crate::sites) fn sunnypt(value: &Value) -> Result<SiteAccount> {
    let mut account = SiteAccount {
        user_id: account_id(&value["id"])?,
        username: clean(
            value["username"]
                .as_str()
                .ok_or_else(|| failure("site_statistics_response"))?,
        )?,
        level: value["level"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                value["class"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| value["class"].as_u64().map(|n| n.to_string()))
            })
            .filter(|s| !s.is_empty())
            .map(|s| clean(&s))
            .transpose()?,
        joined_at: value["registered_at"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(clean)
            .transpose()?,
        uploaded: number(&value["uploaded"])?,
        downloaded: number(&value["downloaded"])?,
        bonus: optional_decimal(&value["bonus"])?,
        seeding: optional_u32(&value["seeding_count"])?,
        leeching: optional_u32(&value["leeching_count"])?,
        seeding_bytes: number(&value["seeding_size"])?,
        seeding_summary: value.get("seeding_count").is_some(),
        seeding_complete: true,
        unread_messages: optional_u32(&value["unread_messages"])?,
        ..Default::default()
    };
    if let Some(rate) = optional_decimal(&value["ratio"])? {
        account.ratio = Some(rate);
    } else {
        ratio(&mut account, None)?;
    }
    require_traffic(&account)?;
    Ok(account)
}

/// TNode `api/user/getMainInfo` data object (status 200 wrapper stripped by caller).
pub(in crate::sites) fn tnode(value: &Value) -> Result<SiteAccount> {
    let unread = ["unreadAdmin", "unreadInbox", "unreadSystem"]
        .iter()
        .try_fold(0u64, |sum, key| {
            Ok::<_, AppError>(sum + number(&value[key])?.unwrap_or(0))
        })?;
    let mut account = SiteAccount {
        user_id: account_id(&value["id"])?,
        username: clean(
            value["username"]
                .as_str()
                .ok_or_else(|| failure("site_statistics_response"))?,
        )?,
        level: value["class"]["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(clean)
            .transpose()?,
        joined_at: value["regTime"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| value["regTime"].as_u64().map(|n| n.to_string()))
            .or_else(|| value["regTime"].as_i64().map(|n| n.to_string()))
            .filter(|s| !s.is_empty())
            .map(|s| clean(&s))
            .transpose()?,
        uploaded: number(&value["upload"])?,
        downloaded: number(&value["download"])?,
        bonus: optional_decimal(&value["bonus"])?,
        unread_messages: u32::try_from(unread)
            .ok()
            .or_else(|| (unread > u32::MAX as u64).then_some(u32::MAX)),
        ..Default::default()
    };
    ratio(&mut account, None)?;
    require_traffic(&account)?;
    Ok(account)
}

fn require_traffic(account: &SiteAccount) -> Result<()> {
    if account.uploaded.is_none() || account.downloaded.is_none() {
        return Err(failure("site_statistics_response"));
    }
    Ok(())
}

pub(in crate::sites) fn bitpt_user_id(html: &str) -> Result<String> {
    let document = super::super::nexus::document(html)?;
    let owner = document
        .select(&select!("#userinfotop"))
        .next()
        .ok_or_else(|| failure("authentication"))?;
    let owner_link = |node: ElementRef<'_>| {
        capture(
            r"(?:^|/)userdetails\.php\?uid=(\d+)(?:&|$)",
            node.value().attr("href")?,
        )
    };
    owner
        .select(&select!("a[href]"))
        .find_map(owner_link)
        .or_else(|| {
            document
                .select(&select_optional!("a[href*='userdetails.php?uid=']")?)
                .find_map(owner_link)
        })
        .ok_or_else(|| failure("authentication"))
}

pub(in crate::sites) fn zhixing_identity(html: &str) -> Result<u64> {
    let document = super::super::nexus::document(html)?;
    document
        .select(&select!("#um a[href]"))
        .find_map(|link| {
            capture(r"/user/(\d+)/", link.value().attr("href")?)?
                .parse::<u64>()
                .ok()
                .filter(|id| *id > 0)
        })
        .ok_or_else(|| failure("authentication"))
}

pub(in crate::sites) fn zhixing_profile(html: &str, id: u64) -> Result<SiteAccount> {
    let document = super::super::nexus::document(html)?;
    let fields: std::collections::HashMap<_, _> = document
        .select(&select!(".user-details-tabs p"))
        .filter_map(|row| {
            let value = text(row);
            let (label, value) = value.split_once(['：', ':'])?;
            let value = value
                .split(['(', '（'])
                .next()?
                .split("查看")
                .next()?
                .trim();
            Some((label.trim().to_owned(), value.to_owned()))
        })
        .collect();
    let field = |key: &str| {
        fields
            .get(key)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    };
    if field("UID").and_then(|uid| uid.parse::<u64>().ok()) != Some(id) {
        return Err(failure("site_statistics_identity"));
    }
    let amount = |key| {
        field(key)
            .map(|value| {
                if value.bytes().all(|byte| byte.is_ascii_digit()) {
                    value
                        .parse()
                        .map_err(|_| failure("site_statistics_response"))
                } else {
                    size(value)
                }
            })
            .transpose()
    };
    let user_id = id.to_string();
    let mut account = SiteAccount {
        username: clean(field("用户名").unwrap_or(&user_id))?,
        user_id,
        level: field("用户组").map(clean).transpose()?,
        joined_at: field("注册时间").map(clean).transpose()?,
        uploaded: amount("上传流量")?,
        downloaded: amount("下载流量")?,
        bonus: field("保种积分").map(decimal).transpose()?,
        seeding: field("当前保种数量").map(super::nexus::count).transpose()?,
        seeding_bytes: amount("当前保种容量")?,
        unread_messages: Some(0),
        ..Default::default()
    };
    account.seeding_summary = account.seeding.is_some() || account.seeding_bytes.is_some();
    require_traffic(&account)?;
    ratio(&mut account, field("共享率").map(str::to_owned))?;
    Ok(account)
}

pub(in crate::sites) fn zhixing_seeds(html: &str) -> Result<Vec<(u64, u64)>> {
    let document = super::super::nexus::document(html)?;
    let rows = document
        .select(&select!("tr[id^='t']"))
        .filter_map(|row| {
            let id = row
                .value()
                .attr("id")?
                .strip_prefix('t')?
                .parse::<u64>()
                .ok()?;
            Some((id, row))
        })
        .collect::<Vec<_>>();
    if rows.len() > 200 {
        return Err(failure("site_limit"));
    }
    rows.into_iter()
        .map(|(id, row)| {
            let cell = row
                .select(&select!("td.r"))
                .next()
                .ok_or_else(|| failure("site_statistics_response"))?;
            let value = cell
                .select(&select!("a"))
                .next()
                .map(text)
                .unwrap_or_else(|| text(cell));
            Ok((id, size(&value)?))
        })
        .collect()
}

pub(in crate::sites) fn bitpt_profile(html: &str, uid: &str) -> Result<SiteAccount> {
    let document = super::super::nexus::document(html)?;
    let table = document
        .select(&select!("table.frmtable"))
        .next()
        .ok_or_else(|| failure("site_statistics_response"))?;
    let fields: std::collections::HashMap<_, _> = table
        .select(&select!("tr"))
        .filter_map(|row| {
            let cells = row
                .children()
                .filter_map(ElementRef::wrap)
                .filter(|node| node.value().name() == "td")
                .collect::<Vec<_>>();
            let [label, value] = cells.as_slice() else {
                return None;
            };
            Some((text(*label), text(*value)))
        })
        .collect();
    let field = |key: &str| {
        fields
            .get(key)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    };
    if field("UID") != Some(uid) {
        return Err(failure("site_statistics_identity"));
    }
    let mut account = SiteAccount {
        user_id: uid.into(),
        username: clean(field("用户名").unwrap_or(uid))?,
        level: field("用户级别").map(clean).transpose()?,
        joined_at: field("注册时间").map(clean).transpose()?,
        uploaded: field("上传流量").map(size).transpose()?,
        downloaded: field("下载流量").map(size).transpose()?,
        bonus: field("星辰")
            .and_then(|value| capture(r"累计\s*([\d,.]+)", value))
            .as_deref()
            .map(decimal)
            .transpose()?,
        unread_messages: Some(0),
        ..Default::default()
    };
    require_traffic(&account)?;
    ratio(&mut account, field("共享率").map(str::to_owned))?;
    Ok(account)
}

pub(in crate::sites) fn bitpt_seeds(html: &str) -> Result<Vec<(String, u64)>> {
    let document = super::super::nexus::document(html)?;
    let table = document
        .select(&select!("table.torrenttable"))
        .next()
        .ok_or_else(|| failure("site_statistics_response"))?;
    let rows = table.select(&select!("tr.btr")).collect::<Vec<_>>();
    if rows.len() > 200 {
        return Err(failure("site_limit"));
    }
    rows.into_iter()
        .map(|row| {
            let cell = row
                .select(&select!("td.r"))
                .next()
                .ok_or_else(|| failure("site_statistics_response"))?;
            let value = cell
                .select(&select!("a"))
                .next()
                .map(text)
                .unwrap_or_else(|| text(cell));
            Ok((text(row), size(&value)?))
        })
        .collect()
}

pub(in crate::sites) fn discuz_identity(html: &str) -> Result<(String, String)> {
    let document = super::super::nexus::document(html)?;
    for css in ["#um a[href]", "a[href*='home.php?']"] {
        for link in document.select(&select!(css)) {
            let Some(uid) = link
                .value()
                .attr("href")
                .and_then(|href| capture(r"[?&]uid=(\d+)(?:&|$)", href))
            else {
                continue;
            };
            let username = text(link);
            if !username.is_empty() {
                return Ok((uid, clean(&username)?));
            }
        }
    }
    Err(failure("authentication"))
}

pub(in crate::sites) fn discuz_profile(
    html: &str,
    uid: String,
    username: String,
) -> Result<SiteAccount> {
    let document = super::super::nexus::document(html)?;
    let field = |label: &str| {
        document.select(&select_optional!("li")?).find_map(|row| {
            let heading = row.select(&select_optional!("em")?).next()?;
            let heading = text(heading);
            let matched = heading == label || (label != "积分" && heading.contains(label));
            if !matched {
                return None;
            }
            let value = text(row);
            value
                .strip_prefix(&heading)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        })
    };
    let traffic = |label| {
        field(label)
            .map(|value| size(value.rsplit('/').next().unwrap_or_default().trim()))
            .transpose()
    };
    let mut account = SiteAccount {
        user_id: uid,
        username,
        level: document
            .select(&select!("a[href*='usergroup']"))
            .next_back()
            .map(text)
            .filter(|value| !value.is_empty())
            .as_deref()
            .map(clean)
            .transpose()?,
        joined_at: field("注册时间").as_deref().map(clean).transpose()?,
        uploaded: traffic("上传量")?,
        downloaded: traffic("下载量")?,
        bonus: field("积分").as_deref().map(decimal).transpose()?,
        ..Default::default()
    };
    require_traffic(&account)?;
    let share = document
        .select(&select!("li"))
        .map(text)
        .find_map(|value| capture(r"分享率\s*[:：]?\s*[（(]?\s*([\d,.]+)", &value));
    ratio(&mut account, share)?;
    Ok(account)
}

pub(in crate::sites) fn discuz_seeds(html: &str) -> Result<(Vec<SeedingSample>, Option<String>)> {
    let document = super::super::nexus::document(html)?;
    let mut samples = Vec::new();
    for table in document.select(&select!("table")) {
        let rows = table
            .select(&select!("tr"))
            .filter(|row| {
                row.ancestors()
                    .filter_map(ElementRef::wrap)
                    .find(|owner| owner.value().name() == "table")
                    .is_some_and(|owner| owner.id() == table.id())
            })
            .collect::<Vec<_>>();
        let Some(header) = rows.first() else { continue };
        let column = |marker: &str| {
            header
                .children()
                .filter_map(ElementRef::wrap)
                .filter(|cell| matches!(cell.value().name(), "td" | "th"))
                .position(|cell| {
                    select_optional!(marker)
                        .is_some_and(|selector| cell.select(&selector).next().is_some())
                })
        };
        let size_col = column("img.size, img[alt='size']");
        let seeder_col = column("img.seeders, img[alt='seeders']");
        if size_col.is_none() && seeder_col.is_none() {
            continue;
        }
        for row in rows.into_iter().skip(1) {
            let cells: Vec<_> = row
                .children()
                .filter_map(ElementRef::wrap)
                .filter(|cell| cell.value().name() == "td")
                .collect();
            if let Some((size_cell, seed_cell)) = cells
                .get(size_col.unwrap_or(2))
                .zip(cells.get(seeder_col.unwrap_or(3)))
            {
                if let Ok(bytes) = size(&text(*size_cell)) {
                    samples.push(SeedingSample {
                        bytes,
                        seeders: super::nexus::count(&text(*seed_cell))?,
                    });
                }
            }
        }
        let next = document
            .select(&select!("a[href]"))
            .find(|link| is_next_link(*link))
            .and_then(|link| link.value().attr("href"))
            .map(str::to_owned);
        return Ok((samples, next));
    }
    Err(failure("site_statistics_response"))
}

pub(in crate::sites) fn rabbit_user_id(html: &str) -> Result<u64> {
    let document = super::super::nexus::document(html)?;
    for css in ["#info_block a[href], .layui-nav a[href]", "a[href]"] {
        let ids: HashSet<u64> = document
            .select(&select!(css))
            .filter_map(|node| {
                capture(
                    r"(?:^|/)user\.php\?id=(\d+)(?:&|$)",
                    node.value().attr("href")?,
                )
            })
            .filter_map(|id| id.parse().ok())
            .filter(|id| *id > 0)
            .collect();
        if ids.len() > 1 {
            return Err(failure("site_statistics_identity"));
        }
        if let Some(id) = ids.into_iter().next() {
            return Ok(id);
        }
    }
    Err(failure("authentication"))
}

pub(in crate::sites) fn small_horse_profile(
    html: &str,
    home: &str,
    id: u64,
) -> Result<SiteAccount> {
    let document = super::super::nexus::document(html)?;
    let groups = document
        .select(&select!("ul.stats.nobullet"))
        .collect::<Vec<_>>();
    let field = |group: usize, index: usize| {
        groups
            .get(group)?
            .select(&select_optional!("li")?)
            .nth(index)
    };
    let value = |group, index| {
        let row = text(field(group, index)?);
        let (_, value) = row.split_once([':', '：'])?;
        Some(value.trim().to_owned())
    };
    let required_size =
        |index| size(&value(1, index).ok_or_else(|| failure("site_statistics_response"))?);
    let selected = format!("user.php?id={id}");
    let home = super::super::nexus::document(home)?;
    let user = home
        .select(&select!("a[href]"))
        .find(|node| {
            node.value().attr("href").is_some_and(|href| {
                href.contains(&selected)
                    && capture(r"(?:^|/)user\.php\?id=(\d+)(?:&|$)", href).as_deref()
                        == Some(id.to_string().as_str())
            })
        })
        .map(text)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| id.to_string());
    let mut account = SiteAccount {
        user_id: id.to_string(),
        username: clean(&user)?,
        joined_at: field(1, 0)
            .and_then(|row| row.select(&select_optional!("span")?).next())
            .map(text)
            .filter(|value| !value.is_empty())
            .as_deref()
            .map(clean)
            .transpose()?,
        uploaded: Some(required_size(2)?),
        downloaded: Some(required_size(3)?),
        bonus: value(1, 5).as_deref().map(decimal).transpose()?,
        level: value(3, 0).as_deref().map(clean).transpose()?,
        leeching: value(4, 6)
            .and_then(|value| super::nexus::count(value.trim_matches(['[', ']']).trim()).ok()),
        ..Default::default()
    };
    let share = field(1, 4)
        .and_then(|row| row.select(&select_optional!("span")?).next())
        .map(text)
        .filter(|value| !value.is_empty())
        .or_else(|| value(1, 4));
    ratio(&mut account, share)?;
    Ok(account)
}

pub(in crate::sites) fn small_horse_seeds(html: &str) -> Result<(Vec<SeedingSample>, Option<u32>)> {
    let document = super::super::nexus::document(html)?;
    let table = document
        .select(&select!("table#torrent_table"))
        .next()
        .ok_or_else(|| failure("site_statistics_response"))?;
    let mut rows = Vec::new();
    for row in table.select(&select!("tr")).skip(1) {
        let cells = row
            .children()
            .filter_map(ElementRef::wrap)
            .filter(|node| node.value().name() == "td")
            .collect::<Vec<_>>();
        if let Some((bytes, seeders)) = cells.get(5).zip(cells.get(7)) {
            rows.push(SeedingSample {
                bytes: size(&text(*bytes))?,
                seeders: super::nexus::count(&text(*seeders))?,
            });
        }
    }
    let next = document
        .select(&select!("ul.pagination li.active"))
        .next()
        .and_then(|current| current.next_siblings().find_map(ElementRef::wrap))
        .and_then(|node| text(node).parse::<u32>().ok());
    Ok((rows, next))
}

pub(in crate::sites) fn rabbit_profile(html: &str, home: &str, id: u64) -> Result<SiteAccount> {
    let document = super::super::nexus::document(html)?;
    let profile = document
        .select(&select!(".layui-hares-user-info-right"))
        .next()
        .ok_or_else(|| failure("site_statistics_response"))?;
    let profile_field = |label: &str| {
        profile
            .select(&select_optional!("span")?)
            .map(text)
            .find_map(|value| {
                let (name, value) = value.split_once(['：', ':'])?;
                (name.trim() == label && !value.trim().is_empty()).then(|| value.trim().to_owned())
            })
    };
    let home = super::super::nexus::document(home)?;
    let bonus = home
        .select(&select!("div"))
        .find(|node| text(*node) == "奶糖余额")
        .and_then(|node| node.next_siblings().find_map(ElementRef::wrap))
        .and_then(|node| decimal(&text(node)).ok());
    let user_id = id.to_string();
    let mut account = SiteAccount {
        username: clean(&profile_field("用户名").unwrap_or_else(|| user_id.clone()))?,
        user_id,
        level: profile_field("等级").as_deref().map(clean).transpose()?,
        joined_at: profile_field("注册日期")
            .as_deref()
            .map(clean)
            .transpose()?,
        uploaded: profile_field("上传量").as_deref().map(size).transpose()?,
        downloaded: profile_field("下载量").as_deref().map(size).transpose()?,
        bonus,
        ..Default::default()
    };
    require_traffic(&account)?;
    ratio(&mut account, profile_field("分享率"))?;
    Ok(account)
}

pub(in crate::sites) fn profile_link(html: &str, leech: bool) -> Result<(String, String)> {
    let document = super::super::nexus::document(html)?;
    if leech {
        let scope = document
            .select(&select!(".centerTopBar [onclick]"))
            .filter_map(|e| e.value().attr("onclick"))
            .collect::<Vec<_>>()
            .join(" ");
        let pattern = r#"/profile/([^/'"\s<>]+)/view"#;
        let encoded = capture(pattern, &scope).ok_or_else(|| failure("authentication"))?;
        let id = percent_encoding::percent_decode_str(&encoded)
            .decode_utf8()
            .map_err(|_| failure("site_statistics_identity"))?;
        if id.contains(['/', '\\', '?', '#']) || matches!(id.as_ref(), "." | "..") {
            return Err(failure("site_statistics_identity"));
        }
        return Ok((clean(&id)?, format!("profile/{encoded}/view")));
    }
    let mut links = vec![];
    for css in [
        "#info_block a[href], #info_block_body a[href], .userinfo a[href], #user-info a[href]",
        "[data-uploader-url][data-uploader-stats]",
        "a[href]",
    ] {
        for link in document.select(&select!(css)) {
            if let Some(href) = link
                .value()
                .attr("href")
                .or_else(|| link.value().attr("data-uploader-url"))
            {
                if let Some(id) = capture(
                    r"(?:^|/)(?:userdetails\.php\?(?:id|uuid)|p_user/user_detail\.php\?uid)=([0-9A-Za-z_-]+)(?:&|$)",
                    href,
                ) {
                    links.push((id, href.to_owned()));
                }
            }
        }
        let ids = links.iter().map(|(id, _)| id).collect::<HashSet<_>>();
        if ids.len() == 1 {
            return Ok(links.remove(0));
        }
        if !ids.is_empty() {
            return Err(failure("site_statistics_identity"));
        }
    }
    Err(failure("authentication"))
}
pub(in crate::sites) fn profile(
    html: &str,
    home: &str,
    id: &str,
    leech: bool,
    template: crate::models::NexusAccountTemplate,
) -> Result<SiteAccount> {
    let document = super::super::nexus::document(html)?;
    let mut account = SiteAccount {
        user_id: clean(id)?,
        username: id.into(),
        ..Default::default()
    };
    let mut fields = std::collections::HashMap::<String, String>::new();
    for row in document.select(&select!("tr")) {
        let cells = row
            .children()
            .filter_map(ElementRef::wrap)
            .filter(|e| matches!(e.value().name(), "td" | "th"))
            .collect::<Vec<_>>();
        if cells.len() >= 2 {
            let label = text(cells[0])
                .trim_end_matches([':', '：'])
                .to_ascii_lowercase();
            if label.len() < 48 {
                fields.insert(label, text(cells[1]));
            }
        }
    }
    let field = |labels: &[&str]| labels.iter().find_map(|l| fields.get(*l)).cloned();
    let selector_text = |css: &str| document.select(&select_optional!(css)?).next().map(text);
    account.username = selector_text(".profile-username")
        .or_else(|| field(&["username", "用户名", "用戶名"]))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| id.into());
    if !leech && account.username == id {
        for anchor in document.select(&select!(
            "a[href*='userdetails.php'], a[href*='user_detail.php']",
        )) {
            let href = anchor.value().attr("href").unwrap_or("");
            if capture(r"(?:id|uuid)=([0-9A-Za-z_-]+)(?:&|$)", href).as_deref() == Some(id) {
                let name = text(anchor);
                if !name.is_empty() {
                    account.username = name;
                    break;
                }
            }
        }
    }
    account.username = clean(&account.username)?;
    account.level = field(&["class", "等级", "等級", "用户等级", "用戶等級"])
        .filter(|v| !v.trim().is_empty())
        .map(|v| clean(&v))
        .transpose()?;
    account.joined_at = field(&[
        "registration date",
        "join date",
        "加入日期",
        "注册日期",
        "註冊日期",
    ])
    .map(|v| clean(&v))
    .transpose()?;
    let hhan_panel = (!leech && home.contains("user-info-panel"))
        .then(|| super::super::nexus::document(home))
        .transpose()?;
    let hhan = hhan_panel
        .as_ref()
        .and_then(|home| home.select(&select_optional!("#user-info-panel")?).next());
    if hhan.is_some() {
        if let Some(level) = selector_text("b[class*='_Name']").filter(|v| !v.is_empty()) {
            account.level = Some(clean(&level)?);
        }
        for label in document.select(&select!("span")) {
            if text(label).trim_end_matches([':', '：']).trim() != "加入日期" {
                continue;
            }
            if let Some(date) = label
                .next_siblings()
                .find_map(ElementRef::wrap)
                .and_then(|value| value.select(&select_optional!("span[title]")?).next())
                .and_then(|value| value.value().attr("title"))
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                account.joined_at = Some(clean(date)?);
                break;
            }
        }
    }
    let hhan_size = |column: usize| {
        fn div_at(parent: ElementRef<'_>, index: usize) -> Option<ElementRef<'_>> {
            parent
                .children()
                .filter_map(ElementRef::wrap)
                .filter(|child| child.value().name() == "div")
                .nth(index)
        }
        let root = div_at(hhan?, 1)?;
        let traffic = div_at(root, 1)?;
        let value = text(div_at(traffic, column - 1)?);
        capture(r"(?i)([\d,.]+\s*[KMGTPI]*B)", &value)
    };
    let project_selector = select!("span#user_info, span#user_info_no_hover");
    let project_traffic = (!leech && home.contains("user_info"))
        .then(|| super::super::nexus::document(home))
        .transpose()?
        .map(|home| {
            home.select(&project_selector)
                .map(text)
                .collect::<Vec<_>>()
                .join(" ")
        });
    let project_size = |label: &str| {
        let value = project_traffic.as_deref()?;
        let pattern = format!(r"(?i){label}[：:]\s*([\d,.]+\s*[GMKT]?(?:i?B)?)");
        let value = capture(&pattern, value)?;
        if value.ends_with(['b', 'B']) {
            Some(value)
        } else {
            Some(format!("{value}B"))
        }
    };
    let mut compact = std::collections::HashMap::new();
    if !leech && home.contains("data-uploader-stats") {
        let home = super::super::nexus::document(home)?;
        if let Some(node) = home
            .select(&select!("[data-uploader-url][data-uploader-stats]"))
            .find(|node| {
                node.value()
                    .attr("data-uploader-url")
                    .and_then(|href| capture(r"(?:^|/)userdetails\.php\?id=(\d+)(?:&|$)", href))
                    .as_deref()
                    == Some(id)
            })
        {
            let attr = |name| {
                node.value()
                    .attr(name)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
            };
            if let Some(name) = attr("data-uploader-label") {
                account.username = clean(name)?;
            }
            if let Some(badge) = attr("data-uploader-badge") {
                let level = badge
                    .strip_prefix('(')
                    .and_then(|value| value.split_once(')'))
                    .map_or(badge, |(_, level)| level.trim());
                if !level.is_empty() {
                    account.level = Some(clean(level)?);
                }
            }
            if let Some(raw) = attr("data-uploader-stats").filter(|raw| raw.len() <= 8192) {
                if let Ok(items) = serde_json::from_str::<Vec<Value>>(raw) {
                    for item in items {
                        let key = match item["tone"]
                            .as_str()
                            .filter(|tone| !tone.is_empty())
                            .or_else(|| {
                                item["label"]
                                    .as_str()
                                    .map(|label| label.trim_matches([' ', '：', ':']))
                            }) {
                            Some("uploaded" | "upload" | "上传量") => "uploaded",
                            Some("downloaded" | "download" | "下载量") => "downloaded",
                            Some("bonus" | "爆米花") => "bonus",
                            Some("active" | "活跃") => "active",
                            _ => continue,
                        };
                        if let Some(value) = item["value"]
                            .as_str()
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                        {
                            compact.insert(key, value.to_owned());
                        }
                    }
                }
            }
            for key in ["ratio", "uploaded", "downloaded", "bonus", "active"] {
                let css = format!(".site-userbar__compact-metric--{key}");
                if let Some(metric) = home.select(&select!(&css)).next() {
                    let value = metric
                        .select(&select!("span"))
                        .map(text)
                        .filter(|v| !v.is_empty())
                        .last()
                        .unwrap_or_else(|| text(metric));
                    if !value.is_empty() {
                        compact.insert(key, value);
                    }
                }
            }
        }
    }
    if let Some(active) = compact.get("active") {
        account.seeding = capture(r"↑\s*([\d,]+)\s*/\s*↓", active)
            .and_then(|value| super::nexus::count(&value).ok());
        account.leeching =
            capture(r"↓\s*([\d,]+)", active).and_then(|value| super::nexus::count(&value).ok());
    }
    let body = text(document.root_element());
    let upload = compact
        .remove("uploaded")
        .filter(|value| size(value).is_ok())
        .or_else(|| hhan_size(4))
        .or_else(|| project_size("上传"))
        .or_else(|| selector_text(".profile-uploaded span"))
        .or_else(|| field(&["uploaded", "上传量", "上傳量", "上传", "上傳"]))
        .or_else(|| {
            capture(
                r"(?i)(?:Uploaded|上传量?|上傳量?)\s*[:：]?\s*([\d,.\s]+[KMGTPEI]*B)",
                &body,
            )
        });
    let download = compact
        .remove("downloaded")
        .filter(|value| size(value).is_ok())
        .or_else(|| hhan_size(5))
        .or_else(|| project_size("下载"))
        .or_else(|| selector_text(".profile-downloaded span"))
        .or_else(|| field(&["downloaded", "下载量", "下載量", "下载", "下載"]))
        .or_else(|| {
            capture(
                r"(?i)(?:Downloaded|下载量?|下載量?)\s*[:：]?\s*([\d,.\s]+[KMGTPEI]*B)",
                &body,
            )
        });
    account.uploaded = upload.map(|v| size(&v)).transpose()?;
    account.downloaded = download.map(|v| size(&v)).transpose()?;
    ratio(
        &mut account,
        compact
            .remove("ratio")
            .or_else(|| {
                let panel = hhan?;
                capture(
                    r"(?i)分享率\s*[:：]?\s*([\d,.]+|∞|Inf(?:inity)?)",
                    &text(panel),
                )
            })
            .or_else(|| selector_text(".profile-ratio span"))
            .or_else(|| field(&["ratio", "share ratio", "分享率"]))
            .or_else(|| {
                capture(
                    r"(?i)(?:Ratio|分享率)\s*[:：]?\s*([\d,.]+|∞|Inf(?:inity)?)",
                    &body,
                )
            }),
    )?;
    let bonus = compact
        .remove("bonus")
        .filter(|value| decimal(value).is_ok())
        .or_else(|| selector_text(".total-TL-points"))
        .or_else(|| field(&["bonus", "bonus points", "魔力值", "积分", "積分"]))
        .or_else(|| {
            document
                .select(&select_optional!("a[href*='mybonus']")?)
                .map(text)
                .find_map(|v| capture(r"([\d][\d,.]*)", &v))
        });
    account.bonus = bonus.map(|v| decimal(&v)).transpose()?;
    if template == crate::models::NexusAccountTemplate::FileList {
        account.bonus = selector_text("a[href*='shop.php']")
            .and_then(|text| capture(r"([\d,.]+)", &text))
            .and_then(|value| decimal(&value).ok())
            .or(account.bonus);
        if let Some(seed_bonus) = field(&["seed bonus"]) {
            account.seeding = capture(
                r"(?i)(?:seeding|seeded torrents)\s*[:(]?\s*([\d,]+)",
                &seed_bonus,
            )
            .and_then(|count| super::nexus::count(&count).ok());
            account.seeding_bytes = capture(r"(?i)([\d,.]+\s*[KMGTPI]*B)", &seed_bonus)
                .and_then(|value| size(&value).ok());
            account.seeding_summary = account.seeding.is_some() || account.seeding_bytes.is_some();
        }
    }
    require_traffic(&account)?;
    Ok(account)
}
pub(in crate::sites) fn is_next_link(anchor: ElementRef<'_>) -> bool {
    if anchor.value().attr("rel").is_some_and(|rel| {
        rel.split_ascii_whitespace()
            .any(|token| token.eq_ignore_ascii_case("next"))
    }) {
        return true;
    }
    let label = text(anchor);
    let plain =
        label.trim_matches(|c: char| c.is_whitespace() || matches!(c, '>' | '›' | '»' | '→'));
    matches!(plain, "下一页" | "下一頁")
        || plain.eq_ignore_ascii_case("next")
        || matches!(label.as_str(), ">" | ">>" | "›" | "»" | "→")
}
pub(in crate::sites) fn seeding_html(
    html: &str,
    leech: bool,
    template: crate::models::NexusAccountTemplate,
) -> Result<(Vec<SeedingSample>, Option<String>)> {
    let document = super::super::nexus::document(html)?;
    let mut samples = vec![];
    let mut indices = if leech {
        (1, 6)
    } else {
        match template {
            crate::models::NexusAccountTemplate::Pterclub => (3, 4),
            crate::models::NexusAccountTemplate::Keepfrds => (4, 5),
            crate::models::NexusAccountTemplate::FileList => (5, 6),
            _ => (2, 3),
        }
    };
    let mut headers = (false, false);
    let size_pattern = regex::Regex::new(r"(?i)^\s*[\d,.]+\s*[KMGTPEI]*B\s*$")
        .map_err(|_| failure("site_statistics_response"))?;
    let has_torrent_table = document.select(&select!("table.torrents")).next().is_some();
    for row in document.select(&select!(if has_torrent_table {
        "table.torrents tr"
    } else {
        "table tr"
    })) {
        // Overlapping selector alternatives return each element once.
        let cells = row
            .children()
            .filter_map(ElementRef::wrap)
            .filter(|e| matches!(e.value().name(), "td" | "th"))
            .collect::<Vec<_>>();
        for (i, cell) in cells.iter().enumerate() {
            let label = text(*cell).to_ascii_lowercase();
            let markers = cell
                .select(&select!("img"))
                .filter_map(|e| e.value().attr("alt"))
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            if matches!(label.as_str(), "size" | "大小") || markers == "size" {
                indices.0 = i;
                headers.0 = true;
            }
            if matches!(label.as_str(), "seeders" | "在做种" | "做种数") || markers == "seeders"
            {
                indices.1 = i;
                headers.1 = true;
            }
        }
        if cells.len() <= indices.0.max(indices.1) {
            continue;
        }
        let size_text = text(cells[indices.0]);
        if !size_pattern.is_match(&size_text) {
            if row
                .select(&select!(
                    "a[href*='details.php'], a[href*='/torrent/'], a[href*='download.php']",
                ))
                .next()
                .is_some()
            {
                return Err(failure("site_statistics_response"));
            }
            continue;
        }
        let seeders = text(cells[indices.1])
            .replace(',', "")
            .parse::<u32>()
            .map_err(|_| failure("site_statistics_response"))?;
        samples.push(SeedingSample {
            seeders,
            bytes: size(&size_text)?,
        });
        if samples.len() > 2000 {
            return Err(failure("site_limit"));
        }
    }
    let next = document
        .select(&select!("a[href]"))
        .find(|a| is_next_link(*a))
        .and_then(|e| e.value().attr("href"))
        .map(str::to_owned);
    let body = text(document.root_element()).to_ascii_lowercase();
    let explicitly_empty = [
        "no torrents",
        "no seeding torrents",
        "没有做种",
        "没有种子",
        "沒有種子",
        "无做种",
        "暂无数据",
    ]
    .iter()
    .any(|marker| body.contains(marker));
    let summary = !leech && super::nexus::summary(html)?.count.is_some();
    if samples.is_empty() && !(headers.0 && headers.1) && !explicitly_empty && !summary {
        return Err(AppError::new(
            "site_statistics_response",
            "The site did not return a recognizable seeding list.",
        ));
    }
    Ok((samples, next))
}
pub(in crate::sites) fn set_seeding(
    account: &mut SiteAccount,
    samples: Vec<SeedingSample>,
    complete: bool,
) -> Result<()> {
    let bytes = samples.iter().try_fold(0u64, |sum, s| {
        sum.checked_add(s.bytes)
            .ok_or_else(|| failure("site_statistics_response"))
    })?;
    if complete {
        account.seeding = Some(samples.len() as u32);
        account.seeding_bytes = Some(bytes);
    }
    account.distribution = samples;
    account.seeding_complete = complete;
    Ok(())
}
