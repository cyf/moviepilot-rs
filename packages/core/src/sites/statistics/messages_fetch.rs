//! Bounded account inbox reads; message bodies are collected only when enabled for this site.
use super::super::DirectSite;
use crate::{
    models::SiteKind,
    sites::statistics::{failure, messages, nexus, parse, SiteAccount},
    Result,
};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

impl DirectSite {
    pub(in crate::sites) async fn statistics_message_receipt(&self, source_id: &str) -> Result<()> {
        if self.config.collect_messages && nexus::rabbit(&self.config) {
            let id = messages::source_id(
                source_id
                    .strip_prefix("rabbit:")
                    .ok_or_else(|| failure("site_messages_response"))?,
            )?;
            let id = id
                .parse::<u64>()
                .map_err(|_| failure("site_messages_response"))?;
            let response = self
                .rabbit_request(
                    "api/general?loading=true",
                    json!({
                        "action": "readMessage", "data": {"ids": [id]},
                    }),
                )
                .await?;
            if !response.is_object() || response["success"] == false || !response["error"].is_null()
            {
                return Err(failure("site_messages_acknowledgement"));
            }
            return Ok(());
        }
        if self.config.kind != SiteKind::Mtorrent || !self.config.collect_messages {
            return Err(failure("site_messages_unsupported"));
        }
        let id = messages::source_id(
            source_id
                .strip_prefix("mteam:")
                .ok_or_else(|| failure("site_messages_response"))?,
        )?;
        // The durable receipt journal owns retries; one attempt sends exactly one request.
        let response = self
            .request(
                reqwest::Method::POST,
                self.endpoint("api/msg/markRead")?,
                true,
            )?
            .form(&[("msgId", id)])
            .send()
            .await?;
        self.json(crate::providers::checked(response).await?)
            .await?;
        Ok(())
    }
    pub(super) async fn statistics_messages(&self, account: &mut SiteAccount, home: Option<&str>) {
        if let Some(home) = home {
            match messages::unread(home) {
                Ok(count) => account.unread_messages = count,
                Err(error) => account.messages_error = Some(error.code),
            }
        }
        if !self.config.collect_messages {
            return;
        }
        let result = tokio::time::timeout(Duration::from_secs(30), async {
            match self.config.kind {
                SiteKind::NexusPhp if nexus::rabbit(&self.config) => {
                    self.rabbit_messages(account).await
                }
                SiteKind::NexusPhp => self.nexus_messages(account).await,
                SiteKind::Mtorrent => self.mteam_messages(account).await,
                SiteKind::Rousi => self.rousi_messages(account).await,
                SiteKind::Sunnypt => self.sunnypt_messages(account).await,
                SiteKind::TorrentLeech
                | SiteKind::Milkie
                | SiteKind::Yema
                | SiteKind::Tnode
                | SiteKind::Haidan
                | SiteKind::Gazelle
                | SiteKind::Unit3d
                | SiteKind::Iptorrents
                | SiteKind::Hddolby => Err(failure("site_messages_unsupported")),
            }
        })
        .await
        .unwrap_or_else(|_| Err(failure("timeout")));
        match result {
            Ok(()) => {
                account.messages_complete = true;
                account.messages_error = None;
            }
            Err(error) => account.messages_error = Some(error.code),
        }
    }

    async fn rabbit_messages(&self, account: &mut SiteAccount) -> Result<()> {
        let mut seen = HashSet::new();
        let mut bytes = 0;
        for page in 1..=10 {
            let value = self
                .rabbit_request(
                    "api/general",
                    json!({
                        "page": page, "limit": 100, "action": "getMessageIn",
                    }),
                )
                .await?;
            let rows = value["data"]
                .as_array()
                .ok_or_else(|| failure("site_messages_response"))?;
            if rows.len() > 100 {
                return Err(failure("site_limit"));
            }
            for row in rows {
                if !matches!(row["unread"].as_str(), Some("yes"))
                    && row["unread"].as_bool() != Some(true)
                {
                    continue;
                }
                let id = parse::number(&row["id"])?
                    .filter(|id| *id > 0)
                    .ok_or_else(|| failure("site_messages_response"))?;
                if !seen.insert(id) {
                    continue;
                }
                if seen.len() > messages::MAX_MESSAGES {
                    return Err(failure("site_limit"));
                }
                let text = |field| row[field].as_str().unwrap_or_default().trim().to_owned();
                let message = messages::message(
                    format!("rabbit:{id}"),
                    text("subject"),
                    text("added"),
                    text("msg"),
                )?;
                bytes += message.body.len();
                if bytes > messages::MAX_MESSAGE_BYTES {
                    return Err(failure("site_limit"));
                }
                account.messages.push(message);
            }
            if rows.len() < 100 {
                account.unread_messages = u32::try_from(seen.len()).ok();
                return Ok(());
            }
        }
        Err(failure("site_messages_incomplete"))
    }
    fn message_url(&self, url: url::Url, action: &str, mailbox: &str) -> Result<url::Url> {
        if url.origin() != self.base.origin()
            || url.path() != self.endpoint("messages.php")?.path()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(failure("site_statistics_identity"));
        }
        let mut parameters = HashMap::new();
        for (key, value) in url.query_pairs() {
            if !["action", "box", "unread", "page", "id"].contains(&key.as_ref())
                || parameters
                    .insert(key.into_owned(), value.into_owned())
                    .is_some()
            {
                return Err(failure("site_statistics_identity"));
            }
        }
        if parameters
            .get("action")
            .is_some_and(|value| value != action)
            || parameters.get("box").is_some_and(|value| value != mailbox)
            || parameters.get("unread").is_some_and(|value| value != "yes")
            || parameters
                .get("page")
                .is_some_and(|value| value.parse::<u32>().is_err())
        {
            return Err(failure("site_statistics_identity"));
        }
        if action == "viewmessage" {
            messages::source_id(
                parameters
                    .get("id")
                    .ok_or_else(|| failure("site_statistics_identity"))?,
            )?;
        } else if parameters.contains_key("id") {
            return Err(failure("site_statistics_identity"));
        }
        parameters.insert("action".into(), action.into());
        parameters.insert("box".into(), mailbox.into());
        if action == "viewmailbox" {
            parameters.insert("unread".into(), "yes".into());
        }
        let mut url = url;
        // Stable parameter order makes repeated routes detectable even if the page reorders them.
        let mut parameters = parameters.into_iter().collect::<Vec<_>>();
        parameters.sort();
        url.set_query(None);
        url.query_pairs_mut().extend_pairs(parameters);
        Ok(url)
    }
    async fn nexus_messages(&self, account: &mut SiteAccount) -> Result<()> {
        if account.unread_messages == Some(0) {
            return Ok(());
        }
        let mut visited = HashSet::new();
        let mut ids = HashSet::new();
        let mut pending = vec![];
        // Gather links before opening messages: reading a message can remove it from the unread list.
        let audiences = self
            .base
            .host_str()
            .is_some_and(|host| matches!(host, "audiences.me" | "www.audiences.me"));
        let mailboxes: &[&str] = if audiences { &["1"] } else { &["1", "-2"] };
        for &mailbox in mailboxes {
            let mut url =
                self.message_url(self.endpoint("messages.php")?, "viewmailbox", mailbox)?;
            let mut exhausted = false;
            for page in 0..10 {
                if !visited.insert(url.to_string()) {
                    return Err(failure("site_messages_response"));
                }
                let html = self.statistics_html(url.clone()).await?;
                let (links, next) = messages::links(&html, audiences)?;
                let previous_count = pending.len();
                for link in links {
                    let message = self.message_url(
                        url.join(&link.href)
                            .map_err(|_| failure("site_statistics_identity"))?,
                        "viewmessage",
                        mailbox,
                    )?;
                    let Some((_, id_value)) = message.query_pairs().find(|(key, _)| key == "id")
                    else {
                        continue;
                    };
                    let id = messages::source_id(&id_value)?;
                    if ids.insert(id.clone()) {
                        pending.push((message, format!("nexus:{id}"), link.preview));
                    }
                    if pending.len() > messages::MAX_MESSAGES {
                        return Err(failure("site_limit"));
                    }
                }
                if audiences
                    && (pending.len() == previous_count
                        || account
                            .unread_messages
                            .is_some_and(|count| pending.len() >= count as usize))
                {
                    exhausted = true;
                    break;
                }
                if audiences && next.is_none() {
                    let mut next_url = self.endpoint("messages.php")?;
                    next_url
                        .query_pairs_mut()
                        .append_pair("page", &(page + 1).to_string());
                    url = self.message_url(next_url, "viewmailbox", mailbox)?;
                    continue;
                }
                let Some(next) = next else {
                    exhausted = true;
                    break;
                };
                url = self.message_url(
                    url.join(&next)
                        .map_err(|_| failure("site_statistics_identity"))?,
                    "viewmailbox",
                    mailbox,
                )?;
            }
            if !exhausted {
                return Err(failure("site_messages_incomplete"));
            }
        }
        let count = pending.len() as u32;
        if account.unread_messages.is_none() {
            account.unread_messages = Some(count);
        }
        let mut bytes = 0;
        let mut incomplete = false;
        for (url, source, preview) in pending {
            let result = match self.statistics_html(url).await {
                Ok(html) => messages::content(&html, source, preview),
                Err(error) => Err(error),
            };
            let message = match result {
                Ok(message) => message,
                Err(_) if audiences => {
                    incomplete = true;
                    continue;
                }
                Err(error) => return Err(error),
            };
            bytes += message.body.len();
            if bytes > messages::MAX_MESSAGE_BYTES {
                return Err(failure("site_limit"));
            }
            account.messages.push(message);
        }
        if incomplete
            || account
                .unread_messages
                .is_some_and(|expected| expected > count)
        {
            return Err(failure("site_messages_incomplete"));
        }
        Ok(())
    }
    async fn mteam_messages(&self, account: &mut SiteAccount) -> Result<()> {
        let mut ids = HashSet::new();
        let mut bytes = 0;
        let mut visited = 0;
        for page in 1..=10 {
            let data=self.statistics_json("api/msg/search",json!({"keyword":"","box":"-2","type":"pageNumber","pageNumber":page,"pageSize":100}),false).await?;
            let rows = data["data"]["data"]
                .as_array()
                .ok_or_else(|| failure("site_messages_response"))?;
            if rows.len() > 100 {
                return Err(failure("site_limit"));
            }
            let total = parse::number(&data["data"]["total"])?;
            for row in rows {
                let unread = row["unread"]
                    .as_bool()
                    .ok_or_else(|| failure("site_messages_response"))?;
                if !unread {
                    continue;
                }
                let id = row["id"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| row["id"].as_u64().map(|id| id.to_string()))
                    .ok_or_else(|| failure("site_messages_response"))?;
                let id = messages::source_id(&id)?;
                if !ids.insert(id.clone()) {
                    return Err(failure("site_messages_response"));
                }
                if account.messages.len() >= messages::MAX_MESSAGES {
                    return Err(failure("site_messages_incomplete"));
                }
                let value = |key: &str| {
                    row[key]
                        .as_str()
                        .ok_or_else(|| failure("site_messages_response"))
                };
                let body = scraper::Html::parse_fragment(value("context")?);
                let message = messages::message(
                    format!("mteam:{id}"),
                    value("title")?.into(),
                    value("createdDate")?.into(),
                    parse::text(body.root_element()),
                )?;
                bytes += message.body.len();
                if bytes > messages::MAX_MESSAGE_BYTES {
                    return Err(failure("site_limit"));
                }
                account.messages.push(message);
            }
            visited += rows.len() as u64;
            if rows.len() < 100 || total.is_some_and(|total| visited >= total) {
                account.unread_messages = Some(account.messages.len() as u32);
                return Ok(());
            }
        }
        Err(failure("site_messages_incomplete"))
    }
    async fn rousi_messages(&self, account: &mut SiteAccount) -> Result<()> {
        let mut ids = HashSet::new();
        let mut bytes = 0;
        let mut page = 0u32;
        let mut total_pages = 1u32;
        while page < total_pages && page < 10 {
            let mut url = self.endpoint("api/messages")?;
            url.query_pairs_mut()
                .append_pair("page", &page.to_string())
                .append_pair("page_size", "100")
                .append_pair("unread_only", "true");
            let value = self
                .json_document(
                    self.read(self.request(reqwest::Method::GET, url, true)?)
                        .await?,
                )
                .await?;
            if value["code"].as_i64() != Some(0) && value["code"].as_u64() != Some(0) {
                return Err(failure("site_messages_response"));
            }
            let data = &value["data"];
            total_pages = parse::number(&data["total_pages"])?
                .map(u32::try_from)
                .transpose()
                .map_err(|_| failure("site_messages_response"))?
                .unwrap_or(0);
            let rows = data["messages"]
                .as_array()
                .ok_or_else(|| failure("site_messages_response"))?;
            if rows.len() > 100 {
                return Err(failure("site_limit"));
            }
            for row in rows {
                let id = row["id"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| row["id"].as_u64().map(|id| id.to_string()))
                    .ok_or_else(|| failure("site_messages_response"))?;
                let id = messages::source_id(&id)?;
                if !ids.insert(id.clone()) {
                    return Err(failure("site_messages_response"));
                }
                if account.messages.len() >= messages::MAX_MESSAGES {
                    return Err(failure("site_messages_incomplete"));
                }
                let title = row["title"]
                    .as_str()
                    .ok_or_else(|| failure("site_messages_response"))?;
                let date = row["created_at"]
                    .as_str()
                    .ok_or_else(|| failure("site_messages_response"))?;
                let body = row["content"]
                    .as_str()
                    .ok_or_else(|| failure("site_messages_response"))?;
                let message = messages::message(
                    format!("rousi:{id}"),
                    title.into(),
                    date.into(),
                    body.into(),
                )?;
                bytes += message.body.len();
                if bytes > messages::MAX_MESSAGE_BYTES {
                    return Err(failure("site_limit"));
                }
                account.messages.push(message);
            }
            page += 1;
            if rows.len() < 100 {
                break;
            }
        }
        account.unread_messages = Some(account.messages.len() as u32);
        Ok(())
    }
    async fn sunnypt_messages(&self, account: &mut SiteAccount) -> Result<()> {
        let mut ids = HashSet::new();
        let mut bytes = 0;
        for page in 1..=10 {
            let mut url = self.endpoint("messages")?;
            url.query_pairs_mut()
                .append_pair("unread_only", "true")
                .append_pair("page", &page.to_string())
                .append_pair("page_size", "100");
            let value = self
                .json_document(
                    self.read(self.request(reqwest::Method::GET, url, true)?)
                        .await?,
                )
                .await?;
            if value["code"].as_str() != Some("0")
                && value["code"].as_i64() != Some(0)
                && value["code"].as_u64() != Some(0)
            {
                return Err(failure("site_messages_response"));
            }
            let data = &value["data"];
            if let Some(count) = parse::number(&data["unread_count"])? {
                account.unread_messages = u32::try_from(count).ok();
            }
            let rows = data["items"]
                .as_array()
                .ok_or_else(|| failure("site_messages_response"))?;
            if rows.len() > 100 {
                return Err(failure("site_limit"));
            }
            for row in rows {
                if row["unread"].as_bool() == Some(false) {
                    continue;
                }
                let id = row["id"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| row["id"].as_u64().map(|id| id.to_string()))
                    .ok_or_else(|| failure("site_messages_response"))?;
                let id = messages::source_id(&id)?;
                if !ids.insert(id.clone()) {
                    return Err(failure("site_messages_response"));
                }
                if account.messages.len() >= messages::MAX_MESSAGES {
                    return Err(failure("site_messages_incomplete"));
                }
                let title = row["title"]
                    .as_str()
                    .ok_or_else(|| failure("site_messages_response"))?;
                let date = row["created_at"]
                    .as_str()
                    .ok_or_else(|| failure("site_messages_response"))?;
                let body = row["content"]
                    .as_str()
                    .ok_or_else(|| failure("site_messages_response"))?;
                let message = messages::message(
                    format!("sunnypt:{id}"),
                    title.into(),
                    date.into(),
                    body.into(),
                )?;
                bytes += message.body.len();
                if bytes > messages::MAX_MESSAGE_BYTES {
                    return Err(failure("site_limit"));
                }
                account.messages.push(message);
            }
            if data["has_more"].as_bool() != Some(true) {
                account.unread_messages = Some(
                    account
                        .unread_messages
                        .unwrap_or(account.messages.len() as u32),
                );
                return Ok(());
            }
        }
        Err(failure("site_messages_incomplete"))
    }
}
